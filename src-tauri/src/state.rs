//! Application state: at most one open vault per window (M1), plus its background watcher.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use synapse_index::VaultSession;
use synapse_vault::{IgnoreRules, VaultWatcher};
use tauri::AppHandle;
use tauri_specta::Event;

use crate::dto::VaultChanged;
use crate::sync::{Msg, SyncSlot};

/// How often to run a full reconciliation scan even without watcher events
/// (watchers can miss changes: sleep/resume, network drives, dual-boot edits).
const RECONCILE_EVERY: Duration = Duration::from_secs(30);

pub struct OpenVault {
    pub root: PathBuf,
    pub data_dir: PathBuf,
    pub session: Arc<Mutex<VaultSession>>,
    pub sync: Arc<SyncSlot>,
    stop: Arc<AtomicBool>,
}

impl Drop for OpenVault {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.sync.send(Msg::Stop);
    }
}

#[derive(Default)]
pub struct AppState {
    pub current: Mutex<Option<OpenVault>>,
    /// The rename plan last shown to the user; `apply_rename` only executes this exact plan.
    pub pending_rename: Mutex<Option<synapse_index::RenamePlan>>,
    /// Set to stop the running "Import from Google Drive"; each import installs its own flag.
    pub import_cancel: Mutex<Arc<AtomicBool>>,
}

impl AppState {
    /// Run `f` with the open session, or fail with a user-facing message.
    pub fn with_session<T>(
        &self,
        f: impl FnOnce(&mut VaultSession) -> Result<T, crate::dto::CmdError>,
    ) -> Result<T, crate::dto::CmdError> {
        let guard = self.current.lock().expect("state lock");
        let open = guard.as_ref().ok_or_else(|| crate::dto::CmdError::new("no_vault", "No vault is open"))?;
        let mut session = open.session.lock().expect("session lock");
        f(&mut session)
    }
}

/// Start watching `root`: debounced watcher events and a periodic reconcile both trigger an
/// incremental refresh; changed paths are emitted to the UI as [`VaultChanged`].
pub fn start_watcher(app: AppHandle, root: PathBuf, session: Arc<Mutex<VaultSession>>) -> OpenVault {
    let stop = Arc::new(AtomicBool::new(false));
    let thread_stop = stop.clone();
    let thread_session = session.clone();
    let thread_root = root.clone();
    let sync = Arc::new(SyncSlot::default());
    let thread_sync = sync.clone();
    let data_dir = session.lock().expect("session lock").data_dir().to_path_buf();
    std::thread::Builder::new()
        .name("vault-watcher".into())
        .spawn(move || {
            let watcher = match VaultWatcher::start(&thread_root, IgnoreRules::default(), Duration::from_millis(400)) {
                Ok(w) => Some(w),
                Err(e) => {
                    tracing::warn!("file watcher unavailable, falling back to periodic scans: {e}");
                    None
                }
            };
            while !thread_stop.load(Ordering::Relaxed) {
                match &watcher {
                    Some(w) => {
                        let _ = w.next(RECONCILE_EVERY); // event or timeout: either way, reconcile
                    }
                    None => std::thread::sleep(RECONCILE_EVERY),
                }
                if thread_stop.load(Ordering::Relaxed) {
                    break;
                }
                let report = thread_session.lock().expect("session lock").refresh();
                match report {
                    Ok(r) if !r.changed.is_empty() => {
                        thread_sync.send(Msg::LocalChange);
                        let paths = r.changed.iter().map(|p| p.to_string()).collect();
                        let _ = VaultChanged { paths }.emit(&app);
                    }
                    Ok(_) => {}
                    Err(e) => tracing::warn!("background refresh failed: {e}"),
                }
            }
        })
        .expect("spawn watcher thread");
    OpenVault { root, data_dir, session, sync, stop }
}
