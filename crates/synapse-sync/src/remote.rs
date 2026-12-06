//! The provider boundary. Google Drive is the first implementation (M3); the trait keeps the
//! engine provider-independent (ADR-003 §1).
//!
//! The trait is **blocking**: the engine runs on its own thread, and a synchronous interface
//! keeps the multi-device simulation deterministic without an async runtime.
//!
//! There is deliberately **no hard-delete method**. Sync can only move remote files to the
//! provider's trash (non-negotiable rule 5).

use crate::model::{ChangePage, Cursor, NodeId, RemoteEntry, RemoteId, Rev};

#[derive(Debug, Clone, thiserror::Error, PartialEq, Eq)]
pub enum RemoteError {
    /// Network trouble, 429/5xx, timeouts. The write may or may not have been applied.
    #[error("temporary remote error: {0}")]
    Transient(String),
    #[error("remote item not found")]
    NotFound,
    /// The saved change-feed cursor is no longer valid: do a full listing.
    #[error("change cursor expired")]
    InvalidCursor,
    /// Credentials missing, revoked or expired beyond refresh.
    #[error("not authorised: {0}")]
    Auth(String),
    #[error("remote error: {0}")]
    Fatal(String),
}

/// What a provider can do natively. The engine adapts (research §5.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Capabilities {
    /// Real conditional writes (Dropbox, Graph, WebDAV, S3). Drive: `false`, so the provider
    /// emulates CAS with a pre-check and a post-write revision audit.
    pub cas_writes: bool,
}

/// Result of a conditional write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WriteOutcome {
    Ok(RemoteEntry),
    /// The remote no longer has the expected revision; nothing was written.
    PreconditionFailed(RemoteEntry),
    /// Emulated CAS only: our write succeeded, but the post-write audit found another revision
    /// written between our pre-check and our upload. `lost` are those revisions (oldest first);
    /// the engine pins each one and preserves it as a conflict copy.
    Raced {
        ours: RemoteEntry,
        lost: Vec<Rev>,
    },
}

/// A new file. `id` is pre-generated with [`RemoteProvider::generate_id`], so retrying a create
/// after a timeout can never produce a duplicate.
#[derive(Debug, Clone, Copy)]
pub struct NewFile<'a> {
    pub id: &'a RemoteId,
    pub parent: &'a RemoteId,
    pub name: &'a str,
    /// Stored as Drive `appProperties.synapseNodeId` (diagnostics, future "rebuild from Drive").
    pub node: &'a NodeId,
    pub bytes: &'a [u8],
}

pub trait RemoteProvider: Send + Sync {
    fn capabilities(&self) -> Capabilities;

    /// Find or create the vault's root folder (`My Drive/Synapse/<name>`).
    fn ensure_root(&self, vault_id: &str, name: &str) -> Result<RemoteId, RemoteError>;

    /// A fresh file ID for an idempotent create.
    fn generate_id(&self) -> Result<RemoteId, RemoteError>;

    /// Everything under `root` (recursively, including trashed items still visible) plus a cursor
    /// positioned at "now".
    fn list_all(&self, root: &RemoteId) -> Result<(Vec<RemoteEntry>, Cursor), RemoteError>;

    /// The next page of changes after `cursor`. May repeat or reorder entries; the engine
    /// only uses the latest state of each item.
    fn changes_since(&self, cursor: &Cursor) -> Result<ChangePage, RemoteError>;

    fn stat(&self, id: &RemoteId) -> Result<Option<RemoteEntry>, RemoteError>;

    /// Content of the head revision, or of `rev` when given.
    fn download(&self, id: &RemoteId, rev: Option<&Rev>) -> Result<Vec<u8>, RemoteError>;

    /// Create a file. Idempotent on `file.id`: if it already exists, returns it unchanged.
    fn create_file(&self, file: NewFile<'_>) -> Result<RemoteEntry, RemoteError>;

    /// Create a folder. Idempotent on `id`.
    fn create_folder(&self, id: &RemoteId, parent: &RemoteId, name: &str) -> Result<RemoteEntry, RemoteError>;

    /// Replace the content if the head revision is still `expected` and the file is not trashed
    /// (writing into a trashed file would hide an edit inside the trash).
    fn update_content(&self, id: &RemoteId, bytes: &[u8], expected: &Rev) -> Result<WriteOutcome, RemoteError>;

    /// Rename and/or move if the head revision is still `expected`.
    fn move_rename(
        &self,
        id: &RemoteId,
        parent: &RemoteId,
        name: &str,
        expected: &Rev,
    ) -> Result<WriteOutcome, RemoteError>;

    /// Move to the provider's trash if the head revision is still `expected`.
    fn trash(&self, id: &RemoteId, expected: &Rev) -> Result<WriteOutcome, RemoteError>;

    /// Content revisions written after `after`, oldest first (Drive `revisions.list`). Used by
    /// crash recovery to audit an upload whose outcome was never recorded.
    fn revisions_after(&self, id: &RemoteId, after: &Rev) -> Result<Vec<Rev>, RemoteError>;

    /// Keep a revision from being purged (Drive `keepForever`). No-op where unsupported.
    fn pin_revision(&self, id: &RemoteId, rev: &Rev) -> Result<(), RemoteError>;
}
