//! Atomic, compare-and-swap writes, renames and deletes.

use std::io::Write;
use std::path::Path;

use synapse_core::{ContentHash, VaultPath};

use crate::history::HistoryReason;
use crate::{Vault, VaultError};

/// What the caller believes is currently on disk. The write only happens if that's true.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Expect {
    /// The file must not exist (creating a new note).
    Absent,
    /// The file must currently have exactly this content (the version the editor loaded).
    Hash(ContentHash),
    /// Overwrite whatever is there. Reserved for internal recovery paths; still snapshots history.
    Anything,
}

impl Vault {
    /// Atomically write `bytes` to `path` if the file matches `expect`.
    /// Returns the hash of the new content. Parent folders are created as needed.
    pub fn write(&self, path: &VaultPath, bytes: &[u8], expect: Expect) -> Result<ContentHash, VaultError> {
        let abs = self.checked_path(path)?;
        let current = self.current_hash(path)?;
        check(path, expect, current)?;
        let new_hash = ContentHash::of(bytes);
        if current == Some(new_hash) {
            return Ok(new_hash); // nothing to do; avoid touching mtime (and waking sync/watchers)
        }
        if let Some(old) = current {
            let old_bytes = std::fs::read(&abs).map_err(|e| VaultError::io(&abs, e))?;
            if ContentHash::of(&old_bytes) != old {
                // changed between our check and now
                return Err(VaultError::Conflict { path: path.clone(), expected: Some(old), found: None });
            }
            self.history.record(self.id(), path, &old_bytes, HistoryReason::Overwrite)?;
        }
        if let Some(parent) = abs.parent() {
            std::fs::create_dir_all(parent).map_err(|e| VaultError::io(parent, e))?;
        }
        // Final re-check immediately before the rename to keep the race window tiny.
        let latest = self.current_hash(path)?;
        if latest != current {
            return Err(VaultError::Conflict { path: path.clone(), expected: current, found: latest });
        }
        atomic_replace(&abs, bytes)?;
        Ok(new_hash)
    }

    /// Convenience for UTF-8 text.
    pub fn write_text(&self, path: &VaultPath, text: &str, expect: Expect) -> Result<ContentHash, VaultError> {
        self.write(path, text.as_bytes(), expect)
    }

    /// Move a file. Refuses to overwrite an existing target, including a target that differs
    /// only by letter case (those collide on Windows/macOS and would break sync).
    pub fn rename(&self, from: &VaultPath, to: &VaultPath) -> Result<(), VaultError> {
        let src = self.checked_path(from)?;
        let dst = self.checked_path(to)?;
        if !src.exists() {
            return Err(VaultError::NotFound(from.clone()));
        }
        let case_only = from.collision_key() == to.collision_key() && from != to;
        if !case_only && (dst.exists() || self.case_collision(to)?) {
            return Err(VaultError::AlreadyExists(to.clone()));
        }
        if let Some(parent) = dst.parent() {
            std::fs::create_dir_all(parent).map_err(|e| VaultError::io(parent, e))?;
        }
        if case_only {
            // two-step rename so case-insensitive filesystems actually change the name
            let tmp = src.with_file_name(format!(".synapse-rename-{}", synapse_core::NoteId::new()));
            std::fs::rename(&src, &tmp).map_err(|e| VaultError::io(&src, e))?;
            std::fs::rename(&tmp, &dst).map_err(|e| VaultError::io(&dst, e))?;
        } else {
            std::fs::rename(&src, &dst).map_err(|e| VaultError::io(&src, e))?;
        }
        sync_dir(dst.parent());
        Ok(())
    }

    /// Delete a file if it matches `expect`: snapshot it into history, then move it to the OS trash.
    pub fn delete(&self, path: &VaultPath, expect: Expect) -> Result<(), VaultError> {
        let abs = self.checked_path(path)?;
        let current = self.current_hash(path)?;
        if current.is_none() {
            return Err(VaultError::NotFound(path.clone()));
        }
        check(path, expect, current)?;
        let bytes = std::fs::read(&abs).map_err(|e| VaultError::io(&abs, e))?;
        self.history.record(self.id(), path, &bytes, HistoryReason::Delete)?;
        trash::delete(&abs).map_err(|e| VaultError::Trash(e.to_string()))?;
        Ok(())
    }

    /// Does another file in the same folder have the same name ignoring case?
    fn case_collision(&self, path: &VaultPath) -> Result<bool, VaultError> {
        let dir = path.parent().map(|p| self.fs_path(&p)).unwrap_or_else(|| self.root().to_path_buf());
        let Ok(entries) = std::fs::read_dir(&dir) else { return Ok(false) };
        let want = path.file_name().to_lowercase();
        Ok(entries.flatten().any(|e| e.file_name().to_string_lossy().to_lowercase() == want))
    }

    /// Restore a history version over the current file (itself recorded in history first).
    pub fn restore(&self, path: &VaultPath, version: ContentHash) -> Result<ContentHash, VaultError> {
        let bytes = self.history.blob(&version)?;
        self.write(path, &bytes, Expect::Anything)
    }
}

fn check(path: &VaultPath, expect: Expect, current: Option<ContentHash>) -> Result<(), VaultError> {
    let ok = match expect {
        Expect::Absent => current.is_none(),
        Expect::Hash(h) => current == Some(h),
        Expect::Anything => true,
    };
    if ok {
        Ok(())
    } else {
        let expected = match expect {
            Expect::Hash(h) => Some(h),
            _ => None,
        };
        Err(VaultError::Conflict { path: path.clone(), expected, found: current })
    }
}

/// Write via temp file + fsync + rename. The temp file lives in the target's directory so the
/// rename never crosses filesystems (which would not be atomic).
pub(crate) fn atomic_replace(target: &Path, bytes: &[u8]) -> Result<(), VaultError> {
    let dir = target.parent().expect("vault files always have a parent directory");
    let mut tmp =
        tempfile::Builder::new().prefix(".synapse-tmp-").tempfile_in(dir).map_err(|e| VaultError::io(dir, e))?;
    tmp.write_all(bytes).map_err(|e| VaultError::io(tmp.path(), e))?;
    tmp.as_file().sync_all().map_err(|e| VaultError::io(tmp.path(), e))?;
    // preserve the existing file's permissions (tempfile creates 0600 on Unix)
    if let Ok(meta) = std::fs::metadata(target) {
        let _ = std::fs::set_permissions(tmp.path(), meta.permissions());
    } else {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(tmp.path(), std::fs::Permissions::from_mode(0o644));
        }
    }
    tmp.persist(target).map_err(|e| VaultError::io(target, e.error))?;
    sync_dir(Some(dir));
    Ok(())
}

/// Flush the directory entry so the rename itself survives a power loss (Unix only).
fn sync_dir(dir: Option<&Path>) {
    #[cfg(unix)]
    if let Some(d) = dir
        && let Ok(f) = std::fs::File::open(d)
    {
        let _ = f.sync_all();
    }
    #[cfg(not(unix))]
    let _ = dir;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::*;

    #[test]
    fn create_then_update_with_cas() {
        let t = vault();
        let path = p("Projects/Synapse/Synapse.md");
        let h1 = t.vault.write_text(&path, "# v1\n", Expect::Absent).unwrap();
        assert_eq!(t.vault.read(&path).unwrap().text().unwrap(), "# v1\n");
        let h2 = t.vault.write_text(&path, "# v2\n", Expect::Hash(h1)).unwrap();
        assert_ne!(h1, h2);
        assert_eq!(t.vault.read(&path).unwrap().hash, h2);
    }

    #[test]
    fn stale_hash_is_a_conflict_and_writes_nothing() {
        let t = vault();
        let path = p("note.md");
        let h1 = t.vault.write_text(&path, "original\n", Expect::Absent).unwrap();
        // someone else edits the file (another editor, sync)
        std::fs::write(t.vault.fs_path(&path), "external edit\n").unwrap();
        let err = t.vault.write_text(&path, "my edit\n", Expect::Hash(h1)).unwrap_err();
        assert!(matches!(err, VaultError::Conflict { .. }));
        assert_eq!(t.vault.read(&path).unwrap().text().unwrap(), "external edit\n");
    }

    #[test]
    fn creating_over_existing_file_is_refused() {
        let t = vault();
        let path = p("a.md");
        t.vault.write_text(&path, "x", Expect::Absent).unwrap();
        assert!(matches!(t.vault.write_text(&path, "y", Expect::Absent), Err(VaultError::Conflict { .. })));
    }

    #[test]
    fn overwrite_records_history_and_restore_works() {
        let t = vault();
        let path = p("journal.md");
        let h1 = t.vault.write_text(&path, "day one\n", Expect::Absent).unwrap();
        t.vault.write_text(&path, "day two\n", Expect::Hash(h1)).unwrap();
        let entries = t.vault.history().entries(t.vault.id(), &path).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].hash, h1);
        t.vault.restore(&path, h1).unwrap();
        assert_eq!(t.vault.read(&path).unwrap().text().unwrap(), "day one\n");
        // restoring recorded the "day two" version too: nothing is ever lost
        assert_eq!(t.vault.history().entries(t.vault.id(), &path).unwrap().len(), 2);
    }

    #[test]
    fn identical_write_is_a_no_op() {
        let t = vault();
        let path = p("same.md");
        let h = t.vault.write_text(&path, "same", Expect::Absent).unwrap();
        assert_eq!(t.vault.write_text(&path, "same", Expect::Hash(h)).unwrap(), h);
        assert!(t.vault.history().entries(t.vault.id(), &path).unwrap().is_empty());
    }

    #[test]
    fn no_temp_files_left_behind() {
        let t = vault();
        let path = p("dir/a.md");
        t.vault.write_text(&path, "x", Expect::Absent).unwrap();
        let leftovers: Vec<_> = std::fs::read_dir(t.vault.root().join("dir"))
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with(".synapse-tmp-"))
            .collect();
        assert!(leftovers.is_empty());
    }

    #[test]
    fn rename_refuses_overwrite_and_case_collisions() {
        let t = vault();
        t.vault.write_text(&p("a.md"), "a", Expect::Absent).unwrap();
        t.vault.write_text(&p("b.md"), "b", Expect::Absent).unwrap();
        assert!(matches!(t.vault.rename(&p("a.md"), &p("b.md")), Err(VaultError::AlreadyExists(_))));
        assert!(matches!(t.vault.rename(&p("a.md"), &p("B.md")), Err(VaultError::AlreadyExists(_))));
        t.vault.rename(&p("a.md"), &p("folder/c.md")).unwrap();
        assert_eq!(t.vault.read(&p("folder/c.md")).unwrap().text().unwrap(), "a");
        // case-only rename of the same file is allowed
        t.vault.rename(&p("folder/c.md"), &p("folder/C.md")).unwrap();
        assert!(t.vault.fs_path(&p("folder/C.md")).exists());
    }

    #[test]
    fn delete_checks_hash_and_keeps_history() {
        let t = vault();
        let path = p("gone.md");
        let h = t.vault.write_text(&path, "bye", Expect::Absent).unwrap();
        let wrong = ContentHash::of(b"other");
        assert!(matches!(t.vault.delete(&path, Expect::Hash(wrong)), Err(VaultError::Conflict { .. })));
        // OS trash may be unavailable in sandboxed test environments; history must be written first either way
        let res = t.vault.delete(&path, Expect::Hash(h));
        let entries = t.vault.history().entries(t.vault.id(), &path).unwrap();
        assert_eq!(entries.last().unwrap().hash, h);
        if res.is_ok() {
            assert!(!t.vault.fs_path(&path).exists());
        }
    }
}
