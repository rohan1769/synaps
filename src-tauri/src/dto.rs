//! Types crossing the IPC boundary. TypeScript definitions are generated from these
//! (`ui/src/bindings.ts`), so the UI and Rust can't drift apart.

use serde::{Deserialize, Serialize};
use specta::Type;

/// Error returned by every command. `kind` is stable and machine-readable; `message` is for people.
#[derive(Debug, Clone, Serialize, Type)]
pub struct CmdError {
    /// `no_vault` | `not_a_vault` | `conflict` | `exists` | `not_found` | `invalid_path` | `internal`
    pub kind: String,
    pub message: String,
    /// For `conflict`: hash of what is on disk now (`null` if the file was deleted).
    pub current_hash: Option<String>,
}

impl CmdError {
    pub fn new(kind: &str, message: impl Into<String>) -> Self {
        Self { kind: kind.into(), message: message.into(), current_hash: None }
    }
    pub fn internal(e: impl std::fmt::Display) -> Self {
        Self::new("internal", e.to_string())
    }
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct VaultInfo {
    pub id: String,
    pub name: String,
    pub root: String,
    pub notes: u32,
    pub attachments: u32,
    pub unresolved_links: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct RecentVault {
    pub name: String,
    pub root: String,
    /// Unix milliseconds.
    pub opened_at: f64,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct FileItem {
    pub path: String,
    /// `markdown` | `attachment`
    pub kind: String,
    pub note_type: Option<String>,
    pub title: String,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct NoteContent {
    pub path: String,
    pub text: String,
    /// Content hash of exactly this text; pass it back when saving (compare-and-swap).
    pub hash: String,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct SearchResult {
    pub path: String,
    pub title: String,
    /// Excerpt; matches are wrapped in U+0002 … U+0003. Empty when searching by filters only.
    pub snippet: String,
    pub note_type: Option<String>,
    /// Unix ms.
    pub mtime: Option<f64>,
}

/// Search filters from the UI controls (typed operators in the query are added on top).
#[derive(Debug, Clone, Default, Deserialize, Type)]
pub struct SearchFilterInput {
    pub types: Vec<String>,
    pub folder: Option<String>,
    pub project: Option<String>,
    pub tags: Vec<String>,
    /// Unix ms (inclusive).
    pub modified_after: Option<f64>,
    /// Unix ms (exclusive).
    pub modified_before: Option<f64>,
}

impl From<SearchFilterInput> for synapse_index::SearchFilter {
    fn from(f: SearchFilterInput) -> Self {
        Self {
            types: f.types,
            folder: f.folder,
            project: f.project,
            tags: f.tags,
            modified_after: f.modified_after.map(|t| t as i64),
            modified_before: f.modified_before.map(|t| t as i64),
        }
    }
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct Facet {
    pub value: String,
    pub count: u32,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct ProjectRef {
    pub path: String,
    pub title: String,
}

/// Values for the search filter controls.
#[derive(Debug, Clone, Serialize, Type)]
pub struct SearchFacetsInfo {
    pub types: Vec<Facet>,
    pub folders: Vec<String>,
    pub projects: Vec<ProjectRef>,
    pub tags: Vec<Facet>,
}

impl From<synapse_index::SearchFacets> for SearchFacetsInfo {
    fn from(f: synapse_index::SearchFacets) -> Self {
        let facet = |(value, count): (String, i64)| Facet { value, count: count as u32 };
        Self {
            types: f.types.into_iter().map(facet).collect(),
            folders: f.folders,
            projects: f.projects.into_iter().map(|(path, title)| ProjectRef { path, title }).collect(),
            tags: f.tags.into_iter().map(facet).collect(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct BacklinkItem {
    pub from: String,
    pub line: u32,
    pub kind: String,
    pub property: Option<String>,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct RenameEdit {
    pub path: String,
    pub links: u32,
}

/// What a rename will change. Nothing is written until `apply_rename`.
#[derive(Debug, Clone, Serialize, Type)]
pub struct RenamePreview {
    pub from: String,
    pub to: String,
    pub edits: Vec<RenameEdit>,
    pub total_links: u32,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct RenameFailure {
    pub path: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct RenameResult {
    pub updated: Vec<String>,
    pub failed: Vec<RenameFailure>,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct HistoryItem {
    pub hash: String,
    /// Unix milliseconds.
    pub at: f64,
    /// `overwrite` | `delete` | `sync` | `conflict`
    pub reason: String,
    pub size: f64,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct AttachmentSaved {
    pub path: String,
    /// Text to put inside `![[…]]`.
    pub link: String,
}

/// The user's local time, supplied by the UI (Rust has no reliable local timezone).
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct LocalTime {
    /// `YYYY-MM-DD`
    pub date: String,
    /// `HH:MM`
    pub time: String,
    /// RFC 3339 with offset
    pub iso: String,
    pub weekday: String,
}

impl From<LocalTime> for synapse_index::LocalNow {
    fn from(t: LocalTime) -> Self {
        Self { date: t.date, time: t.time, iso: t.iso, weekday: t.weekday }
    }
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct CaptureResult {
    /// Inbox note created, or `null` if the capture was spooled (no vault open).
    pub path: Option<String>,
    pub spooled: bool,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct InboxEntry {
    pub path: String,
    pub captured: Option<String>,
    pub kind: Option<String>,
    pub source: Option<String>,
    pub preview: String,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct ProjectInfo {
    pub path: String,
    pub title: String,
    /// idea | planned | active | paused | completed | abandoned
    pub status: String,
    pub objective: Option<String>,
    pub area: Option<String>,
    pub start: Option<String>,
    pub target: Option<String>,
    pub notes: u32,
    pub open_tasks: u32,
    /// Unix ms.
    pub last_activity: Option<f64>,
}

impl From<synapse_index::ProjectSummary> for ProjectInfo {
    fn from(p: synapse_index::ProjectSummary) -> Self {
        Self {
            path: p.path,
            title: p.title,
            status: p.status,
            objective: p.objective,
            area: p.area,
            start: p.start,
            target: p.target,
            notes: p.notes as u32,
            open_tasks: p.open_tasks as u32,
            last_activity: p.last_activity.map(|t| t as f64),
        }
    }
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct MemberInfo {
    pub path: String,
    pub title: String,
    pub note_type: Option<String>,
    pub mtime: Option<f64>,
    /// `property` | `folder`
    pub via: String,
}

impl From<synapse_index::Member> for MemberInfo {
    fn from(m: synapse_index::Member) -> Self {
        Self { path: m.path, title: m.title, note_type: m.note_type, mtime: m.mtime.map(|t| t as f64), via: m.via }
    }
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct TaskInfo {
    pub path: String,
    pub line: u32,
    pub status: String,
    pub text: String,
    pub due: Option<String>,
    pub priority: Option<String>,
}

/// A task in the vault-wide Tasks view.
#[derive(Debug, Clone, Serialize, Type)]
pub struct TaskItem {
    pub path: String,
    pub line: u32,
    pub status: String,
    pub text: String,
    pub due: Option<String>,
    pub scheduled: Option<String>,
    pub priority: Option<String>,
    pub recurrence: Option<String>,
    pub project: Option<String>,
    pub project_path: Option<String>,
    /// Every project the task's note belongs to (the first is `project`).
    pub projects: Vec<ProjectRef>,
}

impl From<synapse_index::TaskWithProject> for TaskItem {
    fn from(t: synapse_index::TaskWithProject) -> Self {
        Self {
            path: t.task.path,
            line: t.task.line as u32,
            status: t.task.status,
            text: t.task.text,
            due: t.task.due,
            scheduled: t.task.scheduled,
            priority: t.task.priority,
            recurrence: t.task.recurrence,
            project: t.project.as_ref().map(|p| p.0.clone()),
            project_path: t.project.map(|p| p.1),
            projects: t.projects.into_iter().map(|(title, path)| ProjectRef { path, title }).collect(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct RecentNoteInfo {
    pub path: String,
    pub title: String,
    pub note_type: Option<String>,
    /// Unix ms.
    pub mtime: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct TemplatePrompt {
    pub question: String,
    pub default: Option<String>,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct TemplateItem {
    pub path: String,
    pub name: String,
    /// `synapse` | `obsidian`
    pub source: String,
    pub prompts: Vec<TemplatePrompt>,
}

impl From<synapse_index::TemplateInfo> for TemplateItem {
    fn from(t: synapse_index::TemplateInfo) -> Self {
        Self {
            path: t.path,
            name: t.name,
            source: t.source,
            prompts: t.prompts.into_iter().map(|(question, default)| TemplatePrompt { question, default }).collect(),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Type)]
pub struct TemplateAnswer {
    pub question: String,
    pub value: String,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct JournalNote {
    pub path: String,
    pub title: String,
    pub note_type: Option<String>,
    /// Local date for created / on-this-day items; empty for edits.
    pub date: String,
    /// Unix ms (last modification).
    pub mtime: Option<f64>,
}

impl From<synapse_index::NoteActivity> for JournalNote {
    fn from(n: synapse_index::NoteActivity) -> Self {
        Self { path: n.path, title: n.title, note_type: n.note_type, date: n.date, mtime: n.mtime.map(|t| t as f64) }
    }
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct DailyNoteRef {
    pub date: String,
    pub path: String,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct DoneTaskInfo {
    pub path: String,
    pub line: u32,
    pub text: String,
    pub done: String,
}

/// Daily notes and activity in a date range (see `synapse_index::activity`).
#[derive(Debug, Clone, Serialize, Type)]
pub struct JournalActivity {
    pub daily: Vec<DailyNoteRef>,
    pub created: Vec<JournalNote>,
    pub edited: Vec<JournalNote>,
    pub tasks_done: Vec<DoneTaskInfo>,
    pub truncated: bool,
}

impl From<synapse_index::Activity> for JournalActivity {
    fn from(a: synapse_index::Activity) -> Self {
        Self {
            daily: a.daily.into_iter().map(|d| DailyNoteRef { date: d.date, path: d.path }).collect(),
            created: a.created.into_iter().map(Into::into).collect(),
            edited: a.edited.into_iter().map(Into::into).collect(),
            tasks_done: a
                .tasks_done
                .into_iter()
                .map(|t| DoneTaskInfo { path: t.path, line: t.line as u32, text: t.text, done: t.done })
                .collect(),
            truncated: a.truncated,
        }
    }
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct ResourceInfo {
    pub path: String,
    pub title: String,
    pub note_type: Option<String>,
    /// Subfolder of Resources/, else first tag, else "".
    pub topic: String,
    pub tags: Vec<String>,
    pub source: Option<String>,
    pub mtime: Option<f64>,
}

impl From<synapse_index::ResourceItem> for ResourceInfo {
    fn from(r: synapse_index::ResourceItem) -> Self {
        Self {
            path: r.path,
            title: r.title,
            note_type: r.note_type,
            topic: r.topic,
            tags: r.tags,
            source: r.source,
            mtime: r.mtime.map(|t| t as f64),
        }
    }
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct ArchivedNoteInfo {
    pub path: String,
    pub title: String,
    pub note_type: Option<String>,
    pub group: String,
    pub mtime: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct ArchivedAreaInfo {
    pub path: String,
    pub title: String,
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct ArchiveInfo {
    pub projects: Vec<ProjectInfo>,
    pub areas: Vec<ArchivedAreaInfo>,
    pub notes: Vec<ArchivedNoteInfo>,
}

impl From<synapse_index::ArchiveOverview> for ArchiveInfo {
    fn from(a: synapse_index::ArchiveOverview) -> Self {
        Self {
            projects: a.projects.into_iter().map(Into::into).collect(),
            areas: a
                .areas
                .into_iter()
                .map(|x| ArchivedAreaInfo { path: x.path, title: x.title, status: x.status })
                .collect(),
            notes: a
                .notes
                .into_iter()
                .map(|n| ArchivedNoteInfo {
                    path: n.path,
                    title: n.title,
                    note_type: n.note_type,
                    group: n.group,
                    mtime: n.mtime.map(|t| t as f64),
                })
                .collect(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct TimelineItem {
    /// `log` | `decision` | `created` | `edited` | `task_done`
    pub kind: String,
    /// Local date for dated events; empty for edits (use `mtime`).
    pub date: String,
    pub mtime: Option<f64>,
    pub text: String,
    pub path: String,
    pub line: Option<u32>,
}

impl From<synapse_index::TimelineEvent> for TimelineItem {
    fn from(e: synapse_index::TimelineEvent) -> Self {
        Self {
            kind: e.kind,
            date: e.date,
            mtime: e.mtime.map(|t| t as f64),
            text: e.text,
            path: e.path,
            line: e.line.map(|l| l as u32),
        }
    }
}

/// Everything the Home view shows (lists capped; `*_total` = full counts).
#[derive(Debug, Clone, Serialize, Type)]
pub struct HomeData {
    pub today: String,
    pub daily_path: String,
    pub daily_exists: bool,
    pub inbox_count: u32,
    pub overdue: Vec<TaskItem>,
    pub overdue_total: u32,
    pub due_today: Vec<TaskItem>,
    pub due_today_total: u32,
    pub upcoming: Vec<TaskItem>,
    pub upcoming_total: u32,
    /// Accepted decisions with a review date up to 7 days ahead.
    pub decisions: Vec<DecisionInfo>,
    pub active_projects: Vec<ProjectInfo>,
    pub active_projects_total: u32,
    pub recent: Vec<RecentNoteInfo>,
}

impl From<synapse_index::HomeOverview> for HomeData {
    fn from(h: synapse_index::HomeOverview) -> Self {
        let tasks = |v: Vec<synapse_index::TaskWithProject>| v.into_iter().map(Into::into).collect();
        Self {
            today: h.today,
            daily_path: h.daily_path,
            daily_exists: h.daily_exists,
            inbox_count: h.inbox_count as u32,
            overdue: tasks(h.overdue),
            overdue_total: h.overdue_total as u32,
            due_today: tasks(h.due_today),
            due_today_total: h.due_today_total as u32,
            upcoming: tasks(h.upcoming),
            upcoming_total: h.upcoming_total as u32,
            decisions: h.decisions.into_iter().map(Into::into).collect(),
            active_projects: h.active_projects.into_iter().map(Into::into).collect(),
            active_projects_total: h.active_projects_total as u32,
            recent: h
                .recent
                .into_iter()
                .map(|r| RecentNoteInfo {
                    path: r.path,
                    title: r.title,
                    note_type: r.note_type,
                    mtime: r.mtime.map(|t| t as f64),
                })
                .collect(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct ProjectPage {
    pub project: ProjectInfo,
    pub members: Vec<MemberInfo>,
    pub tasks: Vec<TaskInfo>,
    pub decisions: Vec<MemberInfo>,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct AreaInfo {
    pub path: String,
    pub title: String,
    pub status: String,
    pub projects: Vec<ProjectInfo>,
    pub notes: Vec<MemberInfo>,
    pub last_activity: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct Property {
    pub key: String,
    /// The value as JSON (string, number, bool, list, …).
    pub value_json: String,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct NoteProperties {
    pub properties: Vec<Property>,
    /// Set when the frontmatter is not valid YAML (editing is then refused).
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct DecisionInfo {
    pub path: String,
    pub title: String,
    /// proposed | accepted | superseded | reversed | expired
    pub status: String,
    pub decided: Option<String>,
    pub review_on: Option<String>,
    pub project: Option<String>,
    pub project_path: Option<String>,
    pub supersedes: Option<String>,
    pub superseded_by: Option<String>,
    pub mtime: Option<f64>,
}

impl From<synapse_index::DecisionSummary> for DecisionInfo {
    fn from(d: synapse_index::DecisionSummary) -> Self {
        Self {
            path: d.path,
            title: d.title,
            status: d.status,
            decided: d.decided,
            review_on: d.review_on,
            project: d.project.as_ref().map(|p| p.1.clone()),
            project_path: d.project.map(|p| p.0),
            supersedes: d.supersedes,
            superseded_by: d.superseded_by,
            mtime: d.mtime.map(|t| t as f64),
        }
    }
}

/// A note rendered for reading mode.
#[derive(Debug, Clone, Serialize, Type)]
pub struct RenderedNote {
    /// Sanitised HTML of the body (raw HTML escaped; blocks carry body-relative `data-sourcepos`).
    pub html: String,
    /// Add `body_start_line - 1` to `data-sourcepos` lines to get file lines.
    pub body_start_line: u32,
    /// Content hash of the rendered version (guards checkbox clicks).
    pub hash: String,
    pub properties: Vec<Property>,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct GraphNodeInfo {
    pub id: String,
    pub title: String,
    pub note_type: String,
    pub degree: u32,
    pub mtime: Option<f64>,
    pub project: Option<String>,
    pub area: Option<String>,
    /// Top-level folder ("" = vault root).
    pub folder: String,
    pub tags: Vec<String>,
    /// Creation time (unix ms) for the time-lapse.
    pub created: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct GraphEdgeInfo {
    pub source: String,
    pub target: String,
    /// `link` | `embed` | `property:<key>` | `folder`
    pub kind: String,
    /// `explicit` | `derived` (`suggested` from M5)
    pub origin: String,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct GraphData {
    pub nodes: Vec<GraphNodeInfo>,
    pub edges: Vec<GraphEdgeInfo>,
}

impl From<synapse_index::Graph> for GraphData {
    fn from(g: synapse_index::Graph) -> Self {
        Self {
            nodes: g
                .nodes
                .into_iter()
                .map(|n| GraphNodeInfo {
                    id: n.id,
                    title: n.title,
                    note_type: n.note_type,
                    degree: n.degree as u32,
                    mtime: n.mtime.map(|t| t as f64),
                    project: n.project,
                    area: n.area,
                    folder: n.folder,
                    tags: n.tags,
                    created: n.created.map(|t| t as f64),
                })
                .collect(),
            edges: g
                .edges
                .into_iter()
                .map(|e| GraphEdgeInfo { source: e.source, target: e.target, kind: e.kind, origin: e.origin })
                .collect(),
        }
    }
}

/// Emitted when files changed on disk (other apps, sync, or Synapse's own background refresh).
#[derive(Debug, Clone, Serialize, Deserialize, Type, tauri_specta::Event)]
pub struct VaultChanged {
    pub paths: Vec<String>,
}

// ---- Google Drive sync ----

/// Google Drive connection of this device.
#[derive(Debug, Clone, Serialize, Type)]
pub struct DriveAccount {
    /// `false` if this build/device has no Google OAuth client configured: sync can't be offered.
    pub configured: bool,
    pub email: Option<String>,
    pub name: Option<String>,
}

/// A vault this Google account has synced to Drive (for linking it on this device).
#[derive(Debug, Clone, Serialize, Type)]
pub struct DriveVaultItem {
    /// The vault's Drive folder.
    pub folder_id: String,
    pub vault_id: String,
    /// The folder's name on Drive.
    pub name: String,
    /// RFC 3339, as Drive reports it.
    pub modified: Option<String>,
    /// A folder on this device that already holds this vault (from the recent vaults).
    pub local_root: Option<String>,
}

/// Why sync stopped before changing anything; needs the user.
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct SyncPause {
    /// `vault_missing` | `vault_mismatch` | `remote_missing` | `mass_delete`
    pub kind: String,
    pub deletes: Option<u32>,
    pub total: Option<u32>,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct SyncStatus {
    /// `off` | `starting` | `syncing` | `idle` | `paused` | `offline` | `needs_sign_in` | `error`
    pub state: String,
    /// Sync is switched on for this vault on this device.
    pub enabled: bool,
    pub account: Option<String>,
    pub message: Option<String>,
    /// Unix ms of the last complete sync in this session.
    pub last_synced_ms: Option<f64>,
    pub pause: Option<SyncPause>,
    pub open_conflicts: u32,
}

/// Emitted whenever the sync status changes.
#[derive(Debug, Clone, Serialize, Deserialize, Type, tauri_specta::Event)]
pub struct SyncStatusChanged(pub SyncStatus);

/// A conflict or automatic merge, for the conflict center.
#[derive(Debug, Clone, Serialize, Type)]
pub struct SyncConflict {
    pub id: u32,
    /// `edit_edit` | `create_create` | `rename_rename` | `raced_overwrite` | `merged` | `merged_append`
    pub kind: String,
    pub path: String,
    /// The conflict copy holding the other version (none for automatic merges).
    pub copy_path: Option<String>,
    /// Unix ms.
    pub at: f64,
    /// `open` | `resolved`
    pub status: String,
}

/// The Linux AppImage "add to app menu" offer (`desktop_entry.rs`).
#[derive(Debug, Clone, Serialize, Type)]
pub struct DesktopEntry {
    /// Synapse is running as an AppImage, so it can add itself to the app menu.
    pub available: bool,
    /// Its menu entry exists.
    pub installed: bool,
}

// ---- updates ----

/// A newer release found by `check_update`.
#[derive(Debug, Clone, Serialize, Type)]
pub struct UpdateInfo {
    pub version: String,
    pub current_version: String,
    /// The release notes ("What's new").
    pub notes: Option<String>,
}

/// One file of an "Import from Google Drive".
#[derive(Debug, Clone, Serialize, Type)]
pub struct DriveImportItem {
    /// The file's name on Drive.
    pub name: String,
    /// `imported` | `already_here` (an identical file was there) | `in_vault` (it is in this
    /// vault's Drive folder, so sync brings it in) | `failed`
    pub status: String,
    /// Where it is in the vault (`imported`, `already_here`).
    pub path: Option<String>,
    /// Why it failed.
    pub message: Option<String>,
}

/// The user has chosen files and Synapse is copying them: file `done + 1` of `total`.
#[derive(Debug, Clone, Serialize, Deserialize, Type, tauri_specta::Event)]
pub struct DriveImportProgress {
    pub done: u32,
    pub total: u32,
}

/// Download progress of `install_update` (bytes; `total` unknown for some servers).
#[derive(Debug, Clone, Serialize, Deserialize, Type, tauri_specta::Event)]
pub struct UpdateProgress {
    pub downloaded: f64,
    pub total: Option<f64>,
}
