//! The local-disk boundary. Implemented over the real [`synapse_vault::Vault`] by
//! [`crate::vault_fs::VaultFs`] and in memory by `testkit::MemFs`.
//!
//! Every mutating call is a **compare-and-swap** on the content hash, so the engine never
//! overwrites an edit the user (or the editor's autosave) made after the engine looked.
//! Overwritten and trashed content is always kept in the local version store first.

use std::collections::BTreeMap;

use synapse_core::{ContentHash, VaultPath};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Expect {
    /// The path must be free.
    Absent,
    /// The file must currently have exactly this content.
    Hash(ContentHash),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalFile {
    pub hash: ContentHash,
    pub size: u64,
}

#[derive(Debug, Clone, thiserror::Error, PartialEq, Eq)]
pub enum LocalError {
    /// The file changed since the engine looked (CAS failure).
    #[error("{0} changed on disk")]
    Conflict(VaultPath),
    #[error("{0} not found")]
    NotFound(VaultPath),
    #[error("{0} already exists")]
    AlreadyExists(VaultPath),
    #[error("local I/O error: {0}")]
    Io(String),
}

/// Why the engine stored content in the version store.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeepReason {
    /// Last synced content, the "base" for a later three-way merge. Not shown in file history.
    Base,
}

pub trait LocalFs: Send {
    /// The vault ID in `.synapse/vault.json`, or `None` if the file is missing or unreadable.
    /// This is the sentinel that tells "drive unmounted" apart from "user deleted everything".
    fn vault_id(&self) -> Result<Option<String>, LocalError>;

    /// All synced files (sync ignore rules applied), keyed by path.
    fn scan(&mut self) -> Result<BTreeMap<VaultPath, LocalFile>, LocalError>;

    fn read(&self, path: &VaultPath) -> Result<Vec<u8>, LocalError>;

    /// Atomically write `bytes` if the path matches `expect`. Overwritten content goes to history.
    fn write(&self, path: &VaultPath, bytes: &[u8], expect: Expect) -> Result<ContentHash, LocalError>;

    /// Move a file if it still has content `expect`. Never overwrites an existing target
    /// (case-insensitive comparison).
    fn rename(&self, from: &VaultPath, to: &VaultPath, expect: ContentHash) -> Result<(), LocalError>;

    /// Move a file to the trash if it still has content `expect`, keeping a history copy.
    fn trash(&self, path: &VaultPath, expect: ContentHash) -> Result<(), LocalError>;

    /// Store content in the version store (deduplicated by hash).
    fn keep(&self, bytes: &[u8], reason: KeepReason) -> Result<ContentHash, LocalError>;

    /// Content from the version store.
    fn kept(&self, hash: &ContentHash) -> Result<Option<Vec<u8>>, LocalError>;
}
