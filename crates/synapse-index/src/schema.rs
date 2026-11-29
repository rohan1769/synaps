//! Schema migrations. Forward-only and numbered (`PRAGMA user_version`).
//!
//! Everything in this database is **derived** (data-model tier T4): if a migration ever fails,
//! the safe fallback is to delete the file and rebuild from the vault.

use rusqlite_migration::{M, Migrations};

pub fn migrations() -> Migrations<'static> {
    Migrations::new(vec![M::up(V1), M::up(V2), M::up(V3)])
}

const V1: &str = r#"
CREATE TABLE documents (
    path              TEXT PRIMARY KEY,
    doc_id            TEXT NOT NULL,          -- frontmatter `id` or 'path:' || path (provisional)
    kind              TEXT NOT NULL,          -- markdown | attachment
    note_type         TEXT,                   -- frontmatter `type` (markdown only)
    title             TEXT NOT NULL,
    content_hash      TEXT NOT NULL,
    size              INTEGER NOT NULL,
    properties        TEXT,                   -- JSON object
    frontmatter_error TEXT,
    parser_version    INTEGER NOT NULL,
    indexed_at        INTEGER NOT NULL        -- unix ms
) STRICT;
CREATE INDEX documents_doc_id ON documents(doc_id);
CREATE INDEX documents_type ON documents(note_type);

CREATE TABLE aliases (
    path  TEXT NOT NULL REFERENCES documents(path) ON DELETE CASCADE,
    alias TEXT NOT NULL
) STRICT;
CREATE INDEX aliases_path ON aliases(path);

CREATE TABLE headings (
    path         TEXT NOT NULL REFERENCES documents(path) ON DELETE CASCADE,
    ord          INTEGER NOT NULL,
    level        INTEGER NOT NULL,
    text         TEXT NOT NULL,
    line         INTEGER NOT NULL,
    heading_path TEXT NOT NULL              -- JSON array
) STRICT;
CREATE INDEX headings_path ON headings(path);

CREATE TABLE links (
    path        TEXT NOT NULL REFERENCES documents(path) ON DELETE CASCADE,
    ord         INTEGER NOT NULL,
    kind        TEXT NOT NULL,              -- wiki | wiki_embed | markdown | markdown_embed | property | external
    target_raw  TEXT NOT NULL,
    anchor      TEXT,
    label       TEXT,
    line        INTEGER NOT NULL,
    property    TEXT,
    target_path TEXT                        -- resolved target (NULL = unresolved or external)
) STRICT;
CREATE INDEX links_path ON links(path);
CREATE INDEX links_target ON links(target_path);

CREATE TABLE tags (
    path TEXT NOT NULL REFERENCES documents(path) ON DELETE CASCADE,
    tag  TEXT NOT NULL,                     -- as written, without '#'
    line INTEGER                            -- NULL for frontmatter tags
) STRICT;
CREATE INDEX tags_tag ON tags(tag COLLATE NOCASE);
CREATE INDEX tags_path ON tags(path);

CREATE TABLE tasks (
    path         TEXT NOT NULL REFERENCES documents(path) ON DELETE CASCADE,
    line         INTEGER NOT NULL,
    status       TEXT NOT NULL,             -- todo | in_progress | done | cancelled | deferred | other
    symbol       TEXT NOT NULL,
    text         TEXT NOT NULL,
    due          TEXT,
    scheduled    TEXT,
    start        TEXT,
    done         TEXT,
    priority     TEXT,
    recurrence   TEXT,
    block_id     TEXT,
    depth        INTEGER NOT NULL,
    heading_path TEXT NOT NULL              -- JSON array
) STRICT;
CREATE INDEX tasks_path ON tasks(path);
CREATE INDEX tasks_status_due ON tasks(status, due);

CREATE TABLE block_ids (
    path     TEXT NOT NULL REFERENCES documents(path) ON DELETE CASCADE,
    block_id TEXT NOT NULL,
    line     INTEGER NOT NULL
) STRICT;
CREATE INDEX block_ids_path ON block_ids(path);

CREATE TABLE inline_fields (
    path  TEXT NOT NULL REFERENCES documents(path) ON DELETE CASCADE,
    key   TEXT NOT NULL,
    value TEXT NOT NULL,
    line  INTEGER NOT NULL
) STRICT;
CREATE INDEX inline_fields_path ON inline_fields(path);

-- Note-level keyword search. (Chunk-level FTS for hybrid retrieval arrives with M5.)
CREATE VIRTUAL TABLE notes_fts USING fts5(
    path UNINDEXED, title, headings, body, tags,
    tokenize = 'unicode61 remove_diacritics 2'
);
"#;

/// V2 (M2): file modification time, for "last activity" on projects/areas and timelines.
const V2: &str = r#"
ALTER TABLE documents ADD COLUMN mtime INTEGER;   -- unix ms (file system mtime)
CREATE INDEX documents_mtime ON documents(mtime);
"#;

/// V3 (M2, G-E): find a note's search row by key instead of scanning the FTS table.
/// `path` is UNINDEXED in FTS5, so `DELETE … WHERE path = ?` read every row: re-indexing one
/// note cost O(vault) and a full index O(vault²). The search table is recreated empty and every
/// note is marked stale (`parser_version = 0`), so the next refresh refills it.
const V3: &str = r#"
DROP TABLE notes_fts;
CREATE VIRTUAL TABLE notes_fts USING fts5(
    path UNINDEXED, title, headings, body, tags,
    tokenize = 'unicode61 remove_diacritics 2'
);
ALTER TABLE documents ADD COLUMN fts_rowid INTEGER;   -- rowid of this note's notes_fts row
UPDATE documents SET parser_version = 0 WHERE kind = 'markdown';
"#;

#[cfg(test)]
mod tests {
    #[test]
    fn migrations_are_valid() {
        super::migrations().validate().unwrap();
    }
}
