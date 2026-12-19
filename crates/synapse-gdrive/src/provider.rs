//! [`DriveProvider`]: the sync engine's [`RemoteProvider`] on Google Drive v3 (`drive.file`).
//!
//! Layout on Drive: `My Drive/Synapse/<vault name>/…`. The vault folder carries
//! `appProperties.synapseVaultId`, so it's found again even if the user renames or moves it.
//!
//! **Emulated compare-and-swap** (Drive has none; G6 spike): every conditional write first
//! `stat`s the file and refuses if the head revision changed or the file is trashed. Content
//! uploads are then audited against the revision list (see [`crate::audit`]). Two more guards
//! close the races a pre-check can't:
//! - an upload that lands in a file someone trashed meanwhile **untrashes** it (edit beats delete);
//! - a trash that lands on a file someone edited meanwhile is **undone** and reported as a
//!   failed precondition.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Mutex;

use reqwest::blocking::Client;
use serde::Deserialize;
use serde_json::json;
use synapse_sync::model::{ChangePage, Cursor, RemoteEntry, RemoteId, Rev};
use synapse_sync::remote::NewFile;
use synapse_sync::{Capabilities, RemoteError, RemoteProvider, WriteOutcome};

use crate::api::{Api, Failure, transfer_timeout};
use crate::audit;
use crate::mapping::{
    DriveChange, DriveFile, DriveRevision, FILE_FIELDS, FOLDER_MIME, mime_for, q_escape, to_change, to_entry,
};

/// Name of the top-level folder holding all vaults.
pub const HOME_FOLDER: &str = "Synapse";
/// Uploads up to this size go in one request; larger ones use a resumable session.
const SIMPLE_UPLOAD_LIMIT: usize = 5 * 1024 * 1024;

pub struct DriveProvider {
    api: Api,
    ids: Mutex<Vec<String>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FileList<T> {
    #[serde(default = "Vec::new")]
    files: Vec<T>,
    next_page_token: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChangeList {
    #[serde(default)]
    changes: Vec<DriveChange>,
    next_page_token: Option<String>,
    new_start_page_token: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RevisionList {
    #[serde(default)]
    revisions: Vec<DriveRevision>,
    next_page_token: Option<String>,
}

fn entry_of(f: &DriveFile) -> Result<RemoteEntry, RemoteError> {
    to_entry(f).ok_or_else(|| RemoteError::Fatal(format!("{} is not a regular file or folder", f.id)))
}

impl DriveProvider {
    pub fn new(api: Api) -> Self {
        Self { api, ids: Mutex::new(Vec::new()) }
    }

    pub fn api(&self) -> &Api {
        &self.api
    }

    fn files_url(&self) -> String {
        format!("{}/files", self.api.drive_base)
    }

    fn file_url(&self, id: &RemoteId) -> String {
        format!("{}/files/{}", self.api.drive_base, id.0)
    }

    /// All files matching `q`, following pagination.
    fn list(&self, q: Option<&str>) -> Result<Vec<DriveFile>, Failure> {
        self.list_fields(q, FILE_FIELDS)
    }

    /// All files matching `q` with the given per-file `fields`, following pagination.
    pub(crate) fn list_fields<T: serde::de::DeserializeOwned>(
        &self,
        q: Option<&str>,
        file_fields: &str,
    ) -> Result<Vec<T>, Failure> {
        let mut out = Vec::new();
        let mut page: Option<String> = None;
        loop {
            let fields = format!("nextPageToken,files({file_fields})");
            let resp: FileList<T> = self.api.json("files.list", true, |c| {
                let mut r = c.get(self.files_url()).query(&[
                    ("spaces", "drive"),
                    ("pageSize", "1000"),
                    ("fields", fields.as_str()),
                ]);
                if let Some(q) = q {
                    r = r.query(&[("q", q)]);
                }
                if let Some(p) = &page {
                    r = r.query(&[("pageToken", p.as_str())]);
                }
                r
            })?;
            out.extend(resp.files);
            match resp.next_page_token {
                Some(p) => page = Some(p),
                None => return Ok(out),
            }
        }
    }

    fn get_file(&self, id: &RemoteId) -> Result<Option<DriveFile>, RemoteError> {
        match self
            .api
            .json::<DriveFile>("files.get", true, |c| c.get(self.file_url(id)).query(&[("fields", FILE_FIELDS)]))
        {
            Ok(f) => Ok(Some(f)),
            Err(f) if f.status() == Some(404) => Ok(None),
            Err(f) => Err(f.into()),
        }
    }

    fn patch_meta(&self, id: &RemoteId, body: serde_json::Value, query: &[(&str, &str)]) -> Result<DriveFile, Failure> {
        self.api.json("files.update", false, |c| {
            c.patch(self.file_url(id)).query(&[("fields", FILE_FIELDS)]).query(query).json(&body)
        })
    }

    /// The emulated-CAS pre-check: `Some(current)` if the write must not proceed.
    fn precheck(&self, id: &RemoteId, expected: &Rev) -> Result<(DriveFile, Option<RemoteEntry>), RemoteError> {
        let f = self.get_file(id)?.ok_or(RemoteError::NotFound)?;
        let e = entry_of(&f)?;
        let stale = e.trashed || e.rev != *expected;
        Ok((f, stale.then_some(e)))
    }

    fn revisions(&self, id: &RemoteId) -> Result<Vec<DriveRevision>, Failure> {
        let mut out = Vec::new();
        let mut page: Option<String> = None;
        let url = format!("{}/revisions", self.file_url(id));
        loop {
            let resp: RevisionList = self.api.json("revisions.list", true, |c| {
                let mut r =
                    c.get(&url).query(&[("pageSize", "1000"), ("fields", "nextPageToken,revisions(id,keepForever)")]);
                if let Some(p) = &page {
                    r = r.query(&[("pageToken", p.as_str())]);
                }
                r
            })?;
            out.extend(resp.revisions);
            match resp.next_page_token {
                Some(p) => page = Some(p),
                None => return Ok(out),
            }
        }
    }

    /// Create with metadata and content: one multipart request, or a resumable session for
    /// large files.
    fn upload_new(&self, meta: &serde_json::Value, mime: &str, bytes: &[u8]) -> Result<DriveFile, Failure> {
        let url = format!("{}/files", self.api.upload_base);
        if bytes.len() <= SIMPLE_UPLOAD_LIMIT {
            let boundary = format!("synapse{:016x}", random_u64());
            let mut body = Vec::with_capacity(bytes.len() + 512);
            body.extend_from_slice(
                format!("--{boundary}\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n{meta}\r\n--{boundary}\r\nContent-Type: {mime}\r\n\r\n")
                    .as_bytes(),
            );
            body.extend_from_slice(bytes);
            body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
            self.api.json("files.create", false, |c| {
                c.post(&url)
                    .query(&[("uploadType", "multipart"), ("fields", FILE_FIELDS)])
                    .header("Content-Type", format!("multipart/related; boundary={boundary}"))
                    .timeout(transfer_timeout(body.len()))
                    .body(body.clone())
            })
        } else {
            self.resumable(|c| c.post(&url), meta, mime, bytes)
        }
    }

    /// Resumable upload: start a session with the metadata, then send the bytes in one PUT.
    fn resumable(
        &self,
        start: impl Fn(&Client) -> reqwest::blocking::RequestBuilder,
        meta: &serde_json::Value,
        mime: &str,
        bytes: &[u8],
    ) -> Result<DriveFile, Failure> {
        let resp = self.api.send("upload.start", false, |c| {
            start(c)
                .query(&[("uploadType", "resumable"), ("fields", FILE_FIELDS)])
                .header("X-Upload-Content-Type", mime)
                .header("X-Upload-Content-Length", bytes.len())
                .json(meta)
        })?;
        let session =
            resp.headers().get("location").and_then(|v| v.to_str().ok()).map(str::to_owned).ok_or_else(|| {
                Failure::Http { status: 200, reason: "badResponse".into(), message: "no upload session".into() }
            })?;
        self.api.json("upload.put", false, |c| {
            c.put(&session).header("Content-Type", mime).timeout(transfer_timeout(bytes.len())).body(bytes.to_vec())
        })
    }

    /// Replace the content of an existing file.
    fn upload_content(&self, id: &RemoteId, name: &str, bytes: &[u8]) -> Result<DriveFile, Failure> {
        let url = format!("{}/files/{}", self.api.upload_base, id.0);
        let mime = mime_for(name);
        if bytes.len() <= SIMPLE_UPLOAD_LIMIT {
            self.api.json("files.update(media)", false, |c| {
                c.patch(&url)
                    .query(&[("uploadType", "media"), ("fields", FILE_FIELDS)])
                    .header("Content-Type", mime)
                    .timeout(transfer_timeout(bytes.len()))
                    .body(bytes.to_vec())
            })
        } else {
            self.resumable(|c| c.patch(&url), &json!({}), mime, bytes)
        }
    }

    /// A folder with `appProperties[key] == value` (not trashed), lowest ID first.
    fn find_folders(&self, key: &str, value: &str, parent: Option<&str>) -> Result<Vec<DriveFile>, Failure> {
        let mut q = format!(
            "mimeType = '{FOLDER_MIME}' and trashed = false and appProperties has {{ key='{}' and value='{}' }}",
            q_escape(key),
            q_escape(value)
        );
        if let Some(p) = parent {
            q.push_str(&format!(" and '{}' in parents", q_escape(p)));
        }
        let mut found = self.list(Some(&q))?;
        found.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(found)
    }

    /// Find the folder tagged `key=value`, or create it. Two devices creating at once both
    /// converge on the lowest ID; the loser trashes its own (still empty) folder.
    fn find_or_create_folder(&self, key: &str, value: &str, parent: &str, name: &str) -> Result<RemoteId, RemoteError> {
        let scope = (parent == "root").then_some("root");
        if let Some(f) = self.find_folders(key, value, scope)?.first() {
            return Ok(RemoteId(f.id.clone()));
        }
        let id = self.generate_id()?;
        let meta = json!({
            "id": id.0, "name": name, "mimeType": FOLDER_MIME, "parents": [parent],
            "appProperties": { key: value },
        });
        match self.api.json::<DriveFile>("files.create(folder)", false, |c| {
            c.post(self.files_url()).query(&[("fields", FILE_FIELDS)]).json(&meta)
        }) {
            Ok(_) => {}
            Err(f) if f.status() == Some(409) => {}
            Err(f) => return Err(f.into()),
        }
        let found = self.find_folders(key, value, scope)?;
        let winner = found.first().map(|f| RemoteId(f.id.clone())).unwrap_or_else(|| id.clone());
        if winner != id {
            tracing::info!("another device created the same folder at the same time; using theirs");
            let _ = self.patch_meta(&id, json!({ "trashed": true }), &[]);
        }
        Ok(winner)
    }

    /// The Drive account behind this connection (`about.get`).
    pub fn about(&self) -> Result<crate::account::DriveUser, RemoteError> {
        #[derive(Deserialize)]
        struct About {
            user: crate::account::DriveUser,
        }
        let about: About = self.api.json("about.get", true, |c| {
            c.get(format!("{}/about", self.api.drive_base))
                .query(&[("fields", "user(displayName,emailAddress,permissionId)")])
        })?;
        Ok(about.user)
    }
}

fn random_u64() -> u64 {
    let mut b = [0u8; 8];
    getrandom::fill(&mut b).expect("OS random number generator");
    u64::from_le_bytes(b)
}

impl RemoteProvider for DriveProvider {
    fn capabilities(&self) -> Capabilities {
        Capabilities { cas_writes: false }
    }

    fn ensure_root(&self, vault_id: &str, name: &str) -> Result<RemoteId, RemoteError> {
        // The vault folder is found by its tag wherever it lives.
        if let Some(f) = self.find_folders("synapseVaultId", vault_id, None)?.first() {
            return Ok(RemoteId(f.id.clone()));
        }
        let home = self.find_or_create_folder("synapseRole", "home", "root", HOME_FOLDER)?;
        self.find_or_create_folder("synapseVaultId", vault_id, &home.0, name)
    }

    fn generate_id(&self) -> Result<RemoteId, RemoteError> {
        let mut ids = self.ids.lock().expect("id cache lock");
        if ids.is_empty() {
            #[derive(Deserialize)]
            struct Ids {
                ids: Vec<String>,
            }
            let fresh: Ids = self.api.json("files.generateIds", true, |c| {
                c.get(format!("{}/generateIds", self.files_url())).query(&[
                    ("count", "100"),
                    ("space", "drive"),
                    ("type", "files"),
                ])
            })?;
            *ids = fresh.ids;
            ids.reverse();
        }
        ids.pop().map(RemoteId).ok_or_else(|| RemoteError::Transient("Drive returned no IDs".into()))
    }

    fn list_all(&self, root: &RemoteId) -> Result<(Vec<RemoteEntry>, Cursor), RemoteError> {
        // Cursor first: anything that changes while we list shows up again in the feed.
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Start {
            start_page_token: String,
        }
        let start: Start = self.api.json("changes.getStartPageToken", true, |c| {
            c.get(format!("{}/changes/startPageToken", self.api.drive_base))
        })?;
        // With `drive.file` the app sees only files it created, so one listing of everything is
        // small and far cheaper than walking folder by folder. Keep the root's subtree.
        let all: Vec<RemoteEntry> = self.list(None)?.iter().filter_map(to_entry).collect();
        let mut children: HashMap<&RemoteId, Vec<&RemoteEntry>> = HashMap::new();
        for e in &all {
            if let Some(p) = &e.parent {
                children.entry(p).or_default().push(e);
            }
        }
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        let mut queue = VecDeque::from([root]);
        while let Some(id) = queue.pop_front() {
            for e in children.get(id).into_iter().flatten() {
                if seen.insert(&e.id) {
                    out.push((*e).clone());
                    if e.is_dir {
                        queue.push_back(&e.id);
                    }
                }
            }
        }
        Ok((out, Cursor(start.start_page_token)))
    }

    fn changes_since(&self, cursor: &Cursor) -> Result<ChangePage, RemoteError> {
        let fields = format!("nextPageToken,newStartPageToken,changes(changeType,removed,fileId,file({FILE_FIELDS}))");
        let resp: ChangeList = match self.api.json("changes.list", true, |c| {
            c.get(format!("{}/changes", self.api.drive_base)).query(&[
                ("pageToken", cursor.0.as_str()),
                ("spaces", "drive"),
                ("includeRemoved", "true"),
                ("pageSize", "1000"),
                ("fields", fields.as_str()),
            ])
        }) {
            Ok(r) => r,
            // Drive answers an unknown or expired page token with 400/404/410.
            Err(f) if matches!(f.status(), Some(400 | 404 | 410)) => return Err(RemoteError::InvalidCursor),
            Err(f) => return Err(f.into()),
        };
        let changes = resp.changes.iter().filter_map(to_change).collect();
        match (resp.next_page_token, resp.new_start_page_token) {
            (Some(next), _) => Ok(ChangePage { changes, next: Cursor(next), more: true }),
            (None, Some(next)) => Ok(ChangePage { changes, next: Cursor(next), more: false }),
            (None, None) => Err(RemoteError::Fatal("change page without a next token".into())),
        }
    }

    fn stat(&self, id: &RemoteId) -> Result<Option<RemoteEntry>, RemoteError> {
        self.get_file(id)?.as_ref().map(entry_of).transpose()
    }

    fn download(&self, id: &RemoteId, rev: Option<&Rev>) -> Result<Vec<u8>, RemoteError> {
        let url = match rev {
            Some(r) => format!("{}/revisions/{}", self.file_url(id), r.0),
            None => self.file_url(id),
        };
        Ok(self
            .api
            .bytes("download", true, |c| c.get(&url).query(&[("alt", "media")]).timeout(transfer_timeout(64 << 20)))?)
    }

    fn create_file(&self, file: NewFile<'_>) -> Result<RemoteEntry, RemoteError> {
        let mime = mime_for(file.name);
        let meta = json!({
            "id": file.id.0, "name": file.name, "parents": [file.parent.0], "mimeType": mime,
            "appProperties": { "synapseNodeId": file.node.0 },
        });
        match self.upload_new(&meta, mime, file.bytes) {
            Ok(f) => entry_of(&f),
            // The ID exists: an earlier attempt already landed (timeout after apply). Idempotent.
            Err(f) if f.status() == Some(409) => {
                self.stat(file.id)?.ok_or_else(|| RemoteError::Transient("created file not visible yet".into()))
            }
            Err(f) => Err(f.into()),
        }
    }

    fn create_folder(&self, id: &RemoteId, parent: &RemoteId, name: &str) -> Result<RemoteEntry, RemoteError> {
        let meta = json!({ "id": id.0, "name": name, "mimeType": FOLDER_MIME, "parents": [parent.0] });
        match self.api.json::<DriveFile>("files.create(folder)", false, |c| {
            c.post(self.files_url()).query(&[("fields", FILE_FIELDS)]).json(&meta)
        }) {
            Ok(f) => entry_of(&f),
            Err(f) if f.status() == Some(409) => {
                self.stat(id)?.ok_or_else(|| RemoteError::Transient("created folder not visible yet".into()))
            }
            Err(f) => Err(f.into()),
        }
    }

    fn update_content(&self, id: &RemoteId, bytes: &[u8], expected: &Rev) -> Result<WriteOutcome, RemoteError> {
        let (current, stale) = self.precheck(id, expected)?;
        if let Some(e) = stale {
            return Ok(WriteOutcome::PreconditionFailed(e));
        }
        let mut written = self.upload_content(id, &current.name, bytes)?;
        if written.trashed {
            // Someone trashed it between our check and our upload: the edit wins (rule 5).
            tracing::info!("upload landed in a just-trashed file; restoring it");
            written = self.patch_meta(id, json!({ "trashed": false }), &[])?;
        }
        let ours = entry_of(&written)?;
        let lost = audit::lost_between(&self.revisions(id)?, expected, &ours.rev);
        Ok(if lost.is_empty() { WriteOutcome::Ok(ours) } else { WriteOutcome::Raced { ours, lost } })
    }

    fn move_rename(
        &self,
        id: &RemoteId,
        parent: &RemoteId,
        name: &str,
        expected: &Rev,
    ) -> Result<WriteOutcome, RemoteError> {
        let (current, stale) = self.precheck(id, expected)?;
        if let Some(e) = stale {
            return Ok(WriteOutcome::PreconditionFailed(e));
        }
        let old: Vec<&str> = current.parents.iter().map(String::as_str).filter(|p| *p != parent.0).collect();
        let remove = old.join(",");
        let mut query = Vec::new();
        if !current.parents.contains(&parent.0) {
            query.push(("addParents", parent.0.as_str()));
        }
        if !remove.is_empty() {
            query.push(("removeParents", remove.as_str()));
        }
        let f = self.patch_meta(id, json!({ "name": name }), &query)?;
        Ok(WriteOutcome::Ok(entry_of(&f)?))
    }

    fn trash(&self, id: &RemoteId, expected: &Rev) -> Result<WriteOutcome, RemoteError> {
        if let (_, Some(e)) = self.precheck(id, expected)? {
            return Ok(WriteOutcome::PreconditionFailed(e));
        }
        let f = self.patch_meta(id, json!({ "trashed": true }), &[])?;
        let e = entry_of(&f)?;
        if e.rev != *expected {
            // An edit landed between our check and the trash: undo, the edit wins (rule 5).
            tracing::info!("file was edited while being trashed; restoring it");
            let f = self.patch_meta(id, json!({ "trashed": false }), &[])?;
            return Ok(WriteOutcome::PreconditionFailed(entry_of(&f)?));
        }
        Ok(WriteOutcome::Ok(e))
    }

    fn revisions_after(&self, id: &RemoteId, after: &Rev) -> Result<Vec<Rev>, RemoteError> {
        Ok(audit::after(&self.revisions(id)?, after))
    }

    fn pin_revision(&self, id: &RemoteId, rev: &Rev) -> Result<(), RemoteError> {
        let url = format!("{}/revisions/{}", self.file_url(id), rev.0);
        match self.api.send("revisions.update", true, |c| {
            c.patch(&url).query(&[("fields", "id")]).json(&json!({ "keepForever": true }))
        }) {
            Ok(_) => Ok(()),
            Err(f @ (Failure::Auth(_) | Failure::Network(_))) => Err(f.into()),
            Err(f) if f.is_retryable() => Err(f.into()),
            // Best effort: e.g. Drive's 200-pinned-revisions limit. The conflict copy is already
            // written locally, so nothing is lost.
            Err(f) => {
                tracing::warn!(status = ?f.status(), "could not pin a revision on Drive");
                Ok(())
            }
        }
    }
}
