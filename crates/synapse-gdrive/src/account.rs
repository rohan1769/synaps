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
use synapse_sync::model::RemoteId;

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

/// Files the user chose in Google's Picker, and a connection that can read them.
pub struct Picked {
    pub provider: DriveProvider,
    pub ids: Vec<RemoteId>,
}

/// Let the user choose Drive files in the browser. `None` if they chose nothing. They may use a
/// different Google account than the signed-in one: that only affects this import.
pub fn pick_files(
    client: &ClientConfig,
    secrets: &dyn SecretStore,
    file: &AccountFile,
    open: &dyn Fn(&str),
    timeout: Duration,
    cancelled: &dyn Fn() -> bool,
) -> Result<Option<Picked>, AccountError> {
    let http = http_client();
    let hint = file.load()?.map(|u| u.email_address).filter(|e| !e.is_empty());
    let Some((ids, tokens)) = oauth::pick(&http, client, hint.as_deref(), open, timeout, cancelled)? else {
        return Ok(None);
    };
    let refresh = tokens.refresh_token.clone();
    let provider = DriveProvider::new(Api::new(http.clone(), TokenSource::from_tokens(http, client.clone(), tokens)));
    if let Some(refresh) = refresh {
        // upkeep only: the import itself doesn't depend on it
        let kept = provider
            .about()
            .map_err(AccountError::from)
            .and_then(|user| keep_newest_token(secrets, file, &user, &refresh));
        if let Err(e) = kept {
            tracing::warn!("could not store the newer Google sign-in: {e}");
        }
    }
    Ok(Some(Picked { provider, ids: ids.into_iter().map(RemoteId).collect() }))
}

/// Google keeps at most 100 refresh tokens per account and app, and silently drops the **oldest**.
/// Every pick issues a new one, so the signed-in account's stored token is replaced with the
/// newest: otherwise enough imports would sign sync out. Tokens for other accounts aren't kept.
fn keep_newest_token(
    secrets: &dyn SecretStore,
    file: &AccountFile,
    picked_by: &DriveUser,
    refresh: &str,
) -> Result<(), AccountError> {
    if file.load()?.is_some_and(|u| u.permission_id == picked_by.permission_id) {
        secrets.set(&picked_by.secret_key(), refresh)?;
    }
    Ok(())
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

/// The OAuth client built into this binary, if the build set `SYNAPSE_GOOGLE_CLIENT_ID` (and
/// `SYNAPSE_GOOGLE_CLIENT_SECRET`) at compile time, as release builds do. Google treats a
/// desktop client's secret as public (PKCE protects the flow), so shipping it is expected; it is
/// kept out of the repository only to avoid secret scanners and forks reusing the project.
pub fn embedded_client() -> Option<ClientConfig> {
    let id = option_env!("SYNAPSE_GOOGLE_CLIENT_ID").filter(|s| !s.is_empty())?;
    Some(ClientConfig {
        client_id: id.to_owned(),
        client_secret: option_env!("SYNAPSE_GOOGLE_CLIENT_SECRET").unwrap_or("").to_owned(),
        auth_uri: "https://accounts.google.com/o/oauth2/auth".to_owned(),
        token_uri: "https://oauth2.googleapis.com/token".to_owned(),
    })
}

/// Load the OAuth client: an explicit `path`, else `SYNAPSE_GOOGLE_CLIENT_FILE` or the client
/// file in the config directory when it exists (development), else the client built into the
/// binary (release builds).
pub fn load_client(path: Option<&Path>) -> Result<ClientConfig, AccountError> {
    resolve_client(path, default_client_file(), embedded_client())
}

fn resolve_client(
    explicit: Option<&Path>,
    default_file: Option<PathBuf>,
    embedded: Option<ClientConfig>,
) -> Result<ClientConfig, AccountError> {
    if let Some(p) = explicit {
        return Ok(ClientConfig::from_file(p)?);
    }
    let from_env = std::env::var_os("SYNAPSE_GOOGLE_CLIENT_FILE").is_some();
    match (default_file, embedded) {
        (Some(f), _) if from_env || f.exists() => Ok(ClientConfig::from_file(&f)?),
        (_, Some(c)) => Ok(c),
        _ => Err(AuthError::Config(
            "this build has no Google OAuth client: put one at ~/.config/synapse/google-oauth-client.json \
             or set SYNAPSE_GOOGLE_CLIENT_FILE"
                .into(),
        )
        .into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use synapse_secrets::MemoryStore;

    #[test]
    fn client_resolution_prefers_a_file_then_the_built_in_client() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("client.json");
        let built_in = || {
            Some(ClientConfig {
                client_id: "built-in".into(),
                client_secret: String::new(),
                auth_uri: String::new(),
                token_uri: String::new(),
            })
        };
        // no file on disk: the built-in client
        assert_eq!(resolve_client(None, Some(file.clone()), built_in()).unwrap().client_id, "built-in");
        // neither: a clear error
        assert!(resolve_client(None, Some(file.clone()), None).is_err());
        // a file on disk wins (development)
        std::fs::write(&file, br#"{"installed":{"client_id":"from-file","client_secret":"s"}}"#).unwrap();
        assert_eq!(resolve_client(None, Some(file.clone()), built_in()).unwrap().client_id, "from-file");
        // an explicit path wins over everything
        let other = dir.path().join("other.json");
        std::fs::write(&other, br#"{"installed":{"client_id":"explicit","client_secret":"s"}}"#).unwrap();
        assert_eq!(resolve_client(Some(&other), Some(file), built_in()).unwrap().client_id, "explicit");
    }

    #[test]
    fn a_pick_refreshes_only_the_signed_in_accounts_token() {
        let dir = tempfile::tempdir().unwrap();
        let file = AccountFile(dir.path().join("drive-account.json"));
        let user = |id: &str| DriveUser {
            display_name: String::new(),
            email_address: String::new(),
            permission_id: id.into(),
        };
        let secrets = MemoryStore::default();
        // signed out: nothing is stored
        keep_newest_token(&secrets, &file, &user("1"), "new").unwrap();
        assert_eq!(secrets.get("gdrive:1").unwrap(), None);
        file.save(&user("1")).unwrap();
        secrets.set("gdrive:1", "old").unwrap();
        // another account's token is not kept
        keep_newest_token(&secrets, &file, &user("2"), "other").unwrap();
        assert_eq!(secrets.get("gdrive:1").unwrap().as_deref(), Some("old"));
        assert_eq!(secrets.get("gdrive:2").unwrap(), None);
        keep_newest_token(&secrets, &file, &user("1"), "new").unwrap();
        assert_eq!(secrets.get("gdrive:1").unwrap().as_deref(), Some("new"));
    }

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
