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
    /// Excerpt; matches are wrapped in U+0002 … U+0003.
    pub snippet: String,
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

/// Emitted when files changed on disk (other apps, sync, or Synapse's own background refresh).
#[derive(Debug, Clone, Serialize, Deserialize, Type, tauri_specta::Event)]
pub struct VaultChanged {
    pub paths: Vec<String>,
}
