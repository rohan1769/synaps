//! Derived, rebuildable SQLite index of a vault (data-model tier T4).
//!
//! The vault's Markdown files are the source of truth; this database is a fast, queryable
//! projection of them. Deleting it loses nothing: [`reindex`] rebuilds it.
//!
//! Each note is replaced in **one transaction** (delete its rows, insert fresh ones), so a crash
//! mid-index never leaves a half-indexed note, and indexing the same content twice is a no-op.

pub mod activity;
pub mod decisions;
pub mod graph;
pub mod home;
pub mod journal;
pub mod ops;
pub mod organize;
pub mod para;
mod query;
mod schema;
pub mod search;
pub mod session;
pub mod templates;

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, params};
use synapse_core::{ContentHash, VaultPath};
use synapse_markdown::parse::{LinkKind, TaskStatus};
use synapse_markdown::{LinkResolver, PARSER_VERSION, ParsedNote, parse_note};
use synapse_vault::{Scanner, Vault};

pub use activity::{Activity, DailyRef, DoneTask, NoteActivity};
pub use decisions::{DECISION_STATUSES, DecisionSummary};
pub use graph::{Graph, GraphEdge, GraphFilter, GraphNode};
pub use home::{HomeOverview, RecentNote};
pub use journal::{CaptureKind, InboxItem, LocalNow};
pub use ops::{OpError, PlannedEdit, RenameOutcome, RenamePlan};
pub use organize::{ArchiveOverview, ArchivedArea, ArchivedNote, ResourceItem, TimelineEvent};
pub use para::{AreaSummary, Member, PROJECT_STATUSES, ProjectOverview, ProjectSummary, TaskWithProject};
pub use query::{Backlink, DocumentRow, HIGHLIGHT_END, HIGHLIGHT_START, TaskFilter, TaskRow, UnresolvedLink};
pub use search::{SearchFacets, SearchFilter, SearchHit, parse_query};
pub use session::{OpenError, VaultSession, app_data_root, vault_data_dir};
pub use templates::{TEMPLATES_DIR, TemplateInfo};

#[derive(Debug, thiserror::Error)]
pub enum IndexError {
    #[error("database: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("migration: {0}")]
    Migration(#[from] rusqlite_migration::Error),
    #[error("vault: {0}")]
    Vault(#[from] synapse_vault::VaultError),
    #[error("serialisation: {0}")]
    Json(#[from] serde_json::Error),
}

pub type Result<T> = std::result::Result<T, IndexError>;

pub struct Index {
    conn: Connection,
}

/// What a [`reindex`] pass did.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ReindexReport {
    pub indexed: usize,
    pub unchanged: usize,
    pub removed: usize,
    pub errors: Vec<(String, String)>,
    pub unresolved_links: usize,
    /// Paths that changed on disk since the previous scan (added, modified, removed) plus any
    /// (re)indexed in this pass. Includes files Synapse itself wrote and already indexed, so UIs
    /// listening for changes (Inbox, file tree) always hear about new files.
    pub changed: Vec<VaultPath>,
}

impl Index {
    /// Open (creating and migrating if needed) the index database at `path`.
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
        }
        Self::init(Connection::open(path)?)
    }

    pub fn open_in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(mut conn: Connection) -> Result<Self> {
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?; // derived data: speed over fsync-per-commit
        conn.pragma_update(None, "foreign_keys", "ON")?;
        schema::migrations().to_latest(&mut conn)?;
        Ok(Self { conn })
    }

    pub(crate) fn conn(&self) -> &Connection {
        &self.conn
    }

    /// Hash and parser version currently indexed for `path`, if any.
    pub fn indexed_state(&self, path: &VaultPath) -> Result<Option<(String, u32)>> {
        Ok(self
            .conn
            .query_row("SELECT content_hash, parser_version FROM documents WHERE path = ?1", [path.as_str()], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .optional()?)
    }

    /// `indexed_state` for every document at once (path → (hash, parser version)).
    pub fn all_indexed_states(&self) -> Result<std::collections::HashMap<String, (String, u32)>> {
        let mut st = self.conn.prepare("SELECT path, content_hash, parser_version FROM documents")?;
        let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, (r.get(1)?, r.get(2)?))))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Replace everything indexed for one Markdown note.
    pub fn upsert_note(&mut self, path: &VaultPath, text: &str, hash: ContentHash) -> Result<()> {
        let note = parse_note(text);
        let body = &text[byte_offset_of_line(text, note.body_start_line)..];
        let tx = self.conn.transaction()?;
        delete_doc(&tx, path)?;
        insert_note(&tx, path, &note, body, hash, text.len() as u64)?;
        tx.commit()?;
        Ok(())
    }

    /// Record a non-Markdown file (so links/embeds to it resolve).
    pub fn upsert_attachment(&mut self, path: &VaultPath, hash: ContentHash, size: u64) -> Result<()> {
        let tx = self.conn.transaction()?;
        delete_doc(&tx, path)?;
        tx.execute(
            "INSERT INTO documents (path, doc_id, kind, note_type, title, content_hash, size, properties,
                                    frontmatter_error, parser_version, indexed_at)
             VALUES (?1, ?2, 'attachment', NULL, ?3, ?4, ?5, NULL, NULL, ?6, ?7)",
            params![
                path.as_str(),
                format!("hash:{hash}"),
                path.file_name(),
                hash.to_hex(),
                size as i64,
                PARSER_VERSION,
                now_ms()
            ],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn remove(&mut self, path: &VaultPath) -> Result<()> {
        let tx = self.conn.transaction()?;
        delete_doc(&tx, path)?;
        tx.commit()?;
        Ok(())
    }

    /// Resolve every link against the current set of documents. Run after a batch of changes:
    /// adding or removing a file can change what *other* notes' links point to.
    pub fn relink(&mut self) -> Result<usize> {
        self.relink_where(None)
    }

    /// Resolve links (all of them, or only those written in `from`).
    pub(crate) fn relink_where(&mut self, from: Option<&str>) -> Result<usize> {
        let resolver = self.link_resolver()?;
        let tx = self.conn.transaction()?;
        let rows: Vec<(i64, String, String)> = tx
            .prepare(
                "SELECT rowid, path, target_raw FROM links WHERE kind != 'external' AND (?1 IS NULL OR path = ?1)",
            )?
            .query_map([from], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let mut unresolved = 0;
        {
            let mut upd = tx.prepare("UPDATE links SET target_path = ?1 WHERE rowid = ?2")?;
            for (rowid, from, target) in rows {
                let resolved = VaultPath::new(&from).ok().and_then(|f| resolver.resolve(&target, &f));
                if resolved.is_none() {
                    unresolved += 1;
                }
                upd.execute(params![resolved.as_ref().map(VaultPath::as_str), rowid])?;
            }
        }
        tx.commit()?;
        Ok(unresolved)
    }

    /// Index one Markdown file right now (after Synapse itself saved it), then re-resolve links.
    /// The next scan will see the same hash and skip it.
    pub fn reindex_note(&mut self, path: &VaultPath, text: &str, hash: ContentHash) -> Result<()> {
        let before = self.aliases_of(path)?;
        self.upsert_note(path, text, hash)?;
        // Same note names as before (the usual autosave): only this note's own links can change.
        // A new note or changed aliases can change what other notes' links resolve to.
        if before.is_some() && before == self.aliases_of(path)? {
            self.relink_where(Some(path.as_str()))?;
        } else {
            self.relink()?;
        }
        Ok(())
    }

    /// Number of links whose target doesn't exist.
    pub fn unresolved_count(&self) -> Result<usize> {
        let n: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM links WHERE kind != 'external' AND target_path IS NULL",
            [],
            |r| r.get(0),
        )?;
        Ok(n as usize)
    }

    /// The note's aliases, or `None` if it isn't indexed.
    pub(crate) fn aliases_of(&self, path: &VaultPath) -> Result<Option<Vec<String>>> {
        let exists: bool =
            self.conn
                .query_row("SELECT EXISTS(SELECT 1 FROM documents WHERE path = ?1)", [path.as_str()], |r| r.get(0))?;
        if !exists {
            return Ok(None);
        }
        let mut st = self.conn.prepare_cached("SELECT alias FROM aliases WHERE path = ?1 ORDER BY alias")?;
        Ok(Some(st.query_map([path.as_str()], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?))
    }

    /// Documents with no recorded modification time.
    pub fn paths_missing_mtime(&self) -> Result<Vec<VaultPath>> {
        let mut st = self.conn.prepare("SELECT path FROM documents WHERE mtime IS NULL")?;
        let rows: Vec<String> = st.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        Ok(rows.into_iter().filter_map(|p| VaultPath::new(&p).ok()).collect())
    }

    /// Record file modification times (unix ms).
    pub fn set_mtimes(&mut self, items: &[(VaultPath, i64)]) -> Result<()> {
        if items.is_empty() {
            return Ok(());
        }
        let tx = self.conn.transaction()?;
        {
            let mut st = tx.prepare_cached("UPDATE documents SET mtime = ?2 WHERE path = ?1")?;
            for (p, ms) in items {
                st.execute(params![p.as_str(), ms])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// A resolver over every indexed file and alias (Obsidian link-resolution rules).
    pub fn link_resolver(&self) -> Result<LinkResolver> {
        let mut resolver = LinkResolver::new();
        let mut docs = self.conn.prepare("SELECT path FROM documents")?;
        let mut aliases = self.conn.prepare("SELECT alias FROM aliases WHERE path = ?1")?;
        let paths: Vec<String> = docs.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        for p in paths {
            let a: Vec<String> = aliases.query_map([&p], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
            if let Ok(vp) = VaultPath::new(&p) {
                resolver.add(vp, &a);
            }
        }
        Ok(resolver)
    }

    /// Drop every derived row (used before a full rebuild).
    pub fn clear(&mut self) -> Result<()> {
        self.conn.execute_batch("DELETE FROM documents; DELETE FROM notes_fts;")?;
        Ok(())
    }
}

fn delete_doc(tx: &rusqlite::Transaction<'_>, path: &VaultPath) -> rusqlite::Result<()> {
    tx.execute(
        "DELETE FROM notes_fts WHERE rowid = (SELECT fts_rowid FROM documents WHERE path = ?1)",
        [path.as_str()],
    )?;
    tx.execute("DELETE FROM documents WHERE path = ?1", [path.as_str()])?; // children cascade
    Ok(())
}

fn insert_note(
    tx: &rusqlite::Transaction<'_>,
    path: &VaultPath,
    n: &ParsedNote,
    body: &str,
    hash: ContentHash,
    size: u64,
) -> Result<()> {
    let title = n
        .properties
        .get("title")
        .and_then(|v| v.as_str())
        .map(str::to_owned)
        .unwrap_or_else(|| path.file_stem().to_owned());
    let doc_id = n.id.clone().unwrap_or_else(|| format!("path:{path}"));
    tx.execute(
        "INSERT INTO documents (path, doc_id, kind, note_type, title, content_hash, size, properties,
                                frontmatter_error, parser_version, indexed_at)
         VALUES (?1, ?2, 'markdown', ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![
            path.as_str(),
            doc_id,
            n.note_type,
            title,
            hash.to_hex(),
            size as i64,
            serde_json::to_string(&n.properties)?,
            n.frontmatter_error,
            PARSER_VERSION,
            now_ms()
        ],
    )?;
    let mut s = tx.prepare_cached("INSERT INTO aliases (path, alias) VALUES (?1, ?2)")?;
    for a in &n.aliases {
        s.execute(params![path.as_str(), a])?;
    }
    let mut s = tx.prepare_cached(
        "INSERT INTO headings (path, ord, level, text, line, heading_path) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    )?;
    for (i, h) in n.headings.iter().enumerate() {
        s.execute(params![path.as_str(), i as i64, h.level, h.text, h.line as i64, serde_json::to_string(&h.path)?])?;
    }
    let mut s = tx.prepare_cached(
        "INSERT INTO links (path, ord, kind, target_raw, anchor, label, line, property)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
    )?;
    for (i, l) in n.links.iter().enumerate() {
        s.execute(params![
            path.as_str(),
            i as i64,
            link_kind(l.kind),
            l.target,
            l.anchor,
            l.label,
            l.line as i64,
            l.property
        ])?;
    }
    let mut s = tx.prepare_cached("INSERT INTO tags (path, tag, line) VALUES (?1, ?2, ?3)")?;
    for t in &n.tags {
        s.execute(params![path.as_str(), t.name, t.line.map(|l| l as i64)])?;
    }
    let mut s = tx.prepare_cached(
        "INSERT INTO tasks (path, line, status, symbol, text, due, scheduled, start, done, priority, recurrence,
                            block_id, depth, heading_path)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
    )?;
    for t in &n.tasks {
        s.execute(params![
            path.as_str(),
            t.line as i64,
            task_status(t.status),
            t.symbol.to_string(),
            t.text,
            t.meta.due,
            t.meta.scheduled,
            t.meta.start,
            t.meta.done,
            t.meta.priority,
            t.meta.recurrence,
            t.block_id,
            t.depth as i64,
            serde_json::to_string(&t.heading_path)?
        ])?;
    }
    let mut s = tx.prepare_cached("INSERT INTO block_ids (path, block_id, line) VALUES (?1, ?2, ?3)")?;
    for b in &n.block_ids {
        s.execute(params![path.as_str(), b.id, b.line as i64])?;
    }
    let mut s = tx.prepare_cached("INSERT INTO inline_fields (path, key, value, line) VALUES (?1, ?2, ?3, ?4)")?;
    for f in &n.inline_fields {
        s.execute(params![path.as_str(), f.key, f.value, f.line as i64])?;
    }
    let headings = n.headings.iter().map(|h| h.text.as_str()).collect::<Vec<_>>().join("\n");
    let tags = n.tags.iter().map(|t| t.name.as_str()).collect::<Vec<_>>().join(" ");
    tx.execute(
        "INSERT INTO notes_fts (path, title, headings, body, tags) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![path.as_str(), title, headings, body, tags],
    )?;
    tx.execute("UPDATE documents SET fts_rowid = last_insert_rowid() WHERE path = ?1", [path.as_str()])?;
    Ok(())
}

pub(crate) fn link_kind(k: LinkKind) -> &'static str {
    match k {
        LinkKind::Wiki => "wiki",
        LinkKind::WikiEmbed => "wiki_embed",
        LinkKind::Markdown => "markdown",
        LinkKind::MarkdownEmbed => "markdown_embed",
        LinkKind::Property => "property",
        LinkKind::External => "external",
    }
}

pub(crate) fn task_status(s: TaskStatus) -> &'static str {
    match s {
        TaskStatus::Todo => "todo",
        TaskStatus::InProgress => "in_progress",
        TaskStatus::Done => "done",
        TaskStatus::Cancelled => "cancelled",
        TaskStatus::Deferred => "deferred",
        TaskStatus::Other => "other",
    }
}

fn byte_offset_of_line(text: &str, line: usize) -> usize {
    if line <= 1 {
        return 0;
    }
    text.match_indices('\n').nth(line - 2).map_or(text.len(), |(i, _)| i + 1)
}

fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

/// Bring the index in line with the vault: scan for changes, (re)index changed files, drop
/// removed ones, then re-resolve links. Files whose hash and parser version are already indexed
/// are skipped, so this is cheap to call often and idempotent.
pub fn reindex(vault: &Vault, scanner: &mut Scanner, index: &mut Index) -> Result<ReindexReport> {
    let diff = scanner.scan(vault)?;
    let mut report = ReindexReport { errors: diff.errors.clone(), ..Default::default() };
    for path in &diff.removed {
        index.remove(path)?;
        report.removed += 1;
        report.changed.push(path.clone());
    }
    // Consider every known file (not only the diff), so a fresh/emptied DB or a parser upgrade
    // is caught up even when the scanner's own state says nothing changed.
    let files: Vec<(VaultPath, ContentHash, u64)> =
        scanner.files().iter().map(|(p, e)| (p.clone(), e.hash, e.size)).collect();
    // Re-resolving every link is O(links); only needed when the set of names changed
    // (a file added or removed, or aliases edited). Otherwise just the edited notes' own links.
    let mut names_changed = !diff.removed.is_empty();
    let mut edited: Vec<VaultPath> = vec![];
    let states = index.all_indexed_states()?; // one query instead of one per file
    for (path, hash, size) in files {
        if states.get(path.as_str()).is_some_and(|(h, v)| *v == PARSER_VERSION && *h == hash.to_hex()) {
            report.unchanged += 1;
            continue;
        }
        let aliases_before = index.aliases_of(&path)?;
        let res = if path.is_markdown() {
            vault.read(&path).map_err(IndexError::from).and_then(|f| {
                let text = String::from_utf8_lossy(&f.bytes);
                index.upsert_note(&path, &text, f.hash)
            })
        } else {
            index.upsert_attachment(&path, hash, size)
        };
        match res {
            Ok(()) => {
                report.indexed += 1;
                report.changed.push(path.clone());
                if aliases_before.is_none() || aliases_before != index.aliases_of(&path)? {
                    names_changed = true;
                } else {
                    edited.push(path.clone());
                }
            }
            Err(e) => {
                names_changed = true; // be safe: the document may be half-gone
                report.errors.push((path.to_string(), e.to_string()));
            }
        }
    }
    if names_changed {
        report.unresolved_links = index.relink()?;
    } else {
        for p in &edited {
            index.relink_where(Some(p.as_str()))?;
        }
        report.unresolved_links = index.unresolved_count()?;
    }
    // file modification times for everything that is new or changed (cheap, one UPDATE each)
    let removed: std::collections::HashSet<&VaultPath> = diff.removed.iter().collect();
    let mtimes: Vec<(VaultPath, i64)> = report
        .changed
        .iter()
        .chain(diff.added.iter())
        .chain(diff.modified.iter())
        .filter(|p| !removed.contains(p))
        .filter_map(|p| scanner.files().get(p).map(|e| (p.clone(), (e.mtime_ns / 1_000_000) as i64)))
        .collect();
    index.set_mtimes(&mtimes)?;
    // backfill documents indexed before mtimes were recorded (schema v1 → v2 upgrade)
    let missing: Vec<(VaultPath, i64)> = index
        .paths_missing_mtime()?
        .into_iter()
        .filter_map(|p| scanner.files().get(&p).map(|e| (p, (e.mtime_ns / 1_000_000) as i64)))
        .collect();
    index.set_mtimes(&missing)?;
    report.changed.extend(diff.added.iter().cloned());
    report.changed.extend(diff.modified.iter().cloned());
    report.changed.sort();
    report.changed.dedup();
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use synapse_vault::{Expect, IgnoreRules};

    fn fixture() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/obsidian-compat")
    }

    /// Copy the fixture vault into a temp dir so tests can modify it.
    fn temp_vault() -> (tempfile::TempDir, tempfile::TempDir, Vault) {
        let root = tempfile::tempdir().unwrap();
        for entry in walk(&fixture()) {
            let rel = entry.strip_prefix(fixture()).unwrap();
            let dst = root.path().join(rel);
            std::fs::create_dir_all(dst.parent().unwrap()).unwrap();
            std::fs::copy(&entry, dst).unwrap();
        }
        let data = tempfile::tempdir().unwrap();
        let vault = Vault::open(root.path(), data.path(), false).unwrap();
        (root, data, vault)
    }

    fn walk(dir: &Path) -> Vec<std::path::PathBuf> {
        let mut out = vec![];
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() { out.extend(walk(&p)) } else { out.push(p) }
        }
        out
    }

    fn dump(index: &Index) -> Vec<String> {
        // a canonical text dump of all derived rows (minus timestamps) for equality checks
        let mut out = vec![];
        for (table, cols) in [
            ("documents", "path, doc_id, kind, note_type, title, content_hash, properties, frontmatter_error"),
            ("links", "path, ord, kind, target_raw, anchor, line, target_path"),
            ("tags", "path, tag, line"),
            ("tasks", "path, line, status, text, due, priority"),
            ("headings", "path, ord, text, line"),
            ("notes_fts", "path, title, tags"),
        ] {
            let sql = format!("SELECT {cols} FROM {table} ORDER BY 1, 2, 3");
            let mut st = index.conn().prepare(&sql).unwrap();
            let n = st.column_count();
            let rows = st
                .query_map([], |r| {
                    Ok((0..n).map(|i| format!("{:?}", r.get_ref(i).unwrap())).collect::<Vec<_>>().join("|"))
                })
                .unwrap();
            out.extend(rows.map(|r| format!("{table}: {}", r.unwrap())));
        }
        out
    }

    #[test]
    fn indexes_fixture_and_resolves_links() {
        let (_r, _d, vault) = temp_vault();
        let mut idx = Index::open_in_memory().unwrap();
        let mut scanner = Scanner::new(IgnoreRules::default());
        let rep = reindex(&vault, &mut scanner, &mut idx).unwrap();
        assert_eq!(rep.indexed, 8); // 7 notes + 1 attachment
        assert_eq!(rep.unresolved_links, 1); // [[Missing Note]]
        let back = idx.backlinks(&VaultPath::new("Projects/Synapse/Synapse.md").unwrap()).unwrap();
        assert_eq!(back.len(), 5);
    }

    #[test]
    fn reindex_is_idempotent() {
        let (_r, _d, vault) = temp_vault();
        let mut idx = Index::open_in_memory().unwrap();
        let mut scanner = Scanner::new(IgnoreRules::default());
        reindex(&vault, &mut scanner, &mut idx).unwrap();
        let before = dump(&idx);
        let rep = reindex(&vault, &mut scanner, &mut idx).unwrap();
        assert_eq!((rep.indexed, rep.unchanged), (0, 8));
        assert_eq!(dump(&idx), before);
    }

    #[test]
    fn rebuild_from_scratch_equals_incremental() {
        let (_r, _d, vault) = temp_vault();
        let mut inc = Index::open_in_memory().unwrap();
        let mut scanner = Scanner::new(IgnoreRules::default());
        reindex(&vault, &mut scanner, &mut inc).unwrap();
        // a sequence of edits, indexed incrementally
        let p = VaultPath::new("Areas/Engineering.md").unwrap();
        let f = vault.read(&p).unwrap();
        vault
            .write_text(
                &p,
                "---\ntype: area\n---\n# Engineering\nNow links [[Vector DB]] #infra\n",
                Expect::Hash(f.hash),
            )
            .unwrap();
        vault
            .write_text(&VaultPath::new("New note.md").unwrap(), "# New\n- [ ] task 📅 2026-12-24\n", Expect::Absent)
            .unwrap();
        std::fs::remove_file(vault.fs_path(&VaultPath::new("Inbox/broken frontmatter.md").unwrap())).unwrap();
        reindex(&vault, &mut scanner, &mut inc).unwrap();

        let mut fresh = Index::open_in_memory().unwrap();
        reindex(&vault, &mut Scanner::new(IgnoreRules::default()), &mut fresh).unwrap();
        assert_eq!(dump(&inc), dump(&fresh));
    }

    #[test]
    fn deleting_a_target_makes_links_unresolved_and_restoring_fixes_them() {
        let (_r, _d, vault) = temp_vault();
        let mut idx = Index::open_in_memory().unwrap();
        let mut scanner = Scanner::new(IgnoreRules::default());
        reindex(&vault, &mut scanner, &mut idx).unwrap();
        let eng = vault.fs_path(&VaultPath::new("Areas/Engineering.md").unwrap());
        let saved = std::fs::read(&eng).unwrap();
        std::fs::remove_file(&eng).unwrap();
        assert_eq!(reindex(&vault, &mut scanner, &mut idx).unwrap().unresolved_links, 3);
        std::fs::write(&eng, saved).unwrap();
        assert_eq!(reindex(&vault, &mut scanner, &mut idx).unwrap().unresolved_links, 1);
    }

    #[test]
    fn files_already_indexed_by_synapse_are_still_reported_as_changed() {
        // Synapse writes + indexes a capture itself; the next scan must still report it so the UI
        // (Inbox, file tree) refreshes. Regression test for a delayed-Inbox bug.
        let (_r, _d, vault) = temp_vault();
        let mut idx = Index::open_in_memory().unwrap();
        let mut scanner = Scanner::new(IgnoreRules::default());
        reindex(&vault, &mut scanner, &mut idx).unwrap();
        let p = VaultPath::new("Inbox/new capture.md").unwrap();
        let h = vault.write_text(&p, "---\ntype: inbox\n---\nhello\n", Expect::Absent).unwrap();
        idx.reindex_note(&p, "---\ntype: inbox\n---\nhello\n", h).unwrap();
        let rep = reindex(&vault, &mut scanner, &mut idx).unwrap();
        assert_eq!(rep.indexed, 0, "nothing to re-parse");
        assert!(rep.changed.contains(&p), "but the new file is reported: {:?}", rep.changed);
        assert!(reindex(&vault, &mut scanner, &mut idx).unwrap().changed.is_empty());
    }

    #[test]
    fn on_disk_database_survives_reopen() {
        let (_r, data, vault) = temp_vault();
        let db = data.path().join("synapse.db");
        let mut scanner = Scanner::new(IgnoreRules::default());
        {
            let mut idx = Index::open(&db).unwrap();
            reindex(&vault, &mut scanner, &mut idx).unwrap();
        }
        let mut idx = Index::open(&db).unwrap();
        assert_eq!(reindex(&vault, &mut scanner, &mut idx).unwrap().indexed, 0);
        assert!(!idx.search("qdrant", 10).unwrap().is_empty());
    }
}
