//! Rewrite link targets inside a note (used when a note is renamed or moved).
//!
//! Handles `[[target]]`, `[[target#anchor|alias]]`, `![[embed]]` (body and frontmatter) and
//! Markdown links `[text](path.md#anchor)`. Links inside fenced/indented code blocks and inline
//! code spans are never touched. Anchors and aliases are preserved. Everything else in the text is
//! left byte-for-byte identical.

use std::sync::LazyLock;

use comrak::nodes::NodeValue;
use comrak::{Arena, Options, parse_document};
use regex::Regex;

static WIKI_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\[\[([^\[\]|#]*)(#[^\[\]|]*)?(\|[^\[\]]*)?\]\]").unwrap());
static MD_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[([^\]]*)\]\(([^)\s]+?)(#[^)\s]*)?\)").unwrap());
static INLINE_CODE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(`+)[^`]*?(`+)").unwrap());

/// Which kind of link a callback is asked about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkSyntax {
    Wiki,
    Markdown,
}

/// Rewrite link targets. `map(syntax, target)` returns `Some(new_target)` to rewrite a link
/// (target as written, without anchor; Markdown targets are percent-decoded), or `None` to keep it.
/// Returns the new text and how many links were rewritten.
pub fn rewrite_links(text: &str, mut map: impl FnMut(LinkSyntax, &str) -> Option<String>) -> (String, usize) {
    let protected = protected_ranges(text);
    let is_protected = |start: usize, end: usize| protected.iter().any(|&(s, e)| start < e && end > s);
    let mut edits: Vec<(usize, usize, String)> = vec![];

    for c in WIKI_RE.captures_iter(text) {
        let whole = c.get(0).unwrap();
        if is_protected(whole.start(), whole.end()) {
            continue;
        }
        let target = c.get(1).unwrap();
        let raw = target.as_str().trim();
        if raw.is_empty() {
            continue; // [[#Heading]] = same note
        }
        if let Some(new) = map(LinkSyntax::Wiki, raw) {
            edits.push((target.start(), target.end(), new));
        }
    }
    for c in MD_RE.captures_iter(text) {
        let whole = c.get(0).unwrap();
        if is_protected(whole.start(), whole.end()) {
            continue;
        }
        let url = c.get(2).unwrap();
        let raw = url.as_str();
        if raw.contains("://") || raw.starts_with("mailto:") || raw.starts_with('#') {
            continue;
        }
        if let Some(new) = map(LinkSyntax::Markdown, &percent_decode(raw)) {
            edits.push((url.start(), url.end(), percent_encode_path(&new)));
        }
    }

    edits.sort_by_key(|e| e.0);
    let count = edits.len();
    let mut out = String::with_capacity(text.len());
    let mut pos = 0;
    for (s, e, new) in edits {
        if s < pos {
            continue; // overlapping (shouldn't happen); keep the first
        }
        out.push_str(&text[pos..s]);
        out.push_str(&new);
        pos = e;
    }
    out.push_str(&text[pos..]);
    (out, count)
}

/// Byte ranges that must not be rewritten: code blocks and inline code spans.
fn protected_ranges(text: &str) -> Vec<(usize, usize)> {
    let line_starts: Vec<usize> = std::iter::once(0).chain(text.match_indices('\n').map(|(i, _)| i + 1)).collect();
    let offset = |line: usize| line_starts.get(line.saturating_sub(1)).copied().unwrap_or(text.len());
    let mut ranges = vec![];

    // frontmatter is parsed by comrak as a paragraph/thematic break, which is fine: we only need
    // code blocks from the AST.
    let arena = Arena::new();
    let root = parse_document(&arena, text, &Options::default());
    for node in root.descendants() {
        let d = node.data();
        if matches!(d.value, NodeValue::CodeBlock(_) | NodeValue::HtmlBlock(_)) {
            let start = offset(d.sourcepos.start.line);
            let end = line_starts.get(d.sourcepos.end.line).copied().unwrap_or(text.len());
            ranges.push((start, end));
        }
    }
    for m in INLINE_CODE_RE.find_iter(text) {
        ranges.push((m.start(), m.end()));
    }
    ranges
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let (Some(h), Some(l)) = ((b[i + 1] as char).to_digit(16), (b[i + 2] as char).to_digit(16))
        {
            out.push((h * 16 + l) as u8);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_owned())
}

/// Encode characters that would break a Markdown link destination.
fn percent_encode_path(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            ' ' => out.push_str("%20"),
            '(' => out.push_str("%28"),
            ')' => out.push_str("%29"),
            '<' => out.push_str("%3C"),
            '>' => out.push_str("%3E"),
            c => out.push(c),
        }
    }
    out
}

/// Relative path from the folder of `from` to `to` (both vault-relative, `/`-separated).
pub fn relative_path(from_file: &str, to: &str) -> String {
    let from_dir: Vec<&str> = match from_file.rfind('/') {
        Some(i) => from_file[..i].split('/').collect(),
        None => vec![],
    };
    let to_parts: Vec<&str> = to.split('/').collect();
    let common = from_dir.iter().zip(&to_parts).take_while(|(a, b)| a == b).count();
    let mut parts: Vec<&str> = vec![".."; from_dir.len() - common];
    parts.extend(&to_parts[common..]);
    parts.join("/")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rename_old(syntax: LinkSyntax, t: &str) -> Option<String> {
        match (syntax, t) {
            (LinkSyntax::Wiki, "Old") | (LinkSyntax::Wiki, "old") => Some("New".into()),
            (LinkSyntax::Markdown, "Old.md") => Some("Folder/New Name.md".into()),
            _ => None,
        }
    }

    #[test]
    fn rewrites_all_link_forms_and_preserves_anchor_alias() {
        let src = "---\nproject: \"[[Old]]\"\n---\nSee [[Old]], [[old#Heading|alias]], ![[Old]] and [x](Old.md#sec).\nKeep [[Other]].\n";
        let (out, n) = rewrite_links(src, rename_old);
        assert_eq!(n, 5);
        assert_eq!(
            out,
            "---\nproject: \"[[New]]\"\n---\nSee [[New]], [[New#Heading|alias]], ![[New]] and [x](Folder/New%20Name.md#sec).\nKeep [[Other]].\n"
        );
    }

    #[test]
    fn never_touches_code() {
        let src =
            "Real [[Old]]\n\n```\n[[Old]] in a fence\n```\n\nInline `[[Old]]` too.\n\n    [[Old]] indented code\n";
        let (out, n) = rewrite_links(src, rename_old);
        assert_eq!(n, 1);
        assert!(out.starts_with("Real [[New]]"));
        assert_eq!(out.matches("[[Old]]").count(), 3);
    }

    #[test]
    fn no_match_returns_identical_text() {
        let src = "Nothing to see [[Else]] [y](https://x.y/Old.md)\n";
        let (out, n) = rewrite_links(src, rename_old);
        assert_eq!((out.as_str(), n), (src, 0));
    }

    #[test]
    fn markdown_targets_are_decoded_for_matching() {
        let (out, n) = rewrite_links("[a](My%20Note.md)", |s, t| {
            (s == LinkSyntax::Markdown && t == "My Note.md").then(|| "Other Note.md".into())
        });
        assert_eq!((out.as_str(), n), ("[a](Other%20Note.md)", 1));
    }

    #[test]
    fn relative_paths() {
        assert_eq!(relative_path("a.md", "b.md"), "b.md");
        assert_eq!(relative_path("x/y/a.md", "x/b.md"), "../b.md");
        assert_eq!(relative_path("x/a.md", "z/w/b.md"), "../z/w/b.md");
        assert_eq!(relative_path("x/a.md", "x/sub/b.md"), "sub/b.md");
    }
}
