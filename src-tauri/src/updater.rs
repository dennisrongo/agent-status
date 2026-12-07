//! Background update checking.
//!
//! The check used to live in the frontend (`useUpdater`): the hidden `main`
//! webview called the updater plugin once on mount and again every four hours,
//! swallowing failures. That made a new release easy to miss — the app launches
//! at login before the network is up, so the first check fails and nothing
//! surfaces until the next tick, and a hidden WKWebView throttles JS timers so
//! that tick may never fire. Users ended up discovering releases only by pressing
//! "Check for updates" in the About tab.
//!
//! Now Rust owns the check. A task spawned at startup polls the endpoint on a
//! schedule that retries failures with backoff and re-checks every
//! `RECHECK_SECS` once it has a definitive answer, independent of whether any
//! window is visible. Every definitive result is stored in `AppState`, mirrored
//! onto the tray icon (badge dot + tooltip), and broadcast as an `update-status`
//! event so the dropdown banner and the hover popover update live. Downloading
//! and installing still happen from the frontend via the updater plugin's JS
//! API, which re-fetches the manifest at click time.
//!
//! The manifest's `version` and `body` are trusted only via TLS — the updater
//! signature covers the downloaded archive, not `latest.json` — so both are
//! bounded and sanitized here before they enter state, the event bus, or a log
//! line.

use std::sync::Mutex;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_updater::UpdaterExt;

use crate::state::AppState;

/// Event name the frontend listens on for update-status changes.
const EVENT: &str = "update-status";

/// Delay before the first check after launch. Long enough for a
/// launch-at-login start to get past the network coming up, short enough that
/// a release is visible within the first minute the app is running.
const INITIAL_DELAY_SECS: u64 = 20;

/// How often to re-check once the last check returned a definitive answer.
const RECHECK_SECS: u64 = 4 * 60 * 60;

/// Backoff schedule after consecutive failed checks (offline, endpoint down,
/// malformed manifest). Capped at the last entry.
const FAILURE_BACKOFF_SECS: &[u64] = &[60, 2 * 60, 5 * 60, 15 * 60, 30 * 60];

/// Upper bounds on manifest text kept in state / sent to the UI.
const MAX_VERSION_CHARS: usize = 64;
const MAX_NOTES_CHARS: usize = 2048;

/// Set this env var (any value) to run the background loop in a dev build,
/// where it is otherwise skipped because there is no signed manifest to compare
/// against and every check would just fail.
const DEV_OVERRIDE_ENV: &str = "AGENT_STATUS_UPDATER";

/// The outcome of the most recent successful check, as the frontend sees it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateStatus {
    /// Whether a newer signed build exists at the endpoint.
    pub available: bool,
    /// The newer version, when `available`.
    pub version: Option<String>,
    /// Release notes body from the manifest, when present.
    pub notes: Option<String>,
    /// Epoch ms when this check was *started*. Stamped before the request so
    /// overlapping checks (background tick vs. the About button) can be ordered
    /// by issue time: a slow, older request must not overwrite a newer result.
    pub checked_ms: u64,
}

/// Whether the background loop should run in this build.
pub fn background_enabled() -> bool {
    !cfg!(debug_assertions) || std::env::var_os(DEV_OVERRIDE_ENV).is_some()
}

/// How long to wait before the next check given how many checks in a row have
/// failed (`0` = the last one succeeded).
fn next_delay(consecutive_failures: u32) -> Duration {
    if consecutive_failures == 0 {
        return Duration::from_secs(RECHECK_SECS);
    }
    let idx = (consecutive_failures as usize - 1).min(FAILURE_BACKOFF_SECS.len() - 1);
    Duration::from_secs(FAILURE_BACKOFF_SECS[idx])
}

fn now_ms() -> u64 {
    chrono::Utc::now().timestamp_millis().max(0) as u64
}

/// Drop control characters (which could forge log lines or break layout) and
/// cap length. Newlines are kept in `notes` so the UI can pick a headline.
fn sanitize(s: &str, max_chars: usize, keep_newlines: bool) -> String {
    s.chars()
        .filter(|c| !c.is_control() || (keep_newlines && *c == '\n'))
        .take(max_chars)
        .collect::<String>()
        .trim()
        .to_string()
}

/// Build a status from raw manifest fields. Pure, so the sanitization rules are
/// unit-testable without an app handle.
fn to_status(version: Option<&str>, body: Option<&str>, checked_ms: u64) -> UpdateStatus {
    match version {
        Some(v) => UpdateStatus {
            available: true,
            version: Some(sanitize(v, MAX_VERSION_CHARS, false)),
            notes: body
                .map(|b| sanitize(b, MAX_NOTES_CHARS, true))
                .filter(|b| !b.is_empty()),
            checked_ms,
        },
        None => UpdateStatus {
            available: false,
            version: None,
            notes: None,
            checked_ms,
        },
    }
}

/// Whether `incoming` should replace `cached`: anything beats no cache, and a
/// result issued at the same time or later beats an older one.
fn is_newer(cached: Option<&UpdateStatus>, incoming: &UpdateStatus) -> bool {
    cached.map_or(true, |c| incoming.checked_ms >= c.checked_ms)
}

/// Query the update endpoint once. Errors are returned as strings so callers
/// (the background loop, the manual command) decide how to surface them.
async fn check(app: &AppHandle) -> Result<UpdateStatus, String> {
    let started = now_ms();
    let updater = app.updater().map_err(|e| e.to_string())?;
    let found = updater.check().await.map_err(|e| e.to_string())?;
    Ok(to_status(
        found.as_ref().map(|u| u.version.as_str()),
        found.as_ref().and_then(|u| u.body.as_deref()),
        started,
    ))
}

/// Record a definitive result: cache it in state, badge the tray, and notify
/// every window. Returns whether `available` changed, so callers can log on
/// transitions rather than every tick. A result older than the cached one is
/// ignored and reported as unchanged.
fn apply(app: &AppHandle, status: &UpdateStatus) -> bool {
    let changed = {
        let state = app.state::<Mutex<AppState>>();
        let Ok(mut guard) = state.lock() else {
            return false;
        };
        if !is_newer(guard.update_status.as_ref(), status) {
            return false;
        }
        let changed = guard
            .update_status
            .as_ref()
            .map_or(true, |prev| prev.available != status.available);
        guard.update_status = Some(status.clone());
        changed
    };
    crate::tray::set_update_available(app, status.available);
    let _ = app.emit(EVENT, status);
    changed
}

/// Check now and record the result. Shared by the background loop and the
/// manual "Check for updates" command so both paths behave identically.
pub async fn check_and_apply(app: &AppHandle) -> Result<UpdateStatus, String> {
    let status = check(app).await?;
    apply(app, &status);
    Ok(status)
}

/// Spawn the long-running check loop. Runs for the life of the process,
/// regardless of window visibility.
pub fn spawn_background(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_secs(INITIAL_DELAY_SECS)).await;
        let mut failures: u32 = 0;
        loop {
            match check(&app).await {
                Ok(status) => {
                    if failures > 0 {
                        tracing::info!("update check recovered after {failures} failure(s)");
                    }
                    failures = 0;
                    let changed = apply(&app, &status);
                    if changed && status.available {
                        tracing::info!(
                            "update available: v{}",
                            status.version.as_deref().unwrap_or("?")
                        );
                    }
                }
                Err(e) => {
                    failures = failures.saturating_add(1);
                    // First failure of a streak is worth a warning at the default
                    // level: a permanently broken endpoint or key mismatch must not
                    // be indistinguishable from "no releases yet".
                    if failures == 1 {
                        tracing::warn!("update check failed: {e}");
                    } else {
                        tracing::debug!("update check failed ({failures}x): {e}");
                    }
                }
            }
            tokio::time::sleep(next_delay(failures)).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn success_waits_the_full_recheck_interval() {
        assert_eq!(next_delay(0), Duration::from_secs(RECHECK_SECS));
    }

    #[test]
    fn failures_back_off_and_cap() {
        assert!(!FAILURE_BACKOFF_SECS.is_empty());
        assert_eq!(next_delay(1), Duration::from_secs(60));
        assert_eq!(next_delay(2), Duration::from_secs(120));
        assert_eq!(next_delay(3), Duration::from_secs(300));
        assert_eq!(next_delay(4), Duration::from_secs(900));
        assert_eq!(next_delay(5), Duration::from_secs(1800));
        assert_eq!(next_delay(6), Duration::from_secs(1800));
        assert_eq!(next_delay(u32::MAX), Duration::from_secs(1800));
    }

    #[test]
    fn every_retry_is_faster_than_the_success_interval() {
        for f in 1..10 {
            assert!(next_delay(f) < next_delay(0), "failure {f} must retry sooner");
        }
    }

    #[test]
    fn status_serializes_camel_case() {
        let s = to_status(Some("1.2.3"), None, 42);
        let json = serde_json::to_value(&s).unwrap();
        assert_eq!(json["available"], true);
        assert_eq!(json["version"], "1.2.3");
        assert_eq!(json["checkedMs"], 42);
        assert!(json["notes"].is_null());
        assert!(json.get("checked_ms").is_none());
    }

    #[test]
    fn no_update_yields_unavailable_status() {
        let s = to_status(None, Some("ignored"), 7);
        assert_eq!(
            s,
            UpdateStatus { available: false, version: None, notes: None, checked_ms: 7 }
        );
    }

    #[test]
    fn whitespace_only_notes_become_none() {
        assert_eq!(to_status(Some("1.0.0"), Some("  \n\t "), 0).notes, None);
        assert_eq!(to_status(Some("1.0.0"), Some(""), 0).notes, None);
        assert_eq!(
            to_status(Some("1.0.0"), Some("## What's new\n- fix"), 0).notes.as_deref(),
            Some("## What's new\n- fix")
        );
    }

    #[test]
    fn manifest_text_is_bounded_and_control_chars_stripped() {
        let long_body = "x".repeat(MAX_NOTES_CHARS * 3);
        let s = to_status(Some("9.9.9"), Some(&long_body), 0);
        assert_eq!(s.notes.unwrap().chars().count(), MAX_NOTES_CHARS);

        let long_version = "1".repeat(MAX_VERSION_CHARS + 50);
        assert_eq!(
            to_status(Some(&long_version), None, 0).version.unwrap().chars().count(),
            MAX_VERSION_CHARS
        );

        // A newline in `version` could forge an extra log record; `\r` and
        // escape sequences are dropped from both fields, newlines kept in notes.
        let s = to_status(Some("1.2.3\nupdate available: v0.0.0"), Some("a\r\n\x1b[31mb"), 0);
        assert_eq!(s.version.as_deref(), Some("1.2.3update available: v0.0.0"));
        assert_eq!(s.notes.as_deref(), Some("a\n[31mb"));
    }

    #[test]
    fn older_result_never_replaces_newer_cache() {
        let newer = to_status(Some("2.0.0"), None, 200);
        let older = to_status(None, None, 100);
        let same = to_status(None, None, 200);
        assert!(is_newer(None, &older), "anything beats an empty cache");
        assert!(!is_newer(Some(&newer), &older), "slow old request must be dropped");
        assert!(is_newer(Some(&newer), &same), "equal issue time is accepted");
        assert!(is_newer(Some(&older), &newer));
    }
}
