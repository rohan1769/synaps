//! Read queries over the index: backlinks, unresolved links, tasks, keyword search.

use rusqlite::params;
use serde::Serialize;
use synapse_core::VaultPath;

use crate::{Index, Result};

pub const HIGHLIGHT_START: char = '\u{2}';
pub const HIGHLIGHT_END: char = '\u{3}';

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Backlink {
    pub from: String,
    pub line: i64,
    pub kind: String,
    pub target_raw: String,
    pub anchor: Option<String>,
    pub property: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct UnresolvedLink {
    pub from: String,
    pub line: i64,
    pub target_raw: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct TaskRow {
    pub path: String,
    pub line: i64,
    pub status: String,
    pub text: String,
    pub due: Option<String>,
    pub scheduled: Option<String>,
    pub priority: Option<String>,
    pub recurrence: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct DocumentRow {
    pub path: String,
    pub kind: String,
    pub note_type: Option<String>,
    pub title: String,
}

#[derive(Debug, Clone, Default)]
pub struct TaskFilter {
    /// Only open tasks (todo / in progress).
    pub open_only: bool,
    /// Only tasks due on or before this ISO date (`YYYY-MM-DD`).
    pub due_before: Option<String>,
    /// Only tasks in notes under this folder (or exactly this note).
    pub path_prefix: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct SearchHit {
    pub path: String,
    pub title: String,
    /// Matching excerpt; each match is wrapped in [`HIGHLIGHT_START`] … [`HIGHLIGHT_END`]
    /// (control characters that never occur in notes, so the UI can style them unambiguously).
    pub snippet: String,
    /// BM25 score (lower is better in SQLite's convention; already sorted).
    pub score: f64,
}

impl Index {
    /// Notes linking to `target` (links, embeds and property links).
    pub fn backlinks(&self, target: &VaultPath) -> Result<Vec<Backlink>> {
        let mut st = self.conn().prepare(
            "SELECT path, line, kind, target_raw, anchor, property FROM links
             WHERE target_path = ?1 AND path != ?1 ORDER BY path, line",
        )?;
        let rows = st.query_map([target.as_str()], |r| {
            Ok(Backlink {
                from: r.get(0)?,
                line: r.get(1)?,
                kind: r.get(2)?,
                target_raw: r.get(3)?,
                anchor: r.get(4)?,
                property: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn unresolved_links(&self) -> Result<Vec<UnresolvedLink>> {
        let mut st = self.conn().prepare(
            "SELECT path, line, target_raw FROM links
             WHERE target_path IS NULL AND kind != 'external' ORDER BY path, line",
        )?;
        let rows =
            st.query_map([], |r| Ok(UnresolvedLink { from: r.get(0)?, line: r.get(1)?, target_raw: r.get(2)? }))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn tasks(&self, f: &TaskFilter) -> Result<Vec<TaskRow>> {
        let mut st = self.conn().prepare(
            "SELECT path, line, status, text, due, scheduled, priority, recurrence FROM tasks
             WHERE (?1 = 0 OR status IN ('todo', 'in_progress'))
               AND (?2 IS NULL OR (due IS NOT NULL AND due <= ?2))
               AND (?3 IS NULL OR path = ?3 OR path LIKE ?3 || '/%')
             ORDER BY due IS NULL, due,
                      CASE priority WHEN 'highest' THEN 0 WHEN 'high' THEN 1 WHEN 'medium' THEN 2
                                    WHEN 'low' THEN 4 WHEN 'lowest' THEN 5 ELSE 3 END,
                      path, line",
        )?;
        let rows = st.query_map(params![f.open_only as i64, f.due_before, f.path_prefix], |r| {
            Ok(TaskRow {
                path: r.get(0)?,
                line: r.get(1)?,
                status: r.get(2)?,
                text: r.get(3)?,
                due: r.get(4)?,
                scheduled: r.get(5)?,
                priority: r.get(6)?,
                recurrence: r.get(7)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Keyword search with BM25 ranking. Title and headings weigh more than body text.
    /// User input is turned into a safe FTS5 query (each word quoted; last word prefix-matched),
    /// so characters like `-`, `:` or `"` can never cause a syntax error.
    pub fn search(&self, query: &str, limit: usize) -> Result<Vec<SearchHit>> {
        let Some(fts) = to_fts_query(query) else { return Ok(vec![]) };
        let mut st = self.conn().prepare(
            "SELECT path, title, snippet(notes_fts, 3, char(2), char(3), '…', 12),
                    bm25(notes_fts, 0.0, 10.0, 5.0, 1.0, 3.0) AS score
             FROM notes_fts WHERE notes_fts MATCH ?1 ORDER BY score LIMIT ?2",
        )?;
        let rows = st.query_map(params![fts, limit as i64], |r| {
            Ok(SearchHit { path: r.get(0)?, title: r.get(1)?, snippet: r.get(2)?, score: r.get(3)? })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Every indexed file, sorted by path (for the file tree).
    pub fn documents(&self) -> Result<Vec<DocumentRow>> {
        let mut st = self.conn().prepare("SELECT path, kind, note_type, title FROM documents ORDER BY path")?;
        let rows = st.query_map([], |r| {
            Ok(DocumentRow { path: r.get(0)?, kind: r.get(1)?, note_type: r.get(2)?, title: r.get(3)? })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Aliases declared by a note.
    pub fn aliases(&self, path: &VaultPath) -> Result<Vec<String>> {
        let mut st = self.conn().prepare("SELECT alias FROM aliases WHERE path = ?1")?;
        let rows = st.query_map([path.as_str()], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Counts per document kind and note type.
    pub fn stats(&self) -> Result<Vec<(String, i64)>> {
        let mut st = self
            .conn()
            .prepare("SELECT COALESCE(note_type, kind), COUNT(*) FROM documents GROUP BY 1 ORDER BY 2 DESC, 1")?;
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

/// Convert free text into a safe FTS5 expression: `"word1" "word2"*` (implicit AND; `*` = prefix).
/// Text inside double quotes is kept as a phrase.
fn to_fts_query(input: &str) -> Option<String> {
    let mut terms: Vec<String> = vec![];
    for (i, part) in input.split('"').enumerate() {
        if i % 2 == 1 {
            let phrase = part.trim();
            if !phrase.is_empty() {
                terms.push(format!("\"{}\"", phrase.replace('"', "")));
            }
        } else {
            for w in part.split(|c: char| !c.is_alphanumeric() && c != '_') {
                if !w.is_empty() {
                    terms.push(format!("\"{w}\""));
                }
            }
        }
    }
    let last = terms.pop()?;
    let last = if input.trim_end().ends_with('"') { last } else { format!("{last}*") };
    terms.push(last);
    Some(terms.join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use synapse_core::ContentHash;

    fn idx_with(notes: &[(&str, &str)]) -> Index {
        let mut idx = Index::open_in_memory().unwrap();
        for (p, t) in notes {
            idx.upsert_note(&VaultPath::new(p).unwrap(), t, ContentHash::of(t.as_bytes())).unwrap();
        }
        idx.relink().unwrap();
        idx
    }

    #[test]
    fn fts_query_is_always_safe() {
        assert_eq!(to_fts_query("vector db").unwrap(), "\"vector\" \"db\"*");
        assert_eq!(to_fts_query("\"local first\" sync").unwrap(), "\"local first\" \"sync\"*");
        assert_eq!(to_fts_query("AND OR NOT -:*()").as_deref(), Some("\"AND\" \"OR\" \"NOT\"*"));
        assert!(to_fts_query("  ").is_none());
        let idx = idx_with(&[("a.md", "# A\nhello")]);
        for nasty in ["\"", "a\"b\"c", "NEAR(", "*", "col:val", "😀", "^", "--"] {
            idx.search(nasty, 5).unwrap(); // must never error
        }
    }

    #[test]
    fn reindexing_replaces_the_search_row() {
        let mut idx = idx_with(&[("a.md", "alpha words"), ("b.md", "other alpha")]);
        let p = VaultPath::new("a.md").unwrap();
        idx.reindex_note(&p, "beta words", ContentHash::of(b"beta words")).unwrap();
        let alpha: Vec<_> = idx.search("alpha", 10).unwrap().into_iter().map(|h| h.path).collect();
        assert_eq!(alpha, ["b.md"], "old text gone, other notes untouched");
        assert_eq!(idx.search("beta", 10).unwrap().len(), 1);
        idx.remove(&p).unwrap();
        assert!(idx.search("beta", 10).unwrap().is_empty());
    }

    #[test]
    fn saving_a_note_resolves_links_with_the_minimum_work_but_correctly() {
        let mut idx = idx_with(&[("A.md", "see [[B]] and [[Bee]]"), ("C.md", "x")]);
        let unresolved =
            |idx: &Index| idx.unresolved_links().unwrap().into_iter().map(|u| u.target_raw).collect::<Vec<_>>();
        assert_eq!(unresolved(&idx), ["B", "Bee"]);
        // a new note resolves links elsewhere (full relink)
        let b = VaultPath::new("B.md").unwrap();
        idx.reindex_note(&b, "# B", ContentHash::of(b"# B")).unwrap();
        assert_eq!(unresolved(&idx), ["Bee"]);
        // a new alias on an existing note does too
        let t = "---\naliases: [Bee]\n---\n# B";
        idx.reindex_note(&b, t, ContentHash::of(t.as_bytes())).unwrap();
        assert!(unresolved(&idx).is_empty());
        // a plain edit only re-resolves the edited note's own links
        let c = VaultPath::new("C.md").unwrap();
        idx.reindex_note(&c, "now [[A]] and [[Nope]]", ContentHash::of(b"now [[A]] and [[Nope]]")).unwrap();
        assert_eq!(unresolved(&idx), ["Nope"]);
        assert_eq!(idx.backlinks(&VaultPath::new("A.md").unwrap()).unwrap().len(), 1);
    }

    #[test]
    fn title_matches_rank_above_body_mentions() {
        let idx = idx_with(&[
            ("Mentions.md", "# Mentions\nSomething about qdrant in passing.\n"),
            ("Qdrant.md", "# Qdrant\nVector database.\n"),
        ]);
        let hits = idx.search("qdrant", 10).unwrap();
        assert_eq!(hits[0].path, "Qdrant.md");
        assert!(hits[1].snippet.contains("\u{2}qdrant\u{3}"));
    }

    #[test]
    fn prefix_and_diacritic_insensitive() {
        let idx = idx_with(&[("c.md", "Notes from the café about embeddings")]);
        assert_eq!(idx.search("embed", 5).unwrap().len(), 1);
        assert_eq!(idx.search("cafe", 5).unwrap().len(), 1);
    }

    #[test]
    fn task_filters_and_ordering() {
        let idx = idx_with(&[(
            "Projects/P/t.md",
            "- [ ] later 📅 2026-12-20\n- [ ] urgent 📅 2026-12-01 ⏫\n- [x] done 📅 2026-11-01\n- [ ] someday\n",
        )]);
        let open: Vec<_> = idx
            .tasks(&TaskFilter { open_only: true, ..Default::default() })
            .unwrap()
            .into_iter()
            .map(|t| t.text)
            .collect();
        assert_eq!(open, vec!["urgent", "later", "someday"]);
        let due = idx
            .tasks(&TaskFilter { open_only: true, due_before: Some("2026-12-05".into()), ..Default::default() })
            .unwrap();
        assert_eq!(due.len(), 1);
        let scoped = idx.tasks(&TaskFilter { path_prefix: Some("Projects/P".into()), ..Default::default() }).unwrap();
        assert_eq!(scoped.len(), 4);
        assert!(
            idx.tasks(&TaskFilter { path_prefix: Some("Projects/Q".into()), ..Default::default() }).unwrap().is_empty()
        );
    }

    #[test]
    fn frontmatter_is_not_searchable_body_text() {
        let idx = idx_with(&[("n.md", "---\nsecret_key: zebra\n---\n# Note\nbody\n")]);
        assert!(idx.search("zebra", 5).unwrap().is_empty());
    }
}
