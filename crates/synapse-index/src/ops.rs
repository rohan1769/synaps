//! Vault operations that touch several files: rename/move with link updates, and delete.
//!
//! Renames are two-phase so the user stays in control (principle: no silent changes):
//! 1. [`VaultSession::plan_rename`] computes every edit (which notes, how many links) without
//!    writing anything; the UI shows it for confirmation.
//! 2. [`VaultSession::apply_rename`] moves the file, then rewrites each linking note with
//!    compare-and-swap against the hash seen during planning. A note edited in between is
//!    reported, not overwritten. Every overwritten version is in local history.

use serde::Serialize;
use synapse_core::path::sanitize_file_stem;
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

    /// Store new attachment bytes in `folder` under a unique, portable name (never overwrites:
    /// `name.png`, `name-1.png`, …). Returns the vault path and the text to put inside `![[…]]`
    /// (the bare file name when unique in the vault, otherwise the full path).
    pub fn add_attachment(
        &mut self,
        folder: &VaultPath,
        file_name: &str,
        bytes: &[u8],
    ) -> Result<(VaultPath, String), OpError> {
        self.store_attachment(folder, file_name, bytes, false).map(|(path, link, _)| (path, link))
    }

    /// [`Self::add_attachment`] for files imported from elsewhere: importing the same file again
    /// returns the existing copy. The last value says whether a file was written.
    pub fn import_attachment(
        &mut self,
        folder: &VaultPath,
        file_name: &str,
        bytes: &[u8],
    ) -> Result<(VaultPath, String, bool), OpError> {
        self.store_attachment(folder, file_name, bytes, true)
    }

    /// Store an imported Markdown file, unchanged, as a note in `folder` (`None`: the vault root)
    /// under a unique, portable name. Never overwrites; an identical note already there is
    /// returned instead. The last value says whether a file was written.
    pub fn import_note(
        &mut self,
        folder: Option<&VaultPath>,
        file_name: &str,
        text: &str,
    ) -> Result<(VaultPath, bool), OpError> {
        let (stem, ext) = split_name(file_name)?;
        if !matches!(ext.as_str(), "md" | "markdown") {
            return Err(OpError::Invalid(format!("{file_name:?} is not a Markdown file")));
        }
        let (path, hash, new) = self.write_unique(folder, stem, &ext, text.as_bytes(), true)?;
        if new {
            self.index.reindex_note(&path, text, hash)?;
        }
        Ok((path, new))
    }

    /// Write `bytes` as `stem.ext`, `stem-1.ext`, …: the first free name in `folder`. With
    /// `reuse`, an identical file under one of those names is returned instead (`false`).
    fn write_unique(
        &self,
        folder: Option<&VaultPath>,
        stem: &str,
        ext: &str,
        bytes: &[u8],
        reuse: bool,
    ) -> Result<(VaultPath, ContentHash, bool), OpError> {
        let stem = sanitize_file_stem(stem);
        for n in 0..1000 {
            let name = if n == 0 { format!("{stem}.{ext}") } else { format!("{stem}-{n}.{ext}") };
            let path = match folder {
                Some(f) => f.join(&name),
                None => VaultPath::new(&name),
            }
            .map_err(|e| OpError::Invalid(e.to_string()))?;
            match self.vault.write(&path, bytes, Expect::Absent) {
                Ok(hash) => return Ok((path, hash, true)),
                // name taken: use it if it's this very file, else try the next suffix
                Err(VaultError::Conflict { found, .. }) => {
                    if let Some(hash) = found.filter(|h| reuse && *h == ContentHash::of(bytes)) {
                        return Ok((path, hash, false));
                    }
                }
                Err(e) => return Err(e.into()),
            }
        }
        Err(OpError::Invalid("too many files with that name".into()))
    }

    fn store_attachment(
        &mut self,
        folder: &VaultPath,
        file_name: &str,
        bytes: &[u8],
        reuse: bool,
    ) -> Result<(VaultPath, String, bool), OpError> {
        let (stem, ext) = split_name(file_name)?;
        if ext == "md" {
            return Err(OpError::Invalid("Markdown files are notes, not attachments".into()));
        }
        let (path, hash, new) = self.write_unique(Some(folder), stem, &ext, bytes, reuse)?;
        if new {
            self.index.upsert_attachment(&path, hash, bytes.len() as u64)?;
            self.index.relink()?;
        }
        let resolver = self.index.link_resolver()?;
        let link =
            if resolver.name_matches(path.file_name()) == 1 { path.file_name().to_owned() } else { path.to_string() };
        Ok((path, link, new))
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

/// `"Photo.PNG"` → `("Photo", "png")`.
fn split_name(file_name: &str) -> Result<(&str, String), OpError> {
    match file_name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() && !e.is_empty() && e.len() <= 10 => Ok((s, e.to_ascii_lowercase())),
        _ => Err(OpError::Invalid(format!("{file_name:?} has no file extension"))),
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
    fn imports_never_overwrite_and_reuse_identical_files() {
        let (_r, mut s) = session(&[("Inbox/Plan.md", "mine\n"), ("Ref.md", "[[Trip]]\n")]);
        let inbox = p("Inbox");
        let (a, new) = s.import_note(Some(&inbox), "Plan.md", "theirs\n").unwrap();
        assert_eq!((a.as_str(), new), ("Inbox/Plan-1.md", true));
        assert_eq!(read(&s, "Inbox/Plan.md"), "mine\n");
        let (again, new) = s.import_note(Some(&inbox), "Plan.md", "theirs\n").unwrap();
        assert_eq!((again.as_str(), new), ("Inbox/Plan-1.md", false));

        // the vault root, a non-portable name, and links that were waiting for the note
        let (t, _) = s.import_note(None, "Trip.md", "# Trip\n").unwrap();
        assert_eq!(t.as_str(), "Trip.md");
        assert!(s.index.unresolved_links().unwrap().is_empty());
        let (q, _) = s.import_note(Some(&inbox), "What: now?.md", "x\n").unwrap();
        assert_eq!(q.as_str(), "Inbox/What- now-.md");
        assert!(s.import_note(None, "a.txt", "x").is_err());

        let att = p("Attachments");
        let (f, link, new) = s.import_attachment(&att, "scan.PDF", b"1").unwrap();
        assert_eq!((f.as_str(), link.as_str(), new), ("Attachments/scan.pdf", "scan.pdf", true));
        assert!(!s.import_attachment(&att, "scan.PDF", b"1").unwrap().2);
        assert_eq!(s.import_attachment(&att, "scan.PDF", b"2").unwrap().0.as_str(), "Attachments/scan-1.pdf");
    }

    #[test]
    fn attachments_get_unique_names_and_short_links_when_unambiguous() {
        let (_r, mut s) = session(&[("Note.md", "x")]);
        let folder = p("Attachments/2026/11");
        let (a, link_a) = s.add_attachment(&folder, "Screen shot.PNG", b"img1").unwrap();
        assert_eq!((a.as_str(), link_a.as_str()), ("Attachments/2026/11/Screen shot.png", "Screen shot.png"));
        let (b, _) = s.add_attachment(&folder, "Screen shot.png", b"img2").unwrap();
        assert_eq!(b.as_str(), "Attachments/2026/11/Screen shot-1.png");
        assert_eq!(s.vault.read(&a).unwrap().bytes, b"img1"); // never overwritten
        // same name in another folder: links must use the full path to stay unambiguous
        let (_, link_c) = s.add_attachment(&p("Other"), "Screen shot.png", b"img3").unwrap();
        assert_eq!(link_c, "Other/Screen shot.png");
        assert!(matches!(s.add_attachment(&folder, "noext", b"x"), Err(OpError::Invalid(_))));
        assert!(matches!(s.add_attachment(&folder, "a.md", b"x"), Err(OpError::Invalid(_))));
        assert!(s.add_attachment(&folder, "bad:name?.png", b"x").is_ok());
    }

    #[test]
    fn refuses_bad_renames() {
        let (_r, s) = session(&[("A.md", "a"), ("B.md", "b")]);
        assert!(matches!(s.plan_rename(&p("A.md"), &p("B.md")), Err(OpError::Exists(_))));
        assert!(matches!(s.plan_rename(&p("Z.md"), &p("Y.md")), Err(OpError::NotFound(_))));
        assert!(matches!(s.plan_rename(&p("A.md"), &p("A.txt")), Err(OpError::Invalid(_))));
    }
}
