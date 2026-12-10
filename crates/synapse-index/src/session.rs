//! An open vault with its device-local state: the [`Vault`] (files), the [`Index`] (SQLite) and
//! the [`Scanner`] (last known file state). Shared by the CLI and the desktop app so both open,
//! refresh and persist vaults identically.

use std::path::{Path, PathBuf};

use synapse_core::VaultId;
use synapse_vault::{IgnoreRules, Scanner, Vault, VaultError};

use crate::{Index, IndexError, ReindexReport, reindex};

/// Root of Synapse's per-device data, e.g. `~/.local/share/synapse` on Linux.
/// Never inside a vault and never synced.
pub fn app_data_root() -> Result<PathBuf, IndexError> {
    directories::ProjectDirs::from("", "", "synapse")
        .map(|d| d.data_dir().to_path_buf())
        .ok_or_else(|| IndexError::Vault(VaultError::Watch("cannot determine the app-data directory".into())))
}

/// Per-vault data directory: `<app-data>/vaults/<vault-id>/` (index DB, history, scanner state).
pub fn vault_data_dir(id: VaultId) -> Result<PathBuf, IndexError> {
    Ok(app_data_root()?.join("vaults").join(id.to_string()))
}

#[derive(Debug, thiserror::Error)]
pub enum OpenError {
    #[error("{0} is not a Synapse vault yet")]
    NotAVault(PathBuf),
    #[error(transparent)]
    Index(#[from] IndexError),
    #[error(transparent)]
    Vault(#[from] VaultError),
}

pub struct VaultSession {
    /// Shared with the sync engine (`synapse_sync::vault_fs::VaultFs`); all writes are CAS-checked.
    pub vault: std::sync::Arc<Vault>,
    pub index: Index,
    pub scanner: Scanner,
    data_dir: PathBuf,
}

impl VaultSession {
    /// Open a vault folder. If it has no `.synapse/vault.json` and `init` is false, returns
    /// [`OpenError::NotAVault`] so the caller can ask the user before writing anything.
    pub fn open(root: &Path, init: bool) -> Result<Self, OpenError> {
        let id = match Vault::manifest_at(root)? {
            Some(m) => m.id,
            None if init => {
                // Create the manifest (the only file Synapse adds to a folder by itself).
                // unique per call: two vaults initialised concurrently in one process must not share it
                static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
                let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let scratch = std::env::temp_dir().join(format!("synapse-init-{}-{n}", std::process::id()));
                let id = Vault::open(root, &scratch, true)?.id();
                let _ = std::fs::remove_dir_all(&scratch);
                id
            }
            None => return Err(OpenError::NotAVault(root.to_path_buf())),
        };
        let data_dir = vault_data_dir(id)?;
        std::fs::create_dir_all(&data_dir).map_err(|e| VaultError::Io { path: data_dir.clone(), source: e })?;
        let vault = Vault::open(root, &data_dir, false)?;
        let index = Index::open(&data_dir.join("synapse.db"))?;
        let mut scanner: Scanner = std::fs::read(data_dir.join("scanner.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        scanner.rules = IgnoreRules::default();
        Ok(Self { vault: std::sync::Arc::new(vault), index, scanner, data_dir })
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    /// Bring the index up to date with the files and persist the scanner state.
    pub fn refresh(&mut self) -> Result<ReindexReport, IndexError> {
        let report = reindex(&self.vault, &mut self.scanner, &mut self.index)?;
        let state = serde_json::to_vec(&self.scanner)?;
        let _ = std::fs::write(self.data_dir.join("scanner.json"), state);
        Ok(report)
    }

    /// Delete the derived index and scanner state, then rebuild from the files.
    pub fn rebuild(&mut self) -> Result<ReindexReport, IndexError> {
        self.index.clear()?;
        self.scanner = Scanner::new(IgnoreRules::default());
        self.refresh()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_requires_init_for_plain_folders_and_refresh_indexes() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("a.md"), "# A\n[[b]]\n").unwrap();
        assert!(matches!(VaultSession::open(root.path(), false), Err(OpenError::NotAVault(_))));
        let mut s = VaultSession::open(root.path(), true).unwrap();
        let rep = s.refresh().unwrap();
        assert_eq!((rep.indexed, rep.unresolved_links), (1, 1));
        let data = s.data_dir().to_path_buf();
        assert!(!data.starts_with(root.path()), "app data must live outside the vault");
        drop(s);
        let mut again = VaultSession::open(root.path(), false).unwrap();
        assert_eq!(again.refresh().unwrap().unchanged, 1);
        let _ = std::fs::remove_dir_all(data);
    }
}
