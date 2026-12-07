//! Update-status commands: expose the Rust background checker (`updater`) to
//! the UI. Neither command returns manifest text beyond the bounded
//! `UpdateStatus`; downloading/installing goes through the updater plugin.

use std::sync::Mutex;

use tauri::{AppHandle, State};

use crate::error::ResultExt;
use crate::state::AppState;
use crate::updater::UpdateStatus;

/// The cached result of the background update check, or `None` if no check
/// has completed yet. Windows call this on mount so a pending update shows
/// immediately instead of waiting for the next tick.
#[tauri::command]
pub fn get_update_status(
    state: State<'_, Mutex<AppState>>,
) -> Result<Option<UpdateStatus>, String> {
    Ok(state.lock().into_string()?.update_status.clone())
}

/// Check the update endpoint right now (the About tab's manual button). Shares
/// the background loop's path so the tray badge, cached state, and every
/// window are updated identically; errors surface to the caller as text.
#[tauri::command]
pub async fn check_for_update(app: AppHandle) -> Result<UpdateStatus, String> {
    crate::updater::check_and_apply(&app).await
}
