//! Capture, Inbox and Daily notes (workflows W1–W3 in docs/product/second-brain-workflows.md).
//!
//! Local time comes from the caller ([`LocalNow`]): the UI knows the user's timezone, and a
//! capture at 00:30 must land on the right day. Every write is atomic and compare-and-swap;
//! nothing here overwrites existing content.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use synapse_core::VaultPath;
use synapse_core::path::sanitize_file_stem;
use synapse_markdown::frontmatter;
use synapse_vault::{Expect, VaultError};

use crate::VaultSession;
use crate::ops::OpError;

pub const INBOX_FOLDER: &str = "Inbox";
pub const ARCHIVE_INBOX_FOLDER: &str = "Archive/Inbox";
pub const DAILY_FOLDER: &str = "Journal/Daily";
pub const DAILY_TEMPLATE: &str = ".synapse/templates/daily.md";

/// Built-in daily template, used unless the vault has `.synapse/templates/daily.md`.
pub const DEFAULT_DAILY_TEMPLATE: &str =
    "---\ntype: daily\ndate: \"{{date}}\"\n---\n# {{date}} · {{weekday}}\n\n## Focus\n\n## Log\n\n## Notes\n";

/// The user's local "now", supplied by the UI.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LocalNow {
    /// `YYYY-MM-DD`
    pub date: String,
    /// `HH:MM` (24h)
    pub time: String,
    /// RFC 3339 with offset, e.g. `2026-11-28T14:32:05+05:30`
    pub iso: String,
    /// e.g. `Saturday`
    pub weekday: String,
}

impl LocalNow {
    pub(crate) fn validate(&self) -> Result<(), OpError> {
        let d = self.date.as_bytes();
        let ok_date = d.len() == 10
            && d[4] == b'-'
            && d[7] == b'-'
            && self.date.replace('-', "").chars().all(|c| c.is_ascii_digit());
        let ok_time = self.time.len() == 5 && self.time.as_bytes()[2] == b':';
        if ok_date && ok_time { Ok(()) } else { Err(OpError::Invalid(format!("bad local time {:?}", self))) }
    }
    fn year(&self) -> &str {
        &self.date[..4]
    }
    fn hhmm(&self) -> String {
        self.time.replace(':', "")
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CaptureKind {
    Thought,
    Task,
    Url,
}

/// Classify raw capture text: `t …` / `[] …` → task, a bare URL → url, else thought.
pub fn classify(text: &str) -> (CaptureKind, String) {
    let t = text.trim();
    for prefix in ["t ", "[] ", "- [ ] "] {
        if let Some(rest) = t.strip_prefix(prefix) {
            return (CaptureKind::Task, rest.trim().to_owned());
        }
    }
    let one_word = !t.contains(char::is_whitespace);
    if one_word && (t.starts_with("http://") || t.starts_with("https://")) {
        return (CaptureKind::Url, t.to_owned());
    }
    (CaptureKind::Thought, t.to_owned())
}

/// Short, portable slug from the first words of a capture.
fn slug(text: &str) -> String {
    let words: Vec<&str> = text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty() && !matches!(*w, "http" | "https" | "www"))
        .take(6)
        .collect();
    let s = words.join(" ").to_lowercase();
    let s: String = s.chars().take(48).collect();
    if s.trim().is_empty() { "capture".into() } else { sanitize_file_stem(s.trim()) }
}

/// Render the Markdown file for a capture.
pub fn capture_markdown(text: &str, now: &LocalNow, source: Option<&str>) -> (CaptureKind, String) {
    let (kind, body) = classify(text);
    let kind_str = match kind {
        CaptureKind::Thought => "thought",
        CaptureKind::Task => "task",
        CaptureKind::Url => "url",
    };
    let mut fm = format!("---\ntype: inbox\ncaptured: \"{}\"\ncapture_kind: {kind_str}\n", now.iso);
    let src = source.map(str::to_owned).or_else(|| (kind == CaptureKind::Url).then(|| body.clone()));
    if let Some(s) = src {
        fm.push_str(&format!("source: {}\n", serde_json::to_string(&s).expect("string")));
    }
    fm.push_str("---\n");
    let content = match kind {
        CaptureKind::Task => format!("- [ ] {body}\n"),
        CaptureKind::Url => format!("<{body}>\n"),
        CaptureKind::Thought => format!("{body}\n"),
    };
    (kind, fm + &content)
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct InboxItem {
    pub path: String,
    pub captured: Option<String>,
    pub kind: Option<String>,
    pub source: Option<String>,
    /// Body text without frontmatter (trimmed, max ~400 chars).
    pub preview: String,
}

/// Body of a note without its frontmatter.
fn body_of(text: &str) -> &str {
    frontmatter::split(text).body
}

impl VaultSession {
    /// Write a new capture to `Inbox/YYYY-MM-DD HHmm slug.md` (unique name, never overwrites).
    pub fn capture(&mut self, text: &str, now: &LocalNow, source: Option<&str>) -> Result<VaultPath, OpError> {
        now.validate()?;
        if text.trim().is_empty() {
            return Err(OpError::Invalid("nothing to capture".into()));
        }
        let (_, md) = capture_markdown(text, now, source);
        let base = format!("{} {} {}", now.date, now.hhmm(), slug(&classify(text).1));
        for n in 0..1000 {
            let name = if n == 0 { format!("{base}.md") } else { format!("{base}-{n}.md") };
            let path =
                VaultPath::new(&format!("{INBOX_FOLDER}/{name}")).map_err(|e| OpError::Invalid(e.to_string()))?;
            match self.vault.write_text(&path, &md, Expect::Absent) {
                Ok(hash) => {
                    let _ = self.index.reindex_note(&path, &md, hash);
                    return Ok(path);
                }
                Err(VaultError::Conflict { .. }) => continue,
                Err(e) => return Err(e.into()),
            }
        }
        Err(OpError::Invalid("too many captures with the same name".into()))
    }

    /// Unprocessed inbox items: notes with `type: inbox` (or in `Inbox/`), excluding the archive. Oldest first.
    pub fn inbox(&self) -> Result<Vec<InboxItem>, OpError> {
        let mut out = vec![];
        for d in self.index.documents()? {
            let in_folder = d.path.starts_with(&format!("{INBOX_FOLDER}/"));
            let typed = d.note_type.as_deref() == Some("inbox");
            if d.kind != "markdown" || !(in_folder || typed) || d.path.starts_with("Archive/") {
                continue;
            }
            let Ok(p) = VaultPath::new(&d.path) else { continue };
            let Ok(file) = self.vault.read(&p) else { continue };
            let text = String::from_utf8_lossy(&file.bytes);
            let split = frontmatter::split(&text);
            let props = split.frontmatter.and_then(|f| f.values).unwrap_or_default();
            let get = |k: &str| props.get(k).and_then(Value::as_str).map(str::to_owned);
            let preview: String = split.body.trim().chars().take(400).collect();
            out.push(InboxItem {
                path: d.path,
                captured: get("captured"),
                kind: get("capture_kind"),
                source: get("source"),
                preview,
            });
        }
        out.sort_by(|a, b| a.captured.cmp(&b.captured).then(a.path.cmp(&b.path)));
        Ok(out)
    }

    /// Path of the daily note for `date` (`Journal/Daily/YYYY/YYYY-MM-DD.md`).
    pub fn daily_path(date: &str) -> Result<VaultPath, OpError> {
        let now = LocalNow { date: date.into(), time: "00:00".into(), iso: String::new(), weekday: String::new() };
        now.validate()?;
        VaultPath::new(&format!("{DAILY_FOLDER}/{}/{date}.md", now.year())).map_err(|e| OpError::Invalid(e.to_string()))
    }

    /// Return the daily note for `day`, creating it from the template if it doesn't exist.
    /// `day.time`/`iso` fill `{{time}}`; `day.weekday` fills `{{weekday}}`.
    pub fn ensure_daily(&mut self, day: &LocalNow) -> Result<(VaultPath, bool), OpError> {
        let path = Self::daily_path(&day.date)?;
        if self.vault.current_hash(&path)?.is_some() {
            return Ok((path, false));
        }
        let template = VaultPath::new(DAILY_TEMPLATE).expect("valid path");
        let tpl = match self.vault.read(&template) {
            Ok(f) => String::from_utf8_lossy(&f.bytes).into_owned(),
            Err(_) => DEFAULT_DAILY_TEMPLATE.to_owned(),
        };
        // same engine as note templates: {{date:FORMAT}} etc. work; prompts take their defaults
        let vars = synapse_markdown::template::TemplateVars {
            title: day.date.clone(),
            date: synapse_core::Date::parse(&day.date).ok_or_else(|| OpError::Invalid("bad date".into()))?,
            time: day.time.clone(),
            weekday: day.weekday.clone(),
        };
        let text = synapse_markdown::template::render(&tpl, &vars, &[]).map_err(|e| OpError::Invalid(e.to_string()))?;
        match self.vault.write_text(&path, &text, Expect::Absent) {
            Ok(hash) => {
                let _ = self.index.reindex_note(&path, &text, hash);
                Ok((path, true))
            }
            Err(VaultError::Conflict { .. }) => Ok((path, false)), // created meanwhile (e.g. by sync)
            Err(e) => Err(e.into()),
        }
    }

    /// Append text to the end of a note with compare-and-swap (retries once if it changed).
    pub fn append_to_note(&mut self, path: &VaultPath, addition: &str) -> Result<(), OpError> {
        for _ in 0..2 {
            let file = self.vault.read(path)?;
            let text = String::from_utf8_lossy(&file.bytes);
            let sep = if text.is_empty() || text.ends_with('\n') { "" } else { "\n" };
            let new = format!("{text}{sep}{addition}");
            match self.vault.write_text(path, &new, Expect::Hash(file.hash)) {
                Ok(hash) => {
                    let _ = self.index.reindex_note(path, &new, hash);
                    return Ok(());
                }
                Err(VaultError::Conflict { .. }) => continue,
                Err(e) => return Err(e.into()),
            }
        }
        Err(OpError::Invalid(format!("{path} keeps changing; try again")))
    }

    /// Move a processed inbox item to `Archive/Inbox/YYYY/` (links to it are updated).
    pub fn archive_inbox_item(&mut self, item: &VaultPath, now: &LocalNow) -> Result<VaultPath, OpError> {
        now.validate()?;
        let target = self.free_path(&format!("{ARCHIVE_INBOX_FOLDER}/{}", now.year()), item.file_name())?;
        let plan = self.plan_rename(item, &target)?;
        self.apply_rename(&plan)?;
        Ok(target)
    }

    /// Turn an inbox item into a task in today's daily note, then archive the item.
    pub fn inbox_to_task(&mut self, item: &VaultPath, now: &LocalNow) -> Result<VaultPath, OpError> {
        let text = self.vault.read(item)?.text().map_err(OpError::from)?.to_owned();
        let body = body_of(&text).trim();
        let first = body.lines().next().unwrap_or("").trim();
        let task_text = first.strip_prefix("- [ ]").map(str::trim).unwrap_or(first).trim_matches(['<', '>']);
        if task_text.is_empty() {
            return Err(OpError::Invalid("this inbox item is empty".into()));
        }
        let (daily, _) = self.ensure_daily(now)?;
        self.append_to_note(&daily, &format!("- [ ] {task_text} ➕ {}\n", now.date))?;
        self.archive_inbox_item(item, now)?;
        Ok(daily)
    }

    /// Append an inbox item's content to another note under a dated heading, then archive it.
    pub fn inbox_merge(&mut self, item: &VaultPath, target: &VaultPath, now: &LocalNow) -> Result<(), OpError> {
        if item == target {
            return Err(OpError::Invalid("cannot merge a note into itself".into()));
        }
        if !target.is_markdown() || self.vault.current_hash(target)?.is_none() {
            return Err(OpError::NotFound(target.to_string()));
        }
        let text = self.vault.read(item)?.text().map_err(OpError::from)?.to_owned();
        let body = body_of(&text).trim();
        self.append_to_note(target, &format!("\n## From inbox · {} {}\n\n{body}\n", now.date, now.time))?;
        self.archive_inbox_item(item, now)?;
        Ok(())
    }

    /// File an inbox item into a folder as a normal note (`type: note`); links are updated.
    pub fn inbox_move(&mut self, item: &VaultPath, folder: &str) -> Result<VaultPath, OpError> {
        let folder = folder.trim().trim_matches('/');
        let target = self.free_path(folder, item.file_name())?;
        let plan = self.plan_rename(item, &target)?;
        self.apply_rename(&plan)?;
        let file = self.vault.read(&target)?;
        let text = String::from_utf8_lossy(&file.bytes).into_owned();
        if let Ok(new) = frontmatter::set_key(&text, "type", &Value::String("note".into())) {
            let hash = self.vault.write_text(&target, &new, Expect::Hash(file.hash))?;
            let _ = self.index.reindex_note(&target, &new, hash);
        }
        Ok(target)
    }

    /// `folder/name`, or `folder/name-1.ext` … if taken.
    fn free_path(&self, folder: &str, name: &str) -> Result<VaultPath, OpError> {
        let (stem, ext) = name.rsplit_once('.').unwrap_or((name, ""));
        for n in 0..1000 {
            let candidate = match (n, ext.is_empty()) {
                (0, _) => name.to_owned(),
                (_, true) => format!("{stem}-{n}"),
                (_, false) => format!("{stem}-{n}.{ext}"),
            };
            let joined = if folder.is_empty() { candidate } else { format!("{folder}/{candidate}") };
            let p = VaultPath::new(&joined).map_err(|e| OpError::Invalid(e.to_string()))?;
            if self.vault.current_hash(&p)?.is_none() {
                return Ok(p);
            }
        }
        Err(OpError::Invalid("no free file name".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> LocalNow {
        LocalNow {
            date: "2026-11-28".into(),
            time: "14:32".into(),
            iso: "2026-11-28T14:32:05+05:30".into(),
            weekday: "Saturday".into(),
        }
    }

    fn session() -> (tempfile::TempDir, VaultSession) {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("Project.md"), "# Project\n").unwrap();
        let mut s = VaultSession::open(root.path(), true).unwrap();
        s.refresh().unwrap();
        (root, s)
    }

    fn read(s: &VaultSession, p: &str) -> String {
        s.vault.read(&VaultPath::new(p).unwrap()).unwrap().text().unwrap().to_owned()
    }

    #[test]
    fn classify_captures() {
        assert_eq!(classify("t buy milk"), (CaptureKind::Task, "buy milk".into()));
        assert_eq!(classify("https://qdrant.tech/docs"), (CaptureKind::Url, "https://qdrant.tech/docs".into()));
        assert_eq!(classify("read https://x.y later").0, CaptureKind::Thought);
        assert_eq!(classify("  an idea  ").1, "an idea");
    }

    #[test]
    fn capture_writes_unique_inbox_files_with_metadata() {
        let (_r, mut s) = session();
        let a = s.capture("Graph view should dim archived projects", &now(), None).unwrap();
        assert_eq!(a.as_str(), "Inbox/2026-11-28 1432 graph view should dim archived projects.md");
        let b = s.capture("Graph view should dim archived projects", &now(), None).unwrap();
        assert_eq!(b.as_str(), "Inbox/2026-11-28 1432 graph view should dim archived projects-1.md");
        let text = read(&s, a.as_str());
        assert!(
            text.starts_with("---\ntype: inbox\ncaptured: \"2026-11-28T14:32:05+05:30\"\ncapture_kind: thought\n---\n")
        );
        let url = s.capture("https://qdrant.tech/docs", &now(), None).unwrap();
        assert!(read(&s, url.as_str()).contains("source: \"https://qdrant.tech/docs\""));
        let items = s.inbox().unwrap();
        assert_eq!(items.len(), 3);
        assert!(s.capture("   ", &now(), None).is_err());
    }

    #[test]
    fn daily_note_from_default_and_custom_template() {
        let (_r, mut s) = session();
        let (p, created) = s.ensure_daily(&now()).unwrap();
        assert!(created);
        assert_eq!(p.as_str(), "Journal/Daily/2026/2026-11-28.md");
        assert!(read(&s, p.as_str()).contains("# 2026-11-28 · Saturday"));
        assert!(!s.ensure_daily(&now()).unwrap().1, "existing daily note is never recreated");
        std::fs::create_dir_all(s.vault.root().join(".synapse/templates")).unwrap();
        std::fs::write(s.vault.root().join(DAILY_TEMPLATE), "# {{weekday}} {{date}}\n").unwrap();
        let tomorrow = LocalNow { date: "2026-11-29".into(), weekday: "Sunday".into(), ..now() };
        let (p2, _) = s.ensure_daily(&tomorrow).unwrap();
        assert_eq!(read(&s, p2.as_str()), "# Sunday 2026-11-29\n");
    }

    #[test]
    fn inbox_processing_task_merge_move_archive() {
        let (_r, mut s) = session();
        let t = s.capture("t call the bank", &now(), None).unwrap();
        let daily = s.inbox_to_task(&t, &now()).unwrap();
        assert!(read(&s, daily.as_str()).ends_with("- [ ] call the bank ➕ 2026-11-28\n"));
        assert!(s.vault.current_hash(&t).unwrap().is_none());
        assert!(read(&s, "Archive/Inbox/2026/2026-11-28 1432 call the bank.md").contains("call the bank"));

        let m = s.capture("Insight about embeddings", &now(), None).unwrap();
        s.inbox_merge(&m, &VaultPath::new("Project.md").unwrap(), &now()).unwrap();
        assert_eq!(
            read(&s, "Project.md"),
            "# Project\n\n## From inbox · 2026-11-28 14:32\n\nInsight about embeddings\n"
        );

        let v = s.capture("A resource worth keeping", &now(), None).unwrap();
        let moved = s.inbox_move(&v, "Resources").unwrap();
        assert!(moved.as_str().starts_with("Resources/"));
        assert!(read(&s, moved.as_str()).contains("type: note"));

        assert!(s.inbox().unwrap().is_empty(), "all processed items left the inbox");
    }
}
