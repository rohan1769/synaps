//! "Import from Google Drive…": copy files the user picked into a vault.
//!
//! With `drive.file` Synapse can't see files it didn't create until the user picks them in
//! Google's Picker ([`crate::pick_files`]). [`run`] then copies each picked file:
//!
//! - Markdown files become notes, byte for byte. Everything else becomes an attachment.
//! - Google Docs, Sheets, Slides and Drawings have no bytes of their own, so Drive exports them
//!   ([`plan`]). A Doc becomes Markdown; its images, which Google embeds as `data:` text, are
//!   saved as attachments ([`split_images`]).
//! - A file that already lives in **this vault's own Drive folder** is not copied. Once picked it
//!   is visible to sync, which brings it in at its own path; a copy would be a duplicate.
//!
//! The originals on Drive are only read. Where files land and what happens on a name clash is
//! up to the [`Sink`]. One failing file never stops the others.

use std::collections::{HashMap, HashSet};

use base64::Engine as _;
use synapse_sync::RemoteError;
use synapse_sync::model::RemoteId;

use crate::api::{Failure, transfer_timeout};
use crate::mapping::{DriveFile, FILE_FIELDS, FOLDER_MIME, to_entry};
use crate::provider::DriveProvider;

/// Same limit as attachments added from disk.
pub const MAX_FILE_BYTES: u64 = 100 * 1024 * 1024;
const NATIVE_PREFIX: &str = "application/vnd.google-apps.";

/// Where imported files are written.
pub trait Sink {
    /// Save a note. `name` ends in `.md` or `.markdown`.
    fn note(&mut self, name: &str, text: &str) -> Result<Saved, String>;
    /// Save any other file.
    fn attachment(&mut self, name: &str, bytes: &[u8]) -> Result<Saved, String>;
}

/// A file written by a [`Sink`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Saved {
    pub path: String,
    /// Text to put inside `![[…]]`.
    pub link: String,
    /// `false` if an identical file was already there and nothing was written.
    pub new: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Imported {
        path: String,
    },
    /// An identical file is already in the vault at `path`.
    AlreadyHere {
        path: String,
    },
    /// It is in this vault's Drive folder: sync's job, not a copy.
    InVault,
    Failed {
        reason: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    /// The file's name on Drive.
    pub name: String,
    pub outcome: Outcome,
}

/// How to fetch one file, and what it becomes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub name: String,
    pub note: bool,
    /// Export to this type (Google-native files) instead of downloading the bytes.
    pub export: Option<&'static str>,
}

/// Decide what `f` becomes, or why it can't be imported.
pub fn plan(f: &DriveFile) -> Result<Plan, String> {
    if f.trashed {
        return Err("it is in the Google Drive trash".into());
    }
    if f.mime_type == FOLDER_MIME {
        return Err("folders can't be imported; choose the files inside it".into());
    }
    if let Some(kind) = f.mime_type.strip_prefix(NATIVE_PREFIX) {
        let (ext, mime) = match kind {
            "document" => ("md", "text/markdown"),
            "spreadsheet" => ("xlsx", "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"),
            "presentation" => ("pdf", "application/pdf"),
            "drawing" => ("png", "image/png"),
            "shortcut" => return Err("it is a shortcut; choose the original file".into()),
            _ => return Err("this kind of Google file can't be exported".into()),
        };
        return Ok(Plan { name: with_extension(&f.name, ext), note: ext == "md", export: Some(mime) });
    }
    let size = f.size.as_deref().and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
    if size > MAX_FILE_BYTES {
        return Err("it is larger than 100 MB".into());
    }
    let name = match (extension(&f.name), extension_for(&f.mime_type)) {
        (Some(_), _) => f.name.clone(),
        (None, Some(ext)) => with_extension(&f.name, ext),
        (None, None) => return Err("its name has no file extension".into()),
    };
    let note = matches!(extension(&name).as_deref(), Some("md" | "markdown"));
    Ok(Plan { name, note, export: None })
}

fn extension(name: &str) -> Option<String> {
    name.rsplit_once('.').filter(|(s, e)| !s.is_empty() && !e.is_empty()).map(|(_, e)| e.to_ascii_lowercase())
}

/// Append `.ext` unless the name already ends in it.
fn with_extension(name: &str, ext: &str) -> String {
    if extension(name).as_deref() == Some(ext) { name.to_owned() } else { format!("{name}.{ext}") }
}

/// Extension for a file whose Drive name has none.
fn extension_for(mime: &str) -> Option<&'static str> {
    Some(match mime {
        "text/markdown" => "md",
        "text/plain" => "txt",
        "application/pdf" => "pdf",
        other => return image_extension(other),
    })
}

fn image_extension(mime: &str) -> Option<&'static str> {
    Some(match mime {
        "image/png" => "png",
        "image/jpeg" | "image/jpg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "image/bmp" => "bmp",
        "image/svg+xml" => "svg",
        _ => return None,
    })
}

/// An image Google embedded in a Doc's Markdown export.
#[derive(Debug, PartialEq, Eq)]
pub struct EmbeddedImage {
    /// The reference label, e.g. `image1`.
    pub label: String,
    pub ext: &'static str,
    pub bytes: Vec<u8>,
}

/// Google exports a Doc's images as `![][image1]` plus a definition line at the end,
/// `[image1]: <data:image/png;base64,…>`: megabytes of text inside the note. Take the definitions
/// out, returning the remaining text and the decoded images. Lines that don't decode stay.
pub fn split_images(markdown: &str) -> (String, Vec<EmbeddedImage>) {
    let mut images = Vec::new();
    let mut text = String::with_capacity(markdown.len().min(1 << 20));
    for line in markdown.split_inclusive('\n') {
        match image_definition(line.trim_end()) {
            Some(image) => images.push(image),
            None => text.push_str(line),
        }
    }
    if !images.is_empty() {
        text.truncate(text.trim_end().len());
        text.push('\n');
    }
    (text, images)
}

fn image_definition(line: &str) -> Option<EmbeddedImage> {
    let (label, target) = line.strip_prefix('[')?.split_once("]:")?;
    let target = target.trim().trim_start_matches('<').trim_end_matches('>');
    let (mime, data) = target.strip_prefix("data:")?.split_once(";base64,")?;
    let ext = image_extension(mime)?;
    let bytes = base64::engine::general_purpose::STANDARD.decode(data.trim()).ok()?;
    (!label.is_empty() && !bytes.is_empty()).then(|| EmbeddedImage { label: label.to_owned(), ext, bytes })
}

/// Rewrite `![alt][label]` to `![[link|alt]]` for every saved image.
fn embed_images(text: &str, links: &HashMap<String, String>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("![") {
        out.push_str(&rest[..start]);
        rest = &rest[start..];
        let found = rest[2..].split_once("][").and_then(|(alt, tail)| {
            let (label, after) = tail.split_once(']')?;
            // an earlier `]` means this "![" isn't the reference that `][` belongs to
            let link = links.get(label).filter(|_| !alt.contains([']', '[']))?;
            Some((alt, link, after))
        });
        match found {
            Some((alt, link, after)) => {
                let alt = alt.replace(['\n', '|'], " ");
                let alt = alt.trim();
                out.push_str(&if alt.is_empty() { format!("![[{link}]]") } else { format!("![[{link}|{alt}]]") });
                rest = after;
            }
            None => {
                out.push_str("![");
                rest = &rest[2..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Import the picked files `ids`. `vault_root` is this vault's own Drive folder, if it has ever
/// synced. `progress(done, total)` runs before each file; `cancelled` is checked there too.
/// Returns one item per file handled (fewer than `ids` only after a cancel).
pub fn run(
    provider: &DriveProvider,
    ids: &[RemoteId],
    vault_root: Option<&RemoteId>,
    sink: &mut dyn Sink,
    progress: &mut dyn FnMut(usize, usize),
    cancelled: &dyn Fn() -> bool,
) -> Vec<Item> {
    let mut seen = HashSet::new();
    let ids: Vec<&RemoteId> = ids.iter().filter(|id| seen.insert(*id)).collect();
    let mut importer = Importer { provider, vault_root, inside: HashMap::new() };
    let mut out = Vec::new();
    let mut stopped: Option<String> = None;
    for (n, id) in ids.iter().enumerate() {
        if cancelled() {
            break;
        }
        progress(n, ids.len());
        let mut name = "Unnamed file".to_owned();
        // once Drive is unreachable (after retries), don't make the user wait for every file
        let outcome = match &stopped {
            Some(reason) => Outcome::Failed { reason: reason.clone() },
            None => importer.one(id, &mut name, sink).unwrap_or_else(|e| match e {
                Problem::File(reason) => Outcome::Failed { reason },
                Problem::Connection(reason) => {
                    stopped = Some(reason.clone());
                    Outcome::Failed { reason }
                }
            }),
        };
        out.push(Item { name, outcome });
    }
    out
}

enum Problem {
    /// Only this file is affected.
    File(String),
    /// Every following request would fail too.
    Connection(String),
}

impl From<Failure> for Problem {
    fn from(f: Failure) -> Self {
        if let Failure::Http { reason, .. } = &f {
            match reason.as_str() {
                "exportSizeLimitExceeded" => {
                    return Problem::File("it is too large for Google to export (over 10 MB)".into());
                }
                "cannotDownloadFile" | "cannotExportFile" => {
                    return Problem::File("its owner doesn't allow downloading it".into());
                }
                _ => {}
            }
        }
        match f.into_remote() {
            RemoteError::NotFound => Problem::File("Google Drive didn't give Synapse access to it".into()),
            RemoteError::Auth(_) => Problem::Connection("Google Drive access expired; import again".into()),
            RemoteError::Transient(_) => Problem::Connection("couldn't reach Google Drive".into()),
            other => Problem::File(other.to_string()),
        }
    }
}

struct Importer<'a> {
    provider: &'a DriveProvider,
    vault_root: Option<&'a RemoteId>,
    /// Drive folder → is it the vault's folder or inside it?
    inside: HashMap<String, bool>,
}

impl Importer<'_> {
    fn one(&mut self, id: &RemoteId, name: &mut String, sink: &mut dyn Sink) -> Result<Outcome, Problem> {
        let file = self.metadata(&id.0)?;
        if !file.name.is_empty() {
            name.clone_from(&file.name);
        }
        let plan = plan(&file).map_err(Problem::File)?;
        // sync skips Google-native files, so those are always copied
        if to_entry(&file).is_some() && self.in_vault(&file)? {
            return Ok(Outcome::InVault);
        }
        let bytes = self.fetch(&id.0, plan.export)?;
        let saved = if plan.note {
            let text = String::from_utf8(bytes).map_err(|_| Problem::File("it isn't UTF-8 text".into()))?;
            let text = if plan.export.is_some() { save_images(&plan.name, &text, sink)? } else { text };
            sink.note(&plan.name, &text)
        } else {
            sink.attachment(&plan.name, &bytes)
        }
        .map_err(Problem::File)?;
        Ok(match saved {
            Saved { path, new: true, .. } => Outcome::Imported { path },
            Saved { path, new: false, .. } => Outcome::AlreadyHere { path },
        })
    }

    fn metadata(&self, id: &str) -> Result<DriveFile, Failure> {
        let api = self.provider.api();
        api.json("import.get", true, |c| {
            // picked files may live in a shared drive
            c.get(format!("{}/files/{id}", api.drive_base))
                .query(&[("fields", FILE_FIELDS), ("supportsAllDrives", "true")])
        })
    }

    fn fetch(&self, id: &str, export: Option<&str>) -> Result<Vec<u8>, Failure> {
        let api = self.provider.api();
        let timeout = transfer_timeout(MAX_FILE_BYTES as usize);
        api.bytes("import.download", true, |c| {
            let url = format!("{}/files/{id}", api.drive_base);
            match export {
                Some(mime) => c.get(format!("{url}/export")).query(&[("mimeType", mime)]),
                None => c.get(url).query(&[("alt", "media"), ("supportsAllDrives", "true")]),
            }
            .timeout(timeout)
        })
    }

    /// Is the file inside this vault's Drive folder? Walks up the parents. Folders Synapse can't
    /// see (404) are the user's own, so not part of the vault.
    fn in_vault(&mut self, file: &DriveFile) -> Result<bool, Failure> {
        let Some(root) = self.vault_root else { return Ok(false) };
        let mut walked = Vec::new();
        let mut parent = file.parents.first().cloned();
        let mut inside = false;
        while let Some(id) = parent.take() {
            if id == root.0 {
                inside = true;
            } else if let Some(known) = self.inside.get(&id) {
                inside = *known;
            } else if !walked.contains(&id) {
                parent = match self.metadata(&id) {
                    Ok(folder) => folder.parents.first().cloned(),
                    Err(f) if f.status() == Some(404) => None,
                    Err(f) => return Err(f),
                };
                walked.push(id);
            }
        }
        self.inside.extend(walked.into_iter().map(|id| (id, inside)));
        Ok(inside)
    }
}

/// Save a Doc's embedded images as attachments and point the note at them.
fn save_images(note: &str, markdown: &str, sink: &mut dyn Sink) -> Result<String, Problem> {
    let (text, images) = split_images(markdown);
    let stem = note.strip_suffix(".md").unwrap_or(note);
    let mut links = HashMap::new();
    for image in images {
        let saved = sink
            .attachment(&format!("{stem} {}.{}", image.label, image.ext), &image.bytes)
            .map_err(|e| Problem::File(format!("couldn't save its images: {e}")))?;
        links.insert(image.label, saved.link);
    }
    Ok(embed_images(&text, &links))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::testing::{TOKEN, api_with, routes, script};

    fn file(name: &str, mime: &str) -> DriveFile {
        DriveFile { id: "f".into(), name: name.into(), mime_type: mime.into(), ..Default::default() }
    }

    #[test]
    fn plans_notes_attachments_and_exports() {
        let p = |name: &str, mime: &str| plan(&file(name, mime)).map(|p| (p.name, p.note, p.export.is_some()));
        assert_eq!(p("Plan.md", "text/markdown"), Ok(("Plan.md".into(), true, false)));
        assert_eq!(p("Old.markdown", "text/plain"), Ok(("Old.markdown".into(), true, false)));
        assert_eq!(p("scan.PDF", "application/pdf"), Ok(("scan.PDF".into(), false, false)));
        assert_eq!(p("holiday", "image/jpeg"), Ok(("holiday.jpg".into(), false, false)));
        let native = |k: &str| format!("{NATIVE_PREFIX}{k}");
        assert_eq!(p("Meeting", &native("document")), Ok(("Meeting.md".into(), true, true)));
        assert_eq!(p("notes.md", &native("document")), Ok(("notes.md".into(), true, true)));
        assert_eq!(p("Q3 v1.2", &native("document")), Ok(("Q3 v1.2.md".into(), true, true)));
        assert_eq!(p("Budget", &native("spreadsheet")), Ok(("Budget.xlsx".into(), false, true)));
        assert_eq!(p("Deck", &native("presentation")), Ok(("Deck.pdf".into(), false, true)));
        for bad in [native("form"), native("shortcut"), native("folder"), "application/x-thing".into()] {
            assert!(p("x", &bad).is_err(), "{bad}");
        }
        let big = DriveFile { size: Some((MAX_FILE_BYTES + 1).to_string()), ..file("a.zip", "application/zip") };
        assert!(plan(&big).unwrap_err().contains("100 MB"));
        assert!(plan(&DriveFile { trashed: true, ..file("a.md", "text/markdown") }).is_err());
    }

    #[test]
    fn doc_images_leave_the_text_and_become_embeds() {
        let md = "# Trip\n\n![][image1] and ![A map][image2]\n![x][other] [link][image1]\n\n[image1]: <data:image/png;base64,aGk=>\n\n[image2]: <data:image/jpeg;base64,eW8=>\n[other]: https://example.com/x.png\n";
        let (text, images) = split_images(md);
        assert!(!text.contains("base64"));
        assert_eq!(images.len(), 2);
        assert_eq!(
            (images[0].label.as_str(), images[0].ext, images[0].bytes.as_slice()),
            ("image1", "png", &b"hi"[..])
        );
        let links =
            HashMap::from([("image1".to_owned(), "a.png".to_owned()), ("image2".to_owned(), "b.jpg".to_owned())]);
        let out = embed_images(&text, &links);
        assert!(out.contains("![[a.png]] and ![[b.jpg|A map]]"), "{out}");
        // references that aren't ours are untouched
        assert!(out.contains("![x][other] [link][image1]"), "{out}");
        assert!(out.ends_with("[other]: https://example.com/x.png\n"), "{out}");
    }

    #[test]
    fn text_without_embedded_images_is_unchanged() {
        for md in ["", "a ![ b\n", "![a](b.png)\n\n\n", "[x]: <data:image/png;base64,***>\n", "![é][", "![a][b"] {
            let (text, images) = split_images(md);
            assert_eq!((text.as_str(), images.len()), (md, 0));
            assert_eq!(embed_images(&text, &HashMap::new()), md);
        }
    }

    #[derive(Default)]
    struct MemSink(Vec<(String, Vec<u8>)>);
    impl MemSink {
        fn save(&mut self, folder: &str, name: &str, bytes: &[u8]) -> Result<Saved, String> {
            let path = format!("{folder}/{name}");
            let new = !self.0.iter().any(|(p, b)| *p == path && b == bytes);
            if new {
                self.0.push((path.clone(), bytes.to_vec()));
            }
            Ok(Saved { path, link: name.into(), new })
        }
    }
    impl Sink for MemSink {
        fn note(&mut self, name: &str, text: &str) -> Result<Saved, String> {
            self.save("Inbox", name, text.as_bytes())
        }
        fn attachment(&mut self, name: &str, bytes: &[u8]) -> Result<Saved, String> {
            self.save("Att", name, bytes)
        }
    }

    fn import(
        routes_: Vec<(&'static str, u16, &'static str)>,
        ids: &[&str],
        root: Option<&str>,
    ) -> (Vec<Item>, MemSink) {
        let (tok, _) = script(vec![(200, TOKEN)]);
        let mut api = api_with(&tok);
        api.drive_base = routes(routes_);
        let ids: Vec<RemoteId> = ids.iter().map(|i| RemoteId((*i).into())).collect();
        let root = root.map(|r| RemoteId(r.into()));
        let mut sink = MemSink::default();
        let items = run(&DriveProvider::new(api), &ids, root.as_ref(), &mut sink, &mut |_, _| {}, &|| false);
        (items, sink)
    }

    #[test]
    fn imports_files_and_docs_and_reports_each_failure() {
        let (items, sink) = import(
            vec![
                ("/files/n1?alt=media", 200, "# Plan\n"),
                ("/files/n1?", 200, r#"{"id":"n1","name":"Plan.md","mimeType":"text/markdown","parents":["mine"]}"#),
                ("/files/d1/export?", 200, "Hi ![][image1]\n\n[image1]: <data:image/png;base64,aGk=>\n"),
                ("/files/d1?", 200, r#"{"id":"d1","name":"Trip","mimeType":"application/vnd.google-apps.document"}"#),
                ("/files/big/export?", 403, r#"{"error":{"errors":[{"reason":"exportSizeLimitExceeded"}]}}"#),
                ("/files/big?", 200, r#"{"id":"big","name":"Book","mimeType":"application/vnd.google-apps.document"}"#),
            ],
            &["n1", "gone", "d1", "big", "n1"],
            None,
        );
        assert_eq!(items.len(), 4, "the repeated ID is imported once");
        assert_eq!(items[0].outcome, Outcome::Imported { path: "Inbox/Plan.md".into() });
        assert!(matches!(&items[1].outcome, Outcome::Failed { reason } if reason.contains("access")));
        assert_eq!(items[2].outcome, Outcome::Imported { path: "Inbox/Trip.md".into() });
        assert!(matches!(&items[3].outcome, Outcome::Failed { reason } if reason.contains("10 MB")));
        assert_eq!(
            sink.0,
            [
                ("Inbox/Plan.md".into(), b"# Plan\n".to_vec()),
                ("Att/Trip image1.png".into(), b"hi".to_vec()),
                ("Inbox/Trip.md".into(), b"Hi ![[Trip image1.png]]\n".to_vec()),
            ]
        );
    }

    #[test]
    fn files_in_the_vaults_own_drive_folder_are_left_to_sync() {
        let (items, sink) = import(
            vec![
                ("/files/deep?", 200, r#"{"id":"deep","name":"b.md","mimeType":"text/markdown","parents":["sub"]}"#),
                (
                    "/files/sub?",
                    200,
                    r#"{"id":"sub","name":"sub","mimeType":"application/vnd.google-apps.folder","parents":["root"]}"#,
                ),
                ("/files/out?alt=media", 200, "out"),
                ("/files/out?", 200, r#"{"id":"out","name":"o.md","mimeType":"text/markdown","parents":["hidden"]}"#),
                // a Google Doc in the vault folder: sync skips it, so it is copied
                ("/files/doc/export?", 200, "doc"),
                (
                    "/files/doc?",
                    200,
                    r#"{"id":"doc","name":"Doc","mimeType":"application/vnd.google-apps.document","parents":["sub"]}"#,
                ),
            ],
            &["deep", "out", "doc"],
            Some("root"),
        );
        let outcomes: Vec<_> = items.into_iter().map(|i| i.outcome).collect();
        assert_eq!(
            outcomes,
            [
                Outcome::InVault,
                Outcome::Imported { path: "Inbox/o.md".into() },
                Outcome::Imported { path: "Inbox/Doc.md".into() },
            ]
        );
        assert_eq!(sink.0.len(), 2);
    }

    #[test]
    fn an_unreachable_drive_fails_the_rest_without_retrying_each() {
        let (items, _) = import(vec![("/files/", 503, "{}")], &["a", "b", "c"], None);
        assert_eq!(items.len(), 3);
        assert!(items.iter().all(|i| matches!(&i.outcome, Outcome::Failed { reason } if reason.contains("reach"))));
    }

    #[test]
    fn cancelling_stops_before_the_next_file() {
        let (tok, _) = script(vec![(200, TOKEN)]);
        let ids = [RemoteId("a".into())];
        let provider = DriveProvider::new(api_with(&tok));
        let items = run(&provider, &ids, None, &mut MemSink::default(), &mut |_, _| {}, &|| true);
        assert!(items.is_empty());
    }
}
