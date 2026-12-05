//! [`LocalFs`] over the real vault folder, reusing `synapse-vault`'s atomic compare-and-swap
//! writes, history store, OS trash and hash-caching scanner.

use std::collections::BTreeMap;
use std::sync::Arc;

use synapse_core::{ContentHash, VaultPath};
use synapse_vault::{IgnoreRules, Scanner, Vault, VaultError};

use crate::local::{Expect, KeepReason, LocalError, LocalFile, LocalFs};

pub struct VaultFs {
    vault: Arc<Vault>,
    scanner: Scanner,
}

impl VaultFs {
    pub fn new(vault: Arc<Vault>) -> Self {
        Self { vault, scanner: Scanner::new(IgnoreRules::for_sync()) }
    }
}

fn map(path: &VaultPath, e: VaultError) -> LocalError {
    match e {
        VaultError::Conflict { .. } => LocalError::Conflict(path.clone()),
        VaultError::NotFound(p) => LocalError::NotFound(p),
        VaultError::AlreadyExists(p) => LocalError::AlreadyExists(p),
        VaultError::Io { source, .. } if source.kind() == std::io::ErrorKind::NotFound => {
            LocalError::NotFound(path.clone())
        }
        other => LocalError::Io(other.to_string()),
    }
}

impl LocalFs for VaultFs {
    fn vault_id(&self) -> Result<Option<String>, LocalError> {
        // An unreadable or invalid manifest counts as missing: pause rather than guess.
        Ok(Vault::manifest_at(self.vault.root()).ok().flatten().map(|m| m.id.to_string()))
    }

    fn scan(&mut self) -> Result<BTreeMap<VaultPath, LocalFile>, LocalError> {
        let vault = Arc::clone(&self.vault);
        self.scanner.scan(&vault).map_err(|e| LocalError::Io(e.to_string()))?;
        Ok(self.scanner.files().iter().map(|(p, f)| (p.clone(), LocalFile { hash: f.hash, size: f.size })).collect())
    }

    fn read(&self, path: &VaultPath) -> Result<Vec<u8>, LocalError> {
        self.vault.read(path).map(|r| r.bytes).map_err(|e| map(path, e))
    }

    fn write(&self, path: &VaultPath, bytes: &[u8], expect: Expect) -> Result<ContentHash, LocalError> {
        let expect = match expect {
            Expect::Absent => synapse_vault::Expect::Absent,
            Expect::Hash(h) => synapse_vault::Expect::Hash(h),
        };
        self.vault.write(path, bytes, expect).map_err(|e| map(path, e))
    }

    fn rename(&self, from: &VaultPath, to: &VaultPath, expect: ContentHash) -> Result<(), LocalError> {
        // Vault::rename has no content check; check right before (small window, same as the
        // vault's own final re-check before a write).
        match self.vault.current_hash(from).map_err(|e| map(from, e))? {
            None => return Err(LocalError::NotFound(from.clone())),
            Some(h) if h != expect => return Err(LocalError::Conflict(from.clone())),
            Some(_) => {}
        }
        self.vault.rename(from, to).map_err(|e| map(from, e))
    }

    fn trash(&self, path: &VaultPath, expect: ContentHash) -> Result<(), LocalError> {
        self.vault.delete(path, synapse_vault::Expect::Hash(expect)).map_err(|e| map(path, e))
    }

    fn keep(&self, bytes: &[u8], _reason: KeepReason) -> Result<ContentHash, LocalError> {
        self.vault.history().store(bytes).map_err(|e| LocalError::Io(e.to_string()))
    }

    fn kept(&self, hash: &ContentHash) -> Result<Option<Vec<u8>>, LocalError> {
        if !self.vault.history().has(hash) {
            return Ok(None);
        }
        self.vault.history().blob(hash).map(Some).map_err(|e| LocalError::Io(e.to_string()))
    }
}
