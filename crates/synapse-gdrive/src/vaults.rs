//! Vaults already on Drive, for linking one on another device.
//!
//! A vault's Drive folder carries `appProperties.synapseVaultId` (see [`crate::provider`]). Under
//! `drive.file` the app sees only folders it created, so listing every folder and keeping the
//! tagged ones is a small query. Linking downloads the folder's `.synapse/vault.json` (the
//! sentinel) so the new device writes **the same bytes** locally: the first sync then finds
//! identical content on both sides and downloads the rest without conflicts.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use serde::Deserialize;
use synapse_sync::model::RemoteId;
use synapse_sync::{RemoteError, State};
use synapse_vault::{Vault, VaultError, VaultManifest};

use crate::mapping::{FOLDER_MIME, q_escape};
use crate::provider::DriveProvider;

/// The `appProperties` key that marks a vault's sync root.
pub const VAULT_TAG: &str = "synapseVaultId";
const FOLDER_FIELDS: &str = "id,name,modifiedTime,appProperties";

/// A vault folder found on Drive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriveVault {
    /// The Drive folder (the sync root).
    pub folder: RemoteId,
    pub vault_id: String,
    /// The folder's name on Drive.
    pub name: String,
    /// RFC 3339, as Drive reports it.
    pub modified: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct FolderMeta {
    pub id: String,
    pub name: String,
    pub modified_time: Option<String>,
    pub app_properties: HashMap<String, String>,
}

#[derive(Deserialize)]
struct IdOnly {
    id: String,
}

/// Tagged folders → vaults, sorted by name. If one vault ID tags several folders (e.g. a copy
/// made in the Drive web UI keeps the tag), keep the lowest folder ID: the one
/// [`DriveProvider`]'s `ensure_root` syncs with.
pub(crate) fn vaults_from(folders: Vec<FolderMeta>) -> Vec<DriveVault> {
    let mut by_id: BTreeMap<String, FolderMeta> = BTreeMap::new();
    for f in folders {
        let Some(vid) = f.app_properties.get(VAULT_TAG).filter(|v| !v.is_empty()).cloned() else { continue };
        match by_id.get(&vid) {
            Some(kept) if kept.id <= f.id => {}
            _ => {
                by_id.insert(vid, f);
            }
        }
    }
    let mut out: Vec<DriveVault> = by_id
        .into_iter()
        .map(|(vault_id, f)| DriveVault { folder: RemoteId(f.id), vault_id, name: f.name, modified: f.modified_time })
        .collect();
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()).then(a.folder.0.cmp(&b.folder.0)));
    out
}

/// The sentinel must be a JSON object whose `id` is the vault ID the folder is tagged with.
pub fn check_sentinel(bytes: &[u8], expected_vault_id: &str) -> Result<(), String> {
    #[derive(Deserialize)]
    struct Sentinel {
        id: String,
    }
    let s: Sentinel =
        serde_json::from_slice(bytes).map_err(|e| format!("its .synapse/vault.json is not valid: {e}"))?;
    if s.id != expected_vault_id {
        return Err(format!(
            "its .synapse/vault.json belongs to vault {}, but the folder is tagged {expected_vault_id}",
            s.id
        ));
    }
    Ok(())
}

impl DriveProvider {
    /// Every vault this Google account has synced with Synapse (not in the Drive trash).
    pub fn list_vaults(&self) -> Result<Vec<DriveVault>, RemoteError> {
        let q = format!("mimeType = '{FOLDER_MIME}' and trashed = false");
        Ok(vaults_from(self.list_fields(Some(&q), FOLDER_FIELDS)?))
    }

    /// The first (lowest ID) non-trashed child of `parent` named `name`, optionally a folder.
    fn child(&self, parent: &str, name: &str, folder: bool) -> Result<Option<RemoteId>, RemoteError> {
        let mut q = format!("name = '{}' and '{}' in parents and trashed = false", q_escape(name), q_escape(parent));
        if folder {
            q.push_str(&format!(" and mimeType = '{FOLDER_MIME}'"));
        }
        let mut found: Vec<IdOnly> = self.list_fields(Some(&q), "id")?;
        found.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(found.into_iter().next().map(|f| RemoteId(f.id)))
    }

    /// Download and check `vault`'s `.synapse/vault.json`. `NotFound` if the vault has none
    /// yet (its first upload hasn't finished).
    pub fn download_sentinel(&self, vault: &DriveVault) -> Result<Vec<u8>, RemoteError> {
        let dot = self.child(&vault.folder.0, ".synapse", true)?.ok_or(RemoteError::NotFound)?;
        let file = self.child(&dot.0, "vault.json", false)?.ok_or(RemoteError::NotFound)?;
        let bytes = synapse_sync::RemoteProvider::download(self, &file, None)?;
        check_sentinel(&bytes, &vault.vault_id).map_err(RemoteError::Fatal)?;
        Ok(bytes)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum LinkError {
    #[error("this vault hasn't finished its first upload to Google Drive yet; try again in a minute")]
    NoSentinel,
    #[error("the Drive folder {name:?} can't be linked: {reason}")]
    BadSentinel { name: String, reason: String },
    /// The device already holds sync state for this vault (it is synced in another folder, or
    /// was). Linking a second copy with that state would make the empty folder look like
    /// "everything was deleted".
    #[error("this vault is already synced on this device")]
    AlreadyOnDevice,
    #[error(transparent)]
    Vault(#[from] VaultError),
    #[error(transparent)]
    Remote(RemoteError),
    #[error("sync state: {0}")]
    State(String),
}

impl From<RemoteError> for LinkError {
    fn from(e: RemoteError) -> Self {
        match e {
            RemoteError::NotFound => LinkError::NoSentinel,
            other => LinkError::Remote(other),
        }
    }
}

/// What to do with sync state this device still holds for the vault.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StaleState {
    /// Refuse ([`LinkError::AlreadyOnDevice`]).
    Refuse,
    /// The caller knows no other local copy is in use: move `sync.db` aside (renamed, not
    /// deleted) and start fresh.
    MoveAside,
}

/// Link `vault` into the empty folder `root` (created if missing):
/// 1. download and check its `.synapse/vault.json`;
/// 2. refuse (or move aside) sync state this device already has for it;
/// 3. write the sentinel's exact bytes to `root` ([`Vault::adopt_manifest`]);
/// 4. point the sync state at this Drive folder, so the first sync uses the folder the user
///    chose even if a copy carries the same tag.
///
/// `data_dir` maps the vault ID to this device's data directory for it. The first sync then
/// downloads everything.
pub fn link(
    provider: &DriveProvider,
    vault: &DriveVault,
    root: &Path,
    data_dir: impl FnOnce(&VaultManifest) -> Result<PathBuf, String>,
    stale: StaleState,
) -> Result<VaultManifest, LinkError> {
    let bytes = provider.download_sentinel(vault).map_err(|e| match e {
        RemoteError::Fatal(reason) => LinkError::BadSentinel { name: vault.name.clone(), reason },
        other => other.into(),
    })?;
    let manifest: VaultManifest = serde_json::from_slice(&bytes)
        .map_err(|e| LinkError::BadSentinel { name: vault.name.clone(), reason: e.to_string() })?;
    let dir = data_dir(&manifest).map_err(LinkError::State)?;
    let db = dir.join("sync.db");
    if db.exists() {
        match stale {
            StaleState::Refuse => return Err(LinkError::AlreadyOnDevice),
            StaleState::MoveAside => move_aside(&db)?,
        }
    }
    let manifest = Vault::adopt_manifest(root, &bytes)?;
    std::fs::create_dir_all(&dir).map_err(|e| LinkError::State(format!("{}: {e}", dir.display())))?;
    let mut state = State::open(&db).map_err(|e| LinkError::State(e.to_string()))?;
    state.tx(|s| s.set_meta("remote_root", &vault.folder.0)).map_err(|e| LinkError::State(e.to_string()))?;
    Ok(manifest)
}

/// `sync.db` (and its WAL files) → `sync.db.replaced-<unix ms>`.
fn move_aside(db: &Path) -> Result<(), LinkError> {
    let ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    for suffix in ["", "-wal", "-shm"] {
        let from = PathBuf::from(format!("{}{suffix}", db.display()));
        if from.exists() {
            let to = PathBuf::from(format!("{}.replaced-{ms}{suffix}", db.display()));
            std::fs::rename(&from, &to).map_err(|e| LinkError::State(format!("{}: {e}", from.display())))?;
        }
    }
    tracing::info!("moved old sync state aside before linking");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(id: &str, name: &str, tag: Option<&str>) -> FolderMeta {
        FolderMeta {
            id: id.into(),
            name: name.into(),
            modified_time: Some("2026-12-01T10:00:00.000Z".into()),
            app_properties: tag.map(|t| HashMap::from([(VAULT_TAG.to_owned(), t.to_owned())])).unwrap_or_default(),
        }
    }

    #[test]
    fn keeps_only_tagged_folders_sorted_by_name() {
        let v = vaults_from(vec![
            folder("f1", "Work", Some("v-work")),
            folder("f2", "Synapse", None),
            folder("f3", "attachments", None),
            folder("f4", "personal", Some("v-personal")),
        ]);
        let names: Vec<_> = v.iter().map(|v| v.name.as_str()).collect();
        assert_eq!(names, ["personal", "Work"]);
        assert_eq!(v[1].folder, RemoteId("f1".into()));
        assert_eq!(v[1].vault_id, "v-work");
    }

    #[test]
    fn duplicate_tag_keeps_the_lowest_folder_id() {
        let v = vaults_from(vec![folder("f9", "Copy of Notes", Some("v1")), folder("f2", "Notes", Some("v1"))]);
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].folder, RemoteId("f2".into()));
        assert_eq!(v[0].name, "Notes");
    }

    #[test]
    fn empty_tag_is_ignored() {
        assert!(vaults_from(vec![folder("f1", "x", Some(""))]).is_empty());
    }

    #[test]
    fn folder_json_parses() {
        let f: FolderMeta = serde_json::from_str(
            r#"{"id":"abc","name":"Notes","modifiedTime":"2026-12-01T10:00:00.000Z","appProperties":{"synapseVaultId":"v1"}}"#,
        )
        .unwrap();
        assert_eq!(vaults_from(vec![f])[0].vault_id, "v1");
    }

    #[test]
    fn sentinel_must_match_the_tag() {
        assert!(check_sentinel(br#"{"id":"v1","format":1}"#, "v1").is_ok());
        assert!(check_sentinel(br#"{"id":"v2","format":1}"#, "v1").unwrap_err().contains("belongs to vault v2"));
        assert!(check_sentinel(b"not json", "v1").is_err());
    }
}
