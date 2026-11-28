//! Filesystem watcher: a low-latency **hint** that something changed.
//!
//! Events are debounced (editors often write a file several times per save) and translated to
//! vault paths. Because watchers can drop events, a [`WatchEvent::Rescan`] is emitted on watcher
//! errors, and callers should also run the [`crate::Scanner`] periodically.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::Duration;

use notify::RecursiveMode;
use notify_debouncer_full::{DebounceEventResult, Debouncer, RecommendedCache, new_debouncer};
use synapse_core::VaultPath;

use crate::VaultError;
use crate::ignore::IgnoreRules;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WatchEvent {
    /// These paths (files or folders) may have changed: re-check them.
    Changed(Vec<VaultPath>),
    /// The watcher lost track (error/overflow): do a full reconciliation scan.
    Rescan,
}

pub struct VaultWatcher {
    _debouncer: Debouncer<notify::RecommendedWatcher, RecommendedCache>,
    rx: Receiver<WatchEvent>,
}

impl VaultWatcher {
    /// Start watching `root` recursively. `debounce` of ~300–500 ms suits editors' save bursts.
    pub fn start(root: &Path, rules: IgnoreRules, debounce: Duration) -> Result<Self, VaultError> {
        let root = root.canonicalize().map_err(|e| VaultError::io(root, e))?;
        let (tx, rx) = mpsc::channel();
        let handler_root = root.clone();
        let mut debouncer = new_debouncer(debounce, None, move |res: DebounceEventResult| {
            let event = match res {
                Ok(events) => {
                    let paths: BTreeSet<VaultPath> = events
                        .iter()
                        .flat_map(|e| e.event.paths.iter())
                        .filter_map(|p| VaultPath::from_absolute(&handler_root, p).ok())
                        .filter(|p| !rules.is_ignored(p))
                        .collect();
                    if paths.is_empty() {
                        return;
                    }
                    WatchEvent::Changed(paths.into_iter().collect())
                }
                Err(errors) => {
                    tracing::warn!(?errors, "file watcher error; requesting full rescan");
                    WatchEvent::Rescan
                }
            };
            let _ = tx.send(event);
        })
        .map_err(|e| VaultError::Watch(e.to_string()))?;
        debouncer.watch(&root, RecursiveMode::Recursive).map_err(|e| VaultError::Watch(e.to_string()))?;
        Ok(Self { _debouncer: debouncer, rx })
    }

    /// Wait up to `timeout` for the next event.
    pub fn next(&self, timeout: Duration) -> Option<WatchEvent> {
        match self.rx.recv_timeout(timeout) {
            Ok(e) => Some(e),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => Some(WatchEvent::Rescan),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::*;

    #[test]
    fn reports_external_edits_and_skips_ignored() {
        let t = vault();
        let w = VaultWatcher::start(t.vault.root(), IgnoreRules::default(), Duration::from_millis(200)).unwrap();
        std::thread::sleep(Duration::from_millis(100));
        std::fs::create_dir_all(t.vault.root().join(".obsidian")).unwrap();
        std::fs::write(t.vault.root().join(".obsidian/workspace.json"), "{}").unwrap();
        std::fs::write(t.vault.root().join("external.md"), "written by another editor").unwrap();

        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        let mut seen = BTreeSet::new();
        while std::time::Instant::now() < deadline && !seen.contains(&p("external.md")) {
            if let Some(WatchEvent::Changed(paths)) = w.next(Duration::from_millis(500)) {
                seen.extend(paths);
            }
        }
        assert!(seen.contains(&p("external.md")), "saw {seen:?}");
        assert!(!seen.iter().any(|p| p.as_str().starts_with(".obsidian")));
    }
}
