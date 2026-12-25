//! Fault injection: SIGKILL a process in the middle of saving, many times, and prove the note is
//! always either the complete old version or the complete new version, never torn or truncated.
//! (M1 acceptance gap G3: "no capture/note is ever lost, kill-test during save".)
//!
//! The test re-executes its own binary as a child "writer" process (selected by an env var).

#![cfg(unix)]

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use synapse_core::VaultPath;
use synapse_vault::{Expect, IgnoreRules, Scanner, Vault};

const CHILD_ENV: &str = "SYNAPSE_CRASH_CHILD_ROOT";
const SIZE: usize = 2 * 1024 * 1024;

fn version(byte: u8) -> Vec<u8> {
    vec![byte; SIZE]
}

/// Child mode: overwrite the note forever, alternating two full versions.
#[test]
fn crash_child_writer() {
    let Ok(root) = std::env::var(CHILD_ENV) else { return }; // normal test run: no-op
    let data = format!("{root}.data");
    let vault = Vault::open(Path::new(&root), Path::new(&data), false).unwrap();
    let path = VaultPath::new("note.md").unwrap();
    let (a, b) = (version(b'a'), version(b'b'));
    let mut flip = false;
    std::fs::write(format!("{root}.ready"), b"").unwrap(); // the parent's kill timer starts now
    loop {
        vault.write(&path, if flip { &a } else { &b }, Expect::Anything).unwrap();
        flip = !flip;
    }
}

fn jitter_ms(i: u32) -> u64 {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().subsec_nanos();
    u64::from((nanos ^ i.wrapping_mul(2_654_435_761)) % 60)
}

/// Half-written files of saves in progress or interrupted.
fn temp_files(root: &Path) -> usize {
    std::fs::read_dir(root)
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with(".synapse-tmp-"))
        .count()
}

fn wait_for(what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting until {what}");
        std::thread::sleep(Duration::from_micros(200));
    }
}

#[test]
fn sigkill_during_save_never_tears_a_note() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("vault");
    std::fs::create_dir_all(&root).unwrap();
    let data = dir.path().join("vault.data");
    let ready = dir.path().join("vault.ready");
    let vault = Vault::open(&root, &data, true).unwrap();
    let path = VaultPath::new("note.md").unwrap();
    vault.write(&path, &version(b'a'), Expect::Absent).unwrap();
    drop(vault);

    let exe = std::env::current_exe().unwrap();
    let (a, b) = (version(b'a'), version(b'b'));
    let mut kills = 0;
    let mut interrupted = 0;
    let started = Instant::now();
    for i in 0..150u32 {
        let _ = std::fs::remove_file(&ready);
        let mut child = Command::new(&exe)
            .args(["--exact", "crash_child_writer", "--nocapture", "--test-threads=1"])
            .env(CHILD_ENV, &root)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        // Start-up and the work before the temp file (hashing, history, fsync) can each outlast any
        // fixed delay on some machines (macOS CI). So half the kills wait for the temp file itself
        // and land mid-write at any speed; the rest come at random points of a save.
        wait_for("the writer starts saving", || ready.exists());
        if i % 2 == 0 {
            wait_for("a save writes its temp file", || temp_files(&root) > interrupted);
        } else {
            std::thread::sleep(Duration::from_millis(jitter_ms(i)));
        }
        child.kill().unwrap(); // SIGKILL: no destructors, no flush, like a crash or power cut
        child.wait().unwrap();
        kills += 1;
        interrupted = temp_files(&root); // a killed save leaves its temp file behind

        let on_disk = std::fs::read(root.join("note.md")).expect("note must always exist");
        assert!(
            on_disk == a || on_disk == b,
            "kill #{i}: note is torn or truncated ({} bytes, first byte {:?})",
            on_disk.len(),
            on_disk.first()
        );
    }

    // Evidence that kills landed mid-write: each interrupted save leaves its temp file behind.
    let leftovers = temp_files(&root);
    assert!(leftovers > 0, "no kill interrupted a write; the test proved nothing");

    // Leftover temp files from killed writes must never be mistaken for notes...
    let vault = Vault::open(&root, &data, false).unwrap();
    let mut scanner = Scanner::new(IgnoreRules::default());
    scanner.scan(&vault).unwrap();
    let files: Vec<_> = scanner.files().keys().map(|p| p.to_string()).collect();
    assert_eq!(files, vec!["note.md"], "only the real note is visible to the index");
    // ...and stale ones are cleaned up so they don't accumulate (or get synced).
    let mut cleaner = Scanner::new(IgnoreRules::default());
    cleaner.stale_temp_age = Duration::ZERO;
    cleaner.scan(&vault).unwrap();
    assert_eq!(temp_files(&root), 0, "stale temp files are removed by the scanner");
    eprintln!(
        "{kills} SIGKILLs during saves in {:.1}s: note always intact; {leftovers} interrupted mid-write; temp files cleaned",
        started.elapsed().as_secs_f64()
    );
}
