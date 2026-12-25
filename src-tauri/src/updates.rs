//! In-app updates (tauri-plugin-updater). Release builds check
//! `releases/latest/download/latest.json` on GitHub; every installer it points at is verified
//! against the public key in tauri.conf.json before it is installed, so only releases signed with
//! Synapse's update key are accepted. Each installer type updates itself (AppImage in place,
//! .deb/.rpm through a system password prompt, Windows setup, macOS app bundle).
//! Development builds never check.

use std::sync::Mutex;

use tauri::{AppHandle, State};
use tauri_plugin_updater::{Update, UpdaterExt};
use tauri_specta::Event;

use crate::dto::{CmdError, UpdateInfo, UpdateProgress};

/// The update found by the last check; `install_update` installs exactly this one.
#[derive(Default)]
pub struct PendingUpdate(Mutex<Option<Update>>);

fn err(e: impl std::fmt::Display) -> CmdError {
    CmdError::new("update_failed", e.to_string())
}

/// Check GitHub for a newer version. `None` when up to date (and always in development builds).
#[tauri::command]
#[specta::specta]
pub async fn check_update(app: AppHandle, pending: State<'_, PendingUpdate>) -> Result<Option<UpdateInfo>, CmdError> {
    if cfg!(debug_assertions) {
        return Ok(None);
    }
    let update = app.updater().map_err(err)?.check().await.map_err(err)?;
    let info = update.as_ref().map(|u| UpdateInfo {
        version: u.version.clone(),
        current_version: u.current_version.clone(),
        notes: u.body.clone(),
    });
    *pending.0.lock().expect("update lock") = update;
    Ok(info)
}

/// Download, verify and install the update found by `check_update`, then restart Synapse.
/// Progress arrives as `UpdateProgress` events.
#[tauri::command]
#[specta::specta]
pub async fn install_update(app: AppHandle, pending: State<'_, PendingUpdate>) -> Result<(), CmdError> {
    let update = pending
        .0
        .lock()
        .expect("update lock")
        .take()
        .ok_or_else(|| CmdError::new("no_update", "No update to install. Check for updates first."))?;
    let progress = app.clone();
    let mut downloaded: u64 = 0;
    update
        .download_and_install(
            move |chunk, total| {
                downloaded += chunk as u64;
                let _ =
                    UpdateProgress { downloaded: downloaded as f64, total: total.map(|t| t as f64) }.emit(&progress);
            },
            || {},
        )
        .await
        .map_err(err)?;
    // Windows: the installer has already taken over and the app exits; elsewhere start the new version.
    app.restart();
}

/// The running version, for "You're on the latest version (0.1.0)".
#[tauri::command]
#[specta::specta]
pub fn app_version(app: AppHandle) -> String {
    app.package_info().version.to_string()
}
