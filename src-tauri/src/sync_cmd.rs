//! IPC commands for Google Drive: account (sign in/out) and sync of the open vault.

use std::time::Duration;

use synapse_secrets::KeyringStore;
use synapse_sync::State as SyncState;
use tauri::{AppHandle, State};
use tauri_plugin_opener::OpenerExt;

use crate::dto::{CmdError, DriveAccount, SyncConflict, SyncStatus};
use crate::state::{AppState, OpenVault};
use crate::sync::{self, Msg, Settings};

type Res<T> = Result<T, CmdError>;

fn account_info() -> DriveAccount {
    let configured = sync::client().is_some();
    let user = sync::account_file().and_then(|f| f.load().ok().flatten());
    DriveAccount {
        configured,
        email: user.as_ref().map(|u| u.email_address.clone()),
        name: user.map(|u| u.display_name),
    }
}

/// Start or stop the open vault's sync worker to match its setting and the account.
pub fn apply(app: &AppHandle, open: &OpenVault) {
    let enabled = Settings::load(&open.data_dir).enabled;
    let account = account_info();
    if !enabled {
        open.sync.stop(app, sync::base(false));
        return;
    }
    let Some(email) = account.email.filter(|_| account.configured) else {
        let message = if account.configured {
            "Sign in to Google Drive to sync this vault"
        } else {
            "Google Drive isn't configured on this device"
        };
        open.sync
            .stop(app, SyncStatus { state: "needs_sign_in".into(), message: Some(message.into()), ..sync::base(true) });
        return;
    };
    let vault = open.session.lock().expect("session lock").vault.clone();
    open.sync.start(app.clone(), vault, open.data_dir.clone(), email);
}

fn with_open<T>(state: &AppState, f: impl FnOnce(&OpenVault) -> Res<T>) -> Res<T> {
    let guard = state.current.lock().expect("state lock");
    let open = guard.as_ref().ok_or_else(|| CmdError::new("no_vault", "No vault is open"))?;
    f(open)
}

#[tauri::command]
#[specta::specta]
pub fn drive_account() -> DriveAccount {
    account_info()
}

/// Browser sign-in (opens the system browser; waits up to 5 minutes).
#[tauri::command]
#[specta::specta]
pub async fn drive_sign_in(app: AppHandle, state: State<'_, AppState>) -> Res<DriveAccount> {
    let client = sync::client()
        .ok_or_else(|| CmdError::new("not_configured", "Google Drive isn't configured on this device"))?;
    let file = sync::account_file().ok_or_else(|| CmdError::internal("cannot find the config directory"))?;
    let opener = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let open = |url: &str| {
            if let Err(e) = opener.opener().open_url(url, None::<&str>) {
                tracing::warn!("could not open the browser: {e}");
            }
        };
        synapse_gdrive::sign_in(&client, &KeyringStore, &file, &open, Duration::from_secs(300))
    })
    .await
    .map_err(CmdError::internal)?
    .map_err(|e| CmdError::new("sign_in_failed", e.to_string()))?;
    if let Some(open) = state.current.lock().expect("state lock").as_ref() {
        // a worker halted on the old (revoked) token must not be reused
        open.sync.stop(&app, sync::base(Settings::load(&open.data_dir).enabled));
        apply(&app, open);
    }
    Ok(account_info())
}

/// Stop syncing, revoke Synapse's Google access and forget the account on this device.
#[tauri::command]
#[specta::specta]
pub async fn drive_sign_out(app: AppHandle, state: State<'_, AppState>) -> Res<DriveAccount> {
    if let Some(open) = state.current.lock().expect("state lock").as_ref() {
        open.sync.stop(&app, sync::base(false));
    }
    let file = sync::account_file().ok_or_else(|| CmdError::internal("cannot find the config directory"))?;
    tauri::async_runtime::spawn_blocking(move || synapse_gdrive::sign_out(&KeyringStore, &file))
        .await
        .map_err(CmdError::internal)?
        .map_err(CmdError::internal)?;
    if let Some(open) = state.current.lock().expect("state lock").as_ref() {
        apply(&app, open);
    }
    Ok(account_info())
}

#[tauri::command]
#[specta::specta]
pub fn sync_status(state: State<'_, AppState>) -> SyncStatus {
    state.current.lock().expect("state lock").as_ref().map(|o| o.sync.status()).unwrap_or_else(|| sync::base(false))
}

/// Switch Drive sync on or off for the open vault on this device.
#[tauri::command]
#[specta::specta]
pub fn sync_set_enabled(
    app: AppHandle,
    state: State<'_, AppState>,
    enabled: bool,
    utc_offset_minutes: i32,
) -> Res<SyncStatus> {
    with_open(&state, |open| {
        open.sync.utc_offset.store(utc_offset_minutes, std::sync::atomic::Ordering::Relaxed);
        Settings { enabled }.save(&open.data_dir).map_err(CmdError::internal)?;
        apply(&app, open);
        Ok(open.sync.status())
    })
}

/// Sync now (also retries after "sign in again" or an error).
#[tauri::command]
#[specta::specta]
pub fn sync_now(app: AppHandle, state: State<'_, AppState>, utc_offset_minutes: i32) -> Res<SyncStatus> {
    with_open(&state, |open| {
        open.sync.utc_offset.store(utc_offset_minutes, std::sync::atomic::Ordering::Relaxed);
        if !open.sync.is_running() {
            apply(&app, open);
        } else {
            open.sync.send(Msg::Now);
        }
        Ok(open.sync.status())
    })
}

/// The user confirmed a sync the mass-delete guard paused: run it once with the deletes.
#[tauri::command]
#[specta::specta]
pub fn sync_confirm_deletes(state: State<'_, AppState>) -> Res<()> {
    with_open(&state, |open| {
        open.sync.send(Msg::AllowMassDelete);
        open.sync.send(Msg::Now);
        Ok(())
    })
}

fn sync_db(open: &OpenVault) -> Option<std::path::PathBuf> {
    let p = open.data_dir.join("sync.db");
    p.exists().then_some(p)
}

/// Conflicts and automatic merges, newest first.
#[tauri::command]
#[specta::specta]
pub fn sync_conflicts(state: State<'_, AppState>) -> Res<Vec<SyncConflict>> {
    let Some(db) = with_open(&state, |o| Ok(sync_db(o)))? else { return Ok(Vec::new()) };
    let st = SyncState::open(&db).map_err(CmdError::internal)?;
    let mut rows: Vec<SyncConflict> = st
        .read()
        .conflicts()
        .map_err(CmdError::internal)?
        .into_iter()
        .map(|c| SyncConflict {
            id: c.id as u32,
            kind: c.kind,
            path: c.path.to_string(),
            copy_path: c.copy_path.map(|p| p.to_string()),
            at: c.at as f64,
            status: c.status,
        })
        .collect();
    rows.reverse();
    Ok(rows)
}

/// Mark a conflict resolved (or open again).
#[tauri::command]
#[specta::specta]
pub fn sync_set_conflict_resolved(app: AppHandle, state: State<'_, AppState>, id: u32, resolved: bool) -> Res<()> {
    with_open(&state, |open| {
        let db = sync_db(open).ok_or_else(|| CmdError::new("not_found", "this vault has never synced"))?;
        let st = SyncState::open(&db).map_err(CmdError::internal)?;
        let found = st
            .read()
            .set_conflict_status(i64::from(id), if resolved { "resolved" } else { "open" })
            .map_err(CmdError::internal)?;
        if !found {
            return Err(CmdError::new("not_found", "no such conflict"));
        }
        // refresh the count shown in the status bar
        let open_count =
            st.read().conflicts().map(|c| c.iter().filter(|r| r.status == "open").count() as u32).unwrap_or(0);
        let mut status = open.sync.status();
        status.open_conflicts = open_count;
        open.sync.publish(&app, status);
        Ok(())
    })
}

/// Resume sync for a freshly opened vault (if it's switched on).
pub fn on_vault_opened(app: &AppHandle, state: &AppState) {
    if let Some(open) = state.current.lock().expect("state lock").as_ref() {
        apply(app, open);
    }
}
