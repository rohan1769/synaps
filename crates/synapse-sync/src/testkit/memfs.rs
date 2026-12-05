//! In-memory vault filesystem with the same CAS semantics as `synapse_vault::Vault`.
//! Optionally case-insensitive, like Windows NTFS and macOS APFS defaults.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, MutexGuard};

use synapse_core::{ContentHash, VaultPath};

use crate::local::{Expect, KeepReason, LocalError, LocalFile, LocalFs};

pub const MANIFEST: &str = ".synapse/vault.json";

#[derive(Default)]
struct Inner {
    files: BTreeMap<VaultPath, Vec<u8>>,
    /// Overwritten and trashed content (the local version store).
    history: Vec<(VaultPath, Vec<u8>)>,
    trash: Vec<(VaultPath, Vec<u8>)>,
    blobs: HashMap<ContentHash, Vec<u8>>,
    case_insensitive: bool,
}

impl Inner {
    /// The stored spelling of `path`, honouring case-insensitivity.
    fn find(&self, path: &VaultPath) -> Option<VaultPath> {
        if self.files.contains_key(path) {
            return Some(path.clone());
        }
        if self.case_insensitive {
            let key = path.collision_key();
            return self.files.keys().find(|p| p.collision_key() == key).cloned();
        }
        None
    }

    fn current(&self, path: &VaultPath) -> Option<(VaultPath, ContentHash)> {
        self.find(path).map(|p| {
            let h = ContentHash::of(&self.files[&p]);
            (p, h)
        })
    }
}

/// Cheap to clone: clones share the same "disk".
#[derive(Clone, Default)]
pub struct MemFs {
    inner: Arc<Mutex<Inner>>,
}

impl MemFs {
    pub fn new(case_insensitive: bool) -> Self {
        let fs = Self::default();
        fs.lock().case_insensitive = case_insensitive;
        fs
    }

    /// A vault with `.synapse/vault.json` for `vault_id`.
    pub fn vault(vault_id: &str, case_insensitive: bool) -> Self {
        let fs = Self::new(case_insensitive);
        fs.put(MANIFEST, manifest(vault_id).as_bytes());
        fs
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().expect("memfs lock")
    }

    /// Unconditional write, as a user or another program would do it (old content to history).
    pub fn put(&self, path: &str, bytes: &[u8]) {
        let path = VaultPath::new(path).expect("valid path");
        let mut g = self.lock();
        let target = g.find(&path).unwrap_or(path);
        if let Some(old) = g.files.insert(target.clone(), bytes.to_vec()) {
            g.history.push((target, old));
        }
    }

    pub fn get(&self, path: &str) -> Option<Vec<u8>> {
        let path = VaultPath::new(path).ok()?;
        let g = self.lock();
        g.find(&path).map(|p| g.files[&p].clone())
    }

    /// User deletes a file (to trash). Returns false if missing.
    pub fn remove(&self, path: &str) -> bool {
        let path = VaultPath::new(path).expect("valid path");
        let mut g = self.lock();
        match g.find(&path) {
            Some(p) => {
                let bytes = g.files.remove(&p).expect("found");
                g.trash.push((p.clone(), bytes.clone()));
                g.history.push((p, bytes));
                true
            }
            None => false,
        }
    }

    /// User renames a file. Returns false if the source is missing or the target exists.
    pub fn mv(&self, from: &str, to: &str) -> bool {
        let (from, to) = (VaultPath::new(from).expect("valid"), VaultPath::new(to).expect("valid"));
        let mut g = self.lock();
        let Some(src) = g.find(&from) else { return false };
        if g.find(&to).is_some_and(|t| t != src) {
            return false;
        }
        let bytes = g.files.remove(&src).expect("found");
        g.files.insert(to, bytes);
        true
    }

    /// Simulate an unmounted drive: everything, including the sentinel, disappears.
    pub fn wipe(&self) {
        self.lock().files.clear();
    }

    pub fn files(&self) -> BTreeMap<VaultPath, Vec<u8>> {
        self.lock().files.clone()
    }

    pub fn history_len(&self) -> usize {
        self.lock().history.len()
    }
}

pub fn manifest(vault_id: &str) -> String {
    format!("{{\n  \"id\": \"{vault_id}\",\n  \"format\": 1\n}}")
}

impl LocalFs for MemFs {
    fn vault_id(&self) -> Result<Option<String>, LocalError> {
        let Some(bytes) = self.get(MANIFEST) else { return Ok(None) };
        let v: serde_json::Value = match serde_json::from_slice(&bytes) {
            Ok(v) => v,
            Err(_) => return Ok(None),
        };
        Ok(v.get("id").and_then(|i| i.as_str()).map(str::to_owned))
    }

    fn scan(&mut self) -> Result<BTreeMap<VaultPath, LocalFile>, LocalError> {
        let g = self.lock();
        Ok(g.files
            .iter()
            .map(|(p, b)| (p.clone(), LocalFile { hash: ContentHash::of(b), size: b.len() as u64 }))
            .collect())
    }

    fn read(&self, path: &VaultPath) -> Result<Vec<u8>, LocalError> {
        let g = self.lock();
        g.find(path).map(|p| g.files[&p].clone()).ok_or_else(|| LocalError::NotFound(path.clone()))
    }

    fn write(&self, path: &VaultPath, bytes: &[u8], expect: Expect) -> Result<ContentHash, LocalError> {
        let mut g = self.lock();
        let current = g.current(path);
        let ok = match (expect, &current) {
            (Expect::Absent, None) => true,
            (Expect::Hash(h), Some((_, c))) => h == *c,
            _ => false,
        };
        if !ok {
            return Err(LocalError::Conflict(path.clone()));
        }
        let target = current.map(|(p, _)| p).unwrap_or_else(|| path.clone());
        if let Some(old) = g.files.insert(target.clone(), bytes.to_vec()) {
            g.history.push((target, old));
        }
        Ok(ContentHash::of(bytes))
    }

    fn rename(&self, from: &VaultPath, to: &VaultPath, expect: ContentHash) -> Result<(), LocalError> {
        let mut g = self.lock();
        let Some((src, h)) = g.current(from) else { return Err(LocalError::NotFound(from.clone())) };
        if h != expect {
            return Err(LocalError::Conflict(from.clone()));
        }
        // refuse any existing target, including case variants (even on case-sensitive disks,
        // like the real vault does)
        let key = to.collision_key();
        if g.files.keys().any(|p| p.collision_key() == key && *p != src) {
            return Err(LocalError::AlreadyExists(to.clone()));
        }
        let bytes = g.files.remove(&src).expect("found");
        g.files.insert(to.clone(), bytes);
        Ok(())
    }

    fn trash(&self, path: &VaultPath, expect: ContentHash) -> Result<(), LocalError> {
        let mut g = self.lock();
        let Some((p, h)) = g.current(path) else { return Err(LocalError::NotFound(path.clone())) };
        if h != expect {
            return Err(LocalError::Conflict(path.clone()));
        }
        let bytes = g.files.remove(&p).expect("found");
        g.history.push((p.clone(), bytes.clone()));
        g.trash.push((p, bytes));
        Ok(())
    }

    fn keep(&self, bytes: &[u8], _reason: KeepReason) -> Result<ContentHash, LocalError> {
        let h = ContentHash::of(bytes);
        self.lock().blobs.entry(h).or_insert_with(|| bytes.to_vec());
        Ok(h)
    }

    fn kept(&self, hash: &ContentHash) -> Result<Option<Vec<u8>>, LocalError> {
        Ok(self.lock().blobs.get(hash).cloned())
    }
}
