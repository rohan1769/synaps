//! Link resolution: which file does `[[Some Note]]` point to?
//!
//! Follows Obsidian's behaviour so existing vaults resolve identically:
//! 1. A target containing `/` is matched against the end of vault paths (`Projects/Synapse`).
//! 2. A bare name matches a note's file stem (`Synapse` → `Projects/Synapse/Synapse.md`),
//!    or a full file name for attachments (`diagram.png`), case-insensitively.
//! 3. Otherwise a note `aliases:` entry matches.
//! 4. Ties are broken by proximity to the linking note (same folder first), then shortest path,
//!    then alphabetical, so resolution is deterministic on every device.
//!
//! Pure and I/O-free: the index builds a [`LinkResolver`] from its file table.

use std::collections::HashMap;

use synapse_core::VaultPath;

#[derive(Debug, Default, Clone)]
pub struct LinkResolver {
    /// lower-cased file stem (markdown) or file name (other files) → paths
    by_name: HashMap<String, Vec<VaultPath>>,
    /// lower-cased alias → paths
    by_alias: HashMap<String, Vec<VaultPath>>,
    all: Vec<VaultPath>,
}

impl LinkResolver {
    pub fn new() -> Self {
        Self::default()
    }

    /// Register a file and, for notes, its aliases.
    pub fn add(&mut self, path: VaultPath, aliases: &[String]) {
        let key = if path.is_markdown() { path.file_stem() } else { path.file_name() }.to_lowercase();
        self.by_name.entry(key).or_default().push(path.clone());
        if path.is_markdown() {
            // `[[Note.md]]` is also valid
            self.by_name.entry(path.file_name().to_lowercase()).or_default().push(path.clone());
        }
        for a in aliases {
            self.by_alias.entry(a.trim().to_lowercase()).or_default().push(path.clone());
        }
        self.all.push(path);
    }

    /// Resolve a link target written in `from`. Returns `None` for unresolved links
    /// (which Obsidian shows as "create this note").
    pub fn resolve(&self, target: &str, from: &VaultPath) -> Option<VaultPath> {
        let target = target.trim().trim_start_matches("./");
        if target.is_empty() {
            return Some(from.clone()); // `[[#Heading]]` links to the same note
        }
        let lower = target.to_lowercase();

        if lower.contains('/') {
            let with_md =
                if lower.ends_with(".md") || has_extension(&lower) { lower.clone() } else { format!("{lower}.md") };
            // relative to the linking note's folder first (markdown-style links, incl. `../`),
            // then suffix match
            if let Some(rel) = join_relative(from, &with_md)
                && let Some(hit) = self.all.iter().find(|p| p.as_str().to_lowercase() == rel)
            {
                return Some(hit.clone());
            }
            if with_md.starts_with("../") {
                return None; // an explicit relative path that doesn't exist must not suffix-match
            }
            let candidates: Vec<&VaultPath> = self
                .all
                .iter()
                .filter(|p| {
                    let ps = p.as_str().to_lowercase();
                    ps == with_md || ps.ends_with(&format!("/{with_md}"))
                })
                .collect();
            return pick(candidates, from);
        }

        if let Some(c) = self.by_name.get(&lower) {
            return pick(c.iter().collect(), from);
        }
        self.by_alias.get(&lower).and_then(|c| pick(c.iter().collect(), from))
    }
}

/// Resolve `target` (lower-case, `/`-separated, may contain `.`/`..`) against the folder of
/// `from`. `..` above the vault root yields `None` (links can never escape the vault).
fn join_relative(from: &VaultPath, target: &str) -> Option<String> {
    let mut parts: Vec<String> =
        from.parent().map(|p| p.as_str().to_lowercase().split('/').map(str::to_owned).collect()).unwrap_or_default();
    for seg in target.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            s => parts.push(s.to_owned()),
        }
    }
    Some(parts.join("/"))
}

/// Number of files a bare name (file stem for notes, file name otherwise) matches.
impl LinkResolver {
    pub fn name_matches(&self, name: &str) -> usize {
        self.by_name.get(&name.to_lowercase()).map_or(0, |v| {
            let mut v: Vec<&VaultPath> = v.iter().collect();
            v.sort();
            v.dedup();
            v.len()
        })
    }
}

fn has_extension(s: &str) -> bool {
    s.rsplit('/').next().is_some_and(|n| n.rfind('.').is_some_and(|i| i > 0 && n.len() - i <= 5))
}

fn pick(mut candidates: Vec<&VaultPath>, from: &VaultPath) -> Option<VaultPath> {
    let from_dir = from.parent().map(|p| p.as_str().to_owned()).unwrap_or_default();
    candidates.sort_by_key(|p| {
        let dir = p.parent().map(|d| d.as_str().to_owned()).unwrap_or_default();
        let shared = common_prefix_segments(&dir, &from_dir);
        (std::cmp::Reverse(shared), p.as_str().matches('/').count(), p.as_str().to_owned())
    });
    candidates.first().map(|p| (*p).clone())
}

fn common_prefix_segments(a: &str, b: &str) -> usize {
    a.split('/').zip(b.split('/')).take_while(|(x, y)| x == y && !x.is_empty()).count()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> VaultPath {
        VaultPath::new(s).unwrap()
    }

    fn resolver() -> LinkResolver {
        let mut r = LinkResolver::new();
        r.add(p("Projects/Synapse/Synapse.md"), &["Second Brain App".into()]);
        r.add(p("Resources/Vector databases.md"), &["Vector DB".into()]);
        r.add(p("Resources/Ideas.md"), &[]);
        r.add(p("Projects/Synapse/Ideas.md"), &[]);
        r.add(p("Attachments/2026/diagram.png"), &[]);
        r
    }

    #[test]
    fn by_stem_case_insensitive() {
        let r = resolver();
        let from = p("Journal/2026-11-28.md");
        assert_eq!(r.resolve("synapse", &from), Some(p("Projects/Synapse/Synapse.md")));
        assert_eq!(r.resolve("Synapse.md", &from), Some(p("Projects/Synapse/Synapse.md")));
    }

    #[test]
    fn by_alias_and_attachment_name() {
        let r = resolver();
        let from = p("a.md");
        assert_eq!(r.resolve("Vector DB", &from), Some(p("Resources/Vector databases.md")));
        assert_eq!(r.resolve("diagram.png", &from), Some(p("Attachments/2026/diagram.png")));
    }

    #[test]
    fn path_suffix_and_relative() {
        let r = resolver();
        assert_eq!(r.resolve("Synapse/Ideas", &p("x.md")), Some(p("Projects/Synapse/Ideas.md")));
        assert_eq!(r.resolve("Ideas.md", &p("Projects/Synapse/notes.md")), Some(p("Projects/Synapse/Ideas.md")));
    }

    #[test]
    fn ambiguity_prefers_nearest_folder_then_deterministic() {
        let r = resolver();
        assert_eq!(r.resolve("Ideas", &p("Projects/Synapse/log.md")), Some(p("Projects/Synapse/Ideas.md")));
        assert_eq!(r.resolve("Ideas", &p("Resources/x.md")), Some(p("Resources/Ideas.md")));
        // from the root: equal proximity → shallower/alphabetical wins, same answer every time
        assert_eq!(r.resolve("Ideas", &p("root.md")), Some(p("Resources/Ideas.md")));
    }

    #[test]
    fn relative_parent_links_resolve_and_cannot_escape() {
        let r = resolver();
        let from = p("Projects/Synapse/notes.md");
        assert_eq!(r.resolve("../../Resources/Ideas.md", &from), Some(p("Resources/Ideas.md")));
        assert_eq!(r.resolve("./Ideas.md", &from), Some(p("Projects/Synapse/Ideas.md")));
        assert_eq!(r.resolve("../../../Ideas.md", &from), None);
        assert_eq!(r.resolve("../Missing.md", &from), None);
    }

    #[test]
    fn name_match_counts() {
        let r = resolver();
        assert_eq!(r.name_matches("Ideas"), 2);
        assert_eq!(r.name_matches("synapse"), 1);
        assert_eq!(r.name_matches("nope"), 0);
    }

    #[test]
    fn unresolved_and_self_links() {
        let r = resolver();
        assert_eq!(r.resolve("Nonexistent", &p("a.md")), None);
        assert_eq!(r.resolve("", &p("a.md")), Some(p("a.md")));
    }
}
