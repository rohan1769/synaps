//! YAML frontmatter: lossless splitting, tolerant parsing and **surgical** key-level edits.
//!
//! Design rule (ADR-002): Synapse never re-serialises a user's whole frontmatter. Doing so would
//! drop comments, reorder keys and reformat values the user (or Obsidian plugins) care about.
//! Instead, [`set_key`] and [`remove_key`] replace exactly the lines of one top-level key and
//! leave every other byte untouched. Each edit is re-parsed to prove the YAML is still valid.

use serde_json::{Map, Value};

/// The frontmatter block of a note, if present.
#[derive(Debug, Clone, PartialEq)]
pub struct Frontmatter {
    /// The YAML text between the delimiters (without the `---` lines).
    pub raw: String,
    /// Parsed top-level mapping. `None` if the YAML is invalid or not a mapping.
    pub values: Option<Map<String, Value>>,
    /// Parse error message, if the YAML could not be parsed.
    pub error: Option<String>,
}

/// Result of splitting a document into frontmatter and body.
#[derive(Debug, Clone, PartialEq)]
pub struct Split<'a> {
    pub frontmatter: Option<Frontmatter>,
    /// Everything after the closing delimiter (or the whole text if there is no frontmatter).
    pub body: &'a str,
    /// 1-based line number in the original file where `body` starts.
    pub body_start_line: usize,
}

struct Bounds {
    /// Byte offset where the YAML content starts (after the opening `---\n`).
    yaml_start: usize,
    /// Byte offset where the YAML content ends (start of the closing delimiter line).
    yaml_end: usize,
    /// Byte offset just after the closing delimiter line (start of body).
    body_start: usize,
    /// Number of lines consumed by the frontmatter block including both delimiters.
    lines: usize,
}

fn bounds(text: &str) -> Option<Bounds> {
    let start = if text.starts_with('\u{feff}') { 3 } else { 0 };
    let rest = &text[start..];
    let first_line_end = rest.find('\n')?;
    if rest[..first_line_end].trim_end_matches('\r') != "---" {
        return None;
    }
    let yaml_start = start + first_line_end + 1;
    let mut pos = yaml_start;
    let mut lines = 1;
    while pos <= text.len() {
        let line_end = text[pos..].find('\n').map(|i| pos + i);
        let line = &text[pos..line_end.unwrap_or(text.len())];
        lines += 1;
        let trimmed = line.trim_end_matches('\r');
        if trimmed == "---" || trimmed == "..." {
            let body_start = line_end.map(|e| e + 1).unwrap_or(text.len());
            return Some(Bounds { yaml_start, yaml_end: pos, body_start, lines });
        }
        match line_end {
            Some(e) => pos = e + 1,
            None => break,
        }
    }
    None // unterminated: treat as no frontmatter (Obsidian does the same)
}

/// Split a document into frontmatter and body without modifying anything.
pub fn split(text: &str) -> Split<'_> {
    match bounds(text) {
        None => Split { frontmatter: None, body: text, body_start_line: 1 },
        Some(b) => {
            let raw = text[b.yaml_start..b.yaml_end].to_owned();
            let (values, error) = parse_yaml(&raw);
            Split {
                frontmatter: Some(Frontmatter { raw, values, error }),
                body: &text[b.body_start..],
                body_start_line: b.lines + 1,
            }
        }
    }
}

fn parse_yaml(raw: &str) -> (Option<Map<String, Value>>, Option<String>) {
    if raw.trim().is_empty() {
        return (Some(Map::new()), None);
    }
    match serde_yaml_ng::from_str::<Value>(raw) {
        Ok(Value::Object(m)) => (Some(m), None),
        Ok(Value::Null) => (Some(Map::new()), None),
        Ok(_) => (None, Some("frontmatter is not a key/value mapping".into())),
        Err(e) => (None, Some(e.to_string())),
    }
}

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum EditError {
    #[error("existing frontmatter is invalid YAML; refusing to edit: {0}")]
    InvalidExisting(String),
    #[error("edit would produce invalid YAML: {0}")]
    WouldBreak(String),
    #[error("invalid key {0:?}")]
    InvalidKey(String),
}

/// Set (insert or replace) one top-level key. Everything else is preserved byte-for-byte.
pub fn set_key(text: &str, key: &str, value: &Value) -> Result<String, EditError> {
    validate_key(key)?;
    let newline = detect_newline(text);
    let rendered = format!("{key}: {}", render_value(value));
    let out = match bounds(text) {
        None => {
            // No frontmatter yet: create one at the top (after a BOM, if any).
            let (bom, rest) = text.strip_prefix('\u{feff}').map_or(("", text), |r| ("\u{feff}", r));
            format!("{bom}---{newline}{rendered}{newline}---{newline}{rest}")
        }
        Some(b) => {
            ensure_valid(&text[b.yaml_start..b.yaml_end])?;
            let yaml = &text[b.yaml_start..b.yaml_end];
            let new_yaml = match key_span(yaml, key) {
                Some((s, e)) => format!("{}{rendered}{newline}{}", &yaml[..s], &yaml[e..]),
                None => {
                    let sep = if yaml.is_empty() || yaml.ends_with('\n') { "" } else { newline };
                    format!("{yaml}{sep}{rendered}{newline}")
                }
            };
            format!("{}{}{}", &text[..b.yaml_start], new_yaml, &text[b.yaml_end..])
        }
    };
    verify(&out, Some((key, value)))?;
    Ok(out)
}

/// Remove one top-level key if present. Everything else is preserved byte-for-byte.
pub fn remove_key(text: &str, key: &str) -> Result<String, EditError> {
    validate_key(key)?;
    let Some(b) = bounds(text) else { return Ok(text.to_owned()) };
    let yaml = &text[b.yaml_start..b.yaml_end];
    ensure_valid(yaml)?;
    let Some((s, e)) = key_span(yaml, key) else { return Ok(text.to_owned()) };
    let out = format!("{}{}{}{}", &text[..b.yaml_start], &yaml[..s], &yaml[e..], &text[b.yaml_end..]);
    verify(&out, None)?;
    Ok(out)
}

fn validate_key(key: &str) -> Result<(), EditError> {
    let ok = !key.is_empty()
        && key.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.'))
        && !key.starts_with('-');
    if ok { Ok(()) } else { Err(EditError::InvalidKey(key.to_owned())) }
}

fn ensure_valid(yaml: &str) -> Result<(), EditError> {
    match parse_yaml(yaml) {
        (Some(_), _) => Ok(()),
        (None, err) => Err(EditError::InvalidExisting(err.unwrap_or_default())),
    }
}

fn verify(out: &str, expect: Option<(&str, &Value)>) -> Result<(), EditError> {
    let split = split(out);
    let fm = split.frontmatter.ok_or_else(|| EditError::WouldBreak("frontmatter lost".into()))?;
    let values = fm.values.ok_or_else(|| EditError::WouldBreak(fm.error.unwrap_or_default()))?;
    if let Some((k, v)) = expect
        && values.get(k) != Some(v)
    {
        return Err(EditError::WouldBreak(format!("key {k} did not round-trip")));
    }
    Ok(())
}

/// Byte span `[start, end)` within `yaml` of a top-level key and its continuation lines
/// (indented lines and block-sequence items belonging to it).
fn key_span(yaml: &str, key: &str) -> Option<(usize, usize)> {
    let mut offset = 0;
    let mut start = None;
    for line in yaml.split_inclusive('\n') {
        let content = line.trim_end_matches(['\n', '\r']);
        match start {
            None => {
                if top_level_key(content) == Some(key) {
                    start = Some(offset);
                }
            }
            Some(s) => {
                let continues = content.starts_with([' ', '\t']) || content.starts_with("- ") || content == "-";
                if !continues {
                    return Some((s, offset));
                }
            }
        }
        offset += line.len();
    }
    start.map(|s| (s, yaml.len()))
}

fn top_level_key(line: &str) -> Option<&str> {
    if line.starts_with([' ', '\t', '#', '-']) {
        return None;
    }
    let (k, _) = line.split_once(':')?;
    let k = k.trim_end();
    let k = k.strip_prefix('"').and_then(|k| k.strip_suffix('"')).unwrap_or(k);
    let k = k.strip_prefix('\'').and_then(|k| k.strip_suffix('\'')).unwrap_or(k);
    Some(k)
}

fn detect_newline(text: &str) -> &'static str {
    if text.contains("\r\n") { "\r\n" } else { "\n" }
}

/// Render a value on one line. JSON is valid YAML, so non-trivial values use JSON (flow) syntax;
/// simple strings stay unquoted for readability.
fn render_value(v: &Value) -> String {
    match v {
        Value::String(s) if is_plain_safe(s) => s.clone(),
        other => serde_json::to_string(other).expect("JSON values always serialise"),
    }
}

fn is_plain_safe(s: &str) -> bool {
    const RESERVED: [&str; 12] = ["true", "false", "yes", "no", "on", "off", "null", "~", "y", "n", "TRUE", "FALSE"];
    !s.is_empty()
        && !RESERVED.contains(&s)
        && s.parse::<f64>().is_err()
        && s.chars().next().is_some_and(|c| c.is_alphanumeric())
        && !s.ends_with([' ', ':'])
        && s.chars().all(|c| c.is_alphanumeric() || " _-./+()@,".contains(c))
        && !s.contains(": ")
        && !looks_like_date(s)
}

fn looks_like_date(s: &str) -> bool {
    // YAML 1.1 parsers may turn 2026-11-28 into a timestamp; quote dates to keep them strings.
    s.len() >= 10 && s.as_bytes()[4] == b'-' && s[..4].chars().all(|c| c.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const NOTE: &str = "---\nid: 01JDQ7ZK3M8Y6T2VQX9F4N5B1C\n# keep this comment\ntype: project\ntags:\n  - rag\n  - qdrant\nstatus: active   # inline comment\n---\n# Body\n\ntext\n";

    #[test]
    fn splits_frontmatter_and_body() {
        let s = split(NOTE);
        let fm = s.frontmatter.unwrap();
        assert_eq!(fm.values.unwrap()["type"], json!("project"));
        assert_eq!(s.body, "# Body\n\ntext\n");
        assert_eq!(s.body_start_line, 10);
    }

    #[test]
    fn no_frontmatter_and_unterminated() {
        assert!(split("# Hello\n").frontmatter.is_none());
        let s = split("---\nid: 1\nno closing\n");
        assert!(s.frontmatter.is_none());
        assert_eq!(s.body_start_line, 1);
    }

    #[test]
    fn invalid_yaml_is_reported_not_fatal() {
        let s = split("---\nkey: [unclosed\n---\nbody\n");
        let fm = s.frontmatter.unwrap();
        assert!(fm.values.is_none());
        assert!(fm.error.is_some());
        assert_eq!(s.body, "body\n");
    }

    #[test]
    fn replace_key_preserves_everything_else() {
        let out = set_key(NOTE, "status", &json!("completed")).unwrap();
        assert_eq!(out, NOTE.replace("status: active   # inline comment\n", "status: completed\n"));
        assert!(out.contains("# keep this comment"));
    }

    #[test]
    fn replace_block_list_key() {
        let out = set_key(NOTE, "tags", &json!(["rag"])).unwrap();
        assert!(out.contains("tags: [\"rag\"]\nstatus: active"));
        assert!(!out.contains("  - qdrant"));
    }

    #[test]
    fn insert_new_key_at_end_of_frontmatter() {
        let out = set_key(NOTE, "project", &json!("[[Synapse]]")).unwrap();
        assert!(out.contains("# inline comment\nproject: \"[[Synapse]]\"\n---\n# Body"));
        assert_eq!(split(&out).frontmatter.unwrap().values.unwrap()["project"], json!("[[Synapse]]"));
    }

    #[test]
    fn creates_frontmatter_when_missing() {
        let out = set_key("# Title\n", "id", &json!("01JDQ7ZK3M8Y6T2VQX9F4N5B1C")).unwrap();
        assert_eq!(out, "---\nid: 01JDQ7ZK3M8Y6T2VQX9F4N5B1C\n---\n# Title\n");
    }

    #[test]
    fn preserves_crlf() {
        let crlf = "---\r\na: 1\r\n---\r\nbody\r\n";
        let out = set_key(crlf, "b", &json!("x")).unwrap();
        assert_eq!(out, "---\r\na: 1\r\nb: x\r\n---\r\nbody\r\n");
    }

    #[test]
    fn dates_and_ambiguous_strings_are_quoted() {
        let out = set_key("# t\n", "created", &json!("2026-11-28")).unwrap();
        assert!(out.contains("created: \"2026-11-28\""));
        let out = set_key("# t\n", "flag", &json!("yes")).unwrap();
        assert!(out.contains("flag: \"yes\""));
        assert_eq!(split(&out).frontmatter.unwrap().values.unwrap()["flag"], json!("yes"));
    }

    #[test]
    fn refuses_to_edit_invalid_yaml() {
        let bad = "---\nkey: [unclosed\n---\nbody\n";
        assert!(matches!(set_key(bad, "a", &json!(1)), Err(EditError::InvalidExisting(_))));
    }

    #[test]
    fn remove_key_removes_only_that_key() {
        let out = remove_key(NOTE, "tags").unwrap();
        assert_eq!(out, NOTE.replace("tags:\n  - rag\n  - qdrant\n", ""));
        assert_eq!(remove_key(NOTE, "missing").unwrap(), NOTE);
    }

    #[test]
    fn rejects_injection_via_key() {
        assert!(set_key(NOTE, "a: b\nc", &json!(1)).is_err());
    }

    mod props {
        use super::*;
        use proptest::prelude::*;

        proptest! {
            /// Setting a key never changes the body, never changes other keys' values,
            /// and the new value always reads back exactly.
            #[test]
            fn set_key_is_surgical(
                key in "[a-z][a-z_]{0,8}",
                val in prop_oneof![
                    any::<i64>().prop_map(|n| json!(n)),
                    "[ -~]{0,20}".prop_map(|s| json!(s)),
                    prop::collection::vec("[a-z\\[\\] #:]{0,8}", 0..3).prop_map(|v| json!(v)),
                ],
            ) {
                let out = set_key(NOTE, &key, &val).unwrap();
                let before = split(NOTE);
                let after = split(&out);
                prop_assert_eq!(after.body, before.body);
                let (bv, av) = (before.frontmatter.unwrap().values.unwrap(), after.frontmatter.unwrap().values.unwrap());
                prop_assert_eq!(&av[&key], &val);
                for (k, v) in &bv {
                    if k != &key { prop_assert_eq!(&av[k], v); }
                }
            }
        }
    }
}
