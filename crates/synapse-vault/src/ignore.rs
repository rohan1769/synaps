//! Files and folders that are not part of the knowledge base.

use synapse_core::VaultPath;

/// Folders never indexed: VCS, other apps' config, Synapse's own config folder (templates there
/// are read explicitly, not indexed as notes), trash and sync-tool internals.
const IGNORED_DIRS: &[&str] =
    &[".git", ".obsidian", ".synapse", ".trash", ".stversions", ".stfolder", "node_modules", ".dropbox.cache"];

/// File-name prefixes/suffixes of temporary files (ours and other tools').
const IGNORED_PREFIXES: &[&str] = &[".synapse-tmp-", ".synapse-rename-", "~$", ".~lock.", ".syncthing."];
const IGNORED_SUFFIXES: &[&str] = &[".tmp", ".partial", ".swp", ".swx", "~"];
const IGNORED_NAMES: &[&str] = &[".DS_Store", "Thumbs.db", "desktop.ini", ".tmp.drivedownload", ".tmp.driveupload"];

#[derive(Debug, Clone, Default)]
pub struct IgnoreRules {
    /// Extra folder names to skip (from settings).
    pub extra_dirs: Vec<String>,
    /// Include `.synapse/` (vault.json, templates, shared settings, feedback logs). The index
    /// skips it; sync must not (sync-architecture §2).
    pub include_config: bool,
}

impl IgnoreRules {
    /// Rules for sync: like the index's, but `.synapse/` is synced.
    pub fn for_sync() -> Self {
        Self { include_config: true, ..Self::default() }
    }

    /// Is this folder name skipped entirely?
    pub fn is_ignored_dir(&self, name: &str) -> bool {
        if self.include_config && name == ".synapse" {
            return false;
        }
        IGNORED_DIRS.contains(&name) || self.extra_dirs.iter().any(|d| d == name)
    }

    /// Is this file (or any of its ancestor folders) ignored?
    pub fn is_ignored(&self, path: &VaultPath) -> bool {
        let mut segs = path.as_str().split('/').peekable();
        while let Some(seg) = segs.next() {
            if segs.peek().is_some() {
                if self.is_ignored_dir(seg) {
                    return true;
                }
            } else {
                // the last segment may itself be an ignored folder (watchers report folder events)
                return is_ignored_file_name(seg) || self.is_ignored_dir(seg);
            }
        }
        false
    }
}

fn is_ignored_file_name(name: &str) -> bool {
    IGNORED_NAMES.contains(&name)
        || IGNORED_PREFIXES.iter().any(|p| name.starts_with(p))
        || IGNORED_SUFFIXES.iter().any(|s| name.ends_with(s))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ignores_internal_and_temp_files() {
        let r = IgnoreRules::default();
        let ig = |s: &str| r.is_ignored(&VaultPath::new(s).unwrap());
        assert!(ig(".git/config"));
        assert!(ig(".obsidian"));
        assert!(ig(".obsidian/app.json"));
        assert!(ig(".synapse/vault.json"));
        assert!(ig("Notes/.synapse-tmp-abc"));
        assert!(ig("Notes/~$draft.docx"));
        assert!(ig("Notes/.DS_Store"));
        assert!(!ig("Notes/idea.md"));
        assert!(!ig("Attachments/scan.pdf"));
        assert!(!ig("my.git.notes.md"));
    }

    #[test]
    fn sync_rules_include_synapse_config_only() {
        let r = IgnoreRules::for_sync();
        let ig = |s: &str| r.is_ignored(&VaultPath::new(s).unwrap());
        assert!(!ig(".synapse/vault.json"));
        assert!(!ig(".synapse/templates/Meeting.md"));
        assert!(ig(".git/config"));
        assert!(ig(".trash/old.md"));
        assert!(ig("Notes/.synapse-tmp-abc"));
    }
}
