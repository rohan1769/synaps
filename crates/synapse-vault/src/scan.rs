//! Reconciliation scan: the **source of truth** for what changed on disk.
//!
//! File watchers miss events (sleep/resume, network drives, dual-boot edits, editor quirks), so
//! the watcher is only a hint that triggers a scan sooner. The scanner walks the vault and
//! compares with its previous view. To stay fast it reuses a file's hash when size and mtime are
//! unchanged, except for "racy" files modified within the last 2 seconds of the previous scan
//! (a file can change twice within one timestamp tick; git has the same problem).

use std::collections::BTreeMap;
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use synapse_core::{ContentHash, VaultPath};

use crate::ignore::IgnoreRules;
use crate::{Vault, VaultError};

const RACY_WINDOW: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileEntry {
    pub size: u64,
    /// Modification time in nanoseconds since the Unix epoch.
    pub mtime_ns: u128,
    pub hash: ContentHash,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ScanDiff {
    pub added: Vec<VaultPath>,
    pub modified: Vec<VaultPath>,
    pub removed: Vec<VaultPath>,
    /// Files skipped (unreadable, non-UTF-8 names, …) with the reason.
    pub errors: Vec<(String, String)>,
}

impl ScanDiff {
    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.modified.is_empty() && self.removed.is_empty()
    }
}

/// Holds the previous scan's view. Serializable so it can be persisted between runs.
/// Temp files from interrupted saves (crash, power cut) older than this are deleted by a scan.
pub const STALE_TEMP_AGE: Duration = Duration::from_secs(60 * 60);
const TEMP_PREFIXES: [&str; 2] = [".synapse-tmp-", ".synapse-rename-"];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Scanner {
    files: BTreeMap<VaultPath, FileEntry>,
    /// When the previous scan started (ns since epoch).
    last_scan_ns: u128,
    #[serde(skip)]
    pub rules: IgnoreRules,
    /// Leftover `.synapse-tmp-*` files older than this are removed during a scan.
    #[serde(skip, default = "default_stale_age")]
    pub stale_temp_age: Duration,
}

fn default_stale_age() -> Duration {
    STALE_TEMP_AGE
}

impl Default for Scanner {
    fn default() -> Self {
        Self { files: BTreeMap::new(), last_scan_ns: 0, rules: IgnoreRules::default(), stale_temp_age: STALE_TEMP_AGE }
    }
}

impl Scanner {
    pub fn new(rules: IgnoreRules) -> Self {
        Self { rules, ..Default::default() }
    }

    pub fn files(&self) -> &BTreeMap<VaultPath, FileEntry> {
        &self.files
    }

    /// Walk the vault, update the view and report what changed since the previous scan.
    pub fn scan(&mut self, vault: &Vault) -> Result<ScanDiff, VaultError> {
        let started = now_ns();
        let mut diff = ScanDiff::default();
        let mut seen: BTreeMap<VaultPath, FileEntry> = BTreeMap::new();
        let root = vault.root();
        let rules = self.rules.clone();
        let walker = walkdir::WalkDir::new(root).follow_links(false).into_iter().filter_entry(|e| {
            e.depth() == 0 || !(e.file_type().is_dir() && rules.is_ignored_dir(&e.file_name().to_string_lossy()))
        });
        for entry in walker {
            let entry = match entry {
                Ok(e) => e,
                Err(e) => {
                    diff.errors.push((e.path().map(|p| p.display().to_string()).unwrap_or_default(), e.to_string()));
                    continue;
                }
            };
            if !entry.file_type().is_file() {
                continue;
            }
            let name = entry.file_name().to_string_lossy();
            if TEMP_PREFIXES.iter().any(|p| name.starts_with(p)) {
                // Synapse's own temp files: an interrupted save left this behind. The real file
                // is intact (atomic rename), so a stale temp file is garbage. Fresh ones may
                // belong to a save in progress and are left alone.
                let stale = entry
                    .metadata()
                    .ok()
                    .and_then(|m| m.modified().ok())
                    .and_then(|t| t.elapsed().ok())
                    .is_some_and(|age| age >= self.stale_temp_age);
                if stale {
                    let _ = std::fs::remove_file(entry.path());
                }
                continue;
            }
            let path = match VaultPath::from_absolute(root, entry.path()) {
                Ok(p) if !self.rules.is_ignored(&p) => p,
                Ok(_) => continue,
                Err(e) => {
                    diff.errors.push((entry.path().display().to_string(), e.to_string()));
                    continue;
                }
            };
            match self.entry_for(&path, entry.path()) {
                Ok(fe) => {
                    match self.files.get(&path) {
                        None => diff.added.push(path.clone()),
                        Some(old) if old.hash != fe.hash => diff.modified.push(path.clone()),
                        Some(_) => {}
                    }
                    seen.insert(path, fe);
                }
                Err(e) => diff.errors.push((path.to_string(), e.to_string())),
            }
        }
        diff.removed = self.files.keys().filter(|p| !seen.contains_key(*p)).cloned().collect();
        diff.added.sort();
        diff.modified.sort();
        self.files = seen;
        self.last_scan_ns = started;
        Ok(diff)
    }

    fn entry_for(&self, path: &VaultPath, abs: &Path) -> std::io::Result<FileEntry> {
        let meta = std::fs::metadata(abs)?;
        let size = meta.len();
        let mtime_ns = meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos());
        if let Some(prev) = self.files.get(path) {
            let racy = mtime_ns + RACY_WINDOW.as_nanos() >= self.last_scan_ns;
            if prev.size == size && prev.mtime_ns == mtime_ns && !racy {
                return Ok(prev.clone());
            }
        }
        let bytes = std::fs::read(abs)?;
        Ok(FileEntry { size, mtime_ns, hash: ContentHash::of(&bytes) })
    }
}

fn now_ns() -> u128 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Expect;
    use crate::testutil::*;

    #[test]
    fn detects_added_modified_removed_and_ignores_internal() {
        let t = vault();
        let mut s = Scanner::new(IgnoreRules::default());
        t.vault.write_text(&p("a.md"), "a", Expect::Absent).unwrap();
        t.vault.write_text(&p("dir/b.md"), "b", Expect::Absent).unwrap();
        std::fs::create_dir_all(t.vault.root().join(".obsidian")).unwrap();
        std::fs::write(t.vault.root().join(".obsidian/app.json"), "{}").unwrap();

        let d = s.scan(&t.vault).unwrap();
        assert_eq!(d.added, vec![p("a.md"), p("dir/b.md")]); // .synapse and .obsidian ignored
        assert!(s.scan(&t.vault).unwrap().is_empty(), "second scan with no changes is empty");

        std::fs::write(t.vault.fs_path(&p("a.md")), "a changed externally").unwrap();
        std::fs::remove_file(t.vault.fs_path(&p("dir/b.md"))).unwrap();
        std::fs::write(t.vault.root().join("c.md"), "c").unwrap();
        let d = s.scan(&t.vault).unwrap();
        assert_eq!(d.added, vec![p("c.md")]);
        assert_eq!(d.modified, vec![p("a.md")]);
        assert_eq!(d.removed, vec![p("dir/b.md")]);
    }

    #[test]
    fn same_size_same_second_edit_is_still_detected() {
        // the "racy" case: content changes but size stays equal and mtime may not move
        let t = vault();
        let mut s = Scanner::new(IgnoreRules::default());
        let path = p("r.md");
        std::fs::write(t.vault.fs_path(&path), "aaaa").unwrap();
        s.scan(&t.vault).unwrap();
        std::fs::write(t.vault.fs_path(&path), "bbbb").unwrap();
        assert_eq!(s.scan(&t.vault).unwrap().modified, vec![path]);
    }

    #[test]
    fn scanner_state_round_trips() {
        let t = vault();
        let mut s = Scanner::new(IgnoreRules::default());
        t.vault.write_text(&p("a.md"), "a", Expect::Absent).unwrap();
        s.scan(&t.vault).unwrap();
        let json = serde_json::to_string(&s).unwrap();
        let mut restored: Scanner = serde_json::from_str(&json).unwrap();
        assert!(restored.scan(&t.vault).unwrap().is_empty());
    }
}
