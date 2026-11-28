//! IPC commands. Each one is a thin adapter: validate input → call a Synapse crate → map errors.
//! The UI never touches the filesystem directly (see security-architecture §2.5).

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use synapse_core::{ContentHash, VaultPath};
use synapse_index::{OpenError, VaultSession};
use synapse_vault::{Expect, VaultError};
use tauri::{AppHandle, State};

use crate::dto::*;
use crate::recent;
use crate::state::{AppState, start_watcher};

type Res<T> = Result<T, CmdError>;

fn vpath(p: &str) -> Res<VaultPath> {
    VaultPath::new(p).map_err(|e| CmdError::new("invalid_path", e.to_string()))
}

fn map_vault_err(e: VaultError) -> CmdError {
    match e {
        VaultError::Conflict { path, found, .. } => CmdError {
            kind: "conflict".into(),
            message: format!("{path} was changed on disk since it was opened"),
            current_hash: found.map(|h| h.to_hex()),
        },
        VaultError::AlreadyExists(p) => CmdError::new("exists", format!("{p} already exists")),
        VaultError::NotFound(p) => CmdError::new("not_found", format!("{p} not found")),
        VaultError::Io { source, .. } if source.kind() == std::io::ErrorKind::NotFound => {
            CmdError::new("not_found", source.to_string())
        }
        other => CmdError::internal(other),
    }
}

fn vault_info(session: &VaultSession, root: &std::path::Path) -> Res<VaultInfo> {
    let docs = session.index.documents().map_err(CmdError::internal)?;
    let unresolved = session.index.unresolved_links().map_err(CmdError::internal)?.len();
    Ok(VaultInfo {
        id: session.vault.id().to_string(),
        name: root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| root.display().to_string()),
        root: root.display().to_string(),
        notes: docs.iter().filter(|d| d.kind == "markdown").count() as u32,
        attachments: docs.iter().filter(|d| d.kind != "markdown").count() as u32,
        unresolved_links: unresolved as u32,
    })
}

/// Open a folder as the current vault. With `init == false`, a plain folder yields the
/// `not_a_vault` error so the UI can ask before Synapse writes `.synapse/vault.json`.
#[tauri::command]
#[specta::specta]
pub async fn open_vault(app: AppHandle, state: State<'_, AppState>, path: String, init: bool) -> Res<VaultInfo> {
    let root = PathBuf::from(&path);
    let opened = tauri::async_runtime::spawn_blocking(move || -> Res<(VaultSession, VaultInfo, PathBuf)> {
        let mut session = VaultSession::open(&root, init).map_err(|e| match e {
            OpenError::NotAVault(p) => CmdError::new(
                "not_a_vault",
                format!("{} is not a Synapse vault yet. Synapse will add one small file: .synapse/vault.json", p.display()),
            ),
            other => CmdError::internal(other),
        })?;
        session.refresh().map_err(CmdError::internal)?;
        let root = session.vault.root().to_path_buf();
        let info = vault_info(&session, &root)?;
        Ok((session, info, root))
    })
    .await
    .map_err(CmdError::internal)??;
    let (session, info, root) = opened;
    recent::remember(&info.name, &info.root);
    let open = start_watcher(app, root.clone(), Arc::new(Mutex::new(session)));
    *state.current.lock().expect("state lock") = Some(open); // drops (and stops) any previous vault
    Ok(info)
}

#[tauri::command]
#[specta::specta]
pub fn current_vault(state: State<'_, AppState>) -> Res<Option<VaultInfo>> {
    let guard = state.current.lock().expect("state lock");
    match guard.as_ref() {
        None => Ok(None),
        Some(open) => {
            let session = open.session.lock().expect("session lock");
            vault_info(&session, &open.root).map(Some)
        }
    }
}

#[tauri::command]
#[specta::specta]
pub fn recent_vaults() -> Vec<RecentVault> {
    recent::list()
}

#[tauri::command]
#[specta::specta]
pub fn list_files(state: State<'_, AppState>) -> Res<Vec<FileItem>> {
    state.with_session(|s| {
        let docs = s.index.documents().map_err(CmdError::internal)?;
        Ok(docs
            .into_iter()
            .map(|d| FileItem { path: d.path, kind: d.kind, note_type: d.note_type, title: d.title })
            .collect())
    })
}

#[tauri::command]
#[specta::specta]
pub fn read_note(state: State<'_, AppState>, path: String) -> Res<NoteContent> {
    let p = vpath(&path)?;
    state.with_session(|s| {
        let file = s.vault.read(&p).map_err(map_vault_err)?;
        let text = String::from_utf8(file.bytes)
            .map_err(|_| CmdError::new("internal", format!("{p} is not valid UTF-8 text")))?;
        Ok(NoteContent { path, text, hash: file.hash.to_hex() })
    })
}

/// Save a note only if the file on disk still has `expected_hash` (the version the editor
/// loaded). Returns the new hash. On mismatch returns a `conflict` error and writes nothing.
#[tauri::command]
#[specta::specta]
pub fn save_note(state: State<'_, AppState>, path: String, text: String, expected_hash: String) -> Res<String> {
    let p = vpath(&path)?;
    let expected = ContentHash::from_hex(&expected_hash).ok_or_else(|| CmdError::new("invalid_path", "bad hash"))?;
    state.with_session(|s| {
        let hash = s.vault.write_text(&p, &text, Expect::Hash(expected)).map_err(map_vault_err)?;
        if let Err(e) = s.index.reindex_note(&p, &text, hash) {
            tracing::warn!("index update after save failed (background refresh will retry): {e}");
        }
        Ok(hash.to_hex())
    })
}

/// Create a new note; fails with `exists` rather than overwriting.
#[tauri::command]
#[specta::specta]
pub fn create_note(state: State<'_, AppState>, path: String, text: String) -> Res<NoteContent> {
    let p = vpath(&path)?;
    if !p.is_markdown() {
        return Err(CmdError::new("invalid_path", "notes must end in .md"));
    }
    state.with_session(|s| {
        let hash = s.vault.write_text(&p, &text, Expect::Absent).map_err(|e| match e {
            VaultError::Conflict { .. } => CmdError::new("exists", format!("{p} already exists")),
            other => map_vault_err(other),
        })?;
        let _ = s.index.reindex_note(&p, &text, hash);
        Ok(NoteContent { path, text, hash: hash.to_hex() })
    })
}

#[tauri::command]
#[specta::specta]
pub fn search(state: State<'_, AppState>, query: String) -> Res<Vec<SearchResult>> {
    state.with_session(|s| {
        let hits = s.index.search(&query, 30).map_err(CmdError::internal)?;
        Ok(hits.into_iter().map(|h| SearchResult { path: h.path, title: h.title, snippet: h.snippet }).collect())
    })
}

#[tauri::command]
#[specta::specta]
pub fn backlinks(state: State<'_, AppState>, path: String) -> Res<Vec<BacklinkItem>> {
    let p = vpath(&path)?;
    state.with_session(|s| {
        let links = s.index.backlinks(&p).map_err(CmdError::internal)?;
        Ok(links
            .into_iter()
            .map(|b| BacklinkItem { from: b.from, line: b.line as u32, kind: b.kind, property: b.property })
            .collect())
    })
}

/// Resolve a `[[link]]` written in `from` to a vault path (same rules as the index), or `null`.
#[tauri::command]
#[specta::specta]
pub fn resolve_link(state: State<'_, AppState>, from: String, target: String) -> Res<Option<String>> {
    let from = vpath(&from)?;
    state.with_session(|s| {
        let resolver = s.index.link_resolver().map_err(CmdError::internal)?;
        Ok(resolver.resolve(&target, &from).map(|p| p.to_string()))
    })
}
