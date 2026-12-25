//! OAuth 2.0 for an installed (desktop) app: authorization code + **PKCE** + **loopback redirect**
//! (sync-architecture §4, research §1).
//!
//! **Concept.** The app opens Google's sign-in page in the system browser. After the user
//! approves, Google redirects the browser to `http://127.0.0.1:<random port>/?code=…`, where a
//! tiny one-shot server in the app receives the code. The app exchanges the code for tokens.
//! PKCE protects that exchange: the app first sends a hash of a random secret (the *challenge*) and
//! later proves it knows the secret (the *verifier*), so an intercepted code is useless to anyone
//! else. Desktop "client secrets" can't be kept secret (they ship in the app), which is why PKCE
//! matters.
//!
//! The result is a short-lived *access token* (about an hour, kept in memory) and a long-lived
//! *refresh token* (kept only in the OS keyring) that buys new access tokens.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::time::{Duration, Instant};

use base64::Engine as _;
use sha2::Digest;

pub const SCOPE: &str = "https://www.googleapis.com/auth/drive.file";
const REVOKE_URI: &str = "https://oauth2.googleapis.com/revoke";

#[derive(Debug, thiserror::Error)]
pub enum AuthError {
    #[error("sign-in was cancelled or denied: {0}")]
    Denied(String),
    #[error("timed out waiting for the browser sign-in")]
    Timeout,
    /// The app gave up waiting (the user pressed Cancel in Synapse).
    #[error("cancelled")]
    Cancelled,
    /// The refresh token expired or was revoked (in a Cloud project in *Testing* status this
    /// happens after 7 days). The user must sign in again.
    #[error("the Google sign-in expired or was revoked; sign in again")]
    InvalidGrant,
    #[error("Google did not grant Drive access (scope {0:?}); approve the Drive permission when signing in")]
    MissingScope(String),
    #[error("network error during sign-in: {0}")]
    Network(String),
    #[error("OAuth error: {0}")]
    Protocol(String),
    #[error("invalid OAuth client configuration: {0}")]
    Config(String),
}

/// The app's OAuth client (a Google Cloud "Desktop app" client). Not a user secret: it ships in
/// the binary. Still never logged.
#[derive(Clone)]
pub struct ClientConfig {
    pub client_id: String,
    pub client_secret: String,
    pub auth_uri: String,
    pub token_uri: String,
}

impl std::fmt::Debug for ClientConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClientConfig").field("client_id", &self.client_id).finish_non_exhaustive()
    }
}

impl ClientConfig {
    /// Parse the JSON downloaded from Google Cloud ("installed" app type).
    pub fn from_json(bytes: &[u8]) -> Result<Self, AuthError> {
        let v: serde_json::Value = serde_json::from_slice(bytes).map_err(|e| AuthError::Config(e.to_string()))?;
        let inst = v
            .get("installed")
            .ok_or_else(|| AuthError::Config("not a Desktop-app client (no \"installed\")".into()))?;
        let get = |k: &str, default: &str| {
            inst.get(k).and_then(|x| x.as_str()).map(str::to_owned).unwrap_or_else(|| default.to_owned())
        };
        let cfg = Self {
            client_id: get("client_id", ""),
            client_secret: get("client_secret", ""),
            auth_uri: get("auth_uri", "https://accounts.google.com/o/oauth2/auth"),
            token_uri: get("token_uri", "https://oauth2.googleapis.com/token"),
        };
        if cfg.client_id.is_empty() {
            return Err(AuthError::Config("client_id missing".into()));
        }
        Ok(cfg)
    }

    pub fn from_file(path: &Path) -> Result<Self, AuthError> {
        let bytes = std::fs::read(path).map_err(|e| AuthError::Config(format!("{}: {e}", path.display())))?;
        Self::from_json(&bytes)
    }
}

/// Tokens from an exchange or a refresh. `Debug` never shows them.
pub struct Tokens {
    pub access_token: String,
    pub expires_at: Instant,
    /// Present after a sign-in; usually absent after a refresh.
    pub refresh_token: Option<String>,
}

impl std::fmt::Debug for Tokens {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tokens").field("has_refresh_token", &self.refresh_token.is_some()).finish_non_exhaustive()
    }
}

fn random_urlsafe(bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    getrandom::fill(&mut buf).expect("OS random number generator");
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(buf)
}

/// PKCE verifier and its S256 challenge.
pub fn pkce_pair() -> (String, String) {
    let verifier = random_urlsafe(48); // 64 characters, within RFC 7636's 43..128
    (verifier.clone(), challenge(&verifier))
}

fn challenge(verifier: &str) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(sha2::Sha256::digest(verifier.as_bytes()))
}

pub fn authorization_url(cfg: &ClientConfig, redirect: &str, challenge: &str, state: &str) -> String {
    let mut url = url::Url::parse(&cfg.auth_uri)
        .unwrap_or_else(|_| url::Url::parse("https://accounts.google.com/o/oauth2/auth").expect("valid default URL"));
    url.query_pairs_mut()
        .append_pair("client_id", &cfg.client_id)
        .append_pair("redirect_uri", redirect)
        .append_pair("response_type", "code")
        .append_pair("scope", SCOPE)
        .append_pair("code_challenge", challenge)
        .append_pair("code_challenge_method", "S256")
        .append_pair("state", state)
        .append_pair("access_type", "offline") // ask for a refresh token
        .append_pair("prompt", "consent select_account");
    url.into()
}

/// [`authorization_url`] with Google's desktop **Picker**: after consent the browser shows the
/// user's Drive, and the redirect carries the IDs of the files they chose. Choosing a file is what
/// lets a `drive.file` app read it. Files only: a picked folder grants just the empty folder
/// (docs/implementation/spikes/drive-picker.md).
pub fn picker_url(
    cfg: &ClientConfig,
    redirect: &str,
    challenge: &str,
    state: &str,
    login_hint: Option<&str>,
) -> String {
    let base = authorization_url(cfg, redirect, challenge, state);
    let mut url = url::Url::parse(&base).expect("authorization_url returns a valid URL");
    // `prompt` must be exactly `consent` for the Picker
    let kept: Vec<(String, String)> = url.query_pairs().into_owned().filter(|(k, _)| k != "prompt").collect();
    let mut q = url.query_pairs_mut();
    q.clear()
        .extend_pairs(kept)
        .append_pair("prompt", "consent")
        .append_pair("trigger_onepick", "true")
        .append_pair("allow_multiple", "true");
    if let Some(hint) = login_hint {
        q.append_pair("login_hint", hint);
    }
    drop(q);
    url.into()
}

const DONE_PAGE: &str = "<!doctype html><meta charset=utf-8><title>Synapse</title>\
<body style=\"font-family:system-ui;margin:4rem auto;max-width:28rem;text-align:center\">\
<h2>Synapse is connected to Google Drive</h2><p>You can close this tab.</p>";
const PICKED_PAGE: &str = "<!doctype html><meta charset=utf-8><title>Synapse</title>\
<body style=\"font-family:system-ui;margin:4rem auto;max-width:28rem;text-align:center\">\
<h2>Back to Synapse</h2><p>Synapse is importing the files you chose. You can close this tab.</p>";
const FAILED_PAGE: &str = "<!doctype html><meta charset=utf-8><title>Synapse</title>\
<body style=\"font-family:system-ui;margin:4rem auto;max-width:28rem;text-align:center\">\
<h2>Sign-in did not complete</h2><p>Return to Synapse and try again.</p>";

/// Run the whole browser sign-in. `open` shows the URL to the user (system browser).
pub fn login(
    http: &reqwest::blocking::Client,
    cfg: &ClientConfig,
    open: &dyn Fn(&str),
    timeout: Duration,
) -> Result<Tokens, AuthError> {
    let make_url = |redirect: &str, challenge: &str, state: &str| authorization_url(cfg, redirect, challenge, state);
    let (back, verifier, redirect) = authorize(&make_url, open, timeout, &|| false)?;
    let tokens = exchange(http, cfg, &back.code, &verifier, &redirect)?;
    if tokens.refresh_token.is_none() {
        return Err(AuthError::Protocol("Google returned no refresh token".into()));
    }
    Ok(tokens)
}

/// Let the user choose files in Google's Picker (in the browser). Returns the chosen file IDs and
/// tokens that can read them, or `None` if they finished without choosing anything.
pub fn pick(
    http: &reqwest::blocking::Client,
    cfg: &ClientConfig,
    login_hint: Option<&str>,
    open: &dyn Fn(&str),
    timeout: Duration,
    cancelled: &dyn Fn() -> bool,
) -> Result<Option<(Vec<String>, Tokens)>, AuthError> {
    let make_url =
        |redirect: &str, challenge: &str, state: &str| picker_url(cfg, redirect, challenge, state, login_hint);
    let (back, verifier, redirect) = authorize(&make_url, open, timeout, cancelled)?;
    if back.picked.is_empty() {
        return Ok(None); // the unused code simply expires
    }
    let tokens = exchange(http, cfg, &back.code, &verifier, &redirect)?;
    Ok(Some((back.picked, tokens)))
}

/// What Google's redirect brought back.
#[derive(Debug, PartialEq, Eq)]
struct Redirect {
    code: String,
    /// Files chosen in the Picker (always empty for a plain sign-in).
    picked: Vec<String>,
}

/// Open the browser on `make_url(redirect, challenge, state)` and wait for the redirect. Returns
/// it with the PKCE verifier and the redirect URI, both needed for the exchange.
fn authorize(
    make_url: &dyn Fn(&str, &str, &str) -> String,
    open: &dyn Fn(&str),
    timeout: Duration,
    cancelled: &dyn Fn() -> bool,
) -> Result<(Redirect, String, String), AuthError> {
    let listener = TcpListener::bind(("127.0.0.1", 0)).map_err(|e| AuthError::Network(e.to_string()))?;
    let port = listener.local_addr().map_err(|e| AuthError::Network(e.to_string()))?.port();
    let redirect = format!("http://127.0.0.1:{port}");
    let (verifier, challenge) = pkce_pair();
    let state = random_urlsafe(16);
    open(&make_url(&redirect, &challenge, &state));
    let back = wait_for_code(&listener, &state, timeout, cancelled)?;
    Ok((back, verifier, redirect))
}

/// Serve the loopback redirect until a request carrying our `state` arrives.
fn wait_for_code(
    listener: &TcpListener,
    state: &str,
    timeout: Duration,
    cancelled: &dyn Fn() -> bool,
) -> Result<Redirect, AuthError> {
    listener.set_nonblocking(true).map_err(|e| AuthError::Network(e.to_string()))?;
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if cancelled() {
            return Err(AuthError::Cancelled);
        }
        match listener.accept() {
            Ok((stream, _)) => {
                if let Some(result) = handle_redirect(stream, state) {
                    return result;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(50)),
            Err(e) => return Err(AuthError::Network(e.to_string())),
        }
    }
    Err(AuthError::Timeout)
}

/// `None` for unrelated requests (favicon, stale tabs): keep waiting.
fn handle_redirect(mut stream: TcpStream, state: &str) -> Option<Result<Redirect, AuthError>> {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let mut buf = Vec::new();
    let mut chunk = [0u8; 2048];
    while !buf.windows(4).any(|w| w == b"\r\n\r\n") && buf.len() < 16 * 1024 {
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    }
    let request = String::from_utf8_lossy(&buf);
    let target = request.lines().next().and_then(|l| l.split_whitespace().nth(1)).unwrap_or("/");
    let query = target.split_once('?').map(|(_, q)| q).unwrap_or("");
    let params: std::collections::HashMap<String, String> =
        url::form_urlencoded::parse(query.as_bytes()).into_owned().collect();
    let respond = |stream: &mut TcpStream, status: &str, body: &str| {
        let _ = write!(
            stream,
            "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
    };
    if params.get("state").map(String::as_str) != Some(state) {
        respond(&mut stream, "404 Not Found", "");
        return None;
    }
    if let Some(err) = params.get("error") {
        respond(&mut stream, "200 OK", FAILED_PAGE);
        return Some(Err(AuthError::Denied(err.clone())));
    }
    match params.get("code") {
        Some(code) => {
            let picked: Vec<String> = params
                .get("picked_file_ids")
                .map(|ids| ids.split(',').map(str::trim).filter(|i| !i.is_empty()).map(str::to_owned).collect())
                .unwrap_or_default();
            respond(&mut stream, "200 OK", if picked.is_empty() { DONE_PAGE } else { PICKED_PAGE });
            Some(Ok(Redirect { code: code.clone(), picked }))
        }
        None => {
            respond(&mut stream, "200 OK", FAILED_PAGE);
            Some(Err(AuthError::Protocol("redirect without a code".into())))
        }
    }
}

fn token_request(
    http: &reqwest::blocking::Client,
    cfg: &ClientConfig,
    form: &[(&str, &str)],
) -> Result<Tokens, AuthError> {
    let resp = http.post(&cfg.token_uri).form(form).send().map_err(|e| AuthError::Network(e.to_string()))?;
    let status = resp.status();
    let v: serde_json::Value = resp.json().map_err(|e| AuthError::Protocol(e.to_string()))?;
    if !status.is_success() {
        let err = v.get("error").and_then(|e| e.as_str()).unwrap_or("unknown");
        return Err(if err == "invalid_grant" {
            AuthError::InvalidGrant
        } else {
            AuthError::Protocol(format!("{status}: {err}"))
        });
    }
    if let Some(scope) = v.get("scope").and_then(|s| s.as_str())
        && !scope.split(' ').any(|s| s == SCOPE)
    {
        return Err(AuthError::MissingScope(scope.to_owned()));
    }
    let access_token = v
        .get("access_token")
        .and_then(|t| t.as_str())
        .ok_or_else(|| AuthError::Protocol("no access_token in response".into()))?
        .to_owned();
    let expires_in = v.get("expires_in").and_then(|e| e.as_u64()).unwrap_or(3600);
    Ok(Tokens {
        access_token,
        expires_at: Instant::now() + Duration::from_secs(expires_in),
        refresh_token: v.get("refresh_token").and_then(|t| t.as_str()).map(str::to_owned),
    })
}

fn exchange(
    http: &reqwest::blocking::Client,
    cfg: &ClientConfig,
    code: &str,
    verifier: &str,
    redirect: &str,
) -> Result<Tokens, AuthError> {
    token_request(
        http,
        cfg,
        &[
            ("client_id", &cfg.client_id),
            ("client_secret", &cfg.client_secret),
            ("code", code),
            ("code_verifier", verifier),
            ("grant_type", "authorization_code"),
            ("redirect_uri", redirect),
        ],
    )
}

/// Trade a refresh token for a fresh access token.
pub fn refresh(http: &reqwest::blocking::Client, cfg: &ClientConfig, refresh_token: &str) -> Result<Tokens, AuthError> {
    token_request(
        http,
        cfg,
        &[
            ("client_id", &cfg.client_id),
            ("client_secret", &cfg.client_secret),
            ("refresh_token", refresh_token),
            ("grant_type", "refresh_token"),
        ],
    )
}

/// Revoke a token at Google (sign-out). Best effort.
pub fn revoke(http: &reqwest::blocking::Client, token: &str) -> Result<(), AuthError> {
    http.post(REVOKE_URI).form(&[("token", token)]).send().map_err(|e| AuthError::Network(e.to_string()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkce_challenge_matches_rfc7636_example() {
        // RFC 7636 appendix B
        assert_eq!(
            challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
        let (v, c) = pkce_pair();
        assert!((43..=128).contains(&v.len()));
        assert_eq!(c, challenge(&v));
    }

    #[test]
    fn client_config_parses_google_json_and_hides_secret_in_debug() {
        let json = br#"{"installed":{"client_id":"abc.apps.googleusercontent.com","client_secret":"s3cret","auth_uri":"https://accounts.google.com/o/oauth2/auth","token_uri":"https://oauth2.googleapis.com/token","redirect_uris":["http://localhost"]}}"#;
        let c = ClientConfig::from_json(json).unwrap();
        assert_eq!(c.client_id, "abc.apps.googleusercontent.com");
        assert!(!format!("{c:?}").contains("s3cret"));
        assert!(ClientConfig::from_json(br#"{"web":{}}"#).is_err());
    }

    #[test]
    fn authorization_url_requests_offline_drive_file_with_pkce() {
        let cfg = ClientConfig::from_json(br#"{"installed":{"client_id":"id1","client_secret":"x"}}"#).unwrap();
        let url = authorization_url(&cfg, "http://127.0.0.1:5000", "CH", "ST");
        let parsed = url::Url::parse(&url).unwrap();
        let q: std::collections::HashMap<_, _> = parsed.query_pairs().into_owned().collect();
        assert_eq!(q["scope"], SCOPE);
        assert_eq!(q["code_challenge_method"], "S256");
        assert_eq!(q["access_type"], "offline");
        assert_eq!(q["redirect_uri"], "http://127.0.0.1:5000");
        assert!(!url.contains("client_secret"));
    }

    #[test]
    fn loopback_ignores_strangers_and_returns_the_code() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let client = std::thread::spawn(move || {
            let get = |path: &str| {
                let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
                write!(s, "GET {path} HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
                let mut out = String::new();
                let _ = s.read_to_string(&mut out);
                out
            };
            let favicon = get("/favicon.ico");
            let done = get("/?state=good&code=4%2Fabc");
            (favicon, done)
        });
        let back = wait_for_code(&listener, "good", Duration::from_secs(5), &|| false).unwrap();
        assert_eq!(back, Redirect { code: "4/abc".into(), picked: vec![] });
        let (favicon, done) = client.join().unwrap();
        assert!(favicon.starts_with("HTTP/1.1 404"));
        assert!(done.contains("connected to Google Drive"));
    }

    #[test]
    fn loopback_reports_denial() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
            write!(s, "GET /?state=st&error=access_denied HTTP/1.1\r\n\r\n").unwrap();
            let _ = s.read_to_end(&mut Vec::new());
        });
        assert!(
            matches!(wait_for_code(&listener, "st", Duration::from_secs(5), &|| false), Err(AuthError::Denied(e)) if e == "access_denied")
        );
    }

    #[test]
    fn picker_url_adds_the_picker_to_the_same_drive_file_request() {
        let cfg = ClientConfig::from_json(br#"{"installed":{"client_id":"id1","client_secret":"x"}}"#).unwrap();
        let url = picker_url(&cfg, "http://127.0.0.1:5000", "CH", "ST", Some("me@example.com"));
        let pairs: Vec<(String, String)> = url::Url::parse(&url).unwrap().query_pairs().into_owned().collect();
        let all = |k: &str| pairs.iter().filter(|(n, _)| n == k).map(|(_, v)| v.as_str()).collect::<Vec<_>>();
        assert_eq!(all("prompt"), ["consent"]);
        assert_eq!(all("trigger_onepick"), ["true"]);
        assert_eq!(all("allow_multiple"), ["true"]);
        assert_eq!(all("scope"), [SCOPE], "the Picker allows drive.file only");
        assert_eq!(all("code_challenge"), ["CH"]);
        assert_eq!(all("state"), ["ST"]);
        assert_eq!(all("login_hint"), ["me@example.com"]);
        assert!(all("allow_folder_selection").is_empty(), "picked folders grant nothing useful");
    }

    #[test]
    fn redirect_returns_the_picked_files() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let page = std::thread::spawn(move || {
            let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
            write!(s, "GET /?state=st&code=c&picked_file_ids=a1%2Cb2, HTTP/1.1\r\n\r\n").unwrap();
            let mut out = String::new();
            let _ = s.read_to_string(&mut out);
            out
        });
        let back = wait_for_code(&listener, "st", Duration::from_secs(5), &|| false).unwrap();
        assert_eq!(back.picked, ["a1", "b2"]);
        assert!(page.join().unwrap().contains("importing the files you chose"));
    }

    #[test]
    fn waiting_can_be_cancelled() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let t0 = Instant::now();
        assert!(matches!(wait_for_code(&listener, "st", Duration::from_secs(30), &|| true), Err(AuthError::Cancelled)));
        assert!(t0.elapsed() < Duration::from_secs(5));
    }
}
