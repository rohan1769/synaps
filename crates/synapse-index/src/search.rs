//! Keyword search with filters (FR-50): type, folder, project, tag and modification date.
//!
//! * Filters can be given as a [`SearchFilter`] (UI controls) and/or typed into the query
//!   (`#tag`, `tag:x`, `type:decision`, `in:Folder` or `path:Folder`); both are combined with AND.
//! * With words, results are BM25-ranked (title and headings weigh more than the body).
//!   Without words, the filters alone list matching notes, most recently modified first.
//! * Project membership follows the same rules as project pages: the project note itself,
//!   a `project:`/`projects:` link to it, or living inside its folder (`Projects/X/X.md`).
//! * Tags match nested tags too (`#area` finds `#area/health`), case-insensitively.

use rusqlite::types::Value;
use serde::Serialize;

use crate::query::to_fts_query;
use crate::{Index, Result};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SearchFilter {
    /// Note types (`note` = untyped); any of them.
    pub types: Vec<String>,
    /// Folder (vault-relative, no trailing slash); includes subfolders.
    pub folder: Option<String>,
    /// Project note path.
    pub project: Option<String>,
    /// Tags without `#`; all of them must be present.
    pub tags: Vec<String>,
    /// File modification time window, unix ms (inclusive start, exclusive end).
    pub modified_after: Option<i64>,
    pub modified_before: Option<i64>,
}

impl SearchFilter {
    pub fn is_empty(&self) -> bool {
        self.types.is_empty()
            && self.folder.is_none()
            && self.project.is_none()
            && self.tags.is_empty()
            && self.modified_after.is_none()
            && self.modified_before.is_none()
    }
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct SearchHit {
    pub path: String,
    pub title: String,
    /// Matching excerpt; each match is wrapped in [`crate::HIGHLIGHT_START`] … [`crate::HIGHLIGHT_END`].
    /// Empty when searching by filters only.
    pub snippet: String,
    /// BM25 score (lower is better; already sorted). 0 for filter-only listings.
    pub score: f64,
    pub note_type: Option<String>,
    /// Unix ms.
    pub mtime: Option<i64>,
}

/// Split typed filter operators out of a query: returns the remaining free text and the filters.
pub fn parse_query(input: &str) -> (String, SearchFilter) {
    let mut f = SearchFilter::default();
    let mut words: Vec<&str> = vec![];
    let mut in_quote = false;
    for token in input.split_whitespace() {
        // never treat text inside a quoted phrase as an operator
        let quotes = token.matches('"').count();
        if in_quote || quotes > 0 {
            words.push(token);
            if quotes % 2 == 1 {
                in_quote = !in_quote;
            }
            continue;
        }
        let lower = token.to_lowercase();
        let value = |prefix: &str| token[prefix.len()..].trim_matches('/').to_owned();
        if let Some(tag) = token.strip_prefix('#').filter(|t| !t.is_empty() && !t.starts_with('#')) {
            f.tags.push(tag.trim_end_matches(|c: char| ",.;".contains(c)).to_owned());
        } else if lower.starts_with("tag:") && token.len() > 4 {
            f.tags.push(value("tag:").trim_start_matches('#').to_owned());
        } else if lower.starts_with("type:") && token.len() > 5 {
            f.types.push(value("type:").to_lowercase());
        } else if (lower.starts_with("in:") && token.len() > 3) || (lower.starts_with("path:") && token.len() > 5) {
            let v = if lower.starts_with("in:") { value("in:") } else { value("path:") };
            f.folder = Some(v);
        } else {
            words.push(token);
        }
    }
    (words.join(" "), f)
}

/// Escape `%`, `_` and `\` for a `LIKE … ESCAPE '\'` pattern.
fn like_escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_")
}

impl Index {
    /// Keyword search (typed operators in `query` are honoured) without extra filters.
    pub fn search(&self, query: &str, limit: usize) -> Result<Vec<SearchHit>> {
        self.search_filtered(query, &SearchFilter::default(), limit)
    }

    /// Keyword search narrowed by `filter` and any operators typed into `query`.
    pub fn search_filtered(&self, query: &str, filter: &SearchFilter, limit: usize) -> Result<Vec<SearchHit>> {
        let (text, typed) = parse_query(query);
        let mut f = filter.clone();
        f.types.extend(typed.types);
        f.tags.extend(typed.tags);
        if typed.folder.is_some() {
            f.folder = typed.folder;
        }
        let fts = to_fts_query(&text);
        if fts.is_none() && f.is_empty() {
            return Ok(vec![]);
        }

        let mut conds: Vec<String> = vec!["d.kind = 'markdown'".into()];
        let mut args: Vec<Value> = vec![];
        if let Some(q) = &fts {
            conds.push("notes_fts MATCH ?".into());
            args.push(Value::Text(q.clone()));
        }
        if !f.types.is_empty() {
            conds.push(format!("COALESCE(d.note_type, 'note') IN ({})", vec!["?"; f.types.len()].join(", ")));
            args.extend(f.types.iter().map(|t| Value::Text(t.to_lowercase())));
        }
        if let Some(folder) = f.folder.as_deref().map(|s| s.trim_matches('/')).filter(|s| !s.is_empty()) {
            conds.push("d.path LIKE ? ESCAPE '\\'".into());
            args.push(Value::Text(format!("{}/%", like_escape(folder))));
        }
        if let Some(p) = &f.project {
            let mut alts = vec![
                "d.path = ?".to_owned(),
                "EXISTS (SELECT 1 FROM links l WHERE l.path = d.path AND l.kind = 'property'
                         AND l.property IN ('project', 'projects') AND l.target_path = ?)"
                    .to_owned(),
            ];
            args.push(Value::Text(p.clone()));
            args.push(Value::Text(p.clone()));
            // implicit membership: Projects/X/X.md owns everything under Projects/X/
            if let Some((dir, file)) = p.rsplit_once('/')
                && file.trim_end_matches(".md") == dir.rsplit('/').next().unwrap_or(dir)
            {
                alts.push("d.path LIKE ? ESCAPE '\\'".into());
                args.push(Value::Text(format!("{}/%", like_escape(dir))));
            }
            conds.push(format!("({})", alts.join(" OR ")));
        }
        for tag in &f.tags {
            let tag = tag.trim_start_matches('#').trim_matches('/');
            if tag.is_empty() {
                continue;
            }
            conds.push(
                "EXISTS (SELECT 1 FROM tags t WHERE t.path = d.path
                         AND (t.tag = ? COLLATE NOCASE OR t.tag LIKE ? ESCAPE '\\'))"
                    .into(),
            );
            args.push(Value::Text(tag.to_owned()));
            args.push(Value::Text(format!("{}/%", like_escape(tag))));
        }
        if let Some(t) = f.modified_after {
            conds.push("d.mtime >= ?".into());
            args.push(Value::Integer(t));
        }
        if let Some(t) = f.modified_before {
            conds.push("d.mtime < ?".into());
            args.push(Value::Integer(t));
        }
        args.push(Value::Integer(limit as i64));

        let sql = if fts.is_some() {
            format!(
                "SELECT d.path, d.title, snippet(notes_fts, 3, char(2), char(3), '…', 12),
                        bm25(notes_fts, 0.0, 10.0, 5.0, 1.0, 3.0) AS score, d.note_type, d.mtime
                 FROM notes_fts JOIN documents d ON d.fts_rowid = notes_fts.rowid
                 WHERE {} ORDER BY score LIMIT ?",
                conds.join(" AND ")
            )
        } else {
            format!(
                "SELECT d.path, d.title, '', 0.0, d.note_type, d.mtime FROM documents d
                 WHERE {} ORDER BY d.mtime DESC, d.path LIMIT ?",
                conds.join(" AND ")
            )
        };
        let mut st = self.conn().prepare(&sql)?;
        let rows = st.query_map(rusqlite::params_from_iter(args), |r| {
            Ok(SearchHit {
                path: r.get(0)?,
                title: r.get(1)?,
                snippet: r.get(2)?,
                score: r.get(3)?,
                note_type: r.get(4)?,
                mtime: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Values to offer in the filter controls.
    pub fn search_facets(&self) -> Result<SearchFacets> {
        let types: Vec<(String, i64)> = self
            .conn()
            .prepare(
                "SELECT COALESCE(note_type, 'note'), COUNT(*) FROM documents WHERE kind = 'markdown'
                 GROUP BY 1 ORDER BY 2 DESC, 1",
            )?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let mut folders = std::collections::BTreeSet::new();
        let mut st = self.conn().prepare("SELECT path FROM documents WHERE kind = 'markdown'")?;
        for p in st.query_map([], |r| r.get::<_, String>(0))? {
            let p = p?;
            let mut dir = p.as_str();
            while let Some((parent, _)) = dir.rsplit_once('/') {
                if !folders.insert(parent.to_owned()) {
                    break; // its ancestors are already in
                }
                dir = parent;
            }
        }
        let tags: Vec<(String, i64)> = self
            .conn()
            .prepare("SELECT lower(tag), COUNT(DISTINCT path) FROM tags GROUP BY 1 ORDER BY 2 DESC, 1 LIMIT 300")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let projects = self.projects()?.into_iter().map(|p| (p.path, p.title)).collect();
        Ok(SearchFacets { types, folders: folders.into_iter().collect(), projects, tags })
    }
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct SearchFacets {
    /// (type, note count), most common first.
    pub types: Vec<(String, i64)>,
    /// Every folder containing notes, sorted.
    pub folders: Vec<String>,
    /// (project note path, title).
    pub projects: Vec<(String, String)>,
    /// (tag, note count), most used first (top 300).
    pub tags: Vec<(String, i64)>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::VaultSession;

    #[test]
    fn typed_operators_are_split_from_the_words() {
        let (t, f) = parse_query("vector #RAG type:Decision in:Projects/Syn/ \"type:not this\" db");
        assert_eq!(t, "vector \"type:not this\" db");
        assert_eq!(f.tags, ["RAG"]);
        assert_eq!(f.types, ["decision"]);
        assert_eq!(f.folder.as_deref(), Some("Projects/Syn"));
        let (t, f) = parse_query("## heading # #alone tag:#x");
        assert_eq!(t, "## heading #");
        assert_eq!(f.tags, ["alone", "x"]);
    }

    fn session() -> (tempfile::TempDir, VaultSession) {
        let root = tempfile::tempdir().unwrap();
        let files = [
            ("Projects/Syn/Syn.md", "---\ntype: project\nstatus: active\n---\n# Syn\nvector store plan\n"),
            ("Projects/Syn/notes.md", "vector notes in the folder #area/health\n"),
            ("Elsewhere.md", "---\nproject: \"[[Syn]]\"\ntype: decision\n---\nvector decision\n"),
            ("Other/Unrelated.md", "vector but unrelated #area\n"),
            ("Other/Deep/Plain.md", "nothing here #misc\n"),
            ("Projects/Synth/x.md", "vector in a similarly named folder\n"),
            ("100%_done.md", "vector with odd name\n"),
        ];
        for (p, t) in files {
            let abs = root.path().join(p);
            std::fs::create_dir_all(abs.parent().unwrap()).unwrap();
            std::fs::write(abs, t).unwrap();
        }
        let mut s = VaultSession::open(root.path(), true).unwrap();
        s.refresh().unwrap();
        (root, s)
    }

    fn paths(hits: Vec<SearchHit>) -> Vec<String> {
        let mut v: Vec<String> = hits.into_iter().map(|h| h.path).collect();
        v.sort();
        v
    }

    #[test]
    fn filters_narrow_results_and_combine() {
        let (_r, s) = session();
        let i = &s.index;
        let proj = SearchFilter { project: Some("Projects/Syn/Syn.md".into()), ..Default::default() };
        assert_eq!(
            paths(i.search_filtered("vector", &proj, 50).unwrap()),
            ["Elsewhere.md", "Projects/Syn/Syn.md", "Projects/Syn/notes.md"],
            "own note + project: link + folder member; not Projects/Synth"
        );
        assert_eq!(paths(i.search("vector type:decision", 50).unwrap()), ["Elsewhere.md"]);
        assert_eq!(
            paths(i.search("vector #area", 50).unwrap()),
            ["Other/Unrelated.md", "Projects/Syn/notes.md"],
            "nested tags match their parent"
        );
        assert_eq!(paths(i.search("#AREA/Health", 50).unwrap()), ["Projects/Syn/notes.md"], "filters alone list notes");
        assert_eq!(paths(i.search("in:Other", 50).unwrap()), ["Other/Deep/Plain.md", "Other/Unrelated.md"]);
        let folder = SearchFilter { folder: Some("Projects/Syn".into()), ..Default::default() };
        assert_eq!(
            i.search_filtered("vector", &folder, 50).unwrap().len(),
            2,
            "Projects/Synth is not inside Projects/Syn"
        );
        let future = SearchFilter { modified_after: Some(i64::MAX - 1), ..Default::default() };
        assert!(i.search_filtered("vector", &future, 50).unwrap().is_empty());
        let past = SearchFilter { modified_before: Some(i64::MAX), types: vec!["note".into()], ..Default::default() };
        assert_eq!(i.search_filtered("vector", &past, 50).unwrap().len(), 4, "untyped notes are type 'note'");
        assert!(i.search("", 50).unwrap().is_empty());
        let hit = &i.search("unrelated", 5).unwrap()[0];
        assert!(hit.snippet.contains('\u{2}') && hit.mtime.is_some());
    }

    #[test]
    fn facets_list_types_folders_projects_tags() {
        let (_r, s) = session();
        let f = s.index.search_facets().unwrap();
        assert_eq!(f.types[0], ("note".to_owned(), 5));
        assert!(f.folders.contains(&"Other".to_owned()) && f.folders.contains(&"Other/Deep".to_owned()));
        assert_eq!(f.projects, [("Projects/Syn/Syn.md".to_owned(), "Syn".to_owned())]);
        assert!(f.tags.iter().any(|(t, n)| t == "area" && *n == 1));
    }
}
