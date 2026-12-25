//! "Import from Google Drive…": the user picks files in Google's Picker (in the browser) and
//! Synapse copies them into the open vault (`synapse_gdrive::import`).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use synapse_core::VaultPath;
use synapse_gdrive::AccountError;
use synapse_gdrive::import::{Item, Outcome, Saved, Sink};
use synapse_gdrive::oauth::AuthError;
use synapse_index::VaultSession;
use synapse_secrets::KeyringStore;
use synapse_sync::State as SyncState;
use tauri::{AppHandle, Manager, State};
use tauri_plugin_opener::OpenerExt;
use tauri_specta::Event;

use crate::commands::vpath;
use crate::dto::{CmdError, DriveImportItem, DriveImportProgress};
use crate::state::AppState;
use crate::sync::{self, Msg};

type Res<T> = Result<T, CmdError>;

/// Choosing files can take a while (searching a big Drive), so wait longer than for a sign-in.
const PICK_TIMEOUT: Duration = Duration::from_secs(15 * 60);

/// Writes imported files into the vault that was open when the import started.
struct VaultSink {
    session: Arc<Mutex<VaultSession>>,
    notes: Option<VaultPath>,
    attachments: VaultPath,
}

impl Sink for VaultSink {
    fn note(&mut self, name: &str, text: &str) -> Result<Saved, String> {
        let mut s = self.session.lock().expect("session lock");
        let (path, new) = s.import_note(self.notes.as_ref(), name, text).map_err(|e| e.to_string())?;
        Ok(Saved { link: path.file_stem().to_owned(), path: path.to_string(), new })
    }

    fn attachment(&mut self, name: &str, bytes: &[u8]) -> Result<Saved, String> {
        let mut s = self.session.lock().expect("session lock");
        let (path, link, new) = s.import_attachment(&self.attachments, name, bytes).map_err(|e| e.to_string())?;
        Ok(Saved { path: path.to_string(), link, new })
    }
}

fn to_dto(item: Item) -> DriveImportItem {
    let (status, path, message) = match item.outcome {
        Outcome::Imported { path } => ("imported", Some(path), None),
        Outcome::AlreadyHere { path } => ("already_here", Some(path), None),
        Outcome::InVault => ("in_vault", None, None),
        Outcome::Failed { reason } => ("failed", None, Some(reason)),
    };
    DriveImportItem { name: item.name, status: status.into(), path, message }
}

/// A folder the user may import into: not Synapse's own or another hidden folder, which are never
/// shown or indexed.
fn import_folder(folder: &str) -> Res<Option<VaultPath>> {
    if folder.trim().is_empty() {
        return Ok(None);
    }
    let p = vpath(folder)?;
    if p.as_str().split('/').any(|seg| seg.starts_with('.')) {
        return Err(CmdError::new("invalid_path", "Choose a folder that doesn't start with a dot"));
    }
    Ok(Some(p))
}

/// Let the user choose Drive files in the browser and copy them into the open vault: Markdown
/// and Google Docs into `notes_folder` (empty: the vault root), the rest into
/// `attachments_folder`. Emits [`DriveImportProgress`] once files are chosen. An empty result means
/// nothing was chosen. Starting another import cancels this one.
#[tauri::command]
#[specta::specta]
pub async fn drive_import(
    app: AppHandle,
    state: State<'_, AppState>,
    notes_folder: String,
    attachments_folder: String,
) -> Res<Vec<DriveImportItem>> {
    let notes = import_folder(&notes_folder)?;
    let attachments = import_folder(&attachments_folder)?
        .ok_or_else(|| CmdError::new("invalid_path", "attachments need a folder"))?;
    let client = sync::client()
        .ok_or_else(|| CmdError::new("not_configured", "Google Drive isn't configured on this device"))?;
    let file = sync::account_file().ok_or_else(|| CmdError::internal("cannot find the config directory"))?;
    let (session, data_dir, slot) = {
        let guard = state.current.lock().expect("state lock");
        let open = guard.as_ref().ok_or_else(|| CmdError::new("no_vault", "No vault is open"))?;
        (open.session.clone(), open.data_dir.clone(), open.sync.clone())
    };
    let cancel = Arc::new(AtomicBool::new(false));
    std::mem::replace(&mut *state.import_cancel.lock().expect("import lock"), cancel.clone())
        .store(true, Ordering::Relaxed);

    tauri::async_runtime::spawn_blocking(move || {
        // also stop when the user closes or switches the vault
        let cancelled = || {
            let state = app.state::<AppState>();
            let current = state.current.lock().expect("state lock");
            cancel.load(Ordering::Relaxed) || !current.as_ref().is_some_and(|o| Arc::ptr_eq(&o.session, &session))
        };
        let open = |url: &str| {
            if let Err(e) = app.opener().open_url(url, None::<&str>) {
                tracing::warn!("could not open the browser: {e}");
            }
        };
        let picked = match synapse_gdrive::pick_files(&client, &KeyringStore, &file, &open, PICK_TIMEOUT, &cancelled) {
            Ok(Some(p)) => p,
            // finished, declined or cancelled without choosing anything
            Ok(None) | Err(AccountError::Auth(AuthError::Cancelled | AuthError::Denied(_))) => return Ok(Vec::new()),
            Err(e) => return Err(CmdError::new("import_failed", e.to_string())),
        };
        let db = data_dir.join("sync.db");
        let root = match db.exists().then(|| SyncState::open(&db)).transpose() {
            Ok(st) => st.map(|s| s.read().root()).transpose().map_err(CmdError::internal)?.flatten(),
            Err(e) => return Err(CmdError::internal(e)),
        };
        let mut sink = VaultSink { session: session.clone(), notes, attachments };
        let mut progress = |done: usize, total: usize| {
            let _ = DriveImportProgress { done: done as u32, total: total as u32 }.emit(&app);
        };
        let items = synapse_gdrive::import::run(
            &picked.provider,
            &picked.ids,
            root.as_ref(),
            &mut sink,
            &mut progress,
            &cancelled,
        );
        // Files in the vault's own Drive folder: the next sync must look at the whole folder.
        if items.iter().any(|i| i.outcome == Outcome::InVault) && !slot.send(Msg::Relist) {
            // sync isn't running, so nobody else is using the state
            SyncState::open(&db).and_then(|mut s| s.forget_cursor()).map_err(CmdError::internal)?;
        }
        Ok(items.into_iter().map(to_dto).collect())
    })
    .await
    .map_err(CmdError::internal)?
}

/// Stop waiting for the browser, or stop after the file being copied.
#[tauri::command]
#[specta::specta]
pub fn drive_import_cancel(state: State<'_, AppState>) {
    state.import_cancel.lock().expect("import lock").store(true, Ordering::Relaxed);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_folders_are_refused() {
        assert!(import_folder("  ").unwrap().is_none());
        assert_eq!(import_folder("Inbox").unwrap().unwrap().as_str(), "Inbox");
        assert!(import_folder(".synapse/templates").is_err());
        assert!(import_folder("Notes/.hidden").is_err());
        assert!(import_folder("../out").is_err());
    }

    #[test]
    fn imported_files_land_in_the_vault_and_its_index() {
        let root = tempfile::tempdir().unwrap();
        let session = Arc::new(Mutex::new(VaultSession::open(root.path(), true).unwrap()));
        let mut sink = VaultSink {
            session: session.clone(),
            notes: import_folder("Inbox").unwrap(),
            attachments: vpath("Attachments/2026/12").unwrap(),
        };
        let img = sink.attachment("Trip image1.png", b"png").unwrap();
        assert_eq!((img.path.as_str(), img.link.as_str()), ("Attachments/2026/12/Trip image1.png", "Trip image1.png"));
        let note = sink.note("Trip.md", "# Trip\n![[Trip image1.png]]\n").unwrap();
        assert!(note.new);
        assert!(!sink.note("Trip.md", "# Trip\n![[Trip image1.png]]\n").unwrap().new);
        let s = session.lock().unwrap();
        assert!(s.index.unresolved_links().unwrap().is_empty());
        assert_eq!(std::fs::read_to_string(root.path().join(&note.path)).unwrap(), "# Trip\n![[Trip image1.png]]\n");
    }
}
