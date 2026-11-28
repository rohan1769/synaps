//! Note parser: turns Markdown text into the structured facts the index needs.
//!
//! comrak (a CommonMark + GFM parser) builds an **AST** (abstract syntax tree): a tree of
//! nodes such as Heading → Text, List → Item → Paragraph. Walking the tree instead of using
//! regexes over raw text means `[[links]]` inside code blocks or `#tags` inside URLs are
//! correctly ignored. Obsidian-specific syntax that comrak doesn't model (tags, block IDs,
//! task emoji metadata, Dataview inline fields) is extracted from text nodes or source lines
//! with the help of the AST's source positions.
//!
//! All line numbers are **1-based lines of the whole file** (frontmatter included), so they can
//! be used directly for citations and editor navigation.

use std::sync::LazyLock;

use comrak::nodes::{AstNode, NodeValue};
use comrak::{Arena, Options, parse_document};
use regex::Regex;
use serde::Serialize;
use serde_json::{Map, Value};

use crate::frontmatter;

/// Bump when parsing output changes, so derived index rows are re-generated (data-model §6).
pub const PARSER_VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ParsedNote {
    /// Parsed frontmatter mapping (empty if none or invalid).
    pub properties: Map<String, Value>,
    /// Frontmatter parse problem, surfaced to the user rather than failing the whole note.
    pub frontmatter_error: Option<String>,
    /// `type:` property, defaulting to `note`.
    pub note_type: String,
    /// `id:` property if present.
    pub id: Option<String>,
    pub aliases: Vec<String>,
    pub headings: Vec<Heading>,
    pub links: Vec<Link>,
    pub tags: Vec<Tag>,
    pub tasks: Vec<Task>,
    pub block_ids: Vec<BlockId>,
    pub inline_fields: Vec<InlineField>,
    /// 1-based line where the body (after frontmatter) starts.
    pub body_start_line: usize,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Heading {
    pub level: u8,
    pub text: String,
    pub line: usize,
    /// Texts of enclosing headings, outermost first, ending with this heading.
    pub path: Vec<String>,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LinkKind {
    /// `[[Note]]`
    Wiki,
    /// `![[Note]]` / `![[image.png]]`
    WikiEmbed,
    /// `[text](Note.md)`
    Markdown,
    /// `![alt](image.png)`
    MarkdownEmbed,
    /// Link to a frontmatter property value, e.g. `project: "[[Synapse]]"`
    Property,
    /// `http(s)://`, `mailto:` and other external URLs
    External,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Link {
    pub kind: LinkKind,
    /// Target note/file as written, without anchor (e.g. `Synapse`, `Attachments/a.png`).
    pub target: String,
    /// `Heading` or `^block-id` after `#`, if any.
    pub anchor: Option<String>,
    /// Display text (`[[target|label]]` or `[label](url)`), if different from the target.
    pub label: Option<String>,
    pub line: usize,
    /// For `Property` links: the frontmatter key, e.g. `project`.
    pub property: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Tag {
    /// Without the leading `#`, original case.
    pub name: String,
    /// `None` for frontmatter tags.
    pub line: Option<usize>,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    Todo,
    InProgress,
    Done,
    Cancelled,
    Deferred,
    Other,
}

impl TaskStatus {
    pub fn from_symbol(c: Option<char>) -> Self {
        match c {
            None | Some(' ') => Self::Todo,
            Some('x' | 'X') => Self::Done,
            Some('/') => Self::InProgress,
            Some('-') => Self::Cancelled,
            Some('>') => Self::Deferred,
            Some(_) => Self::Other,
        }
    }
}

#[derive(Debug, Clone, Serialize, PartialEq, Default)]
pub struct TaskMeta {
    pub due: Option<String>,
    pub scheduled: Option<String>,
    pub start: Option<String>,
    pub done: Option<String>,
    pub created: Option<String>,
    pub cancelled: Option<String>,
    /// highest | high | medium | low | lowest
    pub priority: Option<String>,
    pub recurrence: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Task {
    pub status: TaskStatus,
    /// The raw character between the brackets (`' '`, `x`, `/`, …).
    pub symbol: char,
    /// Task text with metadata emoji, block ID and inline fields stripped.
    pub text: String,
    pub line: usize,
    pub meta: TaskMeta,
    pub block_id: Option<String>,
    pub tags: Vec<String>,
    /// Heading path the task sits under (for context in task views).
    pub heading_path: Vec<String>,
    /// Indentation depth (0 = top-level item).
    pub depth: usize,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct BlockId {
    pub id: String,
    pub line: usize,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct InlineField {
    pub key: String,
    pub value: String,
    pub line: usize,
}

fn options() -> Options<'static> {
    let mut o = Options::default();
    o.extension.strikethrough = true;
    o.extension.table = true;
    o.extension.autolink = true;
    o.extension.tasklist = true;
    o.extension.footnotes = true;
    o.extension.wikilinks_title_after_pipe = true;
    o.extension.highlight = true;
    o.extension.alerts = true;
    o.parse.relaxed_tasklist_matching = true;
    o
}

static TAG_RE: LazyLock<Regex> = LazyLock::new(|| {
    // Obsidian tags: letters, digits, _, -, / ; must contain at least one non-digit.
    Regex::new(r"(?:^|[\s(\[,;])#([\p{L}\p{N}_/\-]*[\p{L}_/\-][\p{L}\p{N}_/\-]*)").unwrap()
});
static BLOCK_ID_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:^|\s)\^([A-Za-z0-9\-]+)\s*$").unwrap());
static BRACKET_FIELD_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[\[(]([\p{L}\p{N}_\- ]+?)::\s*([^\])]*)[\])]").unwrap());
static LINE_FIELD_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*(?:[-*+]\s+)?([\p{L}\p{N}_\-]+(?: [\p{L}\p{N}_\-]+)*)::\s*(.*)$").unwrap());
static TASK_DATE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(📅|⏳|🛫|✅|➕|❌)️?\s*(\d{4}-\d{2}-\d{2})").unwrap());
static TASK_RECUR_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"🔁️?\s*([^📅⏳🛫✅➕❌🔺⏫🔼🔽⏬^#\[]+)").unwrap());
static WIKILINK_IN_TEXT_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[\[([^\[\]]+?)\]\]").unwrap());

/// Parse a complete note file (frontmatter + body).
pub fn parse_note(text: &str) -> ParsedNote {
    let split = frontmatter::split(text);
    let offset = split.body_start_line - 1;
    let (properties, frontmatter_error) = match &split.frontmatter {
        Some(fm) => (fm.values.clone().unwrap_or_default(), fm.error.clone()),
        None => (Map::new(), None),
    };

    let mut note = ParsedNote {
        note_type: properties.get("type").and_then(Value::as_str).unwrap_or("note").to_owned(),
        id: properties.get("id").and_then(|v| v.as_str().map(str::to_owned)),
        aliases: string_list(properties.get("aliases")),
        properties,
        frontmatter_error,
        headings: vec![],
        links: vec![],
        tags: vec![],
        tasks: vec![],
        block_ids: vec![],
        inline_fields: vec![],
        body_start_line: split.body_start_line,
    };

    collect_property_links_and_tags(&mut note);

    let arena = Arena::new();
    let opts = options();
    let root = parse_document(&arena, split.body, &opts);
    let body_lines: Vec<&str> = split.body.lines().collect();
    let code_lines = code_line_mask(root, body_lines.len());

    let mut heading_stack: Vec<(u8, String)> = vec![];
    for node in root.descendants() {
        let data = node.data();
        let line = data.sourcepos.start.line + offset;
        match &data.value {
            NodeValue::Heading(h) => {
                let text = node.collect_text().trim().to_owned();
                heading_stack.retain(|(lvl, _)| *lvl < h.level);
                heading_stack.push((h.level, text.clone()));
                note.headings.push(Heading {
                    level: h.level,
                    text,
                    line,
                    path: heading_stack.iter().map(|(_, t)| t.clone()).collect(),
                });
            }
            NodeValue::WikiLink(w) => {
                let (target, anchor) = split_anchor(&w.url);
                let label = node.collect_text();
                let label = (!label.is_empty() && label != w.url).then_some(label);
                note.links.push(Link {
                    kind: if w.embed { LinkKind::WikiEmbed } else { LinkKind::Wiki },
                    target,
                    anchor,
                    label,
                    line,
                    property: None,
                });
            }
            NodeValue::Link(l) | NodeValue::Image(l) => {
                let is_image = matches!(data.value, NodeValue::Image(_));
                let label = node.collect_text();
                note.links.push(markdown_link(&l.url, label, line, is_image));
            }
            NodeValue::Text(t) => {
                // Tags appear in text nodes only, never in code spans or code blocks.
                for cap in TAG_RE.captures_iter(t) {
                    note.tags.push(Tag { name: cap[1].trim_end_matches('/').to_owned(), line: Some(line) });
                }
            }
            NodeValue::TaskItem(ti) => {
                let depth = node.ancestors().filter(|a| matches!(a.data().value, NodeValue::List(_))).count();
                let src = body_lines.get(data.sourcepos.start.line - 1).copied().unwrap_or("");
                note.tasks.push(build_task(
                    ti.symbol,
                    src,
                    line,
                    depth.saturating_sub(1),
                    heading_stack.iter().map(|(_, t)| t.clone()).collect(),
                ));
            }
            _ => {}
        }
    }

    for (i, raw) in body_lines.iter().enumerate() {
        if code_lines[i] {
            continue;
        }
        let line = i + 1 + offset;
        if let Some(c) = BLOCK_ID_RE.captures(raw) {
            note.block_ids.push(BlockId { id: c[1].to_owned(), line });
        }
        for c in BRACKET_FIELD_RE.captures_iter(raw) {
            note.inline_fields.push(InlineField { key: c[1].trim().to_owned(), value: c[2].trim().to_owned(), line });
        }
        if let Some(c) = LINE_FIELD_RE.captures(raw)
            && !raw.trim_start().starts_with(['[', '('])
        {
            note.inline_fields.push(InlineField { key: c[1].trim().to_owned(), value: c[2].trim().to_owned(), line });
        }
    }

    note.tags.dedup_by(|a, b| a.name == b.name && a.line == b.line);
    note
}

/// Lines (0-based, body-relative) that are inside fenced/indented code blocks.
fn code_line_mask<'a>(root: &'a AstNode<'a>, n: usize) -> Vec<bool> {
    let mut mask = vec![false; n];
    for node in root.descendants() {
        let d = node.data();
        if matches!(d.value, NodeValue::CodeBlock(_) | NodeValue::HtmlBlock(_)) {
            let (s, e) = (d.sourcepos.start.line, d.sourcepos.end.line);
            for l in s..=e.min(n) {
                if l >= 1 {
                    mask[l - 1] = true;
                }
            }
        }
    }
    mask
}

fn split_anchor(raw: &str) -> (String, Option<String>) {
    match raw.split_once('#') {
        Some((t, a)) => (t.trim().to_owned(), Some(a.trim().to_owned()).filter(|a| !a.is_empty())),
        None => (raw.trim().to_owned(), None),
    }
}

fn markdown_link(url: &str, label: String, line: usize, is_image: bool) -> Link {
    let external = url.contains("://") || url.starts_with("mailto:") || url.starts_with("tel:");
    let decoded = if external { url.to_owned() } else { percent_decode(url) };
    let (target, anchor) = if external { (decoded, None) } else { split_anchor(&decoded) };
    let kind = match (external, is_image) {
        (true, _) => LinkKind::External,
        (false, true) => LinkKind::MarkdownEmbed,
        (false, false) => LinkKind::Markdown,
    };
    Link { kind, target, anchor, label: Some(label).filter(|l| !l.is_empty()), line, property: None }
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(h), Some(l)) = ((bytes[i + 1] as char).to_digit(16), (bytes[i + 2] as char).to_digit(16))
        {
            out.push((h * 16 + l) as u8);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_owned())
}

fn build_task(symbol: Option<char>, src: &str, line: usize, depth: usize, heading_path: Vec<String>) -> Task {
    // Text after the `[x]` marker on the source line.
    let after = src.find(']').map(|i| &src[i + 1..]).unwrap_or(src).trim();
    let mut meta = TaskMeta::default();
    for c in TASK_DATE_RE.captures_iter(after) {
        let date = Some(c[2].to_owned());
        match &c[1] {
            "📅" => meta.due = date,
            "⏳" => meta.scheduled = date,
            "🛫" => meta.start = date,
            "✅" => meta.done = date,
            "➕" => meta.created = date,
            "❌" => meta.cancelled = date,
            _ => {}
        }
    }
    meta.priority = [("🔺", "highest"), ("⏫", "high"), ("🔼", "medium"), ("🔽", "low"), ("⏬", "lowest")]
        .iter()
        .find(|(e, _)| after.contains(e))
        .map(|(_, p)| (*p).to_owned());
    meta.recurrence = TASK_RECUR_RE.captures(after).map(|c| c[1].trim().to_owned());
    for c in BRACKET_FIELD_RE.captures_iter(after) {
        let v = Some(c[2].trim().to_owned());
        match c[1].trim() {
            "due" => meta.due = meta.due.take().or(v),
            "scheduled" => meta.scheduled = meta.scheduled.take().or(v),
            "start" => meta.start = meta.start.take().or(v),
            "completion" | "done" => meta.done = meta.done.take().or(v),
            "created" => meta.created = meta.created.take().or(v),
            "priority" => meta.priority = meta.priority.take().or(v),
            "repeat" | "recurrence" => meta.recurrence = meta.recurrence.take().or(v),
            _ => {}
        }
    }
    let block_id = BLOCK_ID_RE.captures(after).map(|c| c[1].to_owned());
    let tags = TAG_RE.captures_iter(after).map(|c| c[1].to_owned()).collect();

    // Clean display text: cut at the first metadata marker, drop fields and block id.
    let mut text = after.to_owned();
    text = BLOCK_ID_RE.replace(&text, "").into_owned();
    text = BRACKET_FIELD_RE.replace_all(&text, "").into_owned();
    if let Some(i) = text.find(['📅', '⏳', '🛫', '✅', '➕', '❌', '🔁', '🔺', '⏫', '🔼', '🔽', '⏬'])
    {
        text.truncate(i);
    }
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");

    Task {
        status: TaskStatus::from_symbol(symbol),
        symbol: symbol.unwrap_or(' '),
        text,
        line,
        meta,
        block_id,
        tags,
        heading_path,
        depth,
    }
}

fn string_list(v: Option<&Value>) -> Vec<String> {
    match v {
        Some(Value::String(s)) => s.split(',').map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()).collect(),
        Some(Value::Array(a)) => a.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect(),
        _ => vec![],
    }
}

/// Frontmatter `tags:` become tags; any `[[link]]` inside a property value becomes a
/// `Property` link (that's how `project: "[[Synapse]]"` creates a graph edge).
fn collect_property_links_and_tags(note: &mut ParsedNote) {
    for t in string_list(note.properties.get("tags")).into_iter().chain(string_list(note.properties.get("tag"))) {
        let t = t.trim_start_matches('#').to_owned();
        if !t.is_empty() {
            note.tags.push(Tag { name: t, line: None });
        }
    }
    let line = 1; // frontmatter links point at the top of the file
    let mut links = vec![];
    for (key, value) in &note.properties {
        let mut strings = vec![];
        collect_strings(value, &mut strings);
        for s in strings {
            for c in WIKILINK_IN_TEXT_RE.captures_iter(&s) {
                let inner = &c[1];
                let (target_part, label) = match inner.split_once('|') {
                    Some((t, l)) => (t, Some(l.trim().to_owned())),
                    None => (inner, None),
                };
                let (target, anchor) = split_anchor(target_part);
                links.push(Link { kind: LinkKind::Property, target, anchor, label, line, property: Some(key.clone()) });
            }
        }
    }
    note.links.extend(links);
}

fn collect_strings(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::String(s) => out.push(s.clone()),
        Value::Array(a) => a.iter().for_each(|x| collect_strings(x, out)),
        Value::Object(m) => m.values().for_each(|x| collect_strings(x, out)),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOTE: &str = r##"---
id: 01JDQ7ZK3M8Y6T2VQX9F4N5B1C
type: project
tags: [synapse, "#pkm"]
area: "[[Engineering]]"
related:
  - "[[Vector databases|Vector DBs]]"
---
# Synapse

Building a [[Second Brain]] with [[Qdrant#Deployment|the vector DB]] and #rust and #2026 #local-first/sync.
See [the spec](Docs/Product%20Spec.md#Goals) and https://example.com and ![[diagram.png]].

## Tasks

- [ ] Benchmark embeddings 📅 2026-12-05 ⏫ #synapse ^t-k3m8y6
- [x] Spike Qdrant sidecar ✅ 2026-11-27
  - [/] Nested subtask [due:: 2026-12-01]
- [-] Cancelled idea
- [ ] Weekly sync 🔁 every week 📅 2026-12-01

## Notes

A paragraph with a block id ^para-1
status:: active

```rust
// [[NotALink]] #notatag ^notablock
let x = 1;
```

Inline `[[code link]]` and `#codetag` are not links or tags.
"##;

    #[test]
    fn parses_properties_and_type() {
        let n = parse_note(NOTE);
        assert_eq!(n.note_type, "project");
        assert_eq!(n.id.as_deref(), Some("01JDQ7ZK3M8Y6T2VQX9F4N5B1C"));
        assert_eq!(n.body_start_line, 9);
        assert!(n.frontmatter_error.is_none());
    }

    #[test]
    fn headings_have_file_lines_and_paths() {
        let n = parse_note(NOTE);
        let h: Vec<_> = n.headings.iter().map(|h| (h.level, h.text.as_str(), h.line)).collect();
        assert_eq!(h, vec![(1, "Synapse", 9), (2, "Tasks", 14), (2, "Notes", 22)]);
        assert_eq!(n.headings[1].path, vec!["Synapse", "Tasks"]);
    }

    #[test]
    fn links_of_every_kind() {
        let n = parse_note(NOTE);
        let find = |t: &str| n.links.iter().find(|l| l.target == t).unwrap_or_else(|| panic!("missing link {t}"));
        assert_eq!(find("Second Brain").kind, LinkKind::Wiki);
        let q = find("Qdrant");
        assert_eq!(q.anchor.as_deref(), Some("Deployment"));
        assert_eq!(q.label.as_deref(), Some("the vector DB"));
        assert_eq!(q.line, 11);
        let spec = find("Docs/Product Spec.md");
        assert_eq!(spec.kind, LinkKind::Markdown);
        assert_eq!(spec.anchor.as_deref(), Some("Goals"));
        assert_eq!(find("diagram.png").kind, LinkKind::WikiEmbed);
        assert_eq!(find("https://example.com").kind, LinkKind::External);
        let area = find("Engineering");
        assert_eq!((area.kind, area.property.as_deref()), (LinkKind::Property, Some("area")));
        assert_eq!(find("Vector databases").label.as_deref(), Some("Vector DBs"));
        assert!(!n.links.iter().any(|l| l.target.contains("NotALink") || l.target.contains("code link")));
    }

    #[test]
    fn tags_from_frontmatter_and_text_but_not_code_or_numbers() {
        let n = parse_note(NOTE);
        let names: Vec<_> = n.tags.iter().map(|t| t.name.as_str()).collect();
        for expected in ["synapse", "pkm", "rust", "local-first/sync"] {
            assert!(names.contains(&expected), "missing tag {expected}: {names:?}");
        }
        for absent in ["2026", "notatag", "codetag"] {
            assert!(!names.contains(&absent), "unexpected tag {absent}");
        }
    }

    #[test]
    fn tasks_with_obsidian_tasks_metadata() {
        let n = parse_note(NOTE);
        assert_eq!(n.tasks.len(), 5);
        let t = &n.tasks[0];
        assert_eq!(t.text, "Benchmark embeddings");
        assert_eq!(t.status, TaskStatus::Todo);
        assert_eq!(t.meta.due.as_deref(), Some("2026-12-05"));
        assert_eq!(t.meta.priority.as_deref(), Some("high"));
        assert_eq!(t.block_id.as_deref(), Some("t-k3m8y6"));
        assert_eq!(t.tags, vec!["synapse"]);
        assert_eq!(t.line, 16);
        assert_eq!(t.heading_path, vec!["Synapse", "Tasks"]);

        assert_eq!(n.tasks[1].status, TaskStatus::Done);
        assert_eq!(n.tasks[1].meta.done.as_deref(), Some("2026-11-27"));
        let nested = &n.tasks[2];
        assert_eq!((nested.status, nested.depth), (TaskStatus::InProgress, 1));
        assert_eq!(nested.meta.due.as_deref(), Some("2026-12-01"));
        assert_eq!(nested.text, "Nested subtask");
        assert_eq!(n.tasks[3].status, TaskStatus::Cancelled);
        assert_eq!(n.tasks[4].meta.recurrence.as_deref(), Some("every week"));
    }

    #[test]
    fn block_ids_and_inline_fields_outside_code() {
        let n = parse_note(NOTE);
        let ids: Vec<_> = n.block_ids.iter().map(|b| (b.id.as_str(), b.line)).collect();
        assert!(ids.contains(&("para-1", 24)));
        assert!(ids.contains(&("t-k3m8y6", 16)));
        assert!(!ids.iter().any(|(id, _)| *id == "notablock"));
        assert!(n.inline_fields.iter().any(|f| f.key == "status" && f.value == "active" && f.line == 25));
        assert!(n.inline_fields.iter().any(|f| f.key == "due" && f.value == "2026-12-01"));
    }

    #[test]
    fn invalid_frontmatter_still_parses_body() {
        let n = parse_note("---\nbad: [x\n---\n# Title\n[[Link]]\n");
        assert!(n.frontmatter_error.is_some());
        assert_eq!(n.note_type, "note");
        assert_eq!(n.links[0].target, "Link");
        assert_eq!(n.links[0].line, 5);
    }

    #[test]
    fn empty_and_plain_documents() {
        let n = parse_note("");
        assert!(n.headings.is_empty() && n.links.is_empty());
        let n = parse_note("just text");
        assert_eq!(n.body_start_line, 1);
    }

    #[test]
    fn snapshot_full_parse() {
        insta::assert_json_snapshot!(parse_note(NOTE));
    }
}
