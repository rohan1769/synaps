//! Reading mode: render a note's body to HTML with the same parser the index uses, so wikilinks,
//! embeds, tasks, tables and callouts look the same everywhere.
//!
//! Safety: raw HTML in notes is **escaped** (comrak's default `unsafe = false`) and dangerous URL
//! schemes (`javascript:` etc.) are dropped by comrak. The UI additionally intercepts all link clicks.
//! Every block carries `data-sourcepos` (body-relative lines) so the UI can map checkboxes and
//! headings back to file lines (`body_start_line - 1` is the offset).

use comrak::nodes::{NodeLink, NodeValue};
use comrak::{Arena, Options, format_html, parse_document};

use crate::frontmatter;

pub struct Rendered {
    pub html: String,
    /// 1-based file line where the body starts (add `body_start_line - 1` to `data-sourcepos` lines).
    pub body_start_line: usize,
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
    o.extension.alerts = true; // > [!NOTE] / Obsidian-style callouts
    o.parse.relaxed_tasklist_matching = true;
    o.render.sourcepos = true;
    o.render.tasklist_classes = true;
    o.render.hardbreaks = true; // Obsidian's default: a single newline is a line break
    o.render.r#unsafe = false;
    o
}

/// Render the body of a note (frontmatter is shown separately as properties).
pub fn render_note_html(text: &str) -> Rendered {
    let split = frontmatter::split(text);
    let arena = Arena::new();
    let opts = options();
    let root = parse_document(&arena, split.body, &opts);
    // `![[image.png]]` arrives as an embed wikilink: turn it into an image so it renders as <img>.
    // Note embeds (`![[Note]]`) stay links (marked as embeds) until transclusion is supported.
    for node in root.descendants() {
        let replacement = match &node.data().value {
            NodeValue::WikiLink(w) if w.embed && is_image(&w.url) => {
                Some(NodeValue::Image(Box::new(NodeLink::new(w.url.clone(), ""))))
            }
            _ => None,
        };
        if let Some(v) = replacement {
            node.data_mut().value = v;
        }
    }
    let mut html = String::new();
    format_html(root, &opts, &mut html).expect("writing to a String cannot fail");
    Rendered { html, body_start_line: split.body_start_line }
}

fn is_image(url: &str) -> bool {
    let lower = url.split(['#', '|']).next().unwrap_or(url).to_ascii_lowercase();
    [".png", ".jpg", ".jpeg", ".gif", ".webp", ".avif", ".bmp", ".svg"].iter().any(|e| lower.ends_with(e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_obsidian_syntax_safely() {
        let r = render_note_html(
            "---\ntype: note\n---\n# Title\nline one\nline two\n\n- [ ] open task\n- [x] done task\n\nSee [[Other Note|alias]] and ![[pic.png]].\n\n<script>alert(1)</script>\n[x](javascript:alert(1))\n\n> [!NOTE]\n> a callout\n\n| a | b |\n|---|---|\n| 1 | 2 |\n",
        );
        assert_eq!(r.body_start_line, 4);
        let h = &r.html;
        assert!(h.contains("<h1 data-sourcepos=\"1:1-1:7\">Title</h1>"), "{h}");
        assert!(h.contains("line one<br"), "hard line breaks like Obsidian");
        assert!(h.contains("task-list-item-checkbox"));
        assert!(h.contains("data-wikilink=\"true\"") && h.contains(">alias</a>"));
        assert!(h.contains("<img") && h.contains("src=\"pic.png\""), "image embeds become <img>");
        assert!(!h.contains("<script>"), "raw HTML is escaped");
        assert!(!h.contains("javascript:"), "dangerous URLs dropped");
        assert!(h.contains("markdown-alert"), "callouts rendered");
        assert!(h.contains("<table"));
    }

    #[test]
    fn note_embeds_stay_links() {
        let r = render_note_html("![[Some Note]]\n");
        assert!(r.html.contains("data-wikilink=\"true\"") && !r.html.contains("<img"));
    }
}
