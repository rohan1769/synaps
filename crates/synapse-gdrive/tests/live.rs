//! Live tests against the real Google Drive of the signed-in account. Opt-in:
//!
//! ```sh
//! synapse drive login
//! cargo test -p synapse-gdrive --test live -- --ignored --nocapture --test-threads 1
//! ```
//!
//! Each test makes its own vault folder `My Drive/Synapse/synapse-live-<random>` and moves it to
//! the Drive trash at the end (also when the test fails).

use std::path::Path;
use std::sync::Arc;

use synapse_core::VaultPath;
use synapse_gdrive::{AccountFile, DriveProvider};
use synapse_secrets::KeyringStore;
use synapse_sync::model::{NodeId, RemoteId, Rev};
use synapse_sync::remote::NewFile;
use synapse_sync::vault_fs::VaultFs;
use synapse_sync::{Engine, EngineConfig, Options, RemoteProvider, State, SystemEnv, WriteOutcome};
use synapse_vault::{Expect, Vault};

fn provider() -> Arc<DriveProvider> {
    let client = synapse_gdrive::load_client(None).expect("OAuth client file");
    let file = AccountFile::default_location().expect("config dir");
    let (_, p) = synapse_gdrive::connect(&client, &KeyringStore, &file).expect("signed in: run `synapse drive login`");
    Arc::new(p)
}

fn unique(prefix: &str) -> String {
    let mut b = [0u8; 4];
    getrandom::fill(&mut b).unwrap();
    format!("{prefix}-{:08x}", u32::from_le_bytes(b))
}

/// Moves a Drive folder to the trash when dropped.
struct TrashOnDrop(Arc<DriveProvider>, Option<RemoteId>);
impl Drop for TrashOnDrop {
    fn drop(&mut self) {
        if let Some(id) = &self.1 {
            match self.0.stat(id) {
                Ok(Some(e)) => {
                    let _ = self.0.trash(id, &e.rev);
                    eprintln!("moved test folder {} to the Drive trash", e.name);
                }
                other => eprintln!("cleanup: {other:?}"),
            }
        }
    }
}

struct Device {
    vault: Arc<Vault>,
    engine: Engine,
    _dirs: (tempfile::TempDir, tempfile::TempDir),
}

fn device(name: &str, vault_name: &str, remote: &Arc<DriveProvider>, join: Option<&Path>) -> Device {
    let root = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    if let Some(src) = join {
        std::fs::create_dir_all(root.path().join(".synapse")).unwrap();
        std::fs::copy(src.join(".synapse/vault.json"), root.path().join(".synapse/vault.json")).unwrap();
    }
    let vault = Arc::new(Vault::open(root.path(), data.path(), true).unwrap());
    let r: Arc<dyn RemoteProvider> = remote.clone();
    let engine = Engine::new(
        Box::new(VaultFs::new(vault.clone())),
        r,
        State::open(&data.path().join("sync.db")).unwrap(),
        Box::new(SystemEnv { utc_offset_minutes: 0 }),
        EngineConfig::new(vault.id().to_string(), vault_name, name),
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
    for _ in 0..10 {
        let r = d.engine.sync(Options::default()).unwrap();
        assert_eq!(r.paused, None, "paused");
        if !r.busy {
            return;
        }
    }
    panic!("sync did not settle");
}

fn files(d: &Device) -> Vec<String> {
    let mut v: Vec<String> = walk(d.vault.root(), d.vault.root());
    v.sort();
    v
}

fn walk(base: &Path, dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).unwrap() {
        let e = e.unwrap();
        let path = e.path();
        if e.file_type().unwrap().is_dir() {
            out.extend(walk(base, &path));
        } else {
            out.push(path.strip_prefix(base).unwrap().to_string_lossy().replace('\\', "/"));
        }
    }
    out
}

#[test]
#[ignore = "talks to the real Google Drive; run with --ignored after `synapse drive login`"]
fn two_devices_sync_through_real_drive() {
    let drive = provider();
    let name = unique("synapse-live");
    let mut a = device("laptop", &name, &drive, None);
    let mut cleanup = TrashOnDrop(drive.clone(), None);

    a.vault.write_text(&p("Inbox.md"), "# Inbox\n- one\n- two\n- three\n- four\n", Expect::Absent).unwrap();
    a.vault.write_text(&p("Projects/Plan.md"), "# Plan\n", Expect::Absent).unwrap();
    a.vault.write_text(&p("Old.md"), "to be deleted\n", Expect::Absent).unwrap();
    // > 5 MiB: exercises the resumable upload path
    let big: Vec<u8> = (0..6 * 1024 * 1024u32).map(|i| (i % 251) as u8).collect();
    a.vault.write(&p("attachments/big.bin"), &big, Expect::Absent).unwrap();
    sync(&mut a);
    cleanup.1 = a.engine.state().read().root().unwrap();
    eprintln!("A uploaded; vault folder My Drive/Synapse/{name}");

    let mut b = device("desktop", &name, &drive, Some(a.vault.root()));
    sync(&mut b);
    assert_eq!(files(&a), files(&b));
    assert_eq!(b.vault.read(&p("attachments/big.bin")).unwrap().bytes, big);

    // non-overlapping edits merge; rename on A, delete on B
    let inbox = text(&a, "Inbox.md").unwrap();
    a.vault.write_text(&p("Inbox.md"), &inbox.replace("- one", "- ONE"), Expect::Anything).unwrap();
    b.vault.write_text(&p("Inbox.md"), &inbox.replace("- four", "- FOUR"), Expect::Anything).unwrap();
    a.vault.rename(&p("Projects/Plan.md"), &p("Projects/Roadmap.md")).unwrap();
    b.vault.delete(&p("Old.md"), Expect::Anything).unwrap();
    sync(&mut a);
    sync(&mut b);
    sync(&mut a);
    assert_eq!(text(&a, "Inbox.md").as_deref(), Some("# Inbox\n- ONE\n- two\n- three\n- FOUR\n"));
    assert_eq!(text(&a, "Inbox.md"), text(&b, "Inbox.md"));
    assert!(text(&b, "Projects/Roadmap.md").is_some() && text(&b, "Projects/Plan.md").is_none());
    assert!(text(&a, "Old.md").is_none());

    // same line on both: conflict copy, nothing lost
    a.vault.write_text(&p("Inbox.md"), "# Inbox\n- from A\n", Expect::Anything).unwrap();
    b.vault.write_text(&p("Inbox.md"), "# Inbox\n- from B\n", Expect::Anything).unwrap();
    sync(&mut a);
    sync(&mut b);
    sync(&mut a);
    assert_eq!(files(&a), files(&b));
    let all: String = files(&a).iter().filter(|f| f.starts_with("Inbox")).map(|f| text(&a, f).unwrap()).collect();
    assert!(all.contains("from A") && all.contains("from B"), "both versions survive: {:?}", files(&a));
    let rows: Vec<_> = [&a, &b]
        .iter()
        .flat_map(|d| d.engine.state().read().conflicts().unwrap())
        .map(|c| (c.kind, c.path.to_string(), c.copy_path.map(|p| p.to_string())))
        .collect();
    eprintln!("files: {:?}\nconflicts: {rows:?}", files(&a));
    let copies = files(&a).iter().filter(|f| f.contains("(conflict")).count();
    assert_eq!(copies, 1, "exactly one conflict copy");
}

#[test]
#[ignore = "talks to the real Google Drive; run with --ignored after `synapse drive login`"]
fn emulated_cas_on_real_drive() {
    let drive = provider();
    let name = unique("synapse-live-cas");
    let root = drive.ensure_root(&unique("vault-id"), &name).unwrap();
    let _cleanup = TrashOnDrop(drive.clone(), Some(root.clone()));

    let id = drive.generate_id().unwrap();
    let node = NodeId("n1".into());
    let created =
        drive.create_file(NewFile { id: &id, parent: &root, name: "a.md", node: &node, bytes: b"v1\n" }).unwrap();
    // idempotent create: same ID again returns the existing file
    let again =
        drive.create_file(NewFile { id: &id, parent: &root, name: "a.md", node: &node, bytes: b"v1\n" }).unwrap();
    assert_eq!(again.id, created.id);
    let r1 = created.rev.clone();

    // a write with the right expectation succeeds; one with a stale expectation is refused
    let WriteOutcome::Ok(e2) = drive.update_content(&id, b"v2\n", &r1).unwrap() else { panic!("expected Ok") };
    assert!(matches!(drive.update_content(&id, b"stale\n", &r1).unwrap(), WriteOutcome::PreconditionFailed(_)));
    let WriteOutcome::Ok(e3) = drive.update_content(&id, b"v3\n", &e2.rev).unwrap() else { panic!("expected Ok") };
    assert_eq!(drive.download(&id, None).unwrap(), b"v3\n");
    assert_eq!(drive.download(&id, Some(&e2.rev)).unwrap(), b"v2\n");

    // the revision audit sees the history in order
    assert_eq!(drive.revisions_after(&id, &r1).unwrap(), vec![e2.rev.clone(), e3.rev.clone()]);
    drive.pin_revision(&id, &e2.rev).unwrap();

    // rename keeps the revision (so a rename never looks like an edit)
    let sub = drive.generate_id().unwrap();
    drive.create_folder(&sub, &root, "Sub").unwrap();
    let WriteOutcome::Ok(moved) = drive.move_rename(&id, &sub, "b.md", &e3.rev).unwrap() else { panic!() };
    assert_eq!((moved.name.as_str(), moved.parent.as_ref(), &moved.rev), ("b.md", Some(&sub), &e3.rev));

    // trash keeps the revision too (otherwise our trash would undo itself), and a trashed file
    // refuses content writes (the spike showed Drive itself would accept them)
    let WriteOutcome::Ok(t) = drive.trash(&id, &e3.rev).unwrap() else { panic!("trash was undone") };
    assert!(t.trashed);
    assert_eq!(t.rev, e3.rev);
    assert!(matches!(
        drive.update_content(&id, b"into the trash\n", &e3.rev).unwrap(),
        WriteOutcome::PreconditionFailed(_)
    ));
    assert!(drive.revisions_after(&id, &Rev("unknown".into())).unwrap().len() >= 2);

    // the listing sees the subtree; the change feed works from its cursor
    let (entries, cursor) = drive.list_all(&root).unwrap();
    assert!(entries.iter().any(|e| e.id == sub));
    let page = drive.changes_since(&cursor).unwrap();
    assert!(!page.more || !page.next.0.is_empty());
}

#[test]
#[ignore = "talks to the real Google Drive; run with --ignored after `synapse drive login`"]
fn link_existing_vault_on_a_second_device() {
    use synapse_gdrive::vaults::{LinkError, StaleState, link};
    let drive = provider();
    let name = unique("synapse-live");
    let mut a = device("laptop", &name, &drive, None);
    let mut cleanup = TrashOnDrop(drive.clone(), None);
    a.vault.write_text(&p("Notes/Hello.md"), "# Hello\n", Expect::Absent).unwrap();
    sync(&mut a);
    cleanup.1 = a.engine.state().read().root().unwrap();

    // B finds the vault by its tag and links it into a new, empty folder
    let found = drive.list_vaults().unwrap();
    let v = found.iter().find(|v| v.vault_id == a.vault.id().to_string()).expect("vault listed");
    assert_eq!(v.name, name);
    assert_eq!(Some(&v.folder), cleanup.1.as_ref());
    let parent = tempfile::tempdir().unwrap();
    let root = parent.path().join("linked");
    let data = tempfile::tempdir().unwrap();
    let data_dir = data.path().to_path_buf();
    let m = link(&drive, v, &root, |_| Ok(data_dir.clone()), StaleState::Refuse).unwrap();
    assert_eq!(m.id, a.vault.id());
    assert_eq!(
        std::fs::read(root.join(".synapse/vault.json")).unwrap(),
        std::fs::read(a.vault.root().join(".synapse/vault.json")).unwrap(),
        "the sentinel is copied byte for byte"
    );
    // a second link with that sync state is refused
    let other = parent.path().join("again");
    assert!(matches!(
        link(&drive, v, &other, |_| Ok(data_dir.clone()), StaleState::Refuse),
        Err(LinkError::AlreadyOnDevice)
    ));
    assert!(!other.join(".synapse").exists());

    // the first sync downloads everything, without conflicts
    let vault = Arc::new(Vault::open(&root, data.path(), false).unwrap());
    let r: Arc<dyn RemoteProvider> = drive.clone();
    let state = State::open(&data.path().join("sync.db")).unwrap();
    assert_eq!(state.read().root().unwrap().as_ref(), Some(&v.folder), "points at the chosen folder");
    let engine = Engine::new(
        Box::new(VaultFs::new(vault.clone())),
        r,
        state,
        Box::new(SystemEnv { utc_offset_minutes: 0 }),
        EngineConfig::new(vault.id().to_string(), &name, "desktop"),
    );
    let mut b = Device { vault, engine, _dirs: (parent, data) };
    sync(&mut b);
    assert_eq!(files(&a), files(&b));
    assert!(b.engine.state().read().conflicts().unwrap().is_empty());
}
