//! Device-local sync state in SQLite (`<app-data>/vaults/<vault-id>/sync.db`), never synced.
//!
//! * `remote_node`: the remote tree as last seen through the change feed.
//! * `base`: per synced file, what this device last saw as identical on both sides. It is the
//!   heart of three-way reconciliation: "changed" always means "differs from base".
//! * `journal`: remote writes in flight whose effect state alone can't rediscover (see `engine`).
//! * `conflict`: conflicts and automatic merges, for the conflict center.
//!
//! Losing this file loses no knowledge: the next sync is a first-sync union (no deletes).

use std::path::Path;

use rusqlite::{Connection, OptionalExtension, params};
use synapse_core::{ContentHash, VaultPath};

use crate::model::{Cursor, NodeId, RemoteEntry, RemoteId, Rev};

const SCHEMA_VERSION: i64 = 1;

const SCHEMA: &str = r#"
CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE remote_node(
    id TEXT PRIMARY KEY, parent TEXT, name TEXT NOT NULL, is_dir INTEGER NOT NULL,
    hash TEXT, rev TEXT NOT NULL, trashed INTEGER NOT NULL, size INTEGER NOT NULL);
CREATE INDEX remote_node_parent ON remote_node(parent);
CREATE TABLE base(
    node TEXT PRIMARY KEY, path TEXT NOT NULL, local_hash BLOB NOT NULL,
    remote_id TEXT NOT NULL UNIQUE, remote_rev TEXT NOT NULL, remote_hash TEXT);
CREATE TABLE journal(
    id INTEGER PRIMARY KEY, kind TEXT NOT NULL CHECK(kind IN ('create', 'update')),
    node TEXT NOT NULL, path TEXT NOT NULL, remote_id TEXT NOT NULL, local_hash BLOB NOT NULL,
    expected_rev TEXT, at INTEGER NOT NULL);
CREATE TABLE conflict(
    id INTEGER PRIMARY KEY, kind TEXT NOT NULL, path TEXT NOT NULL, copy_path TEXT,
    at INTEGER NOT NULL, status TEXT NOT NULL DEFAULT 'open');
"#;

#[derive(Debug, thiserror::Error)]
pub enum StateError {
    #[error("sync state database: {0}")]
    Sql(#[from] rusqlite::Error),
    #[error("sync state is corrupt: {0}")]
    Corrupt(String),
    #[error("sync state was written by a newer Synapse (schema {0})")]
    TooNew(i64),
}

pub type Result<T> = std::result::Result<T, StateError>;

/// What this device last saw as identical locally and remotely.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BaseRow {
    pub node: NodeId,
    pub path: VaultPath,
    pub local_hash: ContentHash,
    pub remote_id: RemoteId,
    pub remote_rev: Rev,
    pub remote_hash: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JournalKind {
    /// A create with a pre-generated ID that may have reached the server without reaching `base`.
    Create,
    /// A content upload expecting `Rev`. On Drive (emulated CAS) a racing revision may have landed
    /// just before ours; if we crashed before the post-write audit, recovery repeats it.
    Update(Rev),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JournalRow {
    pub id: i64,
    pub kind: JournalKind,
    pub node: NodeId,
    pub path: VaultPath,
    pub remote_id: RemoteId,
    pub local_hash: ContentHash,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConflictRow {
    pub id: i64,
    pub kind: String,
    pub path: VaultPath,
    pub copy_path: Option<VaultPath>,
    pub at: u64,
    pub status: String,
}

pub struct State {
    conn: Connection,
}

impl State {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        // the base and journal must survive power loss (research §4.5)
        conn.pragma_update(None, "synchronous", "FULL")?;
        Self::init(conn)
    }

    /// An in-memory database that lives as long as some connection to `name` is open. The
    /// simulator keeps one "disk" connection per device, so dropping the engine (a crash) loses
    /// exactly the uncommitted transactions.
    #[cfg(feature = "testkit")]
    pub fn open_shared_memory(name: &str) -> Result<Self> {
        use rusqlite::OpenFlags;
        let conn = Connection::open_with_flags(
            format!("file:{name}?mode=memory&cache=shared"),
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE | OpenFlags::SQLITE_OPEN_URI,
        )?;
        Self::init(conn)
    }

    fn init(conn: Connection) -> Result<Self> {
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        let version: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if version > SCHEMA_VERSION {
            return Err(StateError::TooNew(version));
        }
        if version == 0 {
            let tx = conn.unchecked_transaction()?;
            let exists: bool =
                tx.query_row("SELECT count(*) > 0 FROM sqlite_master WHERE type='table' AND name='base'", [], |r| {
                    r.get(0)
                })?;
            if !exists {
                tx.execute_batch(SCHEMA)?;
            }
            tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
            tx.commit()?;
        }
        Ok(Self { conn })
    }

    pub fn read(&self) -> Store<'_> {
        Store { conn: &self.conn }
    }

    /// Forget the change-feed position, so the next cycle lists the whole remote folder.
    pub fn forget_cursor(&mut self) -> Result<()> {
        self.tx(|s| s.delete_meta("cursor"))
    }

    /// Run `f` in one transaction: all of its writes land, or none do.
    pub fn tx<T>(&mut self, f: impl FnOnce(&Store<'_>) -> Result<T>) -> Result<T> {
        let tx = self.conn.transaction()?;
        let out = f(&Store { conn: &tx })?;
        tx.commit()?;
        Ok(out)
    }
}

/// Queries and writes over a connection or an open transaction.
pub struct Store<'c> {
    conn: &'c Connection,
}

fn path_of(s: String) -> rusqlite::Result<VaultPath> {
    VaultPath::new(&s).map_err(|e| rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, e.into()))
}

fn hash_of(b: Vec<u8>) -> rusqlite::Result<ContentHash> {
    let arr: [u8; 32] = b.try_into().map_err(|_| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Blob, "hash must be 32 bytes".into())
    })?;
    Ok(ContentHash::from_bytes(arr))
}

impl Store<'_> {
    pub fn meta(&self, key: &str) -> Result<Option<String>> {
        Ok(self.conn.query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get(0)).optional()?)
    }

    pub fn set_meta(&self, key: &str, value: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO meta(key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [key, value],
        )?;
        Ok(())
    }

    pub fn delete_meta(&self, key: &str) -> Result<()> {
        self.conn.execute("DELETE FROM meta WHERE key = ?1", [key])?;
        Ok(())
    }

    pub fn root(&self) -> Result<Option<RemoteId>> {
        Ok(self.meta("remote_root")?.map(RemoteId))
    }

    pub fn cursor(&self) -> Result<Option<Cursor>> {
        Ok(self.meta("cursor")?.map(Cursor))
    }

    // ---- remote tree ----

    pub fn upsert_remote(&self, e: &RemoteEntry) -> Result<()> {
        self.conn.execute(
            "INSERT INTO remote_node(id, parent, name, is_dir, hash, rev, trashed, size)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(id) DO UPDATE SET parent = excluded.parent, name = excluded.name,
               is_dir = excluded.is_dir, hash = excluded.hash, rev = excluded.rev,
               trashed = excluded.trashed, size = excluded.size",
            params![
                e.id.0,
                e.parent.as_ref().map(|p| &p.0),
                e.name,
                e.is_dir,
                e.hash,
                e.rev.0,
                e.trashed,
                e.size as i64
            ],
        )?;
        Ok(())
    }

    pub fn remove_remote(&self, id: &RemoteId) -> Result<()> {
        self.conn.execute("DELETE FROM remote_node WHERE id = ?1", [&id.0])?;
        Ok(())
    }

    pub fn clear_remote(&self) -> Result<()> {
        self.conn.execute("DELETE FROM remote_node", [])?;
        Ok(())
    }

    pub fn remote_nodes(&self) -> Result<Vec<RemoteEntry>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, parent, name, is_dir, hash, rev, trashed, size FROM remote_node ORDER BY id")?;
        let rows = stmt.query_map([], |r| {
            Ok(RemoteEntry {
                id: RemoteId(r.get(0)?),
                parent: r.get::<_, Option<String>>(1)?.map(RemoteId),
                name: r.get(2)?,
                is_dir: r.get(3)?,
                hash: r.get(4)?,
                rev: Rev(r.get(5)?),
                trashed: r.get(6)?,
                size: r.get::<_, i64>(7)? as u64,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    // ---- base ----

    pub fn put_base(&self, b: &BaseRow) -> Result<()> {
        self.conn.execute(
            "INSERT INTO base(node, path, local_hash, remote_id, remote_rev, remote_hash)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(node) DO UPDATE SET path = excluded.path, local_hash = excluded.local_hash,
               remote_id = excluded.remote_id, remote_rev = excluded.remote_rev, remote_hash = excluded.remote_hash",
            params![
                b.node.0,
                b.path.as_str(),
                b.local_hash.as_bytes().as_slice(),
                b.remote_id.0,
                b.remote_rev.0,
                b.remote_hash
            ],
        )?;
        Ok(())
    }

    pub fn delete_base(&self, node: &NodeId) -> Result<()> {
        self.conn.execute("DELETE FROM base WHERE node = ?1", [&node.0])?;
        Ok(())
    }

    pub fn base_rows(&self) -> Result<Vec<BaseRow>> {
        let mut stmt = self.conn.prepare(
            "SELECT node, path, local_hash, remote_id, remote_rev, remote_hash FROM base ORDER BY path, node",
        )?;
        let rows = stmt.query_map([], base_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn base(&self, node: &NodeId) -> Result<Option<BaseRow>> {
        Ok(self
            .conn
            .query_row(
                "SELECT node, path, local_hash, remote_id, remote_rev, remote_hash FROM base WHERE node = ?1",
                [&node.0],
                base_row,
            )
            .optional()?)
    }

    pub fn base_by_remote(&self, id: &RemoteId) -> Result<Option<BaseRow>> {
        Ok(self
            .conn
            .query_row(
                "SELECT node, path, local_hash, remote_id, remote_rev, remote_hash FROM base WHERE remote_id = ?1",
                [&id.0],
                base_row,
            )
            .optional()?)
    }

    // ---- journal ----

    pub fn add_journal(
        &self,
        kind: &JournalKind,
        node: &NodeId,
        path: &VaultPath,
        remote_id: &RemoteId,
        local_hash: &ContentHash,
        at: u64,
    ) -> Result<i64> {
        let (k, rev) = match kind {
            JournalKind::Create => ("create", None),
            JournalKind::Update(r) => ("update", Some(&r.0)),
        };
        self.conn.execute(
            "INSERT INTO journal(kind, node, path, remote_id, local_hash, expected_rev, at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![k, node.0, path.as_str(), remote_id.0, local_hash.as_bytes().as_slice(), rev, at as i64],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn delete_journal(&self, id: i64) -> Result<()> {
        self.conn.execute("DELETE FROM journal WHERE id = ?1", [id])?;
        Ok(())
    }

    pub fn journal(&self) -> Result<Vec<JournalRow>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, kind, expected_rev, node, path, remote_id, local_hash FROM journal ORDER BY id")?;
        let rows = stmt.query_map([], |r| {
            let kind = match (r.get::<_, String>(1)?.as_str(), r.get::<_, Option<String>>(2)?) {
                ("update", Some(rev)) => JournalKind::Update(Rev(rev)),
                _ => JournalKind::Create,
            };
            Ok(JournalRow {
                id: r.get(0)?,
                kind,
                node: NodeId(r.get(3)?),
                path: path_of(r.get(4)?)?,
                remote_id: RemoteId(r.get(5)?),
                local_hash: hash_of(r.get(6)?)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    // ---- conflicts ----

    pub fn add_conflict(&self, kind: &str, path: &VaultPath, copy: Option<&VaultPath>, at: u64) -> Result<i64> {
        self.conn.execute(
            "INSERT INTO conflict(kind, path, copy_path, at) VALUES (?1, ?2, ?3, ?4)",
            params![kind, path.as_str(), copy.map(|c| c.as_str()), at as i64],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Mark a conflict `open` or `resolved` (the conflict center). Returns `false` if no such row.
    pub fn set_conflict_status(&self, id: i64, status: &str) -> Result<bool> {
        Ok(self.conn.execute("UPDATE conflict SET status = ?2 WHERE id = ?1", params![id, status])? == 1)
    }

    pub fn conflicts(&self) -> Result<Vec<ConflictRow>> {
        let mut stmt = self.conn.prepare("SELECT id, kind, path, copy_path, at, status FROM conflict ORDER BY id")?;
        let rows = stmt.query_map([], |r| {
            Ok(ConflictRow {
                id: r.get(0)?,
                kind: r.get(1)?,
                path: path_of(r.get(2)?)?,
                copy_path: r.get::<_, Option<String>>(3)?.map(path_of).transpose()?,
                at: r.get::<_, i64>(4)? as u64,
                status: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

fn base_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<BaseRow> {
    Ok(BaseRow {
        node: NodeId(r.get(0)?),
        path: path_of(r.get(1)?)?,
        local_hash: hash_of(r.get(2)?)?,
        remote_id: RemoteId(r.get(3)?),
        remote_rev: Rev(r.get(4)?),
        remote_hash: r.get(5)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conflicts_can_be_resolved_from_a_second_connection() {
        let dir = tempfile::tempdir().unwrap();
        let mut engine_side = State::open(&dir.path().join("sync.db")).unwrap();
        let p = VaultPath::new("a.md").unwrap();
        let id = engine_side.tx(|s| s.add_conflict("edit_edit", &p, None, 1)).unwrap();
        let ui_side = State::open(&dir.path().join("sync.db")).unwrap();
        assert!(ui_side.read().set_conflict_status(id, "resolved").unwrap());
        assert!(!ui_side.read().set_conflict_status(id + 100, "resolved").unwrap());
        assert_eq!(engine_side.read().conflicts().unwrap()[0].status, "resolved");
    }

    #[test]
    fn base_round_trip_and_transactions_roll_back() {
        let dir = tempfile::tempdir().unwrap();
        let mut st = State::open(&dir.path().join("sync.db")).unwrap();
        let row = BaseRow {
            node: NodeId("n1".into()),
            path: VaultPath::new("a/b.md").unwrap(),
            local_hash: ContentHash::of(b"x"),
            remote_id: RemoteId("r1".into()),
            remote_rev: Rev("1".into()),
            remote_hash: Some("h".into()),
        };
        st.tx(|s| s.put_base(&row)).unwrap();
        assert_eq!(st.read().base_rows().unwrap(), vec![row.clone()]);
        let failed: Result<()> = st.tx(|s| {
            s.delete_base(&row.node)?;
            Err(StateError::Corrupt("simulated failure".into()))
        });
        assert!(failed.is_err());
        assert_eq!(st.read().base(&row.node).unwrap(), Some(row), "failed transaction must not apply");
        drop(st);
        let st = State::open(&dir.path().join("sync.db")).unwrap();
        assert_eq!(st.read().base_rows().unwrap().len(), 1, "reopen keeps committed state");
    }
}
