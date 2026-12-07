//! Shared application state: the most recent usage snapshot and user settings.

use chrono::{DateTime, Utc};

use crate::scanner::{Bucket, UsageSnapshot};
use crate::settings::Settings;
use crate::vendors::VendorStatus;

/// An in-progress Copilot device-flow authorization, held between
/// `copilot_device_start` and the poll that completes (or expires) it. Carries
/// the user-facing fields too so a repeat `copilot_device_start` can return the
/// same in-flight code rather than orphaning it with a new one.
#[derive(Clone)]
pub struct PendingDevice {
    pub device_code: String,
    pub user_code: String,
    pub verification_uri: String,
    /// Pre-filled verification URL, re-opened in the browser if the user
    /// re-triggers a connect for this still-valid code.
    pub verification_uri_complete: String,
    pub interval: u64,
    pub expires_at: DateTime<Utc>,
}

impl PendingDevice {
    /// Whether this device code is still within its validity window.
    pub fn is_valid(&self, now: DateTime<Utc>) -> bool {
        now < self.expires_at
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
    }

    #[test]
    fn pending_device_validity_window() {
        let p = PendingDevice {
            device_code: "dc".into(),
            user_code: "AB-CD".into(),
            verification_uri: "https://github.com/login/device".into(),
            verification_uri_complete: "https://github.com/login/device?user_code=AB-CD".into(),
            interval: 5,
            expires_at: at("2026-06-20T12:15:00Z"),
        };
        assert!(p.is_valid(at("2026-06-20T12:14:59Z")), "before expiry → valid");
        assert!(!p.is_valid(at("2026-06-20T12:15:00Z")), "at expiry → expired");
        assert!(!p.is_valid(at("2026-06-20T12:20:00Z")), "after expiry → expired");
    }
}

/// An in-progress in-app Claude OAuth login (authorization-code + PKCE), held
/// between `claude_login_start` and `claude_login_finish`. The PKCE `verifier`
/// and `state` stay here so they never round-trip through the UI.
#[derive(Clone)]
pub struct PendingClaudeLogin {
    pub verifier: String,
    pub state: String,
    pub expires_at: DateTime<Utc>,
}

impl PendingClaudeLogin {
    pub fn is_valid(&self, now: DateTime<Utc>) -> bool {
        now < self.expires_at
    }
}

/// An in-progress in-app Codex ChatGPT OAuth login. The PKCE verifier and
/// loopback port stay here so cancel can wake the listener; secrets never
/// round-trip through the UI.
#[derive(Clone)]
pub struct PendingCodexLogin {
    pub verifier: String,
    pub state: String,
    pub redirect_uri: String,
    pub port: u16,
    pub cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    pub expires_at: DateTime<Utc>,
}

impl PendingCodexLogin {
    pub fn is_valid(&self, now: DateTime<Utc>) -> bool {
        now < self.expires_at
    }
}

#[derive(Default)]
pub struct AppState {
    pub snapshot: Option<UsageSnapshot>,
    pub settings: Settings,
    /// In-flight Copilot device-flow authorization, if any.
    pub pending_copilot_device: Option<PendingDevice>,
    /// In-flight in-app Claude OAuth login, if any.
    pub pending_claude_login: Option<PendingClaudeLogin>,
    /// In-flight in-app Codex ChatGPT OAuth login, if any.
    pub pending_codex_login: Option<PendingCodexLogin>,
    /// Last *successful* live Claude meters. The `/usage` endpoint rate-limits
    /// aggressively when polled, so a failed refresh reuses this instead of
    /// swapping in the local estimate — which is on a different scale and would
    /// make the meters visibly flip-flop between two number systems.
    pub live_claude_buckets: Option<Vec<Bucket>>,
    /// When the live Claude `/usage` endpoint was last *attempted*. Used to
    /// throttle it well below the log-scan cadence (see `LIVE_CLAUDE_MIN_SECS`),
    /// since session/weekly windows move slowly and the endpoint throttles hard.
    pub live_claude_attempted_at: Option<DateTime<Utc>>,
    /// When an automatic token *refresh* was last attempted. The token endpoint
    /// rate-limits hard, so a dead/expired refresh token isn't retried more than
    /// once per `LIVE_CLAUDE_REFRESH_MIN_SECS` while the window stays open.
    pub live_claude_refresh_attempted_at: Option<DateTime<Utc>>,
    /// Last *successful* live Copilot reading. Editor Copilot clients cache the
    /// quota and keep showing it through a transient blip; we do the same, so a
    /// momentary network / HTTP 429 error doesn't flip the card to a "connect"
    /// prompt (and so the dropdown and the tray preview agree). Cleared on a
    /// terminal auth failure (revoked token / lost subscription).
    pub copilot_last_good: Option<VendorStatus>,
    /// When the Copilot `/copilot_internal/user` endpoint was last attempted.
    /// Throttles it (see `COPILOT_MIN_SECS`) so opening the dropdown (two
    /// near-simultaneous collects) and every tray hover don't hammer the
    /// undocumented endpoint into rate-limiting.
    pub copilot_attempted_at: Option<DateTime<Utc>>,
    /// When `copilot_last_good` was captured. Bounds how long a cached reading is
    /// served through a sustained outage (see `COPILOT_CACHE_MAX_SECS`), so a
    /// days-long endpoint failure can't keep presenting a quota window that has
    /// since reset as if it were current.
    pub copilot_last_good_at: Option<DateTime<Utc>>,
    /// Last *successful* Bailian CLI reading. The `bl` shell-out can fail
    /// transiently (network blip, CLI timeout, momentary auth hiccup); keeping
    /// the last good reading means one bad tick doesn't flip the Alibaba card
    /// from real quota data to a "couldn't read" error. Bounded by
    /// `ALIBABA_CACHE_MAX_SECS` so a prolonged outage can't present a
    /// since-reset quota window as current.
    pub alibaba_last_good: Option<VendorStatus>,
    /// When `alibaba_last_good` was captured.
    pub alibaba_last_good_at: Option<DateTime<Utc>>,
    /// When the Bailian CLI fetch was last *attempted*. Throttles it (see
    /// `ALIBABA_MIN_SECS`) because each fetch spawns a single `bl`
    /// (Node.js) subprocess calls — polling on every collect cycle would saturate
    /// the process with blocking work. Between fetches we serve the cached
    /// reading, matching the Copilot and Claude-live throttles.
    pub alibaba_attempted_at: Option<DateTime<Utc>>,
    /// When an automatic Kimi Code token *refresh* was last attempted. Kimi
    /// access tokens live only ~15 min, so an idle CLI leaves a dead token
    /// behind; we renew it in place, but a dead refresh token isn't retried
    /// against the token endpoint more than once per `KIMI_REFRESH_MIN_SECS`.
    pub kimi_refresh_attempted_at: Option<DateTime<Utc>>,
    /// When an automatic Grok token *refresh* was last attempted. Grok access
    /// tokens last a few hours and the CLI only renews them while it runs; a
    /// dead refresh token isn't retried more than once per
    /// `GROK_REFRESH_MIN_SECS`.
    pub grok_refresh_attempted_at: Option<DateTime<Utc>>,
    /// When an automatic Codex token *refresh* was last attempted. Codex
    /// access tokens last a few hours and the CLI only renews them while it
    /// runs; a dead refresh token isn't retried more than once per
    /// `CODEX_REFRESH_MIN_SECS`.
    pub codex_refresh_attempted_at: Option<DateTime<Utc>>,
    /// Last *successful* z.ai 7-day model-usage reading. The payload is large
    /// (hourly buckets for a week) and the totals move slowly, so it's fetched
    /// at most once per `GLM_WEEK_MIN_SECS` and the cached reading is served in
    /// between, bounded by `GLM_WEEK_CACHE_MAX_SECS`.
    pub glm_week_last_good: Option<crate::vendors::glm::GlmWeek>,
    /// When `glm_week_last_good` was captured.
    pub glm_week_last_good_at: Option<DateTime<Utc>>,
    /// When the z.ai model-usage endpoint was last *attempted*. Throttles it
    /// (see `GLM_WEEK_MIN_SECS`) so the background loop, window opens, and tray
    /// hovers don't repeatedly pull the week-sized payload. Cleared when the
    /// z.ai key changes so a new key refetches immediately.
    pub glm_week_attempted_at: Option<DateTime<Utc>>,
    /// Last *successful* Cursor 7-day usage-events reading. Same shape and
    /// policy as `glm_week_last_good` — polled gently, cached in between.
    pub cursor_week_last_good: Option<crate::vendors::cursor::CursorWeek>,
    /// When `cursor_week_last_good` was captured.
    pub cursor_week_last_good_at: Option<DateTime<Utc>>,
    /// When the Cursor usage-events endpoint was last *attempted* (see
    /// `CURSOR_WEEK_MIN_SECS`). Cleared when the key changes so a new key
    /// refetches immediately.
    pub cursor_week_attempted_at: Option<DateTime<Utc>>,
    /// Result of the most recent *successful* update check (see `updater`).
    /// Served to windows on mount so the banner / hover popover show a pending
    /// update immediately, without re-hitting the endpoint.
    pub update_status: Option<crate::updater::UpdateStatus>,
}

/// Serializes `collect()` so concurrent callers (refresh-on-open, the frontend
/// `get_usage`, and the background loop) don't race the rate-limited live
/// endpoint and emit conflicting estimate-vs-live snapshots. Managed separately
/// from `AppState` because it must be held across `.await` points.
#[derive(Default)]
pub struct CollectLock(pub tokio::sync::Mutex<()>);

/// Minimum seconds between live `/usage` fetches, independent of the (faster)
/// log-scan refresh interval.
pub const LIVE_CLAUDE_MIN_SECS: i64 = 120;

/// Minimum seconds between automatic token-refresh attempts, so an expired or
/// revoked refresh token can't be hammered against the rate-limited token
/// endpoint on every visible refresh tick.
pub const LIVE_CLAUDE_REFRESH_MIN_SECS: i64 = 60;

/// Minimum seconds between live Copilot fetches. The quota moves slowly (a
/// monthly premium-request budget) and the endpoint is undocumented/internal, so
/// we poll it gently and serve the cached reading in between.
pub const COPILOT_MIN_SECS: i64 = 120;

/// Minimum seconds between Bailian CLI fetches. Each `alibaba::fetch` shells out
/// to a single `bl` (Node.js) subprocess calls, so polling on every
/// collect cycle — the background loop, window open, and every tray hover —
/// would saturate the process with ~16s of blocking work per tick. The 5h/7d
/// Token Plan quota also moves slowly, so we poll gently and serve the cached
/// reading (bounded by `ALIBABA_CACHE_MAX_SECS`) in between, matching the
/// Copilot and Claude-live throttles.
pub const ALIBABA_MIN_SECS: i64 = 120;

/// Minimum seconds between automatic Kimi Code token-refresh attempts, so an
/// expired or revoked refresh token can't be hammered against the token
/// endpoint on every visible refresh tick. Mirrors
/// `LIVE_CLAUDE_REFRESH_MIN_SECS`.
pub const KIMI_REFRESH_MIN_SECS: i64 = 60;

/// Minimum seconds between automatic Grok token-refresh attempts. Mirrors
/// `KIMI_REFRESH_MIN_SECS`.
pub const GROK_REFRESH_MIN_SECS: i64 = 60;

/// Minimum seconds between automatic Codex token-refresh attempts. Mirrors
/// `GROK_REFRESH_MIN_SECS`.
pub const CODEX_REFRESH_MIN_SECS: i64 = 60;

/// Longest a cached Copilot reading is served while live fetches keep failing.
/// Short blips ride on the cache; beyond this the card admits it can't refresh
/// rather than presenting an increasingly stale quota (or a window that has
/// since reset) as current.
pub const COPILOT_CACHE_MAX_SECS: i64 = 1800;

/// Longest a cached Bailian reading is served while `bl` fetches keep failing.
/// Short blips ride on the cache; beyond this the card admits it can't refresh
/// rather than presenting an increasingly stale quota (or a window that has
/// since reset) as current.
pub const ALIBABA_CACHE_MAX_SECS: i64 = 1800;

/// Minimum seconds between z.ai 7-day model-usage fetches. The payload is a
/// week of hourly buckets and the totals move slowly, so it's polled gently
/// (matching the Copilot/Bailian philosophy of throttling slow-moving data).
pub const GLM_WEEK_MIN_SECS: i64 = 900;

/// Longest a cached z.ai 7-day reading is served while fetches keep failing —
/// past this the section hides rather than showing an increasingly stale chart.
pub const GLM_WEEK_CACHE_MAX_SECS: i64 = 7200;

/// Minimum seconds between Cursor 7-day usage-events fetches. Mirrors
/// `GLM_WEEK_MIN_SECS` — the payload is a week of events and moves slowly.
pub const CURSOR_WEEK_MIN_SECS: i64 = 900;

/// Longest a cached Cursor 7-day reading is served while fetches keep failing.
pub const CURSOR_WEEK_CACHE_MAX_SECS: i64 = 7200;

impl AppState {
    pub fn new(settings: Settings) -> Self {
        Self {
            snapshot: None,
            settings,
            pending_copilot_device: None,
            pending_claude_login: None,
            pending_codex_login: None,
            live_claude_buckets: None,
            live_claude_attempted_at: None,
            live_claude_refresh_attempted_at: None,
            copilot_last_good: None,
            copilot_attempted_at: None,
            copilot_last_good_at: None,
            alibaba_last_good: None,
            alibaba_last_good_at: None,
            alibaba_attempted_at: None,
            kimi_refresh_attempted_at: None,
            grok_refresh_attempted_at: None,
            codex_refresh_attempted_at: None,
            glm_week_last_good: None,
            glm_week_last_good_at: None,
            glm_week_attempted_at: None,
            cursor_week_last_good: None,
            cursor_week_last_good_at: None,
            cursor_week_attempted_at: None,
            update_status: None,
        }
    }
}
