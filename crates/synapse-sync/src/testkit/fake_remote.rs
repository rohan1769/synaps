//! In-memory Google Drive (research §5.6.1): stable IDs, parent folders, duplicate names allowed,
//! content revisions, a paged change feed, trash, **no compare-and-swap** (emulated with a
//! pre-check and a post-write audit, like the real Drive provider will), plus injectable faults.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;

use synapse_core::ContentHash;

use super::SplitMix;
use crate::model::{ChangePage, Cursor, RemoteChange, RemoteEntry, RemoteId, Rev};
use crate::remote::{Capabilities, NewFile, RemoteError, RemoteProvider, WriteOutcome};

/// Probabilities (0.0–1.0) of each fault per call.
#[derive(Debug, Clone, Copy, Default)]
pub struct Faults {
    /// Fail before applying anything.
    pub transient: f64,
    /// Apply the write, then report a timeout (the classic duplicate-create trap).
    pub timeout_after_apply: f64,
    /// Another writer's revision lands between our pre-check and our upload.
    pub race_in_upload: f64,
    /// Return a change page without advancing the cursor (duplicates entries).
    pub repeat_page: f64,
    /// The saved cursor expired.
    pub invalid_cursor: f64,
}

impl Faults {
    pub fn chaos() -> Self {
        Self {
            transient: 0.05,
            timeout_after_apply: 0.04,
            race_in_upload: 0.05,
            repeat_page: 0.05,
            invalid_cursor: 0.02,
        }
    }
}

struct Item {
    entry: RemoteEntry,
    revs: Vec<(Rev, Vec<u8>)>,
}

struct Inner {
    items: BTreeMap<RemoteId, Item>,
    /// Change log: one entry per mutation; a cursor is an index into it.
    log: Vec<RemoteId>,
    next_id: u64,
    next_rev: u64,
    root: Option<RemoteId>,
    faults: Faults,
    rng: SplitMix,
    page_size: usize,
    cas: bool,
    pinned: BTreeSet<(RemoteId, String)>,
    /// Lines added by injected racing writers; they must survive like user edits.
    phantom_tokens: Vec<String>,
    phantom_seq: u64,
}

pub struct FakeRemote {
    inner: Mutex<Inner>,
}

fn remote_hash(bytes: &[u8]) -> String {
    format!("h{}", &ContentHash::of(bytes).to_hex()[..16])
}

impl FakeRemote {
    /// Drive semantics: no CAS.
    pub fn new(seed: u64) -> Self {
        Self::with_cas(seed, false)
    }

    /// `cas: true` behaves like Dropbox/Graph/WebDAV (real conditional writes).
    pub fn with_cas(seed: u64, cas: bool) -> Self {
        Self {
            inner: Mutex::new(Inner {
                items: BTreeMap::new(),
                log: Vec::new(),
                next_id: 1,
                next_rev: 1,
                root: None,
                faults: Faults::default(),
                rng: SplitMix::new(seed ^ 0xD21E),
                page_size: 4,
                cas,
                pinned: BTreeSet::new(),
                phantom_tokens: Vec::new(),
                phantom_seq: 0,
            }),
        }
    }

    pub fn set_faults(&self, faults: Faults) {
        self.lock().faults = faults;
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().expect("fake remote lock")
    }

    /// Live files under the root: path → head content.
    pub fn tree(&self) -> BTreeMap<String, Vec<u8>> {
        let g = self.lock();
        let Some(root) = g.root.clone() else { return BTreeMap::new() };
        let mut out = BTreeMap::new();
        for item in g.items.values().filter(|i| !i.entry.is_dir) {
            if let Some(path) = g.path_of(&item.entry.id, &root) {
                out.insert(path, item.revs.last().map(|r| r.1.clone()).unwrap_or_default());
            }
        }
        out
    }

    /// Tokens written by injected racing writers so far.
    pub fn phantom_tokens(&self) -> Vec<String> {
        self.lock().phantom_tokens.clone()
    }

    pub fn pinned_count(&self) -> usize {
        self.lock().pinned.len()
    }

    /// Test helper: write as some other client would (Drive web, another app), bypassing the engine.
    pub fn external_write(&self, id: &RemoteId, bytes: &[u8]) {
        let mut g = self.lock();
        g.apply_content(id, bytes.to_vec());
    }

    /// Test helper: trash an item as another client would.
    pub fn external_trash(&self, id: &RemoteId) {
        let mut g = self.lock();
        if let Some(i) = g.items.get_mut(id) {
            i.entry.trashed = true;
        }
        g.log.push(id.clone());
    }

    /// Test helper: create a file as another client would (may duplicate names).
    pub fn external_create(&self, parent: &RemoteId, name: &str, bytes: &[u8]) -> RemoteId {
        let mut g = self.lock();
        let id = g.fresh_id();
        g.insert_file(&id, parent, name, bytes.to_vec());
        id
    }

    /// Test helper: a file that was already in the folder becomes visible to the app (picked in
    /// Google's Picker). Nothing changed on the remote, so the change feed says nothing.
    pub fn external_grant(&self, parent: &RemoteId, name: &str, bytes: &[u8]) -> RemoteId {
        let mut g = self.lock();
        let id = g.fresh_id();
        g.insert_file(&id, parent, name, bytes.to_vec());
        g.log.pop();
        id
    }

    pub fn find(&self, path: &str) -> Option<RemoteId> {
        let g = self.lock();
        let root = g.root.clone()?;
        g.items.values().find(|i| g.path_of(&i.entry.id, &root).as_deref() == Some(path)).map(|i| i.entry.id.clone())
    }

    pub fn root(&self) -> Option<RemoteId> {
        self.lock().root.clone()
    }
}

impl Inner {
    fn roll(&mut self, p: f64) -> bool {
        p > 0.0 && self.rng.f64() < p
    }

    fn fresh_id(&mut self) -> RemoteId {
        let id = RemoteId(format!("r{:06}", self.next_id));
        self.next_id += 1;
        id
    }

    fn fresh_rev(&mut self) -> Rev {
        let r = Rev(format!("v{}", self.next_rev));
        self.next_rev += 1;
        r
    }

    fn path_of(&self, id: &RemoteId, root: &RemoteId) -> Option<String> {
        let mut parts = Vec::new();
        let mut cur = id.clone();
        for _ in 0..64 {
            let item = self.items.get(&cur)?;
            if item.entry.trashed {
                return None;
            }
            parts.push(item.entry.name.clone());
            match &item.entry.parent {
                Some(p) if p == root => {
                    parts.reverse();
                    return Some(parts.join("/"));
                }
                Some(p) => cur = p.clone(),
                None => return None,
            }
        }
        None
    }

    fn insert_file(&mut self, id: &RemoteId, parent: &RemoteId, name: &str, bytes: Vec<u8>) -> RemoteEntry {
        let rev = self.fresh_rev();
        let entry = RemoteEntry {
            id: id.clone(),
            parent: Some(parent.clone()),
            name: name.to_owned(),
            is_dir: false,
            hash: Some(remote_hash(&bytes)),
            rev: rev.clone(),
            trashed: false,
            size: bytes.len() as u64,
        };
        self.items.insert(id.clone(), Item { entry: entry.clone(), revs: vec![(rev, bytes)] });
        self.log.push(id.clone());
        entry
    }

    fn apply_content(&mut self, id: &RemoteId, bytes: Vec<u8>) -> Option<RemoteEntry> {
        let rev = self.fresh_rev();
        let item = self.items.get_mut(id)?;
        item.entry.rev = rev.clone();
        item.entry.hash = Some(remote_hash(&bytes));
        item.entry.size = bytes.len() as u64;
        item.revs.push((rev, bytes));
        let e = item.entry.clone();
        self.log.push(id.clone());
        Some(e)
    }

    /// Emulated-CAS pre-check: the head revision must still be `expected` and the item live.
    fn precheck(&self, id: &RemoteId, expected: &Rev) -> Result<Option<RemoteEntry>, RemoteError> {
        let item = self.items.get(id).ok_or(RemoteError::NotFound)?;
        if item.entry.trashed || item.entry.rev != *expected {
            return Ok(Some(item.entry.clone()));
        }
        Ok(None)
    }

    fn transient(&mut self) -> Result<(), RemoteError> {
        let p = self.faults.transient;
        if self.roll(p) { Err(RemoteError::Transient("injected 503".into())) } else { Ok(()) }
    }

    fn after_apply<T>(&mut self, v: T) -> Result<T, RemoteError> {
        let p = self.faults.timeout_after_apply;
        if self.roll(p) { Err(RemoteError::Transient("injected timeout after apply".into())) } else { Ok(v) }
    }
}

impl RemoteProvider for FakeRemote {
    fn capabilities(&self) -> Capabilities {
        Capabilities { cas_writes: self.lock().cas }
    }

    fn ensure_root(&self, _vault_id: &str, name: &str) -> Result<RemoteId, RemoteError> {
        let mut g = self.lock();
        g.transient()?;
        if let Some(r) = &g.root {
            return Ok(r.clone());
        }
        let id = g.fresh_id();
        let rev = g.fresh_rev();
        let entry = RemoteEntry {
            id: id.clone(),
            parent: None,
            name: name.to_owned(),
            is_dir: true,
            hash: None,
            rev,
            trashed: false,
            size: 0,
        };
        g.items.insert(id.clone(), Item { entry, revs: Vec::new() });
        g.root = Some(id.clone());
        Ok(id)
    }

    fn generate_id(&self) -> Result<RemoteId, RemoteError> {
        let mut g = self.lock();
        g.transient()?;
        Ok(g.fresh_id())
    }

    fn list_all(&self, _root: &RemoteId) -> Result<(Vec<RemoteEntry>, Cursor), RemoteError> {
        let mut g = self.lock();
        g.transient()?;
        let entries = g.items.values().map(|i| i.entry.clone()).collect();
        Ok((entries, Cursor(format!("c{}", g.log.len()))))
    }

    fn changes_since(&self, cursor: &Cursor) -> Result<ChangePage, RemoteError> {
        let mut g = self.lock();
        g.transient()?;
        let p = g.faults.invalid_cursor;
        if g.roll(p) {
            return Err(RemoteError::InvalidCursor);
        }
        let n: usize = cursor.0.strip_prefix('c').and_then(|s| s.parse().ok()).ok_or(RemoteError::InvalidCursor)?;
        if n > g.log.len() {
            return Err(RemoteError::InvalidCursor);
        }
        let end = (n + g.page_size).min(g.log.len());
        let mut seen = BTreeSet::new();
        let changes = g.log[n..end]
            .iter()
            .filter(|id| seen.insert((*id).clone()))
            .filter_map(|id| g.items.get(id).map(|i| RemoteChange::Upsert(i.entry.clone())))
            .collect();
        let p = g.faults.repeat_page;
        let next = if g.roll(p) { n } else { end };
        Ok(ChangePage { changes, next: Cursor(format!("c{next}")), more: next < g.log.len() })
    }

    fn stat(&self, id: &RemoteId) -> Result<Option<RemoteEntry>, RemoteError> {
        let mut g = self.lock();
        g.transient()?;
        Ok(g.items.get(id).map(|i| i.entry.clone()))
    }

    fn download(&self, id: &RemoteId, rev: Option<&Rev>) -> Result<Vec<u8>, RemoteError> {
        let mut g = self.lock();
        g.transient()?;
        let item = g.items.get(id).ok_or(RemoteError::NotFound)?;
        let found = match rev {
            None => item.revs.last(),
            Some(r) => item.revs.iter().find(|(x, _)| x == r),
        };
        found.map(|(_, b)| b.clone()).ok_or(RemoteError::NotFound)
    }

    fn create_file(&self, f: NewFile<'_>) -> Result<RemoteEntry, RemoteError> {
        let mut g = self.lock();
        g.transient()?;
        if let Some(existing) = g.items.get(f.id) {
            return Ok(existing.entry.clone()); // idempotent retry
        }
        match g.items.get(f.parent) {
            Some(p) if p.entry.is_dir => {}
            _ => return Err(RemoteError::Fatal("parent is not a folder".into())),
        }
        let e = g.insert_file(f.id, f.parent, f.name, f.bytes.to_vec());
        g.after_apply(e)
    }

    fn create_folder(&self, id: &RemoteId, parent: &RemoteId, name: &str) -> Result<RemoteEntry, RemoteError> {
        let mut g = self.lock();
        g.transient()?;
        if let Some(existing) = g.items.get(id) {
            return Ok(existing.entry.clone());
        }
        let rev = g.fresh_rev();
        let entry = RemoteEntry {
            id: id.clone(),
            parent: Some(parent.clone()),
            name: name.to_owned(),
            is_dir: true,
            hash: None,
            rev,
            trashed: false,
            size: 0,
        };
        g.items.insert(id.clone(), Item { entry: entry.clone(), revs: Vec::new() });
        g.log.push(id.clone());
        g.after_apply(entry)
    }

    fn update_content(&self, id: &RemoteId, bytes: &[u8], expected: &Rev) -> Result<WriteOutcome, RemoteError> {
        let mut g = self.lock();
        g.transient()?;
        if let Some(current) = g.precheck(id, expected)? {
            return Ok(WriteOutcome::PreconditionFailed(current));
        }
        let p = g.faults.race_in_upload;
        if g.roll(p) {
            // someone else's revision lands right after our pre-check
            g.phantom_seq += 1;
            let token = format!("phantom{}", g.phantom_seq);
            let mut theirs = g.items[id].revs.last().map(|r| r.1.clone()).unwrap_or_default();
            if !theirs.is_empty() && !theirs.ends_with(b"\n") {
                theirs.push(b'\n');
            }
            theirs.extend_from_slice(format!("{token}\n").as_bytes());
            g.phantom_tokens.push(token);
            let lost = g.apply_content(id, theirs).expect("exists").rev;
            if g.cas {
                // a real conditional write notices and refuses
                let current = g.items[id].entry.clone();
                return Ok(WriteOutcome::PreconditionFailed(current));
            }
            let ours = g.apply_content(id, bytes.to_vec()).expect("exists");
            return g.after_apply(WriteOutcome::Raced { ours, lost: vec![lost] });
        }
        let ours = g.apply_content(id, bytes.to_vec()).expect("exists");
        g.after_apply(WriteOutcome::Ok(ours))
    }

    fn move_rename(
        &self,
        id: &RemoteId,
        parent: &RemoteId,
        name: &str,
        expected: &Rev,
    ) -> Result<WriteOutcome, RemoteError> {
        let mut g = self.lock();
        g.transient()?;
        if let Some(current) = g.precheck(id, expected)? {
            return Ok(WriteOutcome::PreconditionFailed(current));
        }
        let item = g.items.get_mut(id).expect("prechecked");
        item.entry.parent = Some(parent.clone());
        item.entry.name = name.to_owned();
        let e = item.entry.clone();
        g.log.push(id.clone());
        g.after_apply(WriteOutcome::Ok(e))
    }

    fn trash(&self, id: &RemoteId, expected: &Rev) -> Result<WriteOutcome, RemoteError> {
        let mut g = self.lock();
        g.transient()?;
        if let Some(current) = g.precheck(id, expected)? {
            return Ok(WriteOutcome::PreconditionFailed(current));
        }
        let item = g.items.get_mut(id).expect("prechecked");
        item.entry.trashed = true;
        let e = item.entry.clone();
        g.log.push(id.clone());
        g.after_apply(WriteOutcome::Ok(e))
    }

    fn revisions_after(&self, id: &RemoteId, after: &Rev) -> Result<Vec<Rev>, RemoteError> {
        let mut g = self.lock();
        g.transient()?;
        let item = g.items.get(id).ok_or(RemoteError::NotFound)?;
        let revs: Vec<Rev> = item.revs.iter().map(|(r, _)| r.clone()).collect();
        Ok(match revs.iter().position(|r| r == after) {
            Some(i) => revs[i + 1..].to_vec(),
            None => revs,
        })
    }

    fn pin_revision(&self, id: &RemoteId, rev: &Rev) -> Result<(), RemoteError> {
        let mut g = self.lock();
        g.transient()?;
        g.pinned.insert((id.clone(), rev.0.clone()));
        Ok(())
    }
}
