//! End to end on real folders: two vault folders on disk (two "devices"), each with its own
//! app-data and sync.db, syncing through the fake Drive. Also the safety guards.

use std::path::Path;
use std::sync::Arc;

use synapse_core::VaultPath;
use synapse_sync::engine::stamp;
use synapse_sync::model::{NodeId, Stamp};
use synapse_sync::testkit::FakeRemote;
use synapse_sync::vault_fs::VaultFs;
use synapse_sync::{Engine, EngineConfig, Env, Options, PauseReason, RemoteProvider, State};
use synapse_vault::{Expect, Vault};

struct TestEnv(u64, &'static str);
impl Env for TestEnv {
    fn now(&self) -> Stamp {
        stamp(1_764_928_320_000, 0) // 2025-12-05 09:52 UTC
    }
    fn new_node_id(&mut self) -> NodeId {
        self.0 += 1;
        NodeId(format!("{}-{}", self.1, self.0))
    }
}

struct Device {
    vault: Arc<Vault>,
    engine: Engine,
    _dirs: (tempfile::TempDir, tempfile::TempDir),
}

fn device(name: &'static str, remote: &Arc<FakeRemote>, manifest_from: Option<&Path>) -> Device {
    let root = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    if let Some(src) = manifest_from {
        // joining an existing vault: same vault.json (in the app, "link existing Drive vault")
        std::fs::create_dir_all(root.path().join(".synapse")).unwrap();
        std::fs::copy(src.join(".synapse/vault.json"), root.path().join(".synapse/vault.json")).unwrap();
    }
    let vault = Arc::new(Vault::open(root.path(), data.path(), true).unwrap());
    let state = State::open(&data.path().join("sync.db")).unwrap();
    let r: Arc<dyn RemoteProvider> = remote.clone();
    let engine = Engine::new(
        Box::new(VaultFs::new(vault.clone())),
        r,
        state,
        Box::new(TestEnv(0, name)),
        EngineConfig::new(vault.id().to_string(), "Test", name),
    );
    Device { vault, engine, _dirs: (root, data) }
}

fn p(s: &str) -> VaultPath {
    VaultPath::new(s).unwrap()
}

fn text(d: &Device, path: &str) -> Option<String> {
    d.vault.read(&p(path)).ok().map(|r| r.text().unwrap().to_owned())
}

fn sync(d: &mut Device) {
    let r = d.engine.sync(Options::default()).unwrap();
    assert_eq!(r.paused, None);
    assert!(!r.busy);
}

#[test]
fn two_vault_folders_converge_with_merge_and_conflict_copy() {
    let remote = Arc::new(FakeRemote::new(1));
    let mut a = device("laptop", &remote, None);
    a.vault.write_text(&p("Projects/Plan.md"), "# Plan\n- one\n- two\n- three\n", Expect::Absent).unwrap();
    a.vault.write_text(&p(".synapse/templates/Meeting.md"), "# {{title}}\n", Expect::Absent).unwrap();
    sync(&mut a);

    let mut b = device("desktop", &remote, Some(a.vault.root()));
    sync(&mut b);
    assert_eq!(text(&b, "Projects/Plan.md").as_deref(), Some("# Plan\n- one\n- two\n- three\n"));
    assert_eq!(text(&b, ".synapse/templates/Meeting.md").as_deref(), Some("# {{title}}\n"), ".synapse/ syncs");

    // non-overlapping edits on both devices merge automatically
    let h = a.vault.read(&p("Projects/Plan.md")).unwrap().hash;
    a.vault.write_text(&p("Projects/Plan.md"), "# Plan v2\n- one\n- two\n- three\n", Expect::Hash(h)).unwrap();
    let h = b.vault.read(&p("Projects/Plan.md")).unwrap().hash;
    b.vault.write_text(&p("Projects/Plan.md"), "# Plan\n- one\n- two\n- three\n- four\n", Expect::Hash(h)).unwrap();
    sync(&mut a);
    sync(&mut b);
    sync(&mut a);
    let merged = "# Plan v2\n- one\n- two\n- three\n- four\n";
    assert_eq!(text(&a, "Projects/Plan.md").as_deref(), Some(merged));
    assert_eq!(text(&b, "Projects/Plan.md").as_deref(), Some(merged));

    // overlapping edits: canonical takes the remote version, the local one becomes a conflict copy
    let h = a.vault.read(&p("Projects/Plan.md")).unwrap().hash;
    a.vault.write_text(&p("Projects/Plan.md"), "# Plan by laptop\n", Expect::Hash(h)).unwrap();
    let h = b.vault.read(&p("Projects/Plan.md")).unwrap().hash;
    b.vault.write_text(&p("Projects/Plan.md"), "# Plan by desktop\n", Expect::Hash(h)).unwrap();
    sync(&mut a);
    sync(&mut b);
    sync(&mut a);
    assert_eq!(text(&b, "Projects/Plan.md").as_deref(), Some("# Plan by laptop\n"));
    let copy = "Projects/Plan (conflict 2025-12-05 0952 desktop).md";
    assert_eq!(text(&b, copy).as_deref(), Some("# Plan by desktop\n"));
    assert_eq!(text(&a, copy).as_deref(), Some("# Plan by desktop\n"), "the copy syncs to every device");
    let conflicts = b.engine.state().read().conflicts().unwrap();
    assert!(conflicts.iter().any(|c| c.kind == "edit_edit" && c.copy_path.as_ref().map(|c| c.as_str()) == Some(copy)));
}

#[test]
fn unmounted_vault_pauses_instead_of_deleting_everything() {
    let remote = Arc::new(FakeRemote::new(2));
    let mut a = device("laptop", &remote, None);
    for i in 0..5 {
        a.vault.write_text(&p(&format!("n{i}.md")), "x\n", Expect::Absent).unwrap();
    }
    sync(&mut a);
    // the folder's contents vanish (drive unmounted, folder moved): the sentinel goes with them
    for e in std::fs::read_dir(a.vault.root()).unwrap() {
        let e = e.unwrap();
        if e.file_type().unwrap().is_dir() {
            std::fs::remove_dir_all(e.path()).unwrap();
        } else {
            std::fs::remove_file(e.path()).unwrap();
        }
    }
    let r = a.engine.sync(Options::default()).unwrap();
    assert_eq!(r.paused, Some(PauseReason::VaultMissing));
    assert_eq!(remote.tree().len(), 6, "nothing was trashed remotely");
}

#[test]
fn mass_delete_pauses_until_confirmed() {
    let remote = Arc::new(FakeRemote::new(3));
    let mut a = device("laptop", &remote, None);
    for i in 0..20 {
        a.vault.write_text(&p(&format!("n{i}.md")), &format!("{i}\n"), Expect::Absent).unwrap();
    }
    sync(&mut a);
    for i in 0..12 {
        std::fs::remove_file(a.vault.root().join(format!("n{i}.md"))).unwrap();
    }
    let r = a.engine.sync(Options::default()).unwrap();
    assert!(matches!(r.paused, Some(PauseReason::MassDelete { deletes: 12, .. })));
    assert_eq!(remote.tree().len(), 21, "nothing deleted before confirmation");
    let r = a.engine.sync(Options { allow_mass_delete: true }).unwrap();
    assert_eq!(r.paused, None);
    assert_eq!(remote.tree().len(), 9, "deleted files went to the Drive trash");
}

#[test]
fn remote_root_in_trash_pauses() {
    let remote = Arc::new(FakeRemote::new(4));
    let mut a = device("laptop", &remote, None);
    a.vault.write_text(&p("a.md"), "x\n", Expect::Absent).unwrap();
    sync(&mut a);
    remote.external_trash(&remote.root().unwrap());
    let r = a.engine.sync(Options::default()).unwrap();
    assert_eq!(r.paused, Some(PauseReason::RemoteRootMissing));
    assert!(a.vault.read(&p("a.md")).is_ok(), "local files untouched");
}

#[test]
fn edit_beats_remote_delete() {
    let remote = Arc::new(FakeRemote::new(5));
    let mut a = device("laptop", &remote, None);
    a.vault.write_text(&p("keep.md"), "v1\n", Expect::Absent).unwrap();
    sync(&mut a);
    remote.external_trash(&remote.find("keep.md").unwrap());
    let h = a.vault.read(&p("keep.md")).unwrap().hash;
    a.vault.write_text(&p("keep.md"), "v2 edited offline\n", Expect::Hash(h)).unwrap();
    sync(&mut a);
    assert_eq!(remote.tree().get("keep.md").map(|b| b.as_slice()), Some(&b"v2 edited offline\n"[..]));
}

#[test]
fn a_picked_file_arrives_after_a_relist() {
    let remote = Arc::new(FakeRemote::new(7));
    let mut a = device("laptop", &remote, None);
    a.vault.write_text(&p("Notes/a.md"), "a\n", Expect::Absent).unwrap();
    sync(&mut a);

    // files the user had put in the vault's Drive folder by hand, now picked
    let root = remote.root().unwrap();
    remote.external_grant(&root, "from web.md", b"hello\n");
    a.vault.write_text(&p("same.md"), "same\n", Expect::Absent).unwrap();
    remote.external_grant(&root, "same.md", b"same\n");

    a.engine.relist_remote().unwrap();
    sync(&mut a);
    assert_eq!(text(&a, "from web.md").as_deref(), Some("hello\n"));
    assert_eq!(text(&a, "Notes/a.md").as_deref(), Some("a\n"));
    assert_eq!(remote.tree().len(), 4, "nothing was uploaded twice: {:?}", remote.tree().keys()); // + vault.json
    assert!(a.engine.state().read().conflicts().unwrap().is_empty());
}
