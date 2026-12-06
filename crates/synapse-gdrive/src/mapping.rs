//! Pure translation between Drive API JSON and the engine's model. No I/O, fully unit-tested.

use serde::Deserialize;
use synapse_sync::model::{RemoteChange, RemoteEntry, RemoteId, Rev};

pub const FOLDER_MIME: &str = "application/vnd.google-apps.folder";
/// Fields requested for every file. Keep in sync with [`DriveFile`].
pub const FILE_FIELDS: &str = "id,name,mimeType,parents,trashed,headRevisionId,sha256Checksum,md5Checksum,size";
/// Folders have no content revisions. A constant keeps their "revision" stable, so emulated-CAS
/// pre-checks on folders compare equal.
pub const FOLDER_REV: &str = "folder";

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DriveFile {
    pub id: String,
    pub name: String,
    pub mime_type: String,
    pub parents: Vec<String>,
    pub trashed: bool,
    pub head_revision_id: Option<String>,
    pub sha256_checksum: Option<String>,
    pub md5_checksum: Option<String>,
    /// Drive encodes int64 as a JSON string.
    pub size: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DriveChange {
    pub change_type: Option<String>,
    pub removed: bool,
    pub file_id: Option<String>,
    pub file: Option<DriveFile>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DriveRevision {
    pub id: String,
    pub keep_forever: bool,
}

/// `None` for items Synapse doesn't sync: Google Docs/Sheets/… (no downloadable bytes) and
/// shortcuts. They are skipped, never treated as deletions.
pub fn to_entry(f: &DriveFile) -> Option<RemoteEntry> {
    let is_dir = f.mime_type == FOLDER_MIME;
    if !is_dir && f.mime_type.starts_with("application/vnd.google-apps.") {
        return None;
    }
    if f.id.is_empty() {
        return None;
    }
    let hash = if is_dir {
        None
    } else {
        // Prefer SHA-256; tag the algorithm so values from different algorithms never compare equal.
        f.sha256_checksum
            .as_ref()
            .map(|h| format!("sha256:{h}"))
            .or_else(|| f.md5_checksum.as_ref().map(|h| format!("md5:{h}")))
    };
    Some(RemoteEntry {
        id: RemoteId(f.id.clone()),
        parent: f.parents.first().map(|p| RemoteId(p.clone())),
        name: f.name.clone(),
        is_dir,
        hash,
        rev: Rev(if is_dir { FOLDER_REV.to_owned() } else { f.head_revision_id.clone().unwrap_or_default() }),
        trashed: f.trashed,
        size: f.size.as_deref().and_then(|s| s.parse().ok()).unwrap_or(0),
    })
}

/// One change-feed entry. `None` = not ours to sync (drive-level changes, Google Docs).
pub fn to_change(c: &DriveChange) -> Option<RemoteChange> {
    if c.change_type.as_deref().is_some_and(|t| t != "file") {
        return None;
    }
    if c.removed {
        return c.file_id.as_ref().map(|id| RemoteChange::Removed(RemoteId(id.clone())));
    }
    c.file.as_ref().and_then(to_entry).map(RemoteChange::Upsert)
}

/// Escape a value for a Drive search query (`q=`): backslash and single quote.
pub fn q_escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\'', "\\'")
}

/// Content type sent with uploads. Drive never converts uploads unless asked, so this is only a
/// label for the Drive web UI.
pub fn mime_for(name: &str) -> &'static str {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "md" | "markdown" => "text/markdown",
        "txt" => "text/plain",
        "json" => "application/json",
        "jsonl" => "application/x-ndjson",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "pdf" => "application/pdf",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(json: &str) -> DriveFile {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn maps_a_markdown_file() {
        let e = to_entry(&file(
            r#"{"id":"f1","name":"Plan.md","mimeType":"text/markdown","parents":["p1"],"trashed":false,
               "headRevisionId":"r9","sha256Checksum":"abc","md5Checksum":"def","size":"42"}"#,
        ))
        .unwrap();
        assert_eq!(e.id, RemoteId("f1".into()));
        assert_eq!(e.parent, Some(RemoteId("p1".into())));
        assert_eq!(e.hash.as_deref(), Some("sha256:abc"));
        assert_eq!(e.rev, Rev("r9".into()));
        assert_eq!(e.size, 42);
        assert!(!e.is_dir && !e.trashed);
    }

    #[test]
    fn md5_fallback_is_tagged() {
        let e = to_entry(&file(r#"{"id":"f","name":"a.png","mimeType":"image/png","md5Checksum":"m"}"#)).unwrap();
        assert_eq!(e.hash.as_deref(), Some("md5:m"));
    }

    #[test]
    fn folders_have_a_stable_rev_and_no_hash() {
        let e =
            to_entry(&file(&format!(r#"{{"id":"d","name":"Projects","mimeType":"{FOLDER_MIME}","trashed":true}}"#)))
                .unwrap();
        assert!(e.is_dir && e.trashed);
        assert_eq!(e.hash, None);
        assert_eq!(e.rev, Rev(FOLDER_REV.into()));
    }

    #[test]
    fn google_docs_and_shortcuts_are_skipped() {
        assert!(
            to_entry(&file(r#"{"id":"g","name":"Doc","mimeType":"application/vnd.google-apps.document"}"#)).is_none()
        );
        assert!(
            to_entry(&file(r#"{"id":"s","name":"S","mimeType":"application/vnd.google-apps.shortcut"}"#)).is_none()
        );
    }

    #[test]
    fn changes_map_removed_and_skip_drive_level() {
        let removed: DriveChange =
            serde_json::from_str(r#"{"changeType":"file","removed":true,"fileId":"x"}"#).unwrap();
        assert_eq!(to_change(&removed), Some(RemoteChange::Removed(RemoteId("x".into()))));
        let drive: DriveChange = serde_json::from_str(r#"{"changeType":"drive","driveId":"d"}"#).unwrap();
        assert_eq!(to_change(&drive), None);
        let doc: DriveChange = serde_json::from_str(
            r#"{"changeType":"file","fileId":"g","file":{"id":"g","mimeType":"application/vnd.google-apps.document"}}"#,
        )
        .unwrap();
        assert_eq!(to_change(&doc), None, "a Google Doc is never reported as a deletion");
    }

    #[test]
    fn query_escaping_and_mime() {
        assert_eq!(q_escape(r"it's a\b"), r"it\'s a\\b");
        assert_eq!(mime_for("Notes/Plan.MD"), "text/markdown");
        assert_eq!(mime_for("noext"), "application/octet-stream");
    }
}
