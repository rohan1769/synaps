//! Secret storage. Secrets live **only** in the OS keyring (macOS Keychain, Windows Credential
//! Manager, Secret Service on Linux: KWallet or GNOME Keyring), never in the vault, the WebView,
//! config files or logs (CLAUDE.md rule 7).
//!
//! Callers depend on the [`SecretStore`] trait so tests can use [`MemoryStore`].

use std::collections::HashMap;
use std::sync::Mutex;

/// Keyring "service" name under which every Synapse secret is filed.
pub const SERVICE: &str = "synapse";

#[derive(Debug, thiserror::Error)]
pub enum SecretError {
    /// No keyring is available (e.g. no Secret Service on a minimal Linux desktop).
    #[error("the system keyring is unavailable: {0}")]
    Unavailable(String),
    #[error("keyring error: {0}")]
    Other(String),
}

pub trait SecretStore: Send + Sync {
    /// The secret stored under `key`, or `None`.
    fn get(&self, key: &str) -> Result<Option<String>, SecretError>;
    fn set(&self, key: &str, secret: &str) -> Result<(), SecretError>;
    /// Remove the secret. Removing a missing secret is not an error.
    fn delete(&self, key: &str) -> Result<(), SecretError>;
}

/// The OS keyring.
#[derive(Debug, Default, Clone, Copy)]
pub struct KeyringStore;

fn map(e: keyring::Error) -> SecretError {
    match e {
        keyring::Error::NoStorageAccess(inner) | keyring::Error::PlatformFailure(inner) => {
            SecretError::Unavailable(inner.to_string())
        }
        other => SecretError::Other(other.to_string()),
    }
}

impl SecretStore for KeyringStore {
    fn get(&self, key: &str) -> Result<Option<String>, SecretError> {
        let entry = keyring::Entry::new(SERVICE, key).map_err(map)?;
        match entry.get_password() {
            Ok(s) => Ok(Some(s)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(map(e)),
        }
    }

    fn set(&self, key: &str, secret: &str) -> Result<(), SecretError> {
        keyring::Entry::new(SERVICE, key).map_err(map)?.set_password(secret).map_err(map)
    }

    fn delete(&self, key: &str) -> Result<(), SecretError> {
        match keyring::Entry::new(SERVICE, key).map_err(map)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(map(e)),
        }
    }
}

/// In-memory store for tests.
#[derive(Debug, Default)]
pub struct MemoryStore(Mutex<HashMap<String, String>>);

impl SecretStore for MemoryStore {
    fn get(&self, key: &str) -> Result<Option<String>, SecretError> {
        Ok(self.0.lock().expect("lock").get(key).cloned())
    }
    fn set(&self, key: &str, secret: &str) -> Result<(), SecretError> {
        self.0.lock().expect("lock").insert(key.to_owned(), secret.to_owned());
        Ok(())
    }
    fn delete(&self, key: &str) -> Result<(), SecretError> {
        self.0.lock().expect("lock").remove(key);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_store_round_trip() {
        let s = MemoryStore::default();
        assert_eq!(s.get("k").unwrap(), None);
        s.set("k", "v").unwrap();
        assert_eq!(s.get("k").unwrap().as_deref(), Some("v"));
        s.delete("k").unwrap();
        s.delete("k").unwrap();
        assert_eq!(s.get("k").unwrap(), None);
    }

    /// Talks to the real keyring; run with `cargo test -p synapse-secrets -- --ignored`.
    #[test]
    #[ignore = "uses the OS keyring"]
    fn os_keyring_round_trip() {
        let s = KeyringStore;
        let key = "synapse-secrets-selftest";
        s.set(key, "value").unwrap();
        assert_eq!(s.get(key).unwrap().as_deref(), Some("value"));
        s.delete(key).unwrap();
        assert_eq!(s.get(key).unwrap(), None);
    }
}
