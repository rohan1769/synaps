//! Local, content-addressed file history (device-local, never synced).
//!
//! Layout under `<app-data>/vaults/<vault-id>/history/`:
//!   blobs/<aa>/<blake3-hex>     one file per distinct content (deduplicated)
//!   log.jsonl                   append-only: which path had which content, when, and why
//!
//! This is the recovery layer behind "File → History" and behind sync conflict handling
//! (sync-architecture §5.1). Retention/pruning is added with the history UI.

use std::fs::OpenOptions;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use synapse_core::{ContentHash, VaultId, VaultPath};

use crate::VaultError;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum HistoryReason {
    /// Replaced by a newer version written by Synapse.
    Overwrite,
    /// Deleted (moved to trash).
    Delete,
    /// Replaced by sync with a remote version.
    Sync,
    /// Preserved as the losing side of a conflict.
    Conflict,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct HistoryEntry {
    pub vault: VaultId,
    pub path: VaultPath,
    pub hash: ContentHash,
    pub size: u64,
    /// Unix milliseconds.
    pub at: u64,
    pub reason: HistoryReason,
}

#[derive(Debug)]
pub struct History {
    dir: PathBuf,
}

impl History {
    pub fn open(dir: &Path) -> Result<Self, VaultError> {
        std::fs::create_dir_all(dir.join("blobs")).map_err(|e| VaultError::io(dir, e))?;
        Ok(Self { dir: dir.to_path_buf() })
    }

    fn blob_path(&self, h: &ContentHash) -> PathBuf {
        let hex = h.to_hex();
        self.dir.join("blobs").join(&hex[..2]).join(hex)
    }

    /// Store `bytes` (deduplicated) and append a log entry.
    pub fn record(
        &self,
        vault: VaultId,
        path: &VaultPath,
        bytes: &[u8],
        reason: HistoryReason,
    ) -> Result<ContentHash, VaultError> {
        let hash = ContentHash::of(bytes);
        let blob = self.blob_path(&hash);
        if !blob.exists() {
            std::fs::create_dir_all(blob.parent().expect("blob has parent")).map_err(|e| VaultError::io(&blob, e))?;
            crate::write::atomic_replace(&blob, bytes)?;
        }
        let entry = HistoryEntry {
            vault,
            path: path.clone(),
            hash,
            size: bytes.len() as u64,
            at: SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0),
            reason,
        };
        let mut line = serde_json::to_string(&entry).map_err(|e| VaultError::History(e.to_string()))?;
        line.push('\n');
        let log = self.dir.join("log.jsonl");
        let mut f = OpenOptions::new().create(true).append(true).open(&log).map_err(|e| VaultError::io(&log, e))?;
        f.write_all(line.as_bytes()).map_err(|e| VaultError::io(&log, e))?;
        f.sync_data().map_err(|e| VaultError::io(&log, e))?;
        Ok(hash)
    }

    /// History of one path, oldest first.
    pub fn entries(&self, vault: VaultId, path: &VaultPath) -> Result<Vec<HistoryEntry>, VaultError> {
        let log = self.dir.join("log.jsonl");
        let f = match std::fs::File::open(&log) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
            Err(e) => return Err(VaultError::io(&log, e)),
        };
        let mut out = vec![];
        for line in BufReader::new(f).lines() {
            let line = line.map_err(|e| VaultError::io(&log, e))?;
            // a torn final line (crash mid-append) is skipped, not fatal
            if let Ok(e) = serde_json::from_str::<HistoryEntry>(&line)
                && e.vault == vault
                && &e.path == path
            {
                out.push(e);
            }
        }
        Ok(out)
    }

    /// Store content without a log entry (e.g. sync's merge bases, which aren't user-visible
    /// history). Deduplicated with every other version.
    pub fn store(&self, bytes: &[u8]) -> Result<ContentHash, VaultError> {
        let hash = ContentHash::of(bytes);
        let blob = self.blob_path(&hash);
        if !blob.exists() {
            std::fs::create_dir_all(blob.parent().expect("blob has parent")).map_err(|e| VaultError::io(&blob, e))?;
            crate::write::atomic_replace(&blob, bytes)?;
        }
        Ok(hash)
    }

    /// Is this content in the store?
    pub fn has(&self, hash: &ContentHash) -> bool {
        self.blob_path(hash).exists()
    }

    /// Content of a stored version.
    pub fn blob(&self, hash: &ContentHash) -> Result<Vec<u8>, VaultError> {
        let p = self.blob_path(hash);
        let bytes = std::fs::read(&p).map_err(|e| VaultError::io(&p, e))?;
        if ContentHash::of(&bytes) != *hash {
            return Err(VaultError::History(format!("blob {hash} is corrupt")));
        }
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dedupes_blobs_and_tolerates_torn_log_line() {
        let dir = tempfile::tempdir().unwrap();
        let h = History::open(dir.path()).unwrap();
        let v = VaultId::new();
        let p = VaultPath::new("a.md").unwrap();
        h.record(v, &p, b"same", HistoryReason::Overwrite).unwrap();
        h.record(v, &p, b"same", HistoryReason::Overwrite).unwrap();
        let blobs = walkdir::WalkDir::new(dir.path().join("blobs"))
            .into_iter()
            .flatten()
            .filter(|e| e.file_type().is_file())
            .count();
        assert_eq!(blobs, 1);
        // simulate a crash mid-append
        let mut f = OpenOptions::new().append(true).open(dir.path().join("log.jsonl")).unwrap();
        f.write_all(b"{\"vault\":\"01J").unwrap();
        assert_eq!(h.entries(v, &p).unwrap().len(), 2);
    }

    #[test]
    fn detects_corrupt_blob() {
        let dir = tempfile::tempdir().unwrap();
        let h = History::open(dir.path()).unwrap();
        let hash = h.record(VaultId::new(), &VaultPath::new("a.md").unwrap(), b"data", HistoryReason::Delete).unwrap();
        std::fs::write(h.blob_path(&hash), b"tampered").unwrap();
        assert!(h.blob(&hash).is_err());
    }
}
