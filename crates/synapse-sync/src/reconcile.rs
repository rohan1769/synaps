//! Three-way reconciliation: a **pure** function from (Local, Remote, Base) to an ordered list
//! of operations (research §4.2 table, §4.3 renames, §4.4 names).
//!
//! Pure means no I/O: the same inputs always give the same plan, which makes every rule
//! testable with plain values (see the golden tests below) and lets the simulator replay runs.
//!
//! Vocabulary: "changed" always means "differs from base". ΔL = local hash ≠ base local hash.
//! ΔR = remote revision *and* remote hash differ from base (a revision bump with identical content
//! is not a change). Paths are compared exactly for renames, and by `collision_key`
//! (case-insensitive) for clashes, so a vault stays valid on Windows and macOS.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use synapse_core::{ContentHash, VaultPath};

use crate::local::LocalFile;
use crate::model::{NodeId, RemoteId, Rev};
use crate::state::BaseRow;

/// The vault sentinel. Sync never trashes it locally: if its remote copy disappears it is
/// re-uploaded, because without it every device would pause as "vault missing".
pub const SENTINEL: &str = ".synapse/vault.json";

/// A live (not trashed, under the vault root, valid name) remote file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteFile {
    pub id: RemoteId,
    pub path: VaultPath,
    pub hash: Option<String>,
    pub rev: Rev,
}

/// One planned operation. Every op re-checks its preconditions when it runs (local CAS on
/// hashes, remote expected revision), so executing a stale plan is always safe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Op {
    /// Two remote files share a path: rename this one (not the lowest ID) to a free name.
    /// Every device computes the same name, so concurrent fixes converge.
    RenameRemoteDuplicate { remote: RemoteFile, to: VaultPath },
    /// A remote duplicate with content identical to the kept file: move it to the provider's
    /// trash (nothing is lost). Typical cause: two devices uploading the same file at once.
    TrashRemoteDuplicate { remote: RemoteFile },
    /// An unsynced local file sits where a remote file must go: move it aside first.
    MoveAside { from: VaultPath, to: VaultPath, hash: ContentHash },
    /// An unsynced local file pairs with a remote file spelled differently (case only): adopt
    /// the remote spelling. Runs after renames, which may free that spelling.
    Respell { from: VaultPath, to: VaultPath, hash: ContentHash },
    /// Apply a remote rename (or move aside a synced file) locally.
    RenameLocal { node: NodeId, from: VaultPath, to: VaultPath, hash: ContentHash },
    /// Apply a local rename remotely.
    RenameRemote { node: NodeId, remote: RemoteFile, to: VaultPath },
    /// Remote side deleted, local unchanged: move the local file to the trash.
    TrashLocal { node: NodeId, path: VaultPath, hash: ContentHash },
    /// Local side deleted, remote unchanged: move the remote file to the provider's trash.
    TrashRemote { node: NodeId, remote: RemoteFile },
    /// New local file (`node: None`), or an edited file whose remote copy was deleted
    /// (edit beats delete: re-upload as a new remote file, keeping the node).
    Upload { node: Option<NodeId>, path: VaultPath, hash: ContentHash },
    /// New remote file.
    Download { remote: RemoteFile, path: VaultPath },
    /// The same path appeared on both sides with no base, or a synced file's remote copy vanished
    /// while a new remote file appeared at its path (`node: Some`, re-pairs the base).
    /// Identical content: adopt. Otherwise the local version becomes a conflict copy.
    CreateCreate { node: Option<NodeId>, path: VaultPath, local_hash: ContentHash, remote: RemoteFile },
    /// Local edit, remote unchanged.
    Push { node: NodeId, path: VaultPath, hash: ContentHash, remote: RemoteFile },
    /// Remote edit (or remote edit vs local delete: `expect_local: None`, edit wins).
    Pull { node: NodeId, path: VaultPath, expect_local: Option<ContentHash>, remote: RemoteFile },
    /// Both edited: identical → refresh base; Markdown → try a safe merge; else conflict copy.
    Both { node: NodeId, path: VaultPath, local_hash: ContentHash, remote: RemoteFile },
    /// Nothing to transfer, but the base must follow (revision bump, identical renames).
    RefreshBase { node: NodeId, path: VaultPath, local_hash: ContentHash, remote: RemoteFile },
    /// Gone on both sides.
    DropBase { node: NodeId },
}

impl Op {
    /// Execution order: name fixes, renames, deletions, then content. Renames first so content
    /// ops find files at their final paths; deletions before content so a freed path can be reused.
    fn phase(&self) -> u8 {
        match self {
            Op::RenameRemoteDuplicate { .. } | Op::TrashRemoteDuplicate { .. } | Op::MoveAside { .. } => 0,
            Op::RenameLocal { .. } | Op::RenameRemote { .. } => 1,
            Op::Respell { .. } => 2,
            Op::TrashLocal { .. } | Op::TrashRemote { .. } => 3,
            Op::DropBase { .. } => 5,
            _ => 4,
        }
    }

    pub fn is_delete(&self) -> bool {
        matches!(self, Op::TrashLocal { .. } | Op::TrashRemote { .. })
    }
}

/// Informational events detected while planning (shown in the conflict center).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Notice {
    /// Renamed differently on both sides; the remote name won.
    RenameRename { local: VaultPath, remote: VaultPath },
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plan {
    pub ops: Vec<Op>,
    pub notices: Vec<Notice>,
}

impl Plan {
    pub fn deletes(&self) -> usize {
        self.ops.iter().filter(|o| o.is_delete()).count()
    }
}

/// Names for files moved aside. Implemented by the engine (device name + local time).
pub trait Namer {
    /// `stem (conflict 2026-12-05 1432 laptop).ext`, not colliding with `taken` keys.
    fn conflict_name(&self, path: &VaultPath, taken: &dyn Fn(&str) -> bool) -> VaultPath;
}

/// Insert `suffix` before the extension: `a/b.md` + ` (x)` → `a/b (x).md`. Appends ` 2`, ` 3`…
/// until `taken` says the name is free.
pub fn suffixed(path: &VaultPath, suffix: &str, taken: &dyn Fn(&str) -> bool) -> VaultPath {
    let stem = path.file_stem();
    let ext = path.extension().map(|e| format!(".{e}")).unwrap_or_default();
    let dir = path.parent().map(|p| format!("{p}/")).unwrap_or_default();
    for n in 1.. {
        let num = if n == 1 { String::new() } else { format!(" {n}") };
        let candidate =
            VaultPath::new(&format!("{dir}{stem}{suffix}{num}{ext}")).expect("suffixing keeps a valid path");
        if !taken(&candidate.collision_key()) {
            return candidate;
        }
    }
    unreachable!()
}

pub fn reconcile(
    local: &BTreeMap<VaultPath, LocalFile>,
    remote: &BTreeMap<RemoteId, RemoteFile>,
    base: &[BaseRow],
    namer: &dyn Namer,
) -> Plan {
    let mut plan = Plan::default();

    // Every name that exists anywhere right now; fresh names must avoid all of them.
    let mut taken: BTreeSet<String> = local.keys().map(VaultPath::collision_key).collect();
    taken.extend(remote.values().map(|r| r.path.collision_key()));

    // 1. Remote duplicates: the lowest remote ID keeps the name, the others are renamed and sit
    //    out this cycle (the next fetch brings them back under their new names).
    let mut by_key: BTreeMap<String, Vec<&RemoteFile>> = BTreeMap::new();
    for r in remote.values() {
        by_key.entry(r.path.collision_key()).or_default().push(r);
    }
    let mut skipped: BTreeSet<&RemoteId> = BTreeSet::new();
    for group in by_key.values_mut().filter(|g| g.len() > 1) {
        group.sort_by(|a, b| a.id.cmp(&b.id));
        let keeper_hash = group[0].hash.clone();
        for r in &group[1..] {
            skipped.insert(&r.id);
            if r.hash.is_some() && r.hash == keeper_hash {
                plan.ops.push(Op::TrashRemoteDuplicate { remote: (*r).clone() });
                continue;
            }
            let short: String = r.id.0.chars().take(8).collect();
            let to = suffixed(&r.path, &format!(" (conflict {short})"), &|k| taken.contains(k));
            taken.insert(to.collision_key());
            plan.ops.push(Op::RenameRemoteDuplicate { remote: (*r).clone(), to });
        }
    }
    let live = |id: &RemoteId| remote.get(id).filter(|r| !skipped.contains(&r.id));

    // Base rows whose remote file sits out this cycle are left alone entirely.
    let active: Vec<&BaseRow> = base.iter().filter(|b| !skipped.contains(&b.remote_id)).collect();
    let base_paths: BTreeSet<&VaultPath> = base.iter().map(|b| &b.path).collect();
    let known_remote: BTreeSet<&RemoteId> = base.iter().map(|b| &b.remote_id).collect();

    // 2. Local renames: a base path that vanished + an unknown path with the same content,
    //    when that content identifies exactly one file on each side.
    let unknown_local: Vec<(&VaultPath, &LocalFile)> = local.iter().filter(|(p, _)| !base_paths.contains(p)).collect();
    let mut missing_by_hash: HashMap<ContentHash, Vec<&BaseRow>> = HashMap::new();
    for b in &active {
        if !local.contains_key(&b.path) {
            missing_by_hash.entry(b.local_hash).or_default().push(b);
        }
    }
    let mut unknown_by_hash: HashMap<ContentHash, Vec<&VaultPath>> = HashMap::new();
    for (p, f) in &unknown_local {
        unknown_by_hash.entry(f.hash).or_default().push(p);
    }
    let mut renamed: HashMap<&NodeId, &VaultPath> = HashMap::new();
    let mut consumed: BTreeSet<&VaultPath> = BTreeSet::new();
    for (hash, rows) in &missing_by_hash {
        if let (1, Some(paths)) = (rows.len(), unknown_by_hash.get(hash))
            && paths.len() == 1
        {
            renamed.insert(&rows[0].node, paths[0]);
            consumed.insert(paths[0]);
        }
    }

    // Final placements. Remote-anchored paths are claimed first; local-anchored ones that clash
    // are moved aside (remote is what every device converges on).
    let mut remote_claims: BTreeSet<String> = BTreeSet::new();
    struct LocalAnchored {
        node: Option<NodeId>,
        path: VaultPath,
        hash: ContentHash,
        /// For a locally renamed synced file: its remote counterpart (gets `RenameRemote`).
        remote: Option<RemoteFile>,
        /// Content op to run at the final path.
        content: LocalContent,
    }
    enum LocalContent {
        Upload,
        Push,
        Pull,
        Both,
        Refresh,
    }
    let mut local_anchored: Vec<LocalAnchored> = Vec::new();

    // New remote files by path, so a synced file whose remote copy vanished can re-pair with a
    // new remote file at the same path instead of being trashed and re-downloaded.
    let new_remote_by_key: BTreeMap<String, &RemoteFile> = remote
        .values()
        .filter(|r| !known_remote.contains(&r.id) && !skipped.contains(&r.id))
        .map(|r| (r.path.collision_key(), r))
        .collect();
    let mut repaired: BTreeSet<&RemoteId> = BTreeSet::new();

    // 3. Synced files.
    for b in &active {
        let lnow: Option<(&VaultPath, ContentHash)> = match local.get_key_value(&b.path) {
            Some((p, f)) => Some((p, f.hash)),
            None => renamed.get(&b.node).map(|p| (*p, local[*p].hash)),
        };
        let rnow = live(&b.remote_id);
        let r_changed = |r: &RemoteFile| r.rev != b.remote_rev && r.hash != b.remote_hash;
        match (lnow, rnow) {
            (None, None) => plan.ops.push(Op::DropBase { node: b.node.clone() }),
            (Some((lp, lh)), None) => {
                if let Some(k) = new_remote_by_key.get(&lp.collision_key()).filter(|k| !repaired.contains(&k.id)) {
                    repaired.insert(&k.id);
                    remote_claims.insert(k.path.collision_key());
                    if *lp != k.path {
                        plan.ops.push(Op::RenameLocal {
                            node: b.node.clone(),
                            from: lp.clone(),
                            to: k.path.clone(),
                            hash: lh,
                        });
                    }
                    plan.ops.push(Op::CreateCreate {
                        node: Some(b.node.clone()),
                        path: k.path.clone(),
                        local_hash: lh,
                        remote: (*k).clone(),
                    });
                } else if lh == b.local_hash && lp.as_str() != SENTINEL {
                    plan.ops.push(Op::TrashLocal { node: b.node.clone(), path: lp.clone(), hash: lh });
                } else {
                    // edit beats delete
                    local_anchored.push(LocalAnchored {
                        node: Some(b.node.clone()),
                        path: lp.clone(),
                        hash: lh,
                        remote: None,
                        content: LocalContent::Upload,
                    });
                }
            }
            (None, Some(r)) => {
                if !r_changed(r) && r.path == b.path {
                    plan.ops.push(Op::TrashRemote { node: b.node.clone(), remote: r.clone() });
                } else {
                    // edited (or renamed) remotely while deleted locally: edit wins
                    remote_claims.insert(r.path.collision_key());
                    plan.ops.push(Op::Pull {
                        node: b.node.clone(),
                        path: r.path.clone(),
                        expect_local: None,
                        remote: r.clone(),
                    });
                }
            }
            (Some((lp, lh)), Some(r)) => {
                let pl = *lp != b.path;
                let pr = r.path != b.path;
                let dl = lh != b.local_hash;
                let dr = r_changed(r);
                if pl && !pr {
                    // local rename wins the path; may still clash with a remote-anchored path
                    local_anchored.push(LocalAnchored {
                        node: Some(b.node.clone()),
                        path: lp.clone(),
                        hash: lh,
                        remote: Some(r.clone()),
                        content: match (dl, dr) {
                            (false, false) => LocalContent::Refresh,
                            (true, false) => LocalContent::Push,
                            (false, true) => LocalContent::Pull,
                            (true, true) => LocalContent::Both,
                        },
                    });
                    continue;
                }
                let path = &r.path;
                remote_claims.insert(path.collision_key());
                if *lp != r.path {
                    if pl && pr {
                        plan.notices.push(Notice::RenameRename { local: lp.clone(), remote: r.path.clone() });
                    }
                    plan.ops.push(Op::RenameLocal {
                        node: b.node.clone(),
                        from: lp.clone(),
                        to: path.clone(),
                        hash: lh,
                    });
                }
                let node = b.node.clone();
                let remote = r.clone();
                plan.ops.push(match (dl, dr) {
                    (false, false) => {
                        if r.rev == b.remote_rev && b.path == *path {
                            continue; // nothing at all
                        }
                        Op::RefreshBase { node, path: path.clone(), local_hash: lh, remote }
                    }
                    (true, false) => Op::Push { node, path: path.clone(), hash: lh, remote },
                    (false, true) => Op::Pull { node, path: path.clone(), expect_local: Some(lh), remote },
                    (true, true) => Op::Both { node, path: path.clone(), local_hash: lh, remote },
                });
            }
        }
    }

    // 4. New remote files, paired with a new local file at the same path if there is one.
    // (several local case variants can share a key on case-sensitive disks)
    let mut unknown_by_key: BTreeMap<String, Vec<(&VaultPath, &LocalFile)>> = BTreeMap::new();
    for (p, f) in unknown_local.iter().filter(|(p, _)| !consumed.contains(p)) {
        unknown_by_key.entry(p.collision_key()).or_default().push((*p, *f));
    }
    let mut paired: BTreeSet<&VaultPath> = BTreeSet::new();
    for r in new_remote_by_key.values().filter(|r| !repaired.contains(&r.id)) {
        let key = r.path.collision_key();
        remote_claims.insert(key.clone());
        // prefer the exact spelling; otherwise the first unpaired case variant
        let candidate = unknown_by_key.get(&key).and_then(|v| {
            v.iter().find(|(p, _)| **p == r.path).or_else(|| v.iter().find(|(p, _)| !paired.contains(p))).copied()
        });
        match candidate {
            Some((lp, lf)) if !paired.contains(lp) => {
                paired.insert(lp);
                // a case-only difference is resolved by the canonical (remote) spelling
                if *lp != r.path {
                    plan.ops.push(Op::Respell { from: (*lp).clone(), to: r.path.clone(), hash: lf.hash });
                }
                plan.ops.push(Op::CreateCreate {
                    node: None,
                    path: r.path.clone(),
                    local_hash: lf.hash,
                    remote: (*r).clone(),
                });
            }
            _ => plan.ops.push(Op::Download { remote: (*r).clone(), path: r.path.clone() }),
        }
    }

    // 5. New local files.
    for (p, f) in &unknown_local {
        if consumed.contains(p) || paired.contains(p) {
            continue;
        }
        local_anchored.push(LocalAnchored {
            node: None,
            path: (*p).clone(),
            hash: f.hash,
            remote: None,
            content: LocalContent::Upload,
        });
    }

    // 6. Place local-anchored files, moving clashing ones aside.
    local_anchored.sort_by(|a, b| a.path.cmp(&b.path));
    let mut claims = remote_claims;
    for la in local_anchored {
        let mut path = la.path.clone();
        if claims.contains(&path.collision_key()) {
            let to = namer.conflict_name(&path, &|k| taken.contains(k) || claims.contains(k));
            taken.insert(to.collision_key());
            match &la.node {
                Some(node) => plan.ops.push(Op::RenameLocal {
                    node: node.clone(),
                    from: path.clone(),
                    to: to.clone(),
                    hash: la.hash,
                }),
                None => plan.ops.push(Op::MoveAside { from: path.clone(), to: to.clone(), hash: la.hash }),
            }
            path = to;
        }
        claims.insert(path.collision_key());
        if let Some(r) = &la.remote
            && r.path != path
        {
            plan.ops.push(Op::RenameRemote {
                node: la.node.clone().expect("renamed files are synced"),
                remote: r.clone(),
                to: path.clone(),
            });
        }
        let node = la.node;
        plan.ops.push(match la.content {
            LocalContent::Upload => Op::Upload { node, path, hash: la.hash },
            LocalContent::Push => {
                Op::Push { node: node.expect("synced"), path, hash: la.hash, remote: la.remote.expect("synced") }
            }
            LocalContent::Pull => Op::Pull {
                node: node.expect("synced"),
                path,
                expect_local: Some(la.hash),
                remote: la.remote.expect("synced"),
            },
            LocalContent::Both => {
                Op::Both { node: node.expect("synced"), path, local_hash: la.hash, remote: la.remote.expect("synced") }
            }
            LocalContent::Refresh => Op::RefreshBase {
                node: node.expect("synced"),
                path,
                local_hash: la.hash,
                remote: la.remote.expect("synced"),
            },
        });
    }

    plan.ops.sort_by_key(Op::phase); // stable: keeps per-node order within a phase
    plan
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestNamer;
    impl Namer for TestNamer {
        fn conflict_name(&self, path: &VaultPath, taken: &dyn Fn(&str) -> bool) -> VaultPath {
            suffixed(path, " (conflict test)", taken)
        }
    }

    fn p(s: &str) -> VaultPath {
        VaultPath::new(s).unwrap()
    }
    fn h(s: &str) -> ContentHash {
        ContentHash::of(s.as_bytes())
    }
    fn lf(content: &str) -> LocalFile {
        LocalFile { hash: h(content), size: content.len() as u64 }
    }
    fn rf(id: &str, path: &str, content: &str, rev: &str) -> RemoteFile {
        RemoteFile { id: RemoteId(id.into()), path: p(path), hash: Some(format!("r:{content}")), rev: Rev(rev.into()) }
    }
    fn base(node: &str, path: &str, content: &str, id: &str, rev: &str) -> BaseRow {
        BaseRow {
            node: NodeId(node.into()),
            path: p(path),
            local_hash: h(content),
            remote_id: RemoteId(id.into()),
            remote_rev: Rev(rev.into()),
            remote_hash: Some(format!("r:{content}")),
        }
    }

    struct Case {
        local: Vec<(&'static str, &'static str)>,
        remote: Vec<RemoteFile>,
        base: Vec<BaseRow>,
    }
    impl Case {
        fn plan(&self) -> Plan {
            let local = self.local.iter().map(|(path, c)| (p(path), lf(c))).collect();
            let remote = self.remote.iter().map(|r| (r.id.clone(), r.clone())).collect();
            reconcile(&local, &remote, &self.base, &TestNamer)
        }
    }

    fn n(s: &str) -> NodeId {
        NodeId(s.into())
    }

    // ---- research §4.2, one test per row ----

    #[test]
    fn row_new_local_uploads() {
        let plan = Case { local: vec![("a.md", "x")], remote: vec![], base: vec![] }.plan();
        assert_eq!(plan.ops, vec![Op::Upload { node: None, path: p("a.md"), hash: h("x") }]);
    }

    #[test]
    fn row_new_remote_downloads() {
        let r = rf("r1", "a.md", "x", "1");
        let plan = Case { local: vec![], remote: vec![r.clone()], base: vec![] }.plan();
        assert_eq!(plan.ops, vec![Op::Download { remote: r, path: p("a.md") }]);
    }

    #[test]
    fn row_both_new_same_path_is_create_create() {
        let r = rf("r1", "a.md", "y", "1");
        let plan = Case { local: vec![("a.md", "x")], remote: vec![r.clone()], base: vec![] }.plan();
        assert_eq!(plan.ops, vec![Op::CreateCreate { node: None, path: p("a.md"), local_hash: h("x"), remote: r }]);
    }

    #[test]
    fn row_unchanged_does_nothing() {
        let plan = Case {
            local: vec![("a.md", "x")],
            remote: vec![rf("r1", "a.md", "x", "1")],
            base: vec![base("n1", "a.md", "x", "r1", "1")],
        }
        .plan();
        assert!(plan.ops.is_empty());
    }

    #[test]
    fn row_local_edit_pushes() {
        let r = rf("r1", "a.md", "x", "1");
        let plan = Case {
            local: vec![("a.md", "x2")],
            remote: vec![r.clone()],
            base: vec![base("n1", "a.md", "x", "r1", "1")],
        }
        .plan();
        assert_eq!(plan.ops, vec![Op::Push { node: n("n1"), path: p("a.md"), hash: h("x2"), remote: r }]);
    }

    #[test]
    fn row_remote_edit_pulls() {
        let r = rf("r1", "a.md", "x2", "2");
        let plan = Case {
            local: vec![("a.md", "x")],
            remote: vec![r.clone()],
            base: vec![base("n1", "a.md", "x", "r1", "1")],
        }
        .plan();
        assert_eq!(plan.ops, vec![Op::Pull { node: n("n1"), path: p("a.md"), expect_local: Some(h("x")), remote: r }]);
    }

    #[test]
    fn row_both_edited_is_both() {
        let r = rf("r1", "a.md", "x2", "2");
        let plan = Case {
            local: vec![("a.md", "x3")],
            remote: vec![r.clone()],
            base: vec![base("n1", "a.md", "x", "r1", "1")],
        }
        .plan();
        assert_eq!(plan.ops, vec![Op::Both { node: n("n1"), path: p("a.md"), local_hash: h("x3"), remote: r }]);
    }

    #[test]
    fn rev_bump_with_same_content_only_refreshes_base() {
        let r = rf("r1", "a.md", "x", "2");
        let plan = Case {
            local: vec![("a.md", "x")],
            remote: vec![r.clone()],
            base: vec![base("n1", "a.md", "x", "r1", "1")],
        }
        .plan();
        assert_eq!(plan.ops, vec![Op::RefreshBase { node: n("n1"), path: p("a.md"), local_hash: h("x"), remote: r }]);
    }

    #[test]
    fn row_local_delete_trashes_remote() {
        let r = rf("r1", "a.md", "x", "1");
        let plan =
            Case { local: vec![], remote: vec![r.clone()], base: vec![base("n1", "a.md", "x", "r1", "1")] }.plan();
        assert_eq!(plan.ops, vec![Op::TrashRemote { node: n("n1"), remote: r }]);
        assert_eq!(plan.deletes(), 1);
    }

    #[test]
    fn row_remote_delete_trashes_local() {
        let plan =
            Case { local: vec![("a.md", "x")], remote: vec![], base: vec![base("n1", "a.md", "x", "r1", "1")] }.plan();
        assert_eq!(plan.ops, vec![Op::TrashLocal { node: n("n1"), path: p("a.md"), hash: h("x") }]);
    }

    #[test]
    fn row_local_delete_vs_remote_edit_edit_wins() {
        let r = rf("r1", "a.md", "x2", "2");
        let plan =
            Case { local: vec![], remote: vec![r.clone()], base: vec![base("n1", "a.md", "x", "r1", "1")] }.plan();
        assert_eq!(plan.ops, vec![Op::Pull { node: n("n1"), path: p("a.md"), expect_local: None, remote: r }]);
    }

    #[test]
    fn row_local_edit_vs_remote_delete_edit_wins() {
        let plan =
            Case { local: vec![("a.md", "x2")], remote: vec![], base: vec![base("n1", "a.md", "x", "r1", "1")] }.plan();
        assert_eq!(plan.ops, vec![Op::Upload { node: Some(n("n1")), path: p("a.md"), hash: h("x2") }]);
    }

    #[test]
    fn row_deleted_on_both_sides_drops_base() {
        let plan = Case { local: vec![], remote: vec![], base: vec![base("n1", "a.md", "x", "r1", "1")] }.plan();
        assert_eq!(plan.ops, vec![Op::DropBase { node: n("n1") }]);
    }

    // ---- renames (research §4.3) ----

    #[test]
    fn local_rename_is_detected_by_content_and_renamed_remotely() {
        let r = rf("r1", "a.md", "x", "1");
        let plan = Case {
            local: vec![("b/c.md", "x")],
            remote: vec![r.clone()],
            base: vec![base("n1", "a.md", "x", "r1", "1")],
        }
        .plan();
        assert_eq!(
            plan.ops,
            vec![
                Op::RenameRemote { node: n("n1"), remote: r.clone(), to: p("b/c.md") },
                Op::RefreshBase { node: n("n1"), path: p("b/c.md"), local_hash: h("x"), remote: r },
            ]
        );
    }

    #[test]
    fn ambiguous_rename_degrades_to_delete_and_create() {
        // two identical files vanished and one identical file appeared: can't tell which moved
        let plan = Case {
            local: vec![("new.md", "same")],
            remote: vec![rf("r1", "a.md", "same", "1"), rf("r2", "b.md", "same", "1")],
            base: vec![base("n1", "a.md", "same", "r1", "1"), base("n2", "b.md", "same", "r2", "1")],
        }
        .plan();
        assert_eq!(plan.deletes(), 2);
        assert!(plan.ops.iter().any(|o| matches!(o, Op::Upload { path, .. } if *path == p("new.md"))));
    }

    #[test]
    fn remote_rename_applies_locally() {
        let r = rf("r1", "z.md", "x", "1");
        let plan = Case {
            local: vec![("a.md", "x")],
            remote: vec![r.clone()],
            base: vec![base("n1", "a.md", "x", "r1", "1")],
        }
        .plan();
        assert_eq!(
            plan.ops,
            vec![
                Op::RenameLocal { node: n("n1"), from: p("a.md"), to: p("z.md"), hash: h("x") },
                Op::RefreshBase { node: n("n1"), path: p("z.md"), local_hash: h("x"), remote: r },
            ]
        );
    }

    #[test]
    fn rename_on_one_side_edit_on_the_other_composes() {
        let r = rf("r1", "a.md", "x2", "2");
        let plan = Case {
            local: vec![("b.md", "x")],
            remote: vec![r.clone()],
            base: vec![base("n1", "a.md", "x", "r1", "1")],
        }
        .plan();
        assert_eq!(plan.ops[0], Op::RenameRemote { node: n("n1"), remote: r.clone(), to: p("b.md") });
        assert_eq!(plan.ops[1], Op::Pull { node: n("n1"), path: p("b.md"), expect_local: Some(h("x")), remote: r });
    }

    #[test]
    fn rename_rename_remote_wins_with_notice() {
        let r = rf("r1", "remote.md", "x", "1");
        let plan = Case {
            local: vec![("local.md", "x")],
            remote: vec![r.clone()],
            base: vec![base("n1", "a.md", "x", "r1", "1")],
        }
        .plan();
        assert_eq!(
            plan.ops[0],
            Op::RenameLocal { node: n("n1"), from: p("local.md"), to: p("remote.md"), hash: h("x") }
        );
        assert_eq!(plan.notices, vec![Notice::RenameRename { local: p("local.md"), remote: p("remote.md") }]);
    }

    // ---- names (research §4.4) ----

    #[test]
    fn remote_duplicates_keep_lowest_id_and_rename_the_rest() {
        let r1 = rf("r1", "a.md", "x", "1");
        let r2 = rf("r2", "A.md", "y", "1");
        let plan = Case { local: vec![], remote: vec![r1.clone(), r2.clone()], base: vec![] }.plan();
        assert_eq!(
            plan.ops,
            vec![
                Op::RenameRemoteDuplicate { remote: r2, to: p("A (conflict r2).md") },
                Op::Download { remote: r1, path: p("a.md") },
            ]
        );
    }

    #[test]
    fn identical_remote_duplicates_are_trashed_not_renamed() {
        let r1 = rf("r1", "a.md", "same", "1");
        let r2 = rf("r2", "a.md", "same", "1");
        let plan = Case { local: vec![], remote: vec![r1.clone(), r2.clone()], base: vec![] }.plan();
        assert_eq!(
            plan.ops,
            vec![Op::TrashRemoteDuplicate { remote: r2 }, Op::Download { remote: r1, path: p("a.md") }]
        );
        assert_eq!(plan.deletes(), 0, "an identical duplicate is not a user-visible delete");
    }

    #[test]
    fn vanished_remote_with_new_file_at_same_path_re_pairs() {
        // our base points at r2 (a trashed duplicate); r1 lives at the same path
        let r1 = rf("r1", "a.md", "x", "1");
        let plan = Case {
            local: vec![("a.md", "x")],
            remote: vec![r1.clone()],
            base: vec![base("n1", "a.md", "x", "r2", "1")],
        }
        .plan();
        assert_eq!(
            plan.ops,
            vec![Op::CreateCreate { node: Some(n("n1")), path: p("a.md"), local_hash: h("x"), remote: r1 }]
        );
    }

    #[test]
    fn sentinel_is_re_uploaded_never_trashed() {
        let plan =
            Case { local: vec![(SENTINEL, "{}")], remote: vec![], base: vec![base("n1", SENTINEL, "{}", "r1", "1")] }
                .plan();
        assert_eq!(plan.ops, vec![Op::Upload { node: Some(n("n1")), path: p(SENTINEL), hash: h("{}") }]);
    }

    #[test]
    fn new_local_file_clashing_with_remote_path_is_moved_aside() {
        // a synced file was renamed remotely onto a name a new local file already uses
        let r = rf("r1", "b.md", "x", "1");
        let plan = Case {
            local: vec![("a.md", "x"), ("b.md", "mine")],
            remote: vec![r.clone()],
            base: vec![base("n1", "a.md", "x", "r1", "1")],
        }
        .plan();
        assert_eq!(plan.ops[0], Op::MoveAside { from: p("b.md"), to: p("b (conflict test).md"), hash: h("mine") });
        assert!(plan.ops.contains(&Op::RenameLocal { node: n("n1"), from: p("a.md"), to: p("b.md"), hash: h("x") }));
        assert!(plan.ops.contains(&Op::Upload { node: None, path: p("b (conflict test).md"), hash: h("mine") }));
    }

    #[test]
    fn remote_file_pairs_with_the_exact_local_spelling() {
        let r = rf("r1", "Daily.md", "x", "1");
        let plan =
            Case { local: vec![("Daily.md", "x"), ("daily.md", "y")], remote: vec![r.clone()], base: vec![] }.plan();
        assert!(plan.ops.contains(&Op::CreateCreate {
            node: None,
            path: p("Daily.md"),
            local_hash: h("x"),
            remote: r
        }));
        assert!(plan.ops.contains(&Op::MoveAside {
            from: p("daily.md"),
            to: p("daily (conflict test).md"),
            hash: h("y")
        }));
    }

    #[test]
    fn case_variants_of_new_local_files_get_distinct_names() {
        let plan = Case { local: vec![("Note.md", "1"), ("note.md", "2")], remote: vec![], base: vec![] }.plan();
        let uploads: Vec<_> = plan
            .ops
            .iter()
            .filter_map(|o| match o {
                Op::Upload { path, .. } => Some(path.collision_key()),
                _ => None,
            })
            .collect();
        assert_eq!(uploads.len(), 2);
        assert_ne!(uploads[0], uploads[1]);
    }

    #[test]
    fn ops_are_ordered_renames_then_deletes_then_content() {
        let plan = Case {
            local: vec![("moved.md", "m"), ("edited.md", "e2")],
            remote: vec![
                rf("r1", "moved-src.md", "m", "1"),
                rf("r2", "edited.md", "e", "1"),
                rf("r3", "gone.md", "g", "1"),
            ],
            base: vec![
                base("n1", "moved-src.md", "m", "r1", "1"),
                base("n2", "edited.md", "e", "r2", "1"),
                base("n3", "gone.md", "g", "r3", "1"),
            ],
        }
        .plan();
        let phases: Vec<u8> = plan.ops.iter().map(Op::phase).collect();
        let mut sorted = phases.clone();
        sorted.sort();
        assert_eq!(phases, sorted);
        assert!(matches!(plan.ops[0], Op::RenameRemote { .. }));
    }
}
