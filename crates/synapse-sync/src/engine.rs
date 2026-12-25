//! The sync cycle (sync-architecture §5.2):
//!
//! ```text
//! begin: preflight → recover journal → fetch remote → scan local → reconcile → guards
//! step:  execute one op (local CAS / remote expected-revision), commit base in one transaction
//! ```
//!
//! The cycle is split into `begin` + many `step`s so the simulator can interleave devices
//! *between operations*, which is where real races happen. [`Engine::sync`] runs whole cycles
//! until nothing is left to do.
//!
//! **Crash safety.** Every op is idempotent or re-validated, and reconciliation compares reality
//! with the base, so an interrupted op is repaired by the next cycle (e.g. "uploaded but base
//! not saved" shows up as "both sides changed to identical content" → refresh base). The only
//! effect state can't rediscover is a remote create whose ID never reached the base; those are
//! journaled with their pre-generated ID and re-linked on startup.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::Arc;

use synapse_core::{ContentHash, VaultPath};

use crate::local::{Expect, KeepReason, LocalError, LocalFile, LocalFs};
use crate::merge::{MergeKind, merge3};
use crate::model::{NodeId, RemoteChange, RemoteEntry, RemoteId, Rev, Stamp};
use crate::reconcile::{Namer, Notice, Op, RemoteFile, reconcile, suffixed};
use crate::remote::{NewFile, RemoteError, RemoteProvider, WriteOutcome};
use crate::state::{BaseRow, JournalKind, State, StateError};

/// Markdown files up to this size keep their synced content as a merge base.
const MAX_BASE_BLOB: usize = 2 * 1024 * 1024;
/// Whole cycles per [`Engine::sync`] call before reporting "still busy".
const MAX_CYCLES: usize = 8;

#[derive(Debug, thiserror::Error)]
pub enum SyncError {
    #[error(transparent)]
    Remote(#[from] RemoteError),
    #[error(transparent)]
    Local(#[from] LocalError),
    #[error(transparent)]
    State(#[from] StateError),
    /// Simulation only: the device "crashed" at this point.
    #[error("simulated crash at {0}")]
    Crashed(&'static str),
}

/// Why sync stopped before changing anything. Shown in the status bar; never silently resolved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PauseReason {
    /// `.synapse/vault.json` is missing: the folder may be unmounted or moved.
    VaultMissing,
    /// `.synapse/vault.json` belongs to another vault.
    VaultMismatch { found: String },
    /// The vault's Drive folder is gone or in the trash.
    RemoteRootMissing,
    /// The run would delete more than the guard allows; needs the user's confirmation.
    MassDelete { deletes: usize, total: usize },
}

#[derive(Debug, Clone)]
pub struct EngineConfig {
    pub vault_id: String,
    pub vault_name: String,
    /// Used in conflict-copy names, e.g. `Note (conflict 2026-12-05 1432 laptop).md`.
    pub device_name: String,
    /// Mass-delete guard: pause if a run deletes more than this many files…
    pub max_deletes: usize,
    /// …or more than this share of all synced files (once at least `min_deletes_for_ratio`).
    pub max_delete_ratio: f64,
    pub min_deletes_for_ratio: usize,
}

impl EngineConfig {
    pub fn new(vault_id: impl Into<String>, vault_name: impl Into<String>, device_name: impl Into<String>) -> Self {
        Self {
            vault_id: vault_id.into(),
            vault_name: vault_name.into(),
            device_name: device_name.into(),
            max_deletes: 50,
            max_delete_ratio: 0.2,
            min_deletes_for_ratio: 10,
        }
    }
}

/// The engine's view of the outside world besides disk and remote: time (for names only),
/// fresh IDs, and, in simulation, crash injection.
pub trait Env: Send {
    fn now(&self) -> Stamp;
    fn new_node_id(&mut self) -> NodeId;
    /// Simulation hook. Real environments never crash on purpose.
    fn crash_point(&mut self, _at: &'static str) -> Result<(), SyncError> {
        Ok(())
    }
}

/// Real clock + ULIDs. The UTC offset comes from the UI (local time is the UI's job).
pub struct SystemEnv {
    pub utc_offset_minutes: i32,
}

impl Env for SystemEnv {
    fn now(&self) -> Stamp {
        let unix_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        stamp(unix_ms, self.utc_offset_minutes)
    }

    fn new_node_id(&mut self) -> NodeId {
        NodeId(synapse_core::NoteId::new().to_string())
    }
}

/// Local date and time of day for a Unix time and UTC offset.
pub fn stamp(unix_ms: u64, utc_offset_minutes: i32) -> Stamp {
    let local_s = (unix_ms / 1000) as i64 + i64::from(utc_offset_minutes) * 60;
    let day = local_s.div_euclid(86_400);
    let secs = local_s.rem_euclid(86_400);
    Stamp {
        unix_ms,
        local_date: synapse_core::Date::from_days(day),
        local_hhmm: ((secs / 3600) * 100 + (secs % 3600) / 60) as u16,
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Options {
    /// The user confirmed a paused mass delete.
    pub allow_mass_delete: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Begin {
    Planned(usize),
    Paused(PauseReason),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// The op that ran (debug description, for logs and the simulator trace).
    Applied(String),
    /// A precondition failed (the file or the remote changed meanwhile). The rest of the cycle
    /// is dropped; the next cycle re-plans from fresh state.
    Aborted(String),
    /// No cycle in progress.
    Idle,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    pub cycles: usize,
    pub applied: usize,
    pub aborted: usize,
    pub paused: Option<PauseReason>,
    /// `true` if the last cycle still had work (call `sync` again).
    pub busy: bool,
}

struct Cycle {
    ops: VecDeque<Op>,
    root: RemoteId,
    /// Local files, updated as the cycle writes (conflict-copy names and de-duplication).
    local: BTreeMap<VaultPath, LocalFile>,
    /// Remote paths in use (collision keys), for fresh names.
    remote_keys: std::collections::BTreeSet<String>,
    /// Live remote folders by collision key.
    folders: HashMap<String, RemoteId>,
}

pub struct Engine {
    local: Box<dyn LocalFs>,
    remote: Arc<dyn RemoteProvider>,
    state: State,
    env: Box<dyn Env>,
    cfg: EngineConfig,
    cycle: Option<Cycle>,
}

type Applied = bool;

impl Engine {
    pub fn new(
        local: Box<dyn LocalFs>,
        remote: Arc<dyn RemoteProvider>,
        state: State,
        env: Box<dyn Env>,
        cfg: EngineConfig,
    ) -> Self {
        Self { local, remote, state, env, cfg, cycle: None }
    }

    pub fn state(&self) -> &State {
        &self.state
    }

    /// Make the next cycle list the whole remote folder instead of reading the change feed. For
    /// files that became visible without changing: a file picked in Google's Picker is new to
    /// Synapse, but not to Drive, so the feed isn't guaranteed to mention it.
    pub fn relist_remote(&mut self) -> Result<(), SyncError> {
        Ok(self.state.forget_cursor()?)
    }

    pub fn in_cycle(&self) -> bool {
        self.cycle.is_some()
    }

    /// Run cycles until one plans nothing (or a pause, or `MAX_CYCLES`).
    pub fn sync(&mut self, opts: Options) -> Result<Report, SyncError> {
        let mut report = Report::default();
        for _ in 0..MAX_CYCLES {
            report.cycles += 1;
            match self.begin(opts)? {
                Begin::Paused(reason) => {
                    report.paused = Some(reason);
                    return Ok(report);
                }
                Begin::Planned(0) => return Ok(report),
                Begin::Planned(_) => {}
            }
            loop {
                match self.step()? {
                    Step::Applied(_) => report.applied += 1,
                    Step::Aborted(_) => report.aborted += 1,
                    Step::Idle => break,
                }
            }
        }
        report.busy = true;
        Ok(report)
    }

    /// Start a cycle: preflight, recover, fetch, scan, plan, guards.
    pub fn begin(&mut self, opts: Options) -> Result<Begin, SyncError> {
        self.cycle = None;
        // 0. preflight: the vault sentinel tells "unmounted" apart from "everything deleted"
        match self.local.vault_id()? {
            None => return Ok(Begin::Paused(PauseReason::VaultMissing)),
            Some(id) if id != self.cfg.vault_id => {
                return Ok(Begin::Paused(PauseReason::VaultMismatch { found: id }));
            }
            Some(_) => {}
        }
        let root = match self.state.read().root()? {
            Some(root) => {
                match self.remote.stat(&root)? {
                    Some(e) if !e.trashed => {}
                    _ => return Ok(Begin::Paused(PauseReason::RemoteRootMissing)),
                }
                root
            }
            None => {
                let root = self.remote.ensure_root(&self.cfg.vault_id, &self.cfg.vault_name)?;
                self.state.tx(|s| s.set_meta("remote_root", &root.0))?;
                root
            }
        };
        self.fetch(&root)?;
        let local = self.local.scan()?;

        // Recovery runs inside a provisional cycle so it can write conflict copies.
        let view = RemoteView::build(&self.state.read().remote_nodes()?, &root);
        let remote_keys = view.files.values().map(|r| r.path.collision_key()).collect();
        self.cycle =
            Some(Cycle { ops: VecDeque::new(), root: root.clone(), local, remote_keys, folders: view.folders });
        if let Err(e) = self.recover_journal() {
            self.cycle = None;
            return Err(e);
        }
        let local = self.cycle.take().map(|c| c.local).unwrap_or_default();

        // remote view
        let nodes = self.state.read().remote_nodes()?;
        let view = RemoteView::build(&nodes, &root);
        let base = self.state.read().base_rows()?;
        let namer = DeviceNamer { device: &self.cfg.device_name, now: self.env.now() };
        let plan = reconcile(&local, &view.files, &base, &namer);

        // mass-delete guard
        let deletes = plan.deletes();
        let total = base.len();
        let too_many = deletes > self.cfg.max_deletes
            || (deletes >= self.cfg.min_deletes_for_ratio && deletes as f64 > self.cfg.max_delete_ratio * total as f64);
        if too_many && !opts.allow_mass_delete {
            return Ok(Begin::Paused(PauseReason::MassDelete { deletes, total }));
        }

        let at = self.env.now().unix_ms;
        if !plan.notices.is_empty() {
            self.state.tx(|s| {
                for n in &plan.notices {
                    match n {
                        Notice::RenameRename { local, remote } => {
                            s.add_conflict("rename_rename", remote, Some(local), at)?;
                        }
                    }
                }
                Ok(())
            })?;
        }
        let n = plan.ops.len();
        let remote_keys = view.files.values().map(|r| r.path.collision_key()).collect();
        self.cycle = Some(Cycle { ops: plan.ops.into(), root, local, remote_keys, folders: view.folders });
        Ok(Begin::Planned(n))
    }

    /// Execute the next planned op.
    pub fn step(&mut self) -> Result<Step, SyncError> {
        let Some(op) = self.cycle.as_mut().and_then(|c| c.ops.pop_front()) else {
            self.cycle = None;
            return Ok(Step::Idle);
        };
        let desc = format!("{op:?}");
        match self.execute(op) {
            Ok(true) => Ok(Step::Applied(desc)),
            Ok(false) => {
                self.cycle = None;
                Ok(Step::Aborted(desc))
            }
            Err(e) => {
                self.cycle = None;
                Err(e)
            }
        }
    }

    /// Re-verify journaled remote writes against reality (not blind replay).
    fn recover_journal(&mut self) -> Result<(), SyncError> {
        for row in self.state.read().journal()? {
            match &row.kind {
                // Did the create with the pre-generated ID land? Then link it to the base.
                // The remote revision we created is recorded as *unknown*: another device may have
                // edited the file since, and its current revision must not be mistaken for ours.
                // The next reconcile then compares contents (identical → refresh; else pull/merge).
                JournalKind::Create => {
                    let found = self.remote.stat(&row.remote_id)?;
                    if found.as_ref().is_some_and(|e| !e.trashed)
                        && let Some(bytes) = self.read_verified(&row.path, row.local_hash)?
                    {
                        self.keep_base(&row.path, &bytes)?;
                    }
                    self.state.tx(|s| {
                        if let Some(e) = found.as_ref().filter(|e| !e.trashed)
                            && s.base_by_remote(&e.id)?.is_none()
                        {
                            s.upsert_remote(e)?;
                            s.put_base(&BaseRow {
                                node: row.node.clone(),
                                path: row.path.clone(),
                                local_hash: row.local_hash,
                                remote_id: e.id.clone(),
                                remote_rev: Rev(String::new()),
                                remote_hash: None,
                            })?;
                        }
                        s.delete_journal(row.id)
                    })?;
                }
                // Did our upload land, and did some other revision land between the expected one
                // and ours? Those were overwritten without anyone seeing them: rescue them.
                JournalKind::Update(expected) => {
                    let revs = match self.remote.revisions_after(&row.remote_id, expected) {
                        Err(RemoteError::NotFound) => Vec::new(),
                        other => other?,
                    };
                    let mut lost = Vec::new();
                    let mut ours = false;
                    for rev in revs {
                        let bytes = match self.remote.download(&row.remote_id, Some(&rev)) {
                            Err(RemoteError::NotFound) => continue,
                            other => other?,
                        };
                        if ContentHash::of(&bytes) == row.local_hash {
                            ours = true;
                            break;
                        }
                        lost.push(rev);
                    }
                    if ours {
                        for rev in &lost {
                            self.rescue_raced(&row.path, &row.remote_id, rev)?;
                        }
                    }
                    self.state.tx(|s| s.delete_journal(row.id))?;
                }
            }
        }
        Ok(())
    }

    fn fetch(&mut self, root: &RemoteId) -> Result<(), SyncError> {
        let Some(mut cursor) = self.state.read().cursor()? else {
            return self.full_listing(root);
        };
        loop {
            let page = match self.remote.changes_since(&cursor) {
                Err(RemoteError::InvalidCursor) => return self.full_listing(root),
                other => other?,
            };
            self.state.tx(|s| {
                for c in &page.changes {
                    match c {
                        RemoteChange::Upsert(e) => s.upsert_remote(e)?,
                        RemoteChange::Removed(id) => s.remove_remote(id)?,
                    }
                }
                s.set_meta("cursor", &page.next.0)
            })?;
            cursor = page.next;
            if !page.more {
                return Ok(());
            }
        }
    }

    fn full_listing(&mut self, root: &RemoteId) -> Result<(), SyncError> {
        let (entries, cursor) = self.remote.list_all(root)?;
        self.state.tx(|s| {
            s.clear_remote()?;
            for e in &entries {
                s.upsert_remote(e)?;
            }
            s.set_meta("cursor", &cursor.0)
        })?;
        Ok(())
    }

    // ---------------------------------------------------------------- execution

    fn execute(&mut self, op: Op) -> Result<Applied, SyncError> {
        match op {
            Op::RenameRemoteDuplicate { remote, to } => {
                let Some(parent) = self.ensure_remote_parent(&to)? else { return Ok(false) };
                let out = self.remote.move_rename(&remote.id, &parent, to.file_name(), &remote.rev)?;
                self.settle(out, |_, _| Ok(()))
            }
            Op::TrashRemoteDuplicate { remote } => {
                let out = self.remote.trash(&remote.id, &remote.rev)?;
                self.settle(out, |_, _| Ok(()))
            }
            Op::MoveAside { from, to, hash } | Op::Respell { from, to, hash } => {
                if ok_or_abort(self.local.rename(&from, &to, hash))?.is_none() {
                    return Ok(false);
                }
                self.cycle_moved(&from, &to);
                Ok(true)
            }
            Op::RenameLocal { node, from, to, hash } => {
                if ok_or_abort(self.local.rename(&from, &to, hash))?.is_none() {
                    return Ok(false);
                }
                self.env.crash_point("rename_local:after_rename")?;
                self.cycle_moved(&from, &to);
                self.update_base(&node, |b| b.path = to.clone())?;
                Ok(true)
            }
            Op::RenameRemote { node, remote, to } => {
                let Some(parent) = self.ensure_remote_parent(&to)? else { return Ok(false) };
                let out = self.remote.move_rename(&remote.id, &parent, to.file_name(), &remote.rev)?;
                self.env.crash_point("rename_remote:after_move")?;
                self.settle(out, |s, _| {
                    if let Some(mut b) = s.base(&node)? {
                        b.path = to.clone();
                        s.put_base(&b)?;
                    }
                    Ok(())
                })
            }
            Op::TrashLocal { node, path, hash } => {
                if ok_or_abort(self.local.trash(&path, hash))?.is_none() {
                    return Ok(false);
                }
                self.env.crash_point("trash_local:after_trash")?;
                if let Some(c) = self.cycle.as_mut() {
                    c.local.remove(&path);
                }
                self.state.tx(|s| s.delete_base(&node))?;
                Ok(true)
            }
            Op::TrashRemote { node, remote } => {
                let out = self.remote.trash(&remote.id, &remote.rev)?;
                self.env.crash_point("trash_remote:after_trash")?;
                self.settle(out, |s, _| s.delete_base(&node))
            }
            Op::DropBase { node } => {
                self.state.tx(|s| s.delete_base(&node))?;
                Ok(true)
            }
            Op::Upload { node, path, hash } => self.upload(node, &path, hash),
            Op::Download { remote, path } => {
                let Some(bytes) = self.download(&remote)? else { return Ok(false) };
                let Some(h) = ok_or_abort(self.local.write(&path, &bytes, Expect::Absent))? else {
                    return Ok(false);
                };
                self.env.crash_point("download:after_write")?;
                self.cycle_wrote(&path, h, bytes.len());
                self.keep_base(&path, &bytes)?;
                let node = self.env.new_node_id();
                self.state.tx(|s| s.put_base(&base_from_file(&node, &path, h, &remote)))?;
                Ok(true)
            }
            Op::CreateCreate { node, path, local_hash, remote } => {
                let Some(rbytes) = self.download(&remote)? else { return Ok(false) };
                let Some(lbytes) = self.read_verified(&path, local_hash)? else { return Ok(false) };
                let rh = ContentHash::of(&rbytes);
                let node = node.unwrap_or_else(|| self.env.new_node_id());
                if rh == local_hash {
                    self.keep_base(&path, &rbytes)?;
                    self.state.tx(|s| s.put_base(&base_from_file(&node, &path, rh, &remote)))?;
                    return Ok(true);
                }
                let Some(copy) = self.conflict_copy(&path, &lbytes)? else { return Ok(false) };
                self.env.crash_point("create_create:after_copy")?;
                if ok_or_abort(self.local.write(&path, &rbytes, Expect::Hash(local_hash)))?.is_none() {
                    return Ok(false);
                }
                self.cycle_wrote(&path, rh, rbytes.len());
                self.keep_base(&path, &rbytes)?;
                let at = self.env.now().unix_ms;
                self.state.tx(|s| {
                    s.put_base(&base_from_file(&node, &path, rh, &remote))?;
                    s.add_conflict("create_create", &path, Some(&copy), at)?;
                    Ok(())
                })?;
                Ok(true)
            }
            Op::Push { node, path, hash, remote } => {
                let Some(bytes) = self.read_verified(&path, hash)? else { return Ok(false) };
                self.upload_content(&node, &path, &remote, &bytes, hash)
            }
            Op::Pull { node, path, expect_local, remote } => {
                let Some(bytes) = self.download(&remote)? else { return Ok(false) };
                let expect = expect_local.map(Expect::Hash).unwrap_or(Expect::Absent);
                let Some(h) = ok_or_abort(self.local.write(&path, &bytes, expect))? else { return Ok(false) };
                self.env.crash_point("pull:after_write")?;
                self.cycle_wrote(&path, h, bytes.len());
                self.keep_base(&path, &bytes)?;
                self.state.tx(|s| s.put_base(&base_from_file(&node, &path, h, &remote)))?;
                Ok(true)
            }
            Op::Both { node, path, local_hash, remote } => self.both(node, &path, local_hash, &remote),
            Op::RefreshBase { node, path, local_hash, remote } => {
                self.state.tx(|s| s.put_base(&base_from_file(&node, &path, local_hash, &remote)))?;
                Ok(true)
            }
        }
    }

    fn upload(&mut self, node: Option<NodeId>, path: &VaultPath, hash: ContentHash) -> Result<Applied, SyncError> {
        let Some(bytes) = self.read_verified(path, hash)? else { return Ok(false) };
        let Some(parent) = self.ensure_remote_parent(path)? else { return Ok(false) };
        let id = self.remote.generate_id()?;
        let node = node.unwrap_or_else(|| self.env.new_node_id());
        let at = self.env.now().unix_ms;
        let jid = self.state.tx(|s| s.add_journal(&JournalKind::Create, &node, path, &id, &hash, at))?;
        self.env.crash_point("upload:before_create")?;
        let entry = self.remote.create_file(NewFile {
            id: &id,
            parent: &parent,
            name: path.file_name(),
            node: &node,
            bytes: &bytes,
        })?;
        self.env.crash_point("upload:after_create")?;
        self.keep_base(path, &bytes)?;
        self.state.tx(|s| {
            s.upsert_remote(&entry)?;
            s.put_base(&base_row(&node, path, hash, &entry))?;
            s.delete_journal(jid)
        })?;
        if let Some(c) = self.cycle.as_mut() {
            c.remote_keys.insert(path.collision_key());
        }
        Ok(true)
    }

    fn both(
        &mut self,
        node: NodeId,
        path: &VaultPath,
        local_hash: ContentHash,
        remote: &RemoteFile,
    ) -> Result<Applied, SyncError> {
        let Some(rbytes) = self.download(remote)? else { return Ok(false) };
        let Some(lbytes) = self.read_verified(path, local_hash)? else { return Ok(false) };
        let rh = ContentHash::of(&rbytes);
        if rh == local_hash {
            self.keep_base(path, &rbytes)?;
            self.state.tx(|s| s.put_base(&base_from_file(&node, path, rh, remote)))?;
            return Ok(true);
        }
        // Markdown with a true base: try a conservative merge.
        let base_bytes = match self.state.read().base(&node)? {
            Some(b) if path.is_markdown() => self.local.kept(&b.local_hash)?,
            _ => None,
        };
        if let Some(merged) = base_bytes.and_then(|b| merge3(&b, &lbytes, &rbytes)) {
            let bytes = merged.text.into_bytes();
            let mh = ContentHash::of(&bytes);
            if ok_or_abort(self.local.write(path, &bytes, Expect::Hash(local_hash)))?.is_none() {
                return Ok(false);
            }
            self.cycle_wrote(path, mh, bytes.len());
            self.env.crash_point("merge:after_local_write")?;
            let kind = match merged.kind {
                MergeKind::Diff3 => "merged",
                MergeKind::AppendUnion => "merged_append",
            };
            let applied = self.upload_content(&node, path, remote, &bytes, mh)?;
            if applied {
                let at = self.env.now().unix_ms;
                self.state.tx(|s| s.add_conflict(kind, path, None, at).map(|_| ()))?;
            }
            return Ok(applied);
        }
        // Otherwise: the canonical path takes the remote version (all devices converge on it)
        // and the local version is kept beside it as a conflict copy.
        let Some(copy) = self.conflict_copy(path, &lbytes)? else { return Ok(false) };
        self.env.crash_point("edit_edit:after_copy")?;
        if ok_or_abort(self.local.write(path, &rbytes, Expect::Hash(local_hash)))?.is_none() {
            return Ok(false);
        }
        self.cycle_wrote(path, rh, rbytes.len());
        self.keep_base(path, &rbytes)?;
        let at = self.env.now().unix_ms;
        self.state.tx(|s| {
            s.put_base(&base_from_file(&node, path, rh, remote))?;
            s.add_conflict("edit_edit", path, Some(&copy), at)?;
            Ok(())
        })?;
        Ok(true)
    }

    /// Upload new content for a synced file, journaled so a crash can't skip the race audit.
    fn upload_content(
        &mut self,
        node: &NodeId,
        path: &VaultPath,
        remote: &RemoteFile,
        bytes: &[u8],
        hash: ContentHash,
    ) -> Result<Applied, SyncError> {
        let at = self.env.now().unix_ms;
        let jid = self
            .state
            .tx(|s| s.add_journal(&JournalKind::Update(remote.rev.clone()), node, path, &remote.id, &hash, at))?;
        self.env.crash_point("update:before_upload")?;
        let out = self.remote.update_content(&remote.id, bytes, &remote.rev)?;
        self.env.crash_point("update:after_upload")?;
        let entry = match out {
            WriteOutcome::Ok(e) => e,
            WriteOutcome::PreconditionFailed(e) => {
                self.state.tx(|s| {
                    s.upsert_remote(&e)?;
                    s.delete_journal(jid)
                })?;
                return Ok(false);
            }
            WriteOutcome::Raced { ours, lost } => {
                // Emulated CAS lost a race: someone's revision landed between our pre-check and
                // our upload. Pin it and keep it as a conflict copy, so nothing is lost.
                for rev in &lost {
                    self.rescue_raced(path, &ours.id, rev)?;
                }
                ours
            }
        };
        self.keep_base(path, bytes)?;
        self.state.tx(|s| {
            s.upsert_remote(&entry)?;
            s.put_base(&base_row(node, path, hash, &entry))?;
            s.delete_journal(jid)
        })?;
        Ok(true)
    }

    fn rescue_raced(&mut self, path: &VaultPath, id: &RemoteId, lost: &Rev) -> Result<(), SyncError> {
        self.remote.pin_revision(id, lost)?;
        let bytes = self.remote.download(id, Some(lost))?;
        let copy = self.conflict_copy(path, &bytes)?;
        let at = self.env.now().unix_ms;
        self.state.tx(|s| s.add_conflict("raced_overwrite", path, copy.as_ref(), at).map(|_| ()))?;
        Ok(())
    }

    /// Apply a metadata write's outcome; on success run `commit` in the same transaction.
    fn settle(
        &mut self,
        out: WriteOutcome,
        commit: impl FnOnce(&crate::state::Store<'_>, &RemoteEntry) -> crate::state::Result<()>,
    ) -> Result<Applied, SyncError> {
        match out {
            WriteOutcome::Ok(e) | WriteOutcome::Raced { ours: e, .. } => {
                self.state.tx(|s| {
                    s.upsert_remote(&e)?;
                    commit(s, &e)
                })?;
                Ok(true)
            }
            WriteOutcome::PreconditionFailed(e) => {
                self.state.tx(|s| s.upsert_remote(&e))?;
                Ok(false)
            }
        }
    }

    /// Write `bytes` beside `path` as a conflict copy, unless an identical copy already exists
    /// (a repeated step after a crash must not write a second copy).
    fn conflict_copy(&mut self, path: &VaultPath, bytes: &[u8]) -> Result<Option<VaultPath>, SyncError> {
        let hash = ContentHash::of(bytes);
        let cycle = self.cycle.as_ref().expect("ops run inside a cycle");
        let prefix = format!("{} (conflict ", path.file_stem());
        if let Some(existing) = cycle
            .local
            .iter()
            .find(|(p, f)| f.hash == hash && p.parent() == path.parent() && p.file_name().starts_with(&prefix))
            .map(|(p, _)| p.clone())
        {
            return Ok(Some(existing));
        }
        let namer = DeviceNamer { device: &self.cfg.device_name, now: self.env.now() };
        let copy = namer.conflict_name(path, &|k| {
            cycle.remote_keys.contains(k) || cycle.local.keys().any(|p| p.collision_key() == k)
        });
        match ok_or_abort(self.local.write(&copy, bytes, Expect::Absent))? {
            Some(h) => {
                self.cycle_wrote(&copy, h, bytes.len());
                Ok(Some(copy))
            }
            None => Ok(None),
        }
    }

    /// Find or create the remote folders above `path`. `None` if the cycle is gone.
    fn ensure_remote_parent(&mut self, path: &VaultPath) -> Result<Option<RemoteId>, SyncError> {
        let Some(cycle) = self.cycle.as_ref() else { return Ok(None) };
        let mut parent = cycle.root.clone();
        for dir in path.ancestors() {
            let key = dir.to_lowercase();
            if let Some(id) = self.cycle.as_ref().and_then(|c| c.folders.get(&key)) {
                parent = id.clone();
                continue;
            }
            let name = dir.rsplit('/').next().unwrap_or(&dir).to_owned();
            let id = self.remote.generate_id()?;
            let entry = self.remote.create_folder(&id, &parent, &name)?;
            self.state.tx(|s| s.upsert_remote(&entry))?;
            if let Some(c) = self.cycle.as_mut() {
                c.folders.insert(key, id.clone());
            }
            parent = id;
        }
        Ok(Some(parent))
    }

    fn read_verified(&self, path: &VaultPath, hash: ContentHash) -> Result<Option<Vec<u8>>, SyncError> {
        match self.local.read(path) {
            Ok(b) if ContentHash::of(&b) == hash => Ok(Some(b)),
            Ok(_) | Err(LocalError::NotFound(_)) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    /// Download exactly the revision reconcile looked at.
    fn download(&self, r: &RemoteFile) -> Result<Option<Vec<u8>>, SyncError> {
        match self.remote.download(&r.id, Some(&r.rev)) {
            Ok(b) => Ok(Some(b)),
            Err(RemoteError::NotFound) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    fn keep_base(&self, path: &VaultPath, bytes: &[u8]) -> Result<(), SyncError> {
        if path.is_markdown() && bytes.len() <= MAX_BASE_BLOB {
            self.local.keep(bytes, KeepReason::Base)?;
        }
        Ok(())
    }

    fn update_base(&mut self, node: &NodeId, f: impl FnOnce(&mut BaseRow)) -> Result<(), SyncError> {
        self.state.tx(|s| {
            if let Some(mut b) = s.base(node)? {
                f(&mut b);
                s.put_base(&b)?;
            }
            Ok(())
        })?;
        Ok(())
    }

    fn cycle_moved(&mut self, from: &VaultPath, to: &VaultPath) {
        if let Some(c) = self.cycle.as_mut()
            && let Some(f) = c.local.remove(from)
        {
            c.local.insert(to.clone(), f);
        }
    }

    fn cycle_wrote(&mut self, path: &VaultPath, hash: ContentHash, size: usize) {
        if let Some(c) = self.cycle.as_mut() {
            c.local.insert(path.clone(), LocalFile { hash, size: size as u64 });
        }
    }
}

/// CAS-style local failures abort the op (the next cycle re-plans); I/O errors propagate.
fn ok_or_abort<T>(r: Result<T, LocalError>) -> Result<Option<T>, SyncError> {
    match r {
        Ok(v) => Ok(Some(v)),
        Err(LocalError::Conflict(_) | LocalError::NotFound(_) | LocalError::AlreadyExists(_)) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn base_row(node: &NodeId, path: &VaultPath, local_hash: ContentHash, e: &RemoteEntry) -> BaseRow {
    BaseRow {
        node: node.clone(),
        path: path.clone(),
        local_hash,
        remote_id: e.id.clone(),
        remote_rev: e.rev.clone(),
        remote_hash: e.hash.clone(),
    }
}

fn base_from_file(node: &NodeId, path: &VaultPath, local_hash: ContentHash, r: &RemoteFile) -> BaseRow {
    BaseRow {
        node: node.clone(),
        path: path.clone(),
        local_hash,
        remote_id: r.id.clone(),
        remote_rev: r.rev.clone(),
        remote_hash: r.hash.clone(),
    }
}

struct DeviceNamer<'a> {
    device: &'a str,
    now: Stamp,
}

impl Namer for DeviceNamer<'_> {
    fn conflict_name(&self, path: &VaultPath, taken: &dyn Fn(&str) -> bool) -> VaultPath {
        let device: String = synapse_core::path::sanitize_file_stem(self.device);
        suffixed(path, &format!(" (conflict {} {:04} {device})", self.now.local_date, self.now.local_hhmm), taken)
    }
}

/// Live remote files with their vault paths, derived from the parent chain.
struct RemoteView {
    files: BTreeMap<RemoteId, RemoteFile>,
    folders: HashMap<String, RemoteId>,
}

impl RemoteView {
    fn build(nodes: &[RemoteEntry], root: &RemoteId) -> Self {
        let by_id: HashMap<&RemoteId, &RemoteEntry> = nodes.iter().map(|e| (&e.id, e)).collect();
        // path of a node relative to root; None if trashed, detached or invalid
        let mut memo: HashMap<&RemoteId, Option<String>> = HashMap::new();
        fn path_of<'a>(
            id: &'a RemoteId,
            root: &RemoteId,
            by_id: &HashMap<&'a RemoteId, &'a RemoteEntry>,
            memo: &mut HashMap<&'a RemoteId, Option<String>>,
            depth: usize,
        ) -> Option<String> {
            if let Some(p) = memo.get(id) {
                return p.clone();
            }
            let e = by_id.get(id)?;
            let out = if e.trashed || depth > 64 {
                None
            } else {
                match &e.parent {
                    Some(p) if p == root => Some(e.name.clone()),
                    Some(p) => path_of(p, root, by_id, memo, depth + 1).map(|pp| format!("{pp}/{}", e.name)),
                    None => None,
                }
            };
            memo.insert(id, out.clone());
            out
        }
        let mut files = BTreeMap::new();
        let mut folders: HashMap<String, RemoteId> = HashMap::new();
        for e in nodes {
            let Some(raw) = path_of(&e.id, root, &by_id, &mut memo, 0) else { continue };
            // A name that isn't a valid vault path (e.g. contains `/` or `..`) is blocked, never mangled.
            let Ok(path) = VaultPath::new(&raw) else { continue };
            if path.as_str() != raw {
                continue; // non-canonical spelling (e.g. NFD); blocked until renamed on Drive
            }
            if e.is_dir {
                let key = path.collision_key();
                let keep = folders.get(&key).is_none_or(|existing| e.id < *existing);
                if keep {
                    folders.insert(key, e.id.clone());
                }
            } else {
                files.insert(
                    e.id.clone(),
                    RemoteFile { id: e.id.clone(), path, hash: e.hash.clone(), rev: e.rev.clone() },
                );
            }
        }
        Self { files, folders }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stamp_uses_utc_offset() {
        // 2026-12-05 23:30 UTC = 2026-12-06 05:00 in UTC+05:30
        let ms = (synapse_core::Date::new(2026, 12, 5).unwrap().to_days() as u64 * 86_400 + 23 * 3600 + 1800) * 1000;
        let s = stamp(ms, 330);
        assert_eq!(s.local_date, synapse_core::Date::new(2026, 12, 6).unwrap());
        assert_eq!(s.local_hhmm, 500);
    }
}
