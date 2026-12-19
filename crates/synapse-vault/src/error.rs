use std::path::{Path, PathBuf};

use synapse_core::{ContentHash, VaultPath};

#[derive(Debug, thiserror::Error)]
pub enum VaultError {
    #[error("I/O error at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("{0} is not a directory")]
    NotADirectory(PathBuf),
    #[error("{0} is not empty; choose an empty folder")]
    NotEmpty(PathBuf),
    #[error("{0} is already a Synapse vault")]
    AlreadyAVault(PathBuf),
    #[error("{0} is not a Synapse vault (no .synapse/vault.json)")]
    NotAVault(PathBuf),
    #[error("invalid .synapse/vault.json: {0}")]
    BadManifest(String),
    #[error("vault format {0} is newer than this version of Synapse supports")]
    UnsupportedFormat(u32),
    #[error("the app-data directory must not be inside the vault (it would be synced)")]
    DataDirInsideVault,
    #[error("{0} resolves outside the vault (symlink)")]
    EscapesVault(VaultPath),
    /// The file is not in the state the caller expected. Nothing was written.
    #[error("conflict writing {path}: expected {expected:?}, found {found:?}")]
    Conflict { path: VaultPath, expected: Option<ContentHash>, found: Option<ContentHash> },
    #[error("{0} already exists")]
    AlreadyExists(VaultPath),
    #[error("{0} not found")]
    NotFound(VaultPath),
    #[error("file is not valid UTF-8")]
    NotUtf8,
    #[error("history: {0}")]
    History(String),
    #[error("moving to trash failed: {0}")]
    Trash(String),
    #[error("watcher: {0}")]
    Watch(String),
}

impl VaultError {
    pub(crate) fn io(path: &Path, source: std::io::Error) -> Self {
        Self::Io { path: path.to_path_buf(), source }
    }
}
