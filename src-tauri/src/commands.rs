//! IPC commands. Each one is a thin adapter: validate input → call a Synapse crate → map errors.
//! The UI never touches the filesystem directly (see security-architecture §2.5).

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use synapse_core::{ContentHash, VaultPath};
use synapse_index::{OpError, OpenError, VaultSession};
use synapse_vault::{Expect, VaultError};
use tauri::{AppHandle, State};

use crate::dto::*;
use crate::recent;
use crate::state::{AppState, start_watcher};

type Res<T> = Result<T, CmdError>;

pub fn vpath(p: &str) -> Res<VaultPath> {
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
    open_vault_at(&app, &state, PathBuf::from(&path), init).await
}

/// Open `root` as the current vault (shared by `open_vault` and linking a Drive vault).
pub async fn open_vault_at(app: &AppHandle, state: &AppState, root: PathBuf, init: bool) -> Res<VaultInfo> {
    let opened = tauri::async_runtime::spawn_blocking(move || -> Res<(VaultSession, VaultInfo, PathBuf)> {
        let mut session = VaultSession::open(&root, init).map_err(|e| match e {
            OpenError::NotAVault(p) => CmdError::new(
                "not_a_vault",
                format!(
                    "{} is not a Synapse vault yet. Synapse will add one small file: .synapse/vault.json",
                    p.display()
                ),
            ),
            other => CmdError::internal(other),
        })?;
        session.refresh().map_err(CmdError::internal)?;
        let imported = crate::capture::import_spool(&mut session);
        if imported > 0 {
            tracing::info!("imported {imported} capture(s) made while no vault was open");
        }
        let root = session.vault.root().to_path_buf();
        let info = vault_info(&session, &root)?;
        Ok((session, info, root))
    })
    .await
    .map_err(CmdError::internal)??;
    let (session, info, root) = opened;
    recent::remember(&info.name, &info.root);
    let open = start_watcher(app.clone(), root.clone(), Arc::new(Mutex::new(session)));
    *state.current.lock().expect("state lock") = Some(open); // drops (and stops) any previous vault
    crate::sync_cmd::on_vault_opened(app, state);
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
        // templates (and anything else in ignored folders) are editable but never indexed as notes
        if s.scanner.rules.is_ignored(&p) {
            return Ok(hash.to_hex());
        }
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
pub fn search(state: State<'_, AppState>, query: String, filter: SearchFilterInput) -> Res<Vec<SearchResult>> {
    state.with_session(|s| {
        let hits = s.index.search_filtered(&query, &filter.into(), 50).map_err(CmdError::internal)?;
        Ok(hits
            .into_iter()
            .map(|h| SearchResult {
                path: h.path,
                title: h.title,
                snippet: h.snippet,
                note_type: h.note_type,
                mtime: h.mtime.map(|t| t as f64),
            })
            .collect())
    })
}

/// Types, folders, projects and tags to offer as search filters.
#[tauri::command]
#[specta::specta]
pub fn search_facets(state: State<'_, AppState>) -> Res<SearchFacetsInfo> {
    state.with_session(|s| Ok(s.index.search_facets().map_err(CmdError::internal)?.into()))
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

fn map_op_err(e: OpError) -> CmdError {
    match e {
        OpError::NotFound(p) => CmdError::new("not_found", format!("{p} does not exist")),
        OpError::Exists(p) => CmdError::new("exists", format!("{p} already exists")),
        OpError::Invalid(m) => CmdError::new("invalid_path", m),
        OpError::Vault(v) => map_vault_err(v),
        OpError::Index(i) => CmdError::internal(i),
    }
}

/// Compute (but don't apply) a rename/move, including every link that will be updated.
#[tauri::command]
#[specta::specta]
pub fn plan_rename(state: State<'_, AppState>, from: String, to: String) -> Res<RenamePreview> {
    let (from, to) = (vpath(&from)?, vpath(&to)?);
    let plan = state.with_session(|s| s.plan_rename(&from, &to).map_err(map_op_err))?;
    let preview = RenamePreview {
        from: plan.from.clone(),
        to: plan.to.clone(),
        edits: plan.edits.iter().map(|e| RenameEdit { path: e.path.clone(), links: e.links as u32 }).collect(),
        total_links: plan.total_links as u32,
    };
    *state.pending_rename.lock().expect("lock") = Some(plan);
    Ok(preview)
}

/// Apply the rename most recently previewed with `plan_rename` (must match `from`/`to`).
#[tauri::command]
#[specta::specta]
pub fn apply_rename(state: State<'_, AppState>, from: String, to: String) -> Res<RenameResult> {
    let plan = state
        .pending_rename
        .lock()
        .expect("lock")
        .take()
        .filter(|p| p.from == from && p.to == to)
        .ok_or_else(|| CmdError::new("invalid_path", "no matching rename preview; please try again"))?;
    let out = state.with_session(|s| s.apply_rename(&plan).map_err(map_op_err))?;
    Ok(RenameResult {
        updated: out.updated,
        failed: out.failed.into_iter().map(|(path, reason)| RenameFailure { path, reason }).collect(),
    })
}

/// Move a file to the system trash (a copy is kept in local history first).
#[tauri::command]
#[specta::specta]
pub fn delete_file(state: State<'_, AppState>, path: String, expected_hash: Option<String>) -> Res<()> {
    let p = vpath(&path)?;
    let expected = match expected_hash {
        Some(h) => Some(ContentHash::from_hex(&h).ok_or_else(|| CmdError::new("invalid_path", "bad hash"))?),
        None => None,
    };
    state.with_session(|s| s.delete(&p, expected).map_err(map_op_err))
}

/// Earlier versions of a file kept in local history, newest first.
#[tauri::command]
#[specta::specta]
pub fn file_history(state: State<'_, AppState>, path: String) -> Res<Vec<HistoryItem>> {
    let p = vpath(&path)?;
    state.with_session(|s| {
        let mut items: Vec<HistoryItem> = s
            .vault
            .history()
            .entries(s.vault.id(), &p)
            .map_err(map_vault_err)?
            .into_iter()
            .map(|e| HistoryItem {
                hash: e.hash.to_hex(),
                at: e.at as f64,
                reason: serde_json::to_value(e.reason)
                    .ok()
                    .and_then(|v| v.as_str().map(str::to_owned))
                    .unwrap_or_default(),
                size: e.size as f64,
            })
            .collect();
        items.reverse();
        Ok(items)
    })
}

/// Text of one history version (for preview).
#[tauri::command]
#[specta::specta]
pub fn history_version(state: State<'_, AppState>, hash: String) -> Res<String> {
    let h = ContentHash::from_hex(&hash).ok_or_else(|| CmdError::new("invalid_path", "bad hash"))?;
    state.with_session(|s| {
        let bytes = s.vault.history().blob(&h).map_err(map_vault_err)?;
        String::from_utf8(bytes).map_err(|_| CmdError::new("internal", "this version is not text"))
    })
}

/// Restore a history version over the current file (the current version goes to history first).
#[tauri::command]
#[specta::specta]
pub fn restore_version(state: State<'_, AppState>, path: String, hash: String) -> Res<String> {
    let p = vpath(&path)?;
    let h = ContentHash::from_hex(&hash).ok_or_else(|| CmdError::new("invalid_path", "bad hash"))?;
    state.with_session(|s| {
        let new = s.vault.restore(&p, h).map_err(map_vault_err)?;
        let _ = s.refresh();
        Ok(new.to_hex())
    })
}

const MAX_IMPORT_BYTES: u64 = 100 * 1024 * 1024;
const MAX_PREVIEW_BYTES: u64 = 20 * 1024 * 1024;

fn image_mime(path: &VaultPath) -> Option<&'static str> {
    Some(match path.extension()?.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "bmp" => "image/bmp",
        "svg" => "image/svg+xml", // rendered via <img>: scripts inside SVG never run
        _ => return None,
    })
}

/// Save pasted bytes (base64) as a new attachment in `folder`; never overwrites.
#[tauri::command]
#[specta::specta]
pub fn save_attachment(
    state: State<'_, AppState>,
    folder: String,
    file_name: String,
    data_base64: String,
) -> Res<AttachmentSaved> {
    use base64::Engine;
    let folder = vpath(&folder)?;
    if data_base64.len() as u64 > MAX_IMPORT_BYTES * 4 / 3 + 4 {
        return Err(CmdError::new("invalid_path", "attachment is larger than 100 MB"));
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data_base64.as_bytes())
        .map_err(|e| CmdError::new("invalid_path", format!("bad attachment data: {e}")))?;
    state.with_session(|s| {
        let (path, link) = s.add_attachment(&folder, &file_name, &bytes).map_err(map_op_err)?;
        Ok(AttachmentSaved { path: path.to_string(), link })
    })
}

/// Copy a file the user dropped onto the editor into the vault as an attachment.
#[tauri::command]
#[specta::specta]
pub fn import_attachment(state: State<'_, AppState>, folder: String, source_path: String) -> Res<AttachmentSaved> {
    let folder = vpath(&folder)?;
    let src = PathBuf::from(&source_path);
    let meta = std::fs::metadata(&src).map_err(|e| CmdError::new("not_found", format!("{source_path}: {e}")))?;
    if !meta.is_file() {
        return Err(CmdError::new("invalid_path", "only files can be attached (not folders)"));
    }
    if meta.len() > MAX_IMPORT_BYTES {
        return Err(CmdError::new("invalid_path", "attachment is larger than 100 MB"));
    }
    let name = src.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let bytes = std::fs::read(&src).map_err(CmdError::internal)?;
    state.with_session(|s| {
        if src.starts_with(s.vault.root()) {
            // already inside the vault: link to it instead of duplicating
            let p = synapse_core::VaultPath::from_absolute(s.vault.root(), &src)
                .map_err(|e| CmdError::new("invalid_path", e.to_string()))?;
            let resolver = s.index.link_resolver().map_err(CmdError::internal)?;
            let link = if resolver.name_matches(p.file_name()) == 1 { p.file_name().to_owned() } else { p.to_string() };
            return Ok(AttachmentSaved { path: p.to_string(), link });
        }
        let (path, link) = s.add_attachment(&folder, &name, &bytes).map_err(map_op_err)?;
        Ok(AttachmentSaved { path: path.to_string(), link })
    })
}

/// An image attachment as a `data:` URL for inline preview (images only, ≤ 20 MB).
#[tauri::command]
#[specta::specta]
pub fn read_image(state: State<'_, AppState>, path: String) -> Res<String> {
    use base64::Engine;
    let p = vpath(&path)?;
    let mime = image_mime(&p).ok_or_else(|| CmdError::new("invalid_path", "not an image"))?;
    state.with_session(|s| {
        let abs = s.vault.fs_path(&p);
        let len = std::fs::metadata(&abs).map_err(|e| CmdError::new("not_found", e.to_string()))?.len();
        if len > MAX_PREVIEW_BYTES {
            return Err(CmdError::new("invalid_path", "image is too large to preview (over 20 MB)"));
        }
        let file = s.vault.read(&p).map_err(map_vault_err)?;
        Ok(format!("data:{mime};base64,{}", base64::engine::general_purpose::STANDARD.encode(file.bytes)))
    })
}

// ---------- capture, inbox, daily ----------

/// Save a quick capture to the Inbox (or to the local spool if no vault is open).
#[tauri::command]
#[specta::specta]
pub fn capture(state: State<'_, AppState>, text: String, now: LocalTime, source: Option<String>) -> Res<CaptureResult> {
    let now: synapse_index::LocalNow = now.into();
    let has_vault = state.current.lock().expect("state lock").is_some();
    if !has_vault {
        crate::capture::spool(&text, &now, source.as_deref()).map_err(CmdError::internal)?;
        return Ok(CaptureResult { path: None, spooled: true });
    }
    state.with_session(|s| {
        let p = s.capture(&text, &now, source.as_deref()).map_err(map_op_err)?;
        Ok(CaptureResult { path: Some(p.to_string()), spooled: false })
    })
}

#[tauri::command]
#[specta::specta]
pub fn hide_capture(app: AppHandle) {
    crate::capture::hide(&app);
}

/// Toggle "always on top" for the capture window (off while a file picker is open).
#[tauri::command]
#[specta::specta]
pub fn capture_on_top(app: AppHandle, on: bool) {
    crate::capture::set_on_top(&app, on);
}

#[tauri::command]
#[specta::specta]
pub fn inbox_items(state: State<'_, AppState>) -> Res<Vec<InboxEntry>> {
    state.with_session(|s| {
        Ok(s.inbox()
            .map_err(map_op_err)?
            .into_iter()
            .map(|i| InboxEntry {
                path: i.path,
                captured: i.captured,
                kind: i.kind,
                source: i.source,
                preview: i.preview,
            })
            .collect())
    })
}

/// Turn an inbox item into a task in the daily note for `now`; returns the daily note path.
#[tauri::command]
#[specta::specta]
pub fn inbox_to_task(state: State<'_, AppState>, path: String, now: LocalTime) -> Res<String> {
    let p = vpath(&path)?;
    state.with_session(|s| s.inbox_to_task(&p, &now.into()).map(|d| d.to_string()).map_err(map_op_err))
}

#[tauri::command]
#[specta::specta]
pub fn inbox_merge(state: State<'_, AppState>, path: String, target: String, now: LocalTime) -> Res<()> {
    let (p, t) = (vpath(&path)?, vpath(&target)?);
    state.with_session(|s| s.inbox_merge(&p, &t, &now.into()).map_err(map_op_err))
}

/// File an inbox item into `folder` as a normal note; returns the new path.
#[tauri::command]
#[specta::specta]
pub fn inbox_move(state: State<'_, AppState>, path: String, folder: String) -> Res<String> {
    let p = vpath(&path)?;
    state.with_session(|s| s.inbox_move(&p, &folder).map(|d| d.to_string()).map_err(map_op_err))
}

#[tauri::command]
#[specta::specta]
pub fn inbox_archive(state: State<'_, AppState>, path: String, now: LocalTime) -> Res<String> {
    let p = vpath(&path)?;
    state.with_session(|s| s.archive_inbox_item(&p, &now.into()).map(|d| d.to_string()).map_err(map_op_err))
}

/// Open (creating from the template if needed) the daily note for `day`; returns its path.
#[tauri::command]
#[specta::specta]
pub fn open_daily(state: State<'_, AppState>, day: LocalTime) -> Res<String> {
    state.with_session(|s| s.ensure_daily(&day.into()).map(|(p, _)| p.to_string()).map_err(map_op_err))
}

/// Read an image straight from the OS clipboard (fallback for WebKitGTK, which often doesn't
/// expose pasted screenshots to the page) and save it as an attachment. `null` if the clipboard
/// holds no image.
#[tauri::command]
#[specta::specta]
pub async fn paste_clipboard_image(
    state: State<'_, AppState>,
    folder: String,
    file_name: String,
) -> Res<Option<AttachmentSaved>> {
    let folder = vpath(&folder)?;
    let session = {
        let guard = state.current.lock().expect("state lock");
        guard.as_ref().map(|o| o.session.clone()).ok_or_else(|| CmdError::new("no_vault", "No vault is open"))?
    };
    tauri::async_runtime::spawn_blocking(move || -> Res<Option<AttachmentSaved>> {
        let image = match arboard::Clipboard::new().and_then(|mut c| c.get_image()) {
            Ok(img) => img,
            Err(arboard::Error::ContentNotAvailable) => return Ok(None),
            Err(e) => return Err(CmdError::internal(format!("clipboard: {e}"))),
        };
        let mut png_bytes = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut png_bytes, image.width as u32, image.height as u32);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut writer = enc.write_header().map_err(CmdError::internal)?;
            writer.write_image_data(&image.bytes).map_err(CmdError::internal)?;
        }
        let mut s = session.lock().expect("session lock");
        let (path, link) = s.add_attachment(&folder, &file_name, &png_bytes).map_err(map_op_err)?;
        Ok(Some(AttachmentSaved { path: path.to_string(), link }))
    })
    .await
    .map_err(CmdError::internal)?
}

// ---------- projects, areas, properties ----------

#[tauri::command(async)] // off the UI thread: a big vault must not freeze the window
#[specta::specta]
pub fn list_projects(state: State<'_, AppState>) -> Res<Vec<ProjectInfo>> {
    state.with_session(|s| Ok(s.index.projects().map_err(CmdError::internal)?.into_iter().map(Into::into).collect()))
}

#[tauri::command(async)] // off the UI thread: a big vault must not freeze the window
#[specta::specta]
pub fn project_page(state: State<'_, AppState>, path: String) -> Res<ProjectPage> {
    let p = vpath(&path)?;
    state.with_session(|s| {
        let ov = s
            .index
            .project_overview(&p)
            .map_err(CmdError::internal)?
            .ok_or_else(|| CmdError::new("not_found", format!("{path} is not a project")))?;
        Ok(ProjectPage {
            project: ov.summary.into(),
            members: ov.members.into_iter().map(Into::into).collect(),
            tasks: ov
                .tasks
                .into_iter()
                .map(|t| TaskInfo {
                    path: t.path,
                    line: t.line as u32,
                    status: t.status,
                    text: t.text,
                    due: t.due,
                    priority: t.priority,
                })
                .collect(),
            decisions: ov.decisions.into_iter().map(Into::into).collect(),
        })
    })
}

#[tauri::command(async)] // off the UI thread: a big vault must not freeze the window
#[specta::specta]
pub fn list_areas(state: State<'_, AppState>) -> Res<Vec<AreaInfo>> {
    state.with_session(|s| {
        Ok(s.index
            .areas()
            .map_err(CmdError::internal)?
            .into_iter()
            .map(|a| AreaInfo {
                path: a.path,
                title: a.title,
                status: a.status,
                projects: a.projects.into_iter().map(Into::into).collect(),
                notes: a.notes.into_iter().map(Into::into).collect(),
                last_activity: a.last_activity.map(|t| t as f64),
            })
            .collect())
    })
}

#[tauri::command]
#[specta::specta]
pub fn create_project(
    state: State<'_, AppState>,
    name: String,
    objective: String,
    area: Option<String>,
    status: String,
    now: LocalTime,
) -> Res<String> {
    state.with_session(|s| {
        s.create_project(&name, &objective, area.as_deref(), &status, &now.into())
            .map(|p| p.to_string())
            .map_err(map_op_err)
    })
}

#[tauri::command]
#[specta::specta]
pub fn create_area(state: State<'_, AppState>, name: String, description: String) -> Res<String> {
    state.with_session(|s| s.create_area(&name, &description).map(|p| p.to_string()).map_err(map_op_err))
}

#[tauri::command]
#[specta::specta]
pub fn set_project_status(state: State<'_, AppState>, path: String, status: String, now: LocalTime) -> Res<()> {
    let p = vpath(&path)?;
    state.with_session(|s| s.set_project_status(&p, &status, &now.into()).map_err(map_op_err))
}

/// Parse a note's frontmatter (from the editor's current text; nothing is read from disk).
#[tauri::command]
#[specta::specta]
pub fn parse_properties(text: String) -> NoteProperties {
    let split = synapse_markdown::frontmatter::split(&text);
    match split.frontmatter {
        None => NoteProperties { properties: vec![], error: None },
        Some(fm) => match fm.values {
            Some(map) => NoteProperties {
                properties: map
                    .into_iter()
                    .map(|(key, v)| Property { key, value_json: serde_json::to_string(&v).unwrap_or_default() })
                    .collect(),
                error: None,
            },
            None => NoteProperties { properties: vec![], error: fm.error },
        },
    }
}

/// Return `text` with one frontmatter key set (`value_json` = JSON value) or removed (`null`).
/// Pure: the editor applies the result, so undo works and autosave handles the write.
#[tauri::command]
#[specta::specta]
pub fn edit_property(text: String, key: String, value_json: Option<String>) -> Res<String> {
    use synapse_markdown::frontmatter::{remove_key, set_key};
    match value_json {
        None => remove_key(&text, &key).map_err(|e| CmdError::new("invalid_path", e.to_string())),
        Some(j) => {
            let v: serde_json::Value =
                serde_json::from_str(&j).map_err(|e| CmdError::new("invalid_path", format!("bad value: {e}")))?;
            set_key(&text, &key, &v).map_err(|e| CmdError::new("invalid_path", e.to_string()))
        }
    }
}

// ---------- tasks ----------

/// Tasks across the vault (open only unless `include_done`), with their project.
#[tauri::command]
#[specta::specta]
pub fn list_tasks(state: State<'_, AppState>, include_done: bool) -> Res<Vec<TaskItem>> {
    state.with_session(|s| {
        let filter = synapse_index::TaskFilter { open_only: !include_done, ..Default::default() };
        Ok(s.index.tasks_with_projects(&filter).map_err(CmdError::internal)?.into_iter().map(Into::into).collect())
    })
}

// ---------- templates ----------

/// Templates from `.synapse/templates` (and the Obsidian templates folder, if configured).
#[tauri::command]
#[specta::specta]
pub fn list_templates(state: State<'_, AppState>) -> Res<Vec<TemplateItem>> {
    state.with_session(|s| Ok(s.list_templates().map_err(map_op_err)?.into_iter().map(Into::into).collect()))
}

/// Create `folder/<title>.md` from a template, filling its variables and prompt answers.
#[tauri::command]
#[specta::specta]
pub fn create_from_template(
    state: State<'_, AppState>,
    template: String,
    folder: String,
    title: String,
    answers: Vec<TemplateAnswer>,
    now: LocalTime,
) -> Res<String> {
    let t = vpath(&template)?;
    let answers: Vec<(String, String)> = answers.into_iter().map(|a| (a.question, a.value)).collect();
    state.with_session(|s| {
        Ok(s.create_from_template(&t, &folder, &title, &answers, &now.into()).map_err(map_op_err)?.to_string())
    })
}

/// New, nearly empty template in `.synapse/templates` (opened in the editor by the UI).
#[tauri::command]
#[specta::specta]
pub fn create_template(state: State<'_, AppState>, name: String) -> Res<String> {
    state.with_session(|s| Ok(s.create_template(&name).map_err(map_op_err)?.to_string()))
}

/// Add the starter templates that are missing (never overwrites); returns the ones created.
#[tauri::command]
#[specta::specta]
pub fn add_starter_templates(state: State<'_, AppState>) -> Res<Vec<String>> {
    state.with_session(|s| {
        Ok(s.add_starter_templates().map_err(map_op_err)?.into_iter().map(|p| p.to_string()).collect())
    })
}

// ---------- resources, archive, project timeline ----------

/// Resource and concept notes (and everything under Resources/), with their topic.
#[tauri::command]
#[specta::specta]
pub fn list_resources(state: State<'_, AppState>) -> Res<Vec<ResourceInfo>> {
    state.with_session(|s| Ok(s.index.resources().map_err(CmdError::internal)?.into_iter().map(Into::into).collect()))
}

/// Completed/abandoned projects, inactive areas and notes under Archive/.
#[tauri::command]
#[specta::specta]
pub fn archive_overview(state: State<'_, AppState>) -> Res<ArchiveInfo> {
    state.with_session(|s| Ok(s.index.archive().map_err(CmdError::internal)?.into()))
}

/// A project's activity, newest first.
#[tauri::command]
#[specta::specta]
pub fn project_timeline(state: State<'_, AppState>, path: String) -> Res<Vec<TimelineItem>> {
    let p = vpath(&path)?;
    state.with_session(|s| Ok(s.project_timeline(&p).map_err(map_op_err)?.into_iter().map(Into::into).collect()))
}

// ---------- journal ----------

/// Daily notes, created notes and completed tasks between local dates `start`..=`end`
/// (`YYYY-MM-DD`), and notes edited between the instants `start_ms`..`end_ms` (the same days'
/// local boundaries, computed by the UI, which knows the time zone).
#[tauri::command]
#[specta::specta]
pub fn journal_activity(
    state: State<'_, AppState>,
    start: String,
    end: String,
    start_ms: f64,
    end_ms: f64,
) -> Res<JournalActivity> {
    state.with_session(|s| {
        Ok(s.index.activity(&start, &end, start_ms as i64, end_ms as i64).map_err(CmdError::internal)?.into())
    })
}

/// Daily notes and notes created on this month-day in earlier years.
#[tauri::command]
#[specta::specta]
pub fn on_this_day(state: State<'_, AppState>, date: String) -> Res<Vec<JournalNote>> {
    state.with_session(|s| {
        Ok(s.index.on_this_day(&date).map_err(CmdError::internal)?.into_iter().map(Into::into).collect())
    })
}

// ---------- home ----------

/// Home overview for the user's local date `today` (`YYYY-MM-DD`).
#[tauri::command(async)] // off the UI thread: a big vault must not freeze the window
#[specta::specta]
pub fn home_overview(state: State<'_, AppState>, today: String) -> Res<HomeData> {
    state.with_session(|s| Ok(s.home(&today).map_err(CmdError::internal)?.into()))
}

/// Complete/reopen the task at `line` of `path` (guarded by its text; compare-and-swap write).
#[tauri::command]
#[specta::specta]
pub fn set_task_done(
    state: State<'_, AppState>,
    path: String,
    line: u32,
    text: String,
    done: bool,
    today: String,
) -> Res<String> {
    let p = vpath(&path)?;
    state.with_session(|s| s.set_task_done(&p, line as usize, &text, done, &today).map_err(map_op_err))
}

/// Pure: the replacement for one task line when toggled (may be two lines for recurring tasks).
/// Used by the editor so clicking a checkbox there behaves exactly like the Tasks view.
#[tauri::command]
#[specta::specta]
pub fn toggle_task_line(line: String, done: bool, today: String) -> Option<String> {
    let today = synapse_core::Date::parse(&today)?;
    synapse_markdown::tasks::set_task_done(&line, done, today)
}

// ---------- decisions ----------

#[tauri::command]
#[specta::specta]
pub fn list_decisions(state: State<'_, AppState>) -> Res<Vec<DecisionInfo>> {
    state.with_session(|s| Ok(s.index.decisions().map_err(CmdError::internal)?.into_iter().map(Into::into).collect()))
}

/// The supersession chain through a decision, oldest first.
#[tauri::command]
#[specta::specta]
pub fn decision_chain(state: State<'_, AppState>, path: String) -> Res<Vec<DecisionInfo>> {
    state.with_session(|s| {
        Ok(s.index.decision_chain(&path).map_err(CmdError::internal)?.into_iter().map(Into::into).collect())
    })
}

#[tauri::command]
#[specta::specta]
pub fn create_decision(
    state: State<'_, AppState>,
    title: String,
    project: Option<String>,
    status: String,
    now: LocalTime,
) -> Res<String> {
    let project = match project {
        Some(p) => Some(vpath(&p)?),
        None => None,
    };
    state.with_session(|s| {
        s.create_decision(&title, project.as_ref(), &status, &now.into()).map(|p| p.to_string()).map_err(map_op_err)
    })
}

#[tauri::command]
#[specta::specta]
pub fn set_decision_status(state: State<'_, AppState>, path: String, status: String, now: LocalTime) -> Res<()> {
    let p = vpath(&path)?;
    state.with_session(|s| s.set_decision_status(&p, &status, &now.into()).map_err(map_op_err))
}

/// Supersede a decision with a new one (same project); returns the new decision's path.
#[tauri::command]
#[specta::specta]
pub fn supersede_decision(state: State<'_, AppState>, path: String, title: String, now: LocalTime) -> Res<String> {
    let p = vpath(&path)?;
    state.with_session(|s| s.supersede_decision(&p, &title, &now.into()).map(|n| n.to_string()).map_err(map_op_err))
}

// ---------- reading mode ----------

/// Render a note for reading mode.
#[tauri::command]
#[specta::specta]
pub fn render_note(state: State<'_, AppState>, path: String) -> Res<RenderedNote> {
    let p = vpath(&path)?;
    state.with_session(|s| {
        let file = s.vault.read(&p).map_err(map_vault_err)?;
        let text = String::from_utf8_lossy(&file.bytes).into_owned();
        let rendered = synapse_markdown::render::render_note_html(&text);
        let properties = parse_properties(text).properties;
        Ok(RenderedNote {
            html: rendered.html,
            body_start_line: rendered.body_start_line as u32,
            hash: file.hash.to_hex(),
            properties,
        })
    })
}

/// Tick/untick the task on `line` from reading mode, only if the note is still the version shown.
#[tauri::command]
#[specta::specta]
pub fn toggle_task_at(
    state: State<'_, AppState>,
    path: String,
    line: u32,
    done: bool,
    today: String,
    expected_hash: String,
) -> Res<String> {
    let p = vpath(&path)?;
    let h = ContentHash::from_hex(&expected_hash).ok_or_else(|| CmdError::new("invalid_path", "bad hash"))?;
    state.with_session(|s| s.set_task_done_at(&p, line as usize, h, done, &today).map_err(map_op_err))
}

// ---------- knowledge graph ----------

/// The whole vault as a graph (types empty = all).
#[tauri::command]
#[specta::specta]
pub fn graph_global(
    state: State<'_, AppState>,
    types: Vec<String>,
    hide_orphans: bool,
    hide_archived: bool,
) -> Res<GraphData> {
    state.with_session(|s| {
        let f = synapse_index::GraphFilter { types, hide_orphans, hide_archived };
        Ok(s.index.global_graph(&f).map_err(CmdError::internal)?.into())
    })
}

/// Notes within `depth` (1–3) hops of `center`.
#[tauri::command]
#[specta::specta]
pub fn graph_local(state: State<'_, AppState>, center: String, depth: u32) -> Res<GraphData> {
    state.with_session(|s| {
        Ok(s.index.local_graph(&center, depth.clamp(1, 3) as usize).map_err(CmdError::internal)?.into())
    })
}

/// Linux AppImage: whether Synapse can add itself to the app menu, and whether it has.
#[tauri::command]
#[specta::specta]
pub fn desktop_entry_status() -> crate::dto::DesktopEntry {
    crate::desktop_entry::status()
}

/// Linux AppImage: add Synapse to the app menu (an entry and icons under ~/.local/share).
#[tauri::command]
#[specta::specta]
pub fn install_desktop_entry() -> Result<crate::dto::DesktopEntry, CmdError> {
    crate::desktop_entry::install()
}
