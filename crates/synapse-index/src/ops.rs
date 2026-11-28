//! Vault operations that touch several files: rename/move with link updates, and delete.
//!
//! Renames are two-phase so the user stays in control (principle: no silent changes):
//! 1. [`VaultSession::plan_rename`] computes every edit (which notes, how many links) without
//!    writing anything; the UI shows it for confirmation.
//! 2. [`VaultSession::apply_rename`] moves the file, then rewrites each linking note with
//!    compare-and-swap against the hash seen during planning. A note edited in between is
//!    reported, not overwritten. Every overwritten version is in local history.

use serde::Serialize;
use synapse_core::{ContentHash, VaultPath};
use synapse_markdown::LinkResolver;
use synapse_markdown::rewrite::{LinkSyntax, relative_path, rewrite_links};
use synapse_vault::{Expect, VaultError};

use crate::{IndexError, VaultSession};

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct PlannedEdit {
    /// Note to rewrite (its path *before* the rename).
    pub path: String,
    pub links: usize,
    #[serde(skip)]
    old_hash: ContentHash,
    #[serde(skip)]
    new_text: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct RenamePlan {
    pub from: String,
    pub to: String,
    pub edits: Vec<PlannedEdit>,
    pub total_links: usize,
}

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct RenameOutcome {
    pub updated: Vec<String>,
    /// Notes whose links could not be updated (e.g. edited meanwhile), with the reason.
    pub failed: Vec<(String, String)>,
}

#[derive(Debug, thiserror::Error)]
pub enum OpError {
    #[error("{0} does not exist")]
    NotFound(String),
    #[error("{0} already exists")]
    Exists(String),
    #[error("{0}")]
    Invalid(String),
    #[error(transparent)]
    Vault(#[from] VaultError),
    #[error(transparent)]
    Index(#[from] IndexError),
}

/// The link text Obsidian would write for `to` from `source`: the bare name if it resolves
/// uniquely, otherwise the vault path (without `.md` for notes).
fn wiki_target_for(after: &LinkResolver, to: &VaultPath, source: &VaultPath, prefer_path: bool) -> String {
    let full = if to.is_markdown() { to.as_str().trim_end_matches(".md").to_owned() } else { to.as_str().to_owned() };
    if prefer_path {
        return full;
    }
    let short = if to.is_markdown() { to.file_stem().to_owned() } else { to.file_name().to_owned() };
    // Only use the bare name when it is unambiguous: other tools may break ties differently.
    if after.name_matches(&short) == 1 && after.resolve(&short, source).as_ref() == Some(to) { short } else { full }
}

impl VaultSession {
    pub fn plan_rename(&self, from: &VaultPath, to: &VaultPath) -> Result<RenamePlan, OpError> {
        if from == to {
            return Err(OpError::Invalid("the new name is the same as the old one".into()));
        }
        if self.vault.current_hash(from)?.is_none() {
            return Err(OpError::NotFound(from.to_string()));
        }
        if self.vault.current_hash(to)?.is_some() {
            return Err(OpError::Exists(to.to_string()));
        }
        if from.is_markdown() != to.is_markdown() {
            return Err(OpError::Invalid("renaming must keep the file type (.md stays .md)".into()));
        }

        let before = self.index.link_resolver()?;
        let mut after = LinkResolver::new();
        for d in self.index.documents()? {
            let Ok(p) = VaultPath::new(&d.path) else { continue };
            let aliases = self.index.aliases(&p)?;
            after.add(if &p == from { to.clone() } else { p }, &aliases);
        }

        let mut sources: Vec<VaultPath> =
            self.index.backlinks(from)?.into_iter().filter_map(|b| VaultPath::new(&b.from).ok()).collect();
        if from.is_markdown() {
            sources.push(from.clone()); // its own relative links / self-links may need updating
        }
        sources.sort();
        sources.dedup();

        let mut edits = vec![];
        for src in sources {
            if !src.is_markdown() {
                continue;
            }
            let file = self.vault.read(&src)?;
            let Ok(text) = std::str::from_utf8(&file.bytes) else { continue };
            let src_after = if &src == from { to.clone() } else { src.clone() };
            let (new_text, links) = rewrite_links(text, |syntax, target| {
                let resolved = before.resolve(target, &src)?;
                match syntax {
                    LinkSyntax::Wiki if &resolved == from => {
                        Some(wiki_target_for(&after, to, &src_after, target.contains('/')))
                    }
                    LinkSyntax::Wiki => None,
                    LinkSyntax::Markdown => {
                        let dest = if &resolved == from { to.clone() } else { resolved };
                        let new = relative_path(src_after.as_str(), dest.as_str());
                        (new != target).then_some(new)
                    }
                }
            });
            if links > 0 {
                edits.push(PlannedEdit { path: src.to_string(), links, old_hash: file.hash, new_text });
            }
        }
        let total_links = edits.iter().map(|e| e.links).sum();
        Ok(RenamePlan { from: from.to_string(), to: to.to_string(), edits, total_links })
    }

    pub fn apply_rename(&mut self, plan: &RenamePlan) -> Result<RenameOutcome, OpError> {
        let from = VaultPath::new(&plan.from).map_err(|e| OpError::Invalid(e.to_string()))?;
        let to = VaultPath::new(&plan.to).map_err(|e| OpError::Invalid(e.to_string()))?;
        self.vault.rename(&from, &to)?;
        let mut outcome = RenameOutcome::default();
        for edit in &plan.edits {
            let target =
                if edit.path == plan.from { to.clone() } else { VaultPath::new(&edit.path).expect("planned path") };
            match self.vault.write_text(&target, &edit.new_text, Expect::Hash(edit.old_hash)) {
                Ok(_) => outcome.updated.push(target.to_string()),
                Err(e) => outcome.failed.push((target.to_string(), e.to_string())),
            }
        }
        self.refresh()?;
        Ok(outcome)
    }

    /// Move a file to the OS trash (after snapshotting it into history), if it is unchanged
    /// since the caller saw `expected` (pass `None` to skip the check for attachments).
    pub fn delete(&mut self, path: &VaultPath, expected: Option<ContentHash>) -> Result<(), OpError> {
        let expect = expected.map_or(Expect::Anything, Expect::Hash);
        self.vault.delete(path, expect)?;
        self.refresh()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::VaultSession;

    fn session(files: &[(&str, &str)]) -> (tempfile::TempDir, VaultSession) {
        let root = tempfile::tempdir().unwrap();
        for (p, t) in files {
            let abs = root.path().join(p);
            std::fs::create_dir_all(abs.parent().unwrap()).unwrap();
            std::fs::write(abs, t).unwrap();
        }
        let mut s = VaultSession::open(root.path(), true).unwrap();
        s.refresh().unwrap();
        (root, s)
    }

    fn read(s: &VaultSession, p: &str) -> String {
        s.vault.read(&VaultPath::new(p).unwrap()).unwrap().text().unwrap().to_owned()
    }

    fn p(s: &str) -> VaultPath {
        VaultPath::new(s).unwrap()
    }

    #[test]
    fn rename_updates_every_backlink_form() {
        let (_r, mut s) = session(&[
            ("Old.md", "# Old\n[Sibling](Sub/Sib.md)\n"),
            (
                "Sub/Sib.md",
                "---\nproject: \"[[Old]]\"\n---\nSee [[Old#Intro|intro]] and [o](../Old.md).\n`[[Old]]` stays.\n",
            ),
            ("Daily.md", "Worked on [[old]] today. ![[Old]]\n"),
            ("Unrelated.md", "Nothing here [[Else]]\n"),
        ]);
        let plan = s.plan_rename(&p("Old.md"), &p("Projects/New Name.md")).unwrap();
        assert_eq!(plan.total_links, 6);
        assert_eq!(
            plan.edits.iter().map(|e| e.path.as_str()).collect::<Vec<_>>(),
            vec!["Daily.md", "Old.md", "Sub/Sib.md"]
        );

        let out = s.apply_rename(&plan).unwrap();
        assert!(out.failed.is_empty(), "{:?}", out.failed);
        assert_eq!(read(&s, "Daily.md"), "Worked on [[New Name]] today. ![[New Name]]\n");
        assert_eq!(
            read(&s, "Sub/Sib.md"),
            "---\nproject: \"[[New Name]]\"\n---\nSee [[New Name#Intro|intro]] and [o](../Projects/New%20Name.md).\n`[[Old]]` stays.\n"
        );
        // the moved note's own relative link is recomputed from its new folder
        assert_eq!(read(&s, "Projects/New Name.md"), "# Old\n[Sibling](../Sub/Sib.md)\n");
        assert_eq!(read(&s, "Unrelated.md"), "Nothing here [[Else]]\n");
        assert_eq!(s.index.unresolved_links().unwrap().len(), 1); // only [[Else]]
    }

    #[test]
    fn ambiguous_new_name_uses_full_path() {
        let (_r, mut s) = session(&[("A.md", "[[Old]]"), ("Old.md", "x"), ("Other/Target.md", "y")]);
        let plan = s.plan_rename(&p("Old.md"), &p("Here/Target.md")).unwrap();
        s.apply_rename(&plan).unwrap();
        // "Target" alone would resolve to the other note from A.md's location, so the path is written
        let a = read(&s, "A.md");
        assert!(a == "[[Here/Target]]", "got {a}");
        assert_eq!(s.index.unresolved_links().unwrap().len(), 0);
    }

    #[test]
    fn note_edited_after_planning_is_reported_not_overwritten() {
        let (_r, mut s) = session(&[("Old.md", "x"), ("B.md", "[[Old]]")]);
        let plan = s.plan_rename(&p("Old.md"), &p("New.md")).unwrap();
        std::fs::write(s.vault.fs_path(&p("B.md")), "[[Old]] plus a concurrent edit").unwrap();
        let out = s.apply_rename(&plan).unwrap();
        assert_eq!(out.failed.len(), 1);
        assert_eq!(read(&s, "B.md"), "[[Old]] plus a concurrent edit");
    }

    #[test]
    fn refuses_bad_renames() {
        let (_r, s) = session(&[("A.md", "a"), ("B.md", "b")]);
        assert!(matches!(s.plan_rename(&p("A.md"), &p("B.md")), Err(OpError::Exists(_))));
        assert!(matches!(s.plan_rename(&p("Z.md"), &p("Y.md")), Err(OpError::NotFound(_))));
        assert!(matches!(s.plan_rename(&p("A.md"), &p("A.txt")), Err(OpError::Invalid(_))));
    }
}
