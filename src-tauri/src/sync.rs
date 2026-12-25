//! Google Drive sync for the open vault: one background thread per vault running the
//! `synapse-sync` engine with the `synapse-gdrive` provider.
//!
//! **When a cycle runs**
//! - Local edits: the vault watcher nudges the worker, which waits for 3 s of quiet (at most 30 s)
//!   so a burst of autosaves syncs once.
//! - Remote edits: a poll every 60 s (Drive has no push to desktop apps).
//! - On request: "Sync now", or confirming a paused mass delete.
//!
//! The status is mirrored to the UI through [`SyncStatusChanged`]. Sync is opt-in per vault and
//! device. The flag lives in the device's app-data dir (`sync-settings.json`), never in the vault
//! (rule 2).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use synapse_gdrive::AccountFile;
use synapse_secrets::KeyringStore;
use synapse_sync::engine::stamp;
use synapse_sync::model::{NodeId, Stamp};
use synapse_sync::vault_fs::VaultFs;
use synapse_sync::{Engine, EngineConfig, Env, Options, PauseReason, RemoteError, RemoteProvider, State, SyncError};
use synapse_vault::Vault;
use tauri::AppHandle;
use tauri_specta::Event;

use crate::dto::{SyncPause, SyncStatus, SyncStatusChanged};

const QUIET: Duration = Duration::from_secs(3);
const MAX_DEBOUNCE: Duration = Duration::from_secs(30);
const POLL: Duration = Duration::from_secs(60);
const MAX_BACKOFF: Duration = Duration::from_secs(600);

pub enum Msg {
    /// Files changed locally (from the watcher).
    LocalChange,
    Now,
    AllowMassDelete,
    /// List the whole Drive folder (picked files became visible), then sync.
    Relist,
    Stop,
}

/// Device-local per-vault sync settings.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Settings {
    pub enabled: bool,
}

impl Settings {
    fn path(data_dir: &Path) -> PathBuf {
        data_dir.join("sync-settings.json")
    }
    pub fn load(data_dir: &Path) -> Self {
        std::fs::read(Self::path(data_dir)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }
    pub fn save(&self, data_dir: &Path) -> std::io::Result<()> {
        let tmp = Self::path(data_dir).with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec(self).expect("serialisable"))?;
        std::fs::rename(tmp, Self::path(data_dir))
    }
}

/// Shared between the open vault, its watcher thread and the commands.
pub struct SyncSlot {
    worker: Mutex<Option<Worker>>,
    status: Arc<Mutex<SyncStatus>>,
    /// Minutes east of UTC, supplied by the UI (local time is the UI's job). Used only for
    /// conflict-copy names.
    pub utc_offset: Arc<AtomicI32>,
}

impl Default for SyncSlot {
    fn default() -> Self {
        Self {
            worker: Mutex::new(None),
            status: Arc::new(Mutex::new(base(false))),
            utc_offset: Arc::new(AtomicI32::new(0)),
        }
    }
}

struct Worker {
    tx: Sender<Msg>,
    account: String,
}

/// One engine per vault data dir at a time, across restarts and re-opens of the same vault:
/// a new worker waits until the previous one has finished its cycle and exited.
fn exclusive(data_dir: &Path) -> Arc<Mutex<()>> {
    static LOCKS: std::sync::OnceLock<Mutex<std::collections::HashMap<PathBuf, Arc<Mutex<()>>>>> =
        std::sync::OnceLock::new();
    LOCKS.get_or_init(Default::default).lock().expect("locks").entry(data_dir.to_path_buf()).or_default().clone()
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.tx.send(Msg::Stop);
    }
}

impl SyncSlot {
    pub fn status(&self) -> SyncStatus {
        self.status.lock().expect("status lock").clone()
    }

    pub fn send(&self, msg: Msg) -> bool {
        match self.worker.lock().expect("worker lock").as_ref() {
            Some(w) => w.tx.send(msg).is_ok(),
            None => false,
        }
    }

    /// Show `status` without touching the worker.
    pub fn publish(&self, app: &AppHandle, status: SyncStatus) {
        set_status(app, &self.status, status);
    }

    pub fn is_running(&self) -> bool {
        self.worker.lock().expect("worker lock").is_some()
    }

    /// Stop the worker (if any) and show `status`.
    pub fn stop(&self, app: &AppHandle, status: SyncStatus) {
        *self.worker.lock().expect("worker lock") = None;
        set_status(app, &self.status, status);
    }

    /// (Re)start the worker for `vault`.
    pub fn start(&self, app: AppHandle, vault: Arc<Vault>, data_dir: PathBuf, account: String) {
        let mut worker = self.worker.lock().expect("worker lock");
        if let Some(w) = worker.as_ref()
            && w.account == account
            && w.tx.send(Msg::Now).is_ok()
        {
            return; // already running for this account: just sync now
        }
        let (tx, rx) = mpsc::channel();
        let status = self.status.clone();
        let offset = self.utc_offset.clone();
        *worker = Some(Worker { tx: tx.clone(), account: account.clone() }); // drops (stops) the old one
        drop(worker);
        set_status(
            &app,
            &status,
            SyncStatus { state: "starting".into(), account: Some(account.clone()), ..base(true) },
        );
        std::thread::Builder::new()
            .name("vault-sync".into())
            .spawn(move || run(app, vault, data_dir, account, rx, status, offset))
            .expect("spawn sync thread");
        let _ = tx.send(Msg::Now);
    }
}

/// A status with nothing filled in.
pub fn base(enabled: bool) -> SyncStatus {
    SyncStatus {
        state: if enabled { "starting".into() } else { "off".into() },
        enabled,
        account: None,
        message: None,
        last_synced_ms: None,
        pause: None,
        open_conflicts: 0,
    }
}

fn set_status(app: &AppHandle, slot: &Mutex<SyncStatus>, status: SyncStatus) {
    *slot.lock().expect("status lock") = status.clone();
    let _ = SyncStatusChanged(status).emit(app);
}

struct AppEnv {
    offset: Arc<AtomicI32>,
}

impl Env for AppEnv {
    fn now(&self) -> Stamp {
        let ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        stamp(ms, self.offset.load(Ordering::Relaxed))
    }
    fn new_node_id(&mut self) -> NodeId {
        NodeId(synapse_core::NoteId::new().to_string())
    }
}

pub fn device_name() -> String {
    std::env::var("HOSTNAME")
        .ok()
        .or_else(|| std::env::var("COMPUTERNAME").ok())
        .or_else(|| std::fs::read_to_string("/etc/hostname").ok())
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "device".into())
}

/// The OAuth client, if this build/device has one configured.
pub fn client() -> Option<synapse_gdrive::oauth::ClientConfig> {
    synapse_gdrive::load_client(None).ok()
}

pub fn account_file() -> Option<AccountFile> {
    AccountFile::default_location()
}

fn open_conflicts(state: &State) -> u32 {
    state.read().conflicts().map(|c| c.iter().filter(|r| r.status == "open").count() as u32).unwrap_or(0)
}

fn pause_of(r: &PauseReason) -> SyncPause {
    let (kind, deletes, total, message) = match r {
        PauseReason::VaultMissing => (
            "vault_missing",
            None,
            None,
            "The vault's .synapse/vault.json is missing. Is the folder unmounted or moved?".to_owned(),
        ),
        PauseReason::VaultMismatch { .. } => {
            ("vault_mismatch", None, None, "This folder now belongs to a different vault.".to_owned())
        }
        PauseReason::RemoteRootMissing => (
            "remote_missing",
            None,
            None,
            "The vault's Google Drive folder is gone or in the Drive trash. Restore it from the Drive trash to continue."
                .to_owned(),
        ),
        PauseReason::MassDelete { deletes, total } => (
            "mass_delete",
            Some(*deletes as u32),
            Some(*total as u32),
            format!("This sync would delete {deletes} of {total} synced files. Nothing was deleted yet."),
        ),
    };
    SyncPause { kind: kind.into(), deletes, total, message }
}

#[allow(clippy::too_many_arguments)]
fn run(
    app: AppHandle,
    vault: Arc<Vault>,
    data_dir: PathBuf,
    account: String,
    rx: Receiver<Msg>,
    status: Arc<Mutex<SyncStatus>>,
    offset: Arc<AtomicI32>,
) {
    let lock = exclusive(&data_dir);
    let _only_engine = lock.lock().unwrap_or_else(|p| p.into_inner());
    let fail = |state: &str, message: String| {
        set_status(
            &app,
            &status,
            SyncStatus { state: state.into(), message: Some(message), account: Some(account.clone()), ..base(true) },
        )
    };
    let Some(client) = client() else { return fail("error", "Google Drive isn't configured on this device".into()) };
    let Some(file) = account_file() else { return fail("error", "cannot find the config directory".into()) };
    let provider = match synapse_gdrive::connect(&client, &KeyringStore, &file) {
        Ok((_, p)) => p,
        Err(e) => return fail("needs_sign_in", e.to_string()),
    };
    let state = match State::open(&data_dir.join("sync.db")) {
        Ok(s) => s,
        Err(e) => return fail("error", e.to_string()),
    };
    let name = vault.root().file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Vault".into());
    let remote: Arc<dyn RemoteProvider> = Arc::new(provider);
    let mut engine = Engine::new(
        Box::new(VaultFs::new(vault.clone())),
        remote,
        state,
        Box::new(AppEnv { offset }),
        EngineConfig::new(vault.id().to_string(), &name, device_name()),
    );

    let mut last_synced: Option<f64> = None;
    let mut delay = POLL;
    let mut allow_mass_delete = false;
    let mut relist = false;
    let mut halted = false; // needs the user (auth); only "Sync now" retries
    loop {
        // wait for a reason to sync
        let deadline = if relist {
            Some(Instant::now()) // asked for during the last cycle
        } else if halted {
            None
        } else {
            Some(Instant::now() + delay)
        };
        let msg = match deadline {
            Some(d) => rx.recv_timeout(d.saturating_duration_since(Instant::now())),
            None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        match msg {
            Ok(Msg::Stop) | Err(RecvTimeoutError::Disconnected) => return,
            Ok(Msg::LocalChange) => {
                if halted {
                    continue;
                }
                // debounce: wait for QUIET without further changes, at most MAX_DEBOUNCE
                let start = Instant::now();
                loop {
                    match rx.recv_timeout(QUIET) {
                        Ok(Msg::LocalChange) if start.elapsed() < MAX_DEBOUNCE => continue,
                        Ok(Msg::Stop) | Err(RecvTimeoutError::Disconnected) => return,
                        Ok(Msg::AllowMassDelete) => allow_mass_delete = true,
                        Ok(Msg::Relist) => relist = true,
                        _ => break,
                    }
                }
            }
            Ok(Msg::Now) => {}
            Ok(Msg::AllowMassDelete) => allow_mass_delete = true,
            Ok(Msg::Relist) => relist = true,
            Err(RecvTimeoutError::Timeout) => {}
        }
        halted = false;
        if std::mem::take(&mut relist)
            && let Err(e) = engine.relist_remote()
        {
            tracing::warn!("could not schedule a full Drive listing: {e}");
        }

        let conflicts = open_conflicts(engine.state());
        set_status(
            &app,
            &status,
            SyncStatus {
                state: "syncing".into(),
                account: Some(account.clone()),
                last_synced_ms: last_synced,
                open_conflicts: conflicts,
                ..base(true)
            },
        );
        let mut outcome = Ok(None);
        for _ in 0..20 {
            match engine.sync(Options { allow_mass_delete }) {
                Ok(r) if r.paused.is_some() || !r.busy => {
                    outcome = Ok(r.paused);
                    break;
                }
                Ok(_) => {
                    // more work queued; stop promptly if the vault is closing
                    match rx.try_recv() {
                        Ok(Msg::Stop) => return,
                        Ok(Msg::Relist) => relist = true,
                        _ => {}
                    }
                }
                Err(e) => {
                    outcome = Err(e);
                    break;
                }
            }
        }
        let conflicts = open_conflicts(engine.state());
        let mut next = SyncStatus {
            account: Some(account.clone()),
            last_synced_ms: last_synced,
            open_conflicts: conflicts,
            ..base(true)
        };
        match outcome {
            Ok(None) => {
                allow_mass_delete = false;
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis() as f64)
                    .unwrap_or(0.0);
                last_synced = Some(now);
                next.last_synced_ms = last_synced;
                next.state = "idle".into();
                delay = POLL;
            }
            Ok(Some(reason)) => {
                allow_mass_delete = false;
                let pause = pause_of(&reason);
                tracing::warn!(kind = %pause.kind, "sync paused");
                next.state = "paused".into();
                next.message = Some(pause.message.clone());
                next.pause = Some(pause);
                delay = POLL;
            }
            Err(SyncError::Remote(RemoteError::Auth(m))) => {
                next.state = "needs_sign_in".into();
                next.message = Some(format!("Google Drive needs you to sign in again ({m})"));
                halted = true;
            }
            Err(SyncError::Remote(RemoteError::Transient(m))) => {
                tracing::info!("sync offline: {m}");
                next.state = "offline".into();
                next.message = Some("Can't reach Google Drive; will retry".into());
                delay = (delay * 2).clamp(Duration::from_secs(30), MAX_BACKOFF);
            }
            Err(e) => {
                tracing::warn!("sync failed: {e}");
                next.state = "error".into();
                next.message = Some(e.to_string());
                delay = (delay * 2).clamp(Duration::from_secs(60), MAX_BACKOFF);
            }
        }
        set_status(&app, &status, next);
    }
}
