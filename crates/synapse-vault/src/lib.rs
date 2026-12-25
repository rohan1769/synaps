//! Safe access to a Synapse vault on disk.
//!
//! Every write to the user's knowledge goes through [`Vault`]. It guarantees:
//!
//! * **Atomicity:** content is written to a temp file in the same directory, flushed to disk
//!   (`fsync`) and then renamed over the target. A crash leaves either the old or the new file,
//!   never a torn one.
//! * **No silent overwrites (compare-and-swap):** each write states what it expects to replace
//!   ([`Expect`]). If the file changed meanwhile (another editor, sync, a second window), the
//!   write is refused with [`VaultError::Conflict`] and the caller decides (merge, prompt).
//! * **Recoverability:** the previous content is stored in local history before any overwrite
//!   or delete; deletes go to the OS trash.
//! * **Confinement:** only [`VaultPath`]s are accepted, so nothing outside the vault is touched.
//!
//! Derived state (history, indexes) lives in the device's app-data directory, never in the vault.

mod error;
pub mod history;
pub mod ignore;
pub mod scan;
pub mod watch;
mod write;

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use synapse_core::{ContentHash, VaultId, VaultPath};

pub use error::VaultError;
pub use history::{History, HistoryEntry, HistoryReason};
pub use ignore::IgnoreRules;
pub use scan::{FileEntry, ScanDiff, Scanner};
pub use watch::{VaultWatcher, WatchEvent};
pub use write::Expect;

/// Contents of `.synapse/vault.json` (synced; identifies the vault across devices).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct VaultManifest {
    pub id: VaultId,
    /// On-disk format version of the vault conventions.
    pub format: u32,
}

pub const VAULT_FORMAT: u32 = 1;
const MANIFEST: &str = ".synapse/vault.json";

/// A file read from the vault together with the hash that identifies this exact version.
#[derive(Debug, Clone)]
pub struct ReadFile {
    pub bytes: Vec<u8>,
    pub hash: ContentHash,
}

impl ReadFile {
    pub fn text(&self) -> Result<&str, VaultError> {
        std::str::from_utf8(&self.bytes).map_err(|_| VaultError::NotUtf8)
    }
}

/// An open vault.
#[derive(Debug)]
pub struct Vault {
    root: PathBuf,
    manifest: VaultManifest,
    history: History,
}

/// `path` canonicalized as far as it exists, with the rest (not created yet) appended.
fn resolve_lenient(path: &Path) -> PathBuf {
    let mut existing = path;
    let mut rest = Vec::new();
    loop {
        if let Ok(c) = existing.canonicalize() {
            return rest.iter().rev().fold(c, |acc, part| acc.join(part));
        }
        match (existing.parent(), existing.file_name()) {
            (Some(parent), Some(name)) => {
                rest.push(name.to_owned());
                existing = parent;
            }
            _ => return path.to_path_buf(),
        }
    }
}

impl Vault {
    /// Open a folder as a vault. If it has no `.synapse/vault.json` yet and `init` is true, one is
    /// created (that is the only file Synapse adds on first open). `data_dir` is this device's
    /// app-data directory for the vault (history lives there).
    pub fn open(root: &Path, data_dir: &Path, init: bool) -> Result<Self, VaultError> {
        let root = root.canonicalize().map_err(|e| VaultError::io(root, e))?;
        if !root.is_dir() {
            return Err(VaultError::NotADirectory(root));
        }
        // Compare resolved paths: `root` is canonical (on Windows `\\?\C:\…` with long names), so a
        // data dir spelled differently (relative, 8.3 short names, a symlink) must be resolved too.
        if resolve_lenient(data_dir).starts_with(&root) {
            return Err(VaultError::DataDirInsideVault);
        }
        let manifest_path = root.join(MANIFEST);
        let manifest = match std::fs::read(&manifest_path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| VaultError::BadManifest(e.to_string()))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && init => {
                let m = VaultManifest { id: VaultId::new(), format: VAULT_FORMAT };
                let json = serde_json::to_vec_pretty(&m).expect("manifest serialises");
                std::fs::create_dir_all(manifest_path.parent().expect("has parent"))
                    .map_err(|e| VaultError::io(&manifest_path, e))?;
                write::atomic_replace(&manifest_path, &json)?;
                m
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(VaultError::NotAVault(root)),
            Err(e) => return Err(VaultError::io(&manifest_path, e)),
        };
        if manifest.format > VAULT_FORMAT {
            return Err(VaultError::UnsupportedFormat(manifest.format));
        }
        let history = History::open(&data_dir.join("history"))?;
        Ok(Self { root, manifest, history })
    }

    /// Make an empty folder (created if missing) a copy of an existing vault by writing the
    /// manifest bytes downloaded from that vault's remote, unchanged: the first sync then sees
    /// identical content on both sides. Refuses a folder that holds anything, so a link never
    /// mixes unrelated files into a vault.
    pub fn adopt_manifest(root: &Path, bytes: &[u8]) -> Result<VaultManifest, VaultError> {
        let manifest: VaultManifest =
            serde_json::from_slice(bytes).map_err(|e| VaultError::BadManifest(e.to_string()))?;
        if manifest.format > VAULT_FORMAT {
            return Err(VaultError::UnsupportedFormat(manifest.format));
        }
        std::fs::create_dir_all(root).map_err(|e| VaultError::io(root, e))?;
        if !root.is_dir() {
            return Err(VaultError::NotADirectory(root.to_path_buf()));
        }
        if root.join(MANIFEST).exists() {
            return Err(VaultError::AlreadyAVault(root.to_path_buf()));
        }
        if std::fs::read_dir(root).map_err(|e| VaultError::io(root, e))?.next().is_some() {
            return Err(VaultError::NotEmpty(root.to_path_buf()));
        }
        let path = root.join(MANIFEST);
        std::fs::create_dir_all(path.parent().expect("has parent")).map_err(|e| VaultError::io(&path, e))?;
        write::atomic_replace(&path, bytes)?;
        Ok(manifest)
    }

    /// Read a folder's manifest without opening it. `Ok(None)` if it isn't a vault yet.
    pub fn manifest_at(root: &Path) -> Result<Option<VaultManifest>, VaultError> {
        let path = root.join(MANIFEST);
        match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map(Some).map_err(|e| VaultError::BadManifest(e.to_string())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(VaultError::io(&path, e)),
        }
    }

    pub fn id(&self) -> VaultId {
        self.manifest.id
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn history(&self) -> &History {
        &self.history
    }

    /// Absolute path of a vault file.
    pub fn fs_path(&self, path: &VaultPath) -> PathBuf {
        path.to_fs_path(&self.root)
    }

    /// Read a file and its content hash.
    pub fn read(&self, path: &VaultPath) -> Result<ReadFile, VaultError> {
        let abs = self.checked_path(path)?;
        let bytes = std::fs::read(&abs).map_err(|e| VaultError::io(&abs, e))?;
        let hash = ContentHash::of(&bytes);
        Ok(ReadFile { bytes, hash })
    }

    /// Current hash of a file, or `None` if it doesn't exist.
    pub fn current_hash(&self, path: &VaultPath) -> Result<Option<ContentHash>, VaultError> {
        let abs = self.checked_path(path)?;
        match std::fs::read(&abs) {
            Ok(b) => Ok(Some(ContentHash::of(&b))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(VaultError::io(&abs, e)),
        }
    }

    /// Resolve a vault path to disk, refusing to follow symlinks that escape the vault.
    fn checked_path(&self, path: &VaultPath) -> Result<PathBuf, VaultError> {
        let abs = self.fs_path(path);
        // Walk existing ancestors; a symlink anywhere must still resolve inside the root.
        let mut probe = abs.as_path();
        loop {
            if probe.exists() {
                let real = probe.canonicalize().map_err(|e| VaultError::io(probe, e))?;
                if !real.starts_with(&self.root) {
                    return Err(VaultError::EscapesVault(path.clone()));
                }
                break;
            }
            match probe.parent() {
                Some(p) => probe = p,
                None => break,
            }
        }
        Ok(abs)
    }
}

#[cfg(test)]
pub(crate) mod testutil {
    use super::*;

    pub struct TestVault {
        pub vault: Vault,
        pub _root: tempfile::TempDir,
        pub _data: tempfile::TempDir,
    }

    pub fn vault() -> TestVault {
        let root = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        let vault = Vault::open(root.path(), data.path(), true).unwrap();
        TestVault { vault, _root: root, _data: data }
    }

    pub fn p(s: &str) -> VaultPath {
        VaultPath::new(s).unwrap()
    }
}

#[cfg(test)]
mod tests {
    #[cfg(unix)] // only the symlink test (Unix) uses the helpers
    use super::testutil::*;
    use super::*;

    #[test]
    fn open_creates_manifest_once_and_keeps_id() {
        let root = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        let a = Vault::open(root.path(), data.path(), true).unwrap();
        let b = Vault::open(root.path(), data.path(), false).unwrap();
        assert_eq!(a.id(), b.id());
        assert!(root.path().join(".synapse/vault.json").exists());
    }

    #[test]
    fn adopt_manifest_writes_the_exact_bytes_into_an_empty_folder() {
        let parent = tempfile::tempdir().unwrap();
        let root = parent.path().join("new vault");
        let bytes = br#"{
  "id": "01JF0000000000000000000000",
  "format": 1
}"#;
        let m = Vault::adopt_manifest(&root, bytes).unwrap();
        assert_eq!(m.format, 1);
        assert_eq!(std::fs::read(root.join(".synapse/vault.json")).unwrap(), bytes);
        // again: it is a vault now
        assert!(matches!(Vault::adopt_manifest(&root, bytes), Err(VaultError::AlreadyAVault(_))));
        let data = tempfile::tempdir().unwrap();
        assert_eq!(Vault::open(&root, data.path(), false).unwrap().id(), m.id);
    }

    #[test]
    fn adopt_manifest_refuses_non_empty_folders_and_bad_manifests() {
        let root = tempfile::tempdir().unwrap();
        let ok = br#"{"id":"01JF0000000000000000000000","format":1}"#;
        std::fs::write(root.path().join("note.md"), "x").unwrap();
        assert!(matches!(Vault::adopt_manifest(root.path(), ok), Err(VaultError::NotEmpty(_))));
        assert!(!root.path().join(".synapse").exists());
        let empty = tempfile::tempdir().unwrap();
        assert!(matches!(Vault::adopt_manifest(empty.path(), b"{}"), Err(VaultError::BadManifest(_))));
        let future = br#"{"id":"01JF0000000000000000000000","format":99}"#;
        assert!(matches!(Vault::adopt_manifest(empty.path(), future), Err(VaultError::UnsupportedFormat(99))));
        assert!(std::fs::read_dir(empty.path()).unwrap().next().is_none(), "nothing written on refusal");
    }

    #[test]
    fn open_without_init_requires_manifest() {
        let root = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        assert!(matches!(Vault::open(root.path(), data.path(), false), Err(VaultError::NotAVault(_))));
    }

    #[test]
    fn data_dir_inside_vault_is_caught_however_it_is_spelled() {
        let root = tempfile::tempdir().unwrap();
        // not created yet, and reached through `..`
        let sneaky = root.path().join("notes").join("..").join("data").join("deep");
        std::fs::create_dir(root.path().join("notes")).unwrap();
        let err = Vault::open(root.path(), &sneaky, true).unwrap_err();
        assert!(matches!(err, VaultError::DataDirInsideVault));
        assert!(!root.path().join(MANIFEST).exists(), "refused before writing anything");
    }

    #[test]
    fn data_dir_must_not_be_inside_vault() {
        let root = tempfile::tempdir().unwrap();
        let inside = root.path().join("data");
        let err = Vault::open(root.path(), &inside, true).unwrap_err();
        assert!(matches!(err, VaultError::DataDirInsideVault));
    }

    #[cfg(unix)]
    #[test]
    fn symlink_escaping_the_vault_is_refused() {
        let t = vault();
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("secret.txt"), "s").unwrap();
        std::os::unix::fs::symlink(outside.path(), t.vault.root().join("link")).unwrap();
        let err = t.vault.read(&p("link/secret.txt")).unwrap_err();
        assert!(matches!(err, VaultError::EscapesVault(_)));
    }
}
