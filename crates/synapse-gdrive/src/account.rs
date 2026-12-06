//! The signed-in Google account: sign in, connect, sign out.
//!
//! - The **refresh token** goes only to the OS keyring, under `gdrive:<permissionId>`
//!   (rule 7).
//! - Non-secret account details (email, name, permission ID) go to `drive-account.json` in
//!   the app config directory, so `status` works without touching the keyring.
//! - The OAuth client JSON is read from `$SYNAPSE_GOOGLE_CLIENT_FILE`, or else from
//!   `<config>/google-oauth-client.json` (e.g. `~/.config/synapse/`). It is never in the repo.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use synapse_secrets::{SecretError, SecretStore};

use crate::api::{Api, TokenSource, http_client};
use crate::oauth::{self, AuthError, ClientConfig};
use crate::provider::DriveProvider;

#[derive(Debug, thiserror::Error)]
pub enum AccountError {
    #[error("not signed in to Google Drive")]
    NotSignedIn,
    #[error(transparent)]
    Auth(#[from] AuthError),
    #[error(transparent)]
    Secret(#[from] SecretError),
    #[error("Google Drive: {0}")]
    Remote(#[from] synapse_sync::RemoteError),
    #[error("{path}: {msg}")]
    Io { path: PathBuf, msg: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DriveUser {
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub email_address: String,
    pub permission_id: String,
}

impl DriveUser {
    fn secret_key(&self) -> String {
        format!("gdrive:{}", self.permission_id)
    }
}

/// `~/.config/synapse` on Linux (platform equivalent elsewhere).
pub fn config_dir() -> Option<PathBuf> {
    directories::ProjectDirs::from("", "", "synapse").map(|d| d.config_dir().to_path_buf())
}

pub fn default_client_file() -> Option<PathBuf> {
    std::env::var_os("SYNAPSE_GOOGLE_CLIENT_FILE")
        .map(PathBuf::from)
        .or_else(|| config_dir().map(|d| d.join("google-oauth-client.json")))
}

/// Where the signed-in account's public details live.
#[derive(Debug, Clone)]
pub struct AccountFile(pub PathBuf);

impl AccountFile {
    pub fn default_location() -> Option<Self> {
        config_dir().map(|d| Self(d.join("drive-account.json")))
    }

    pub fn load(&self) -> Result<Option<DriveUser>, AccountError> {
        match std::fs::read(&self.0) {
            Ok(b) => serde_json::from_slice(&b)
                .map(Some)
                .map_err(|e| AccountError::Io { path: self.0.clone(), msg: e.to_string() }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(AccountError::Io { path: self.0.clone(), msg: e.to_string() }),
        }
    }

    fn save(&self, user: &DriveUser) -> Result<(), AccountError> {
        let io = |e: std::io::Error| AccountError::Io { path: self.0.clone(), msg: e.to_string() };
        if let Some(dir) = self.0.parent() {
            std::fs::create_dir_all(dir).map_err(io)?;
        }
        let json = serde_json::to_vec_pretty(user).expect("serialisable");
        let tmp = self.0.with_extension("json.tmp");
        std::fs::write(&tmp, json).map_err(io)?;
        std::fs::rename(&tmp, &self.0).map_err(io)
    }

    fn remove(&self) -> Result<(), AccountError> {
        match std::fs::remove_file(&self.0) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(AccountError::Io { path: self.0.clone(), msg: e.to_string() }),
        }
    }
}

/// Browser sign-in. Stores the refresh token in `secrets` and the account in `file`.
pub fn sign_in(
    client: &ClientConfig,
    secrets: &dyn SecretStore,
    file: &AccountFile,
    open: &dyn Fn(&str),
    timeout: Duration,
) -> Result<DriveUser, AccountError> {
    let http = http_client();
    let tokens = oauth::login(&http, client, open, timeout)?;
    let refresh = tokens.refresh_token.clone().ok_or(AuthError::Protocol("no refresh token".into()))?;
    let provider = provider_from(client, refresh.clone());
    let user = provider.about()?;
    secrets.set(&user.secret_key(), &refresh)?;
    file.save(&user)?;
    Ok(user)
}

fn provider_from(client: &ClientConfig, refresh_token: String) -> DriveProvider {
    let http = http_client();
    DriveProvider::new(Api::new(http.clone(), TokenSource::new(http, client.clone(), refresh_token)))
}

/// A provider for the signed-in account.
pub fn connect(
    client: &ClientConfig,
    secrets: &dyn SecretStore,
    file: &AccountFile,
) -> Result<(DriveUser, DriveProvider), AccountError> {
    let user = file.load()?.ok_or(AccountError::NotSignedIn)?;
    let refresh = secrets.get(&user.secret_key())?.ok_or(AccountError::NotSignedIn)?;
    Ok((user.clone(), provider_from(client, refresh)))
}

/// Revoke the grant at Google (best effort) and forget the account locally.
pub fn sign_out(secrets: &dyn SecretStore, file: &AccountFile) -> Result<Option<DriveUser>, AccountError> {
    let Some(user) = file.load()? else { return Ok(None) };
    if let Some(refresh) = secrets.get(&user.secret_key())?
        && let Err(e) = oauth::revoke(&http_client(), &refresh)
    {
        tracing::warn!("could not revoke the Google grant: {e}");
    }
    secrets.delete(&user.secret_key())?;
    file.remove()?;
    Ok(Some(user))
}

/// Load the OAuth client configuration from `path` or the default location.
pub fn load_client(path: Option<&Path>) -> Result<ClientConfig, AccountError> {
    let path = path
        .map(Path::to_path_buf)
        .or_else(default_client_file)
        .ok_or(AuthError::Config("no OAuth client file; set SYNAPSE_GOOGLE_CLIENT_FILE".into()))?;
    Ok(ClientConfig::from_file(&path)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use synapse_secrets::MemoryStore;

    #[test]
    fn account_file_round_trip_and_connect_needs_keyring_entry() {
        let dir = tempfile::tempdir().unwrap();
        let file = AccountFile(dir.path().join("cfg/drive-account.json"));
        assert_eq!(file.load().unwrap(), None);
        let user =
            DriveUser { display_name: "A".into(), email_address: "a@example.com".into(), permission_id: "123".into() };
        file.save(&user).unwrap();
        assert_eq!(file.load().unwrap(), Some(user.clone()));

        let client = ClientConfig::from_json(br#"{"installed":{"client_id":"x","client_secret":"y"}}"#).unwrap();
        let secrets = MemoryStore::default();
        assert!(matches!(connect(&client, &secrets, &file), Err(AccountError::NotSignedIn)));
        secrets.set("gdrive:123", "rt").unwrap();
        assert!(connect(&client, &secrets, &file).is_ok());

        // the account file never holds the token
        assert!(!std::fs::read_to_string(&file.0).unwrap().contains("rt\""));
        file.remove().unwrap();
        assert_eq!(file.load().unwrap(), None);
    }
}
