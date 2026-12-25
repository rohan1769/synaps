//! Thin authenticated HTTP layer over the Drive v3 REST API.
//!
//! - Every request carries a bearer access token from [`TokenSource`]. On `401` the token is
//!   refreshed once and the request is repeated: a 401 means nothing was applied.
//! - Only **idempotent** requests (`GET`s and other repeat-safe calls) are retried, with exponential
//!   backoff, on network errors, `429`, `5xx` and Drive's rate-limit `403`s. Writes run once. If
//!   one fails half-way, the sync engine's journal and next reconcile work out what happened.
//! - Logs never contain tokens, query strings (they hold file names) or bodies.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use reqwest::blocking::{Client, RequestBuilder, Response};
use synapse_sync::RemoteError;

use crate::oauth::{self, AuthError, ClientConfig};

pub const DRIVE_BASE: &str = "https://www.googleapis.com/drive/v3";
pub const UPLOAD_BASE: &str = "https://www.googleapis.com/upload/drive/v3";

/// Shared HTTP client: rustls, sensible timeouts, a generic user agent.
pub fn http_client() -> Client {
    Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(60))
        .user_agent(concat!("synapse/", env!("CARGO_PKG_VERSION")))
        .build()
        .expect("TLS backend initialises")
}

/// Hands out a valid access token, refreshing it from the refresh token when needed.
pub struct TokenSource {
    http: Client,
    cfg: ClientConfig,
    refresh_token: String,
    cached: Mutex<Option<(String, Instant)>>,
}

impl std::fmt::Debug for TokenSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TokenSource").finish_non_exhaustive()
    }
}

impl TokenSource {
    pub fn new(http: Client, cfg: ClientConfig, refresh_token: String) -> Self {
        Self { http, cfg, refresh_token, cached: Mutex::new(None) }
    }

    /// Start from tokens just obtained in the browser, so the first request needs no refresh.
    pub fn from_tokens(http: Client, cfg: ClientConfig, tokens: oauth::Tokens) -> Self {
        let refresh_token = tokens.refresh_token.unwrap_or_default();
        Self { http, cfg, refresh_token, cached: Mutex::new(Some((tokens.access_token, tokens.expires_at))) }
    }

    pub fn access_token(&self) -> Result<String, AuthError> {
        let mut cached = self.cached.lock().expect("token lock");
        if let Some((tok, exp)) = cached.as_ref()
            && *exp > Instant::now() + Duration::from_secs(60)
        {
            return Ok(tok.clone());
        }
        let t = oauth::refresh(&self.http, &self.cfg, &self.refresh_token)?;
        *cached = Some((t.access_token.clone(), t.expires_at));
        Ok(t.access_token)
    }

    fn invalidate(&self) {
        *self.cached.lock().expect("token lock") = None;
    }
}

/// A failed request, before it is translated for the engine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    Http { status: u16, reason: String, message: String },
    Network(String),
    Auth(String),
}

impl Failure {
    pub fn status(&self) -> Option<u16> {
        match self {
            Failure::Http { status, .. } => Some(*status),
            _ => None,
        }
    }

    pub fn is_retryable(&self) -> bool {
        match self {
            Failure::Network(_) => true,
            Failure::Http { status, reason, .. } => {
                *status == 429
                    || *status >= 500
                    || (*status == 403 && matches!(reason.as_str(), "rateLimitExceeded" | "userRateLimitExceeded"))
            }
            Failure::Auth(_) => false,
        }
    }

    pub fn into_remote(self) -> RemoteError {
        match self {
            Failure::Http { status: 404, .. } => RemoteError::NotFound,
            Failure::Http { status: 401, message, .. } | Failure::Auth(message) => RemoteError::Auth(message),
            f if f.is_retryable() => RemoteError::Transient(f.describe()),
            f => RemoteError::Fatal(f.describe()),
        }
    }

    fn describe(&self) -> String {
        match self {
            Failure::Http { status, reason, message } => format!("Drive {status} {reason}: {message}"),
            Failure::Network(m) => format!("network: {m}"),
            Failure::Auth(m) => m.clone(),
        }
    }
}

impl From<Failure> for RemoteError {
    fn from(f: Failure) -> Self {
        f.into_remote()
    }
}

fn auth_failure(e: AuthError) -> Failure {
    match e {
        AuthError::Network(m) => Failure::Network(m),
        other => Failure::Auth(other.to_string()),
    }
}

/// Parse Google's error body `{"error":{"message":…,"errors":[{"reason":…}]}}`.
pub fn parse_error(status: u16, body: &[u8]) -> Failure {
    let v: serde_json::Value = serde_json::from_slice(body).unwrap_or_default();
    let err = &v["error"];
    let reason = err["errors"][0]["reason"].as_str().or_else(|| err["status"].as_str()).unwrap_or("").to_owned();
    let message = err["message"].as_str().unwrap_or("").to_owned();
    Failure::Http { status, reason, message }
}

/// How often and how long to retry idempotent requests.
#[derive(Debug, Clone, Copy)]
pub struct RetryPolicy {
    pub attempts: u32,
    pub base: Duration,
    pub cap: Duration,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self { attempts: 5, base: Duration::from_millis(500), cap: Duration::from_secs(16) }
    }
}

pub struct Api {
    http: Client,
    tokens: TokenSource,
    pub drive_base: String,
    pub upload_base: String,
    pub retry: RetryPolicy,
}

impl Api {
    pub fn new(http: Client, tokens: TokenSource) -> Self {
        Self {
            http,
            tokens,
            drive_base: DRIVE_BASE.to_owned(),
            upload_base: UPLOAD_BASE.to_owned(),
            retry: RetryPolicy::default(),
        }
    }

    pub fn http(&self) -> &Client {
        &self.http
    }

    /// Send a request built by `build` (called again for each attempt). `idempotent` enables retries.
    pub fn send(
        &self,
        what: &str,
        idempotent: bool,
        build: impl Fn(&Client) -> RequestBuilder,
    ) -> Result<Response, Failure> {
        let mut attempt = 0;
        let mut refreshed = false;
        loop {
            attempt += 1;
            let token = self.tokens.access_token().map_err(auth_failure)?;
            let result = build(&self.http).bearer_auth(&token).send();
            let failure = match result {
                Ok(resp) if resp.status().is_success() => return Ok(resp),
                Ok(resp) => {
                    let status = resp.status().as_u16();
                    let body = resp.bytes().unwrap_or_default();
                    parse_error(status, &body)
                }
                Err(e) => Failure::Network(e.without_url().to_string()),
            };
            tracing::debug!(what, attempt, status = ?failure.status(), "drive request failed");
            if failure.status() == Some(401) && !refreshed {
                refreshed = true;
                self.tokens.invalidate();
                attempt -= 1;
                continue;
            }
            if idempotent && failure.is_retryable() && attempt < self.retry.attempts {
                std::thread::sleep(self.backoff(attempt));
                continue;
            }
            return Err(failure);
        }
    }

    fn backoff(&self, attempt: u32) -> Duration {
        let exp = self.retry.base.saturating_mul(1 << (attempt - 1).min(16)).min(self.retry.cap);
        let mut b = [0u8; 2];
        let _ = getrandom::fill(&mut b);
        let jitter = self.retry.base.mul_f64(f64::from(u16::from_le_bytes(b)) / f64::from(u16::MAX));
        exp + jitter
    }

    /// Send and parse a JSON response.
    pub fn json<T: serde::de::DeserializeOwned>(
        &self,
        what: &str,
        idempotent: bool,
        build: impl Fn(&Client) -> RequestBuilder,
    ) -> Result<T, Failure> {
        let resp = self.send(what, idempotent, build)?;
        let bytes = resp.bytes().map_err(|e| Failure::Network(e.without_url().to_string()))?;
        serde_json::from_slice(&bytes).map_err(|e| Failure::Http {
            status: 200,
            reason: "badResponse".into(),
            message: e.to_string(),
        })
    }

    /// Send and return the raw body (downloads).
    pub fn bytes(
        &self,
        what: &str,
        idempotent: bool,
        build: impl Fn(&Client) -> RequestBuilder,
    ) -> Result<Vec<u8>, Failure> {
        let resp = self.send(what, idempotent, build)?;
        resp.bytes().map(|b| b.to_vec()).map_err(|e| Failure::Network(e.without_url().to_string()))
    }
}

/// Request timeout for a body of `len` bytes: 60 s plus 1 s per 100 KiB, so slow links can finish
/// large attachments.
pub fn transfer_timeout(len: usize) -> Duration {
    Duration::from_secs(60 + (len / (100 * 1024)) as u64)
}

/// Scripted local HTTP servers for this crate's tests.
#[cfg(test)]
pub(crate) mod testing {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// A tiny HTTP server answering with scripted (status, body) pairs; returns its URL and the
    /// number of requests seen.
    pub(crate) fn script(responses: Vec<(u16, &'static str)>) -> (String, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let count = Arc::new(AtomicUsize::new(0));
        let seen = count.clone();
        std::thread::spawn(move || {
            for (status, body) in responses {
                let Ok((mut s, _)) = listener.accept() else { return };
                let mut reader = BufReader::new(s.try_clone().unwrap());
                let mut len = 0usize;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                    if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        len = v.trim().parse().unwrap_or(0);
                    }
                }
                let mut body_in = vec![0; len];
                let _ = reader.read_exact(&mut body_in);
                seen.fetch_add(1, Ordering::SeqCst);
                let _ = write!(
                    s,
                    "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        (url, count)
    }

    pub(crate) fn api_with(token_url: &str) -> Api {
        let http = Client::builder().timeout(Duration::from_secs(5)).build().unwrap();
        let cfg = ClientConfig {
            client_id: "id".into(),
            client_secret: "s".into(),
            auth_uri: "http://unused".into(),
            token_uri: format!("{token_url}/token"),
        };
        let mut api = Api::new(http.clone(), TokenSource::new(http, cfg, "refresh".into()));
        api.retry = RetryPolicy { attempts: 3, base: Duration::from_millis(1), cap: Duration::from_millis(5) };
        api
    }

    pub(crate) const TOKEN: &str =
        r#"{"access_token":"at","expires_in":3600,"scope":"https://www.googleapis.com/auth/drive.file"}"#;

    /// A tiny Drive: answers each request with the first route its path starts with, else 404.
    /// Returns its base URL.
    pub(crate) fn routes(routes: Vec<(&'static str, u16, &'static str)>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for s in listener.incoming() {
                let Ok(mut s) = s else { return };
                let mut reader = BufReader::new(s.try_clone().unwrap());
                let mut request = String::new();
                let _ = reader.read_line(&mut request);
                let mut line = String::new();
                while reader.read_line(&mut line).unwrap_or(0) > 0 && line != "\r\n" {
                    line.clear();
                }
                let path = request.split_whitespace().nth(1).unwrap_or("");
                let (status, body) =
                    routes.iter().find(|(p, ..)| path.starts_with(p)).map_or((404, "{}"), |(_, st, b)| (*st, *b));
                let _ = write!(
                    s,
                    "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        url
    }
}

#[cfg(test)]
mod tests {
    use super::testing::{TOKEN, api_with, script};
    use super::*;
    use std::sync::atomic::Ordering;

    #[test]
    fn error_body_parsing_and_classification() {
        let f = parse_error(
            403,
            br#"{"error":{"code":403,"message":"Rate Limit","errors":[{"reason":"userRateLimitExceeded"}]}}"#,
        );
        assert!(f.is_retryable());
        assert!(matches!(f.into_remote(), RemoteError::Transient(_)));
        let f = parse_error(403, br#"{"error":{"errors":[{"reason":"insufficientFilePermissions"}],"message":"no"}}"#);
        assert!(!f.is_retryable());
        assert!(matches!(f.into_remote(), RemoteError::Fatal(_)));
        assert_eq!(parse_error(404, b"not json").into_remote(), RemoteError::NotFound);
        assert!(parse_error(503, b"").is_retryable());
        assert!(matches!(parse_error(401, b"").into_remote(), RemoteError::Auth(_)));
    }

    #[test]
    fn retries_idempotent_requests_on_5xx() {
        let (tok, _) = script(vec![(200, TOKEN)]);
        let (drive, n) = script(vec![(503, "{}"), (500, "{}"), (200, r#"{"ok":1}"#)]);
        let api = api_with(&tok);
        let v: serde_json::Value = api.json("get", true, |c| c.get(format!("{drive}/x"))).unwrap();
        assert_eq!(v["ok"], 1);
        assert_eq!(n.load(Ordering::SeqCst), 3);
    }

    #[test]
    fn writes_are_not_retried() {
        let (tok, _) = script(vec![(200, TOKEN)]);
        let (drive, n) = script(vec![(503, "{}"), (200, "{}")]);
        let api = api_with(&tok);
        let err = api.send("patch", false, |c| c.patch(format!("{drive}/x"))).unwrap_err();
        assert_eq!(err.status(), Some(503));
        assert_eq!(n.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_401_refreshes_the_token_once_then_repeats() {
        let (tok, tokens) = script(vec![(200, TOKEN), (200, TOKEN)]);
        let (drive, n) = script(vec![(401, "{}"), (200, "{}")]);
        let api = api_with(&tok);
        api.send("patch", false, |c| c.patch(format!("{drive}/x"))).unwrap();
        assert_eq!(n.load(Ordering::SeqCst), 2);
        assert_eq!(tokens.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn invalid_grant_becomes_auth_error() {
        let (tok, _) = script(vec![(400, r#"{"error":"invalid_grant"}"#)]);
        let api = api_with(&tok);
        let err = api.send("get", true, |c| c.get("http://127.0.0.1:9/x")).unwrap_err();
        assert!(matches!(err.into_remote(), RemoteError::Auth(m) if m.contains("expired or was revoked")));
    }
}
