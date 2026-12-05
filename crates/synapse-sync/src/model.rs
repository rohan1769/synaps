//! Identifiers and remote metadata shared by the engine, the providers and the state store.

use std::fmt;

/// Device-local identity of a synced file (a row in the `base` table).
///
/// It is *not* shared between devices: each device pairs its local file with a remote file
/// through its own base row. That keeps the engine correct even if two devices give the same
/// logical file different IDs (for example after re-linking a vault).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeId(pub String);

/// The provider's ID for a file or folder (Drive file ID).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RemoteId(pub String);

/// Opaque content revision token (Drive `headRevisionId`). Metadata changes (rename, move,
/// trash) do not change it; content uploads do.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Rev(pub String);

/// Opaque change-feed position (Drive page token).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cursor(pub String);

macro_rules! display_inner {
    ($($t:ty),*) => {$(
        impl fmt::Display for $t {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }
    )*};
}
display_inner!(NodeId, RemoteId, Rev, Cursor);

/// One file or folder as the provider reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteEntry {
    pub id: RemoteId,
    /// Drive allows several parents historically; Synapse only creates single-parent files.
    pub parent: Option<RemoteId>,
    pub name: String,
    pub is_dir: bool,
    /// Provider content hash (Drive `sha256Checksum`/`md5Checksum`). Compared only with other
    /// remote hashes, never with local BLAKE3 hashes. `None` for folders.
    pub hash: Option<String>,
    pub rev: Rev,
    pub trashed: bool,
    pub size: u64,
}

/// One entry of the change feed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoteChange {
    Upsert(RemoteEntry),
    /// Permanently gone or no longer visible to the app.
    Removed(RemoteId),
}

/// One page of the change feed.
#[derive(Debug, Clone)]
pub struct ChangePage {
    pub changes: Vec<RemoteChange>,
    /// Where to continue. Commit it only after `changes` are stored.
    pub next: Cursor,
    /// `true` if more pages follow immediately.
    pub more: bool,
}

/// Wall-clock reading used only for *names and logs* (conflict-copy names, journal timestamps),
/// never for sync decisions (ADR-003: sync never relies on timestamps).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stamp {
    pub unix_ms: u64,
    /// The user's local date and time of day, supplied by the UI (CLAUDE.md: local time comes from the UI).
    pub local_date: synapse_core::Date,
    pub local_hhmm: u16,
}
