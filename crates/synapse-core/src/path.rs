//! Vault-relative paths.
//!
//! Every file Synapse touches is addressed by a [`VaultPath`]: relative to the vault root,
//! `/`-separated, Unicode NFC, and **confined** (no `..`, no absolute paths, no empty or
//! `.` segments). Constructing one is the only way to reach the filesystem, so path-traversal
//! bugs (e.g. a malicious link `[[../../.ssh/id_rsa]]`) are unrepresentable.

use std::fmt;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use unicode_normalization::UnicodeNormalization;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PathError {
    #[error("path is empty")]
    Empty,
    #[error("path must be relative to the vault: {0}")]
    Absolute(String),
    #[error("path escapes the vault or contains '.'/'..' segments: {0}")]
    Traversal(String),
    #[error("path is not inside the vault root: {0}")]
    OutsideRoot(String),
    #[error("path is not valid UTF-8")]
    NotUtf8,
    #[error("path contains a blank (whitespace-only) segment: {0:?}")]
    BlankSegment(String),
}

/// A normalised, confined, vault-relative path such as `Projects/Synapse/Synapse.md`.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct VaultPath(String);

impl VaultPath {
    /// Parse a relative path. Accepts `\` as a separator (Windows input) and normalises to NFC.
    pub fn new(raw: &str) -> Result<Self, PathError> {
        let unified = raw.replace('\\', "/");
        if unified.trim().is_empty() {
            return Err(PathError::Empty);
        }
        if unified.starts_with('/') || has_drive_prefix(&unified) {
            return Err(PathError::Absolute(raw.to_owned()));
        }
        let mut segments = Vec::new();
        for seg in unified.split('/') {
            match seg {
                "" => continue, // tolerate `a//b` and trailing `/`
                "." | ".." => return Err(PathError::Traversal(raw.to_owned())),
                s if s.trim().is_empty() => return Err(PathError::BlankSegment(raw.to_owned())),
                s => segments.push(s.nfc().collect::<String>()),
            }
        }
        if segments.is_empty() {
            return Err(PathError::Empty);
        }
        Ok(Self(segments.join("/")))
    }

    /// Convert an absolute filesystem path into a vault path, refusing anything outside `root`.
    pub fn from_absolute(root: &Path, abs: &Path) -> Result<Self, PathError> {
        let rel = abs.strip_prefix(root).map_err(|_| PathError::OutsideRoot(abs.display().to_string()))?;
        let mut parts = Vec::new();
        for c in rel.components() {
            match c {
                Component::Normal(s) => parts.push(s.to_str().ok_or(PathError::NotUtf8)?),
                _ => return Err(PathError::Traversal(abs.display().to_string())),
            }
        }
        Self::new(&parts.join("/"))
    }

    /// Absolute filesystem location under `root`.
    pub fn to_fs_path(&self, root: &Path) -> PathBuf {
        let mut p = root.to_path_buf();
        p.extend(self.0.split('/'));
        p
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Final segment, e.g. `Synapse.md`.
    pub fn file_name(&self) -> &str {
        self.0.rsplit('/').next().unwrap_or(&self.0)
    }

    /// File name without its last extension, e.g. `Synapse` (used as the note title for links).
    pub fn file_stem(&self) -> &str {
        let name = self.file_name();
        match name.rfind('.') {
            Some(0) | None => name,
            Some(i) => &name[..i],
        }
    }

    /// Lower-cased extension without the dot, if any.
    pub fn extension(&self) -> Option<String> {
        let name = self.file_name();
        match name.rfind('.') {
            Some(0) | None => None,
            Some(i) => Some(name[i + 1..].to_ascii_lowercase()),
        }
    }

    /// Parent folder, or `None` at the vault root.
    pub fn parent(&self) -> Option<VaultPath> {
        self.0.rfind('/').map(|i| VaultPath(self.0[..i].to_owned()))
    }

    /// All ancestor folders from the top: `a/b/c.md` → `["a", "a/b"]`.
    pub fn ancestors(&self) -> Vec<String> {
        let segs: Vec<&str> = self.0.split('/').collect();
        (1..segs.len()).map(|n| segs[..n].join("/")).collect()
    }

    /// Comparison key for case-insensitive filesystems (Windows/macOS): NFC + lowercase.
    /// Two different paths with the same key cannot coexist on those systems.
    pub fn collision_key(&self) -> String {
        self.0.to_lowercase()
    }

    pub fn join(&self, child: &str) -> Result<VaultPath, PathError> {
        VaultPath::new(&format!("{}/{}", self.0, child))
    }

    /// Is this a Markdown note?
    pub fn is_markdown(&self) -> bool {
        matches!(self.extension().as_deref(), Some("md" | "markdown"))
    }
}

fn has_drive_prefix(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':'
}

impl fmt::Display for VaultPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl fmt::Debug for VaultPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "VaultPath({:?})", self.0)
    }
}

impl TryFrom<String> for VaultPath {
    type Error = PathError;
    fn try_from(s: String) -> Result<Self, Self::Error> {
        VaultPath::new(&s)
    }
}

impl From<VaultPath> for String {
    fn from(p: VaultPath) -> String {
        p.0
    }
}

/// Characters or names that are illegal on at least one target OS (Windows is the strictest).
/// Used when *Synapse creates* a file name, so vaults stay portable across devices.
pub fn is_portable_file_name(name: &str) -> bool {
    const RESERVED: [&str; 22] = [
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8", "COM9", "LPT1",
        "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];
    if name.is_empty() || name.ends_with('.') || name.ends_with(' ') {
        return false;
    }
    if name.chars().any(|c| c.is_control() || r#"<>:"/\|?*"#.contains(c)) {
        return false;
    }
    let stem = name.split('.').next().unwrap_or(name).to_ascii_uppercase();
    !RESERVED.contains(&stem.as_str())
}

/// Turn an arbitrary title into a portable file name (without extension).
pub fn sanitize_file_stem(title: &str) -> String {
    let mut s: String =
        title.chars().map(|c| if c.is_control() || r#"<>:"/\|?*"#.contains(c) { '-' } else { c }).collect();
    s = s.trim().trim_end_matches('.').trim().to_owned();
    if s.is_empty() {
        s = "Untitled".to_owned();
    }
    if !is_portable_file_name(&s) {
        s.push('_');
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn normalises_separators_and_duplicates() {
        let p = VaultPath::new(r"Projects\Synapse//Synapse.md").unwrap();
        assert_eq!(p.as_str(), "Projects/Synapse/Synapse.md");
        assert_eq!(p.file_stem(), "Synapse");
        assert_eq!(p.extension().as_deref(), Some("md"));
        assert_eq!(p.parent().unwrap().as_str(), "Projects/Synapse");
        assert_eq!(p.ancestors(), vec!["Projects", "Projects/Synapse"]);
    }

    #[test]
    fn rejects_traversal_and_absolute() {
        for bad in ["../x.md", "a/../../b", "/etc/passwd", "C:/Windows", "./a", "", "   ", " /a.md", "a/ /b.md"] {
            assert!(VaultPath::new(bad).is_err(), "{bad} should be rejected");
        }
    }

    #[test]
    fn nfc_normalisation_makes_equivalent_names_equal() {
        // "é" precomposed vs "e" + combining acute (macOS often returns the latter)
        let a = VaultPath::new("caf\u{e9}.md").unwrap();
        let b = VaultPath::new("cafe\u{301}.md").unwrap();
        assert_eq!(a, b);
    }

    #[test]
    fn from_absolute_confines_to_root() {
        let root = Path::new("/vault");
        assert_eq!(VaultPath::from_absolute(root, Path::new("/vault/a/b.md")).unwrap().as_str(), "a/b.md");
        assert!(VaultPath::from_absolute(root, Path::new("/other/b.md")).is_err());
    }

    #[test]
    fn dotfiles_have_no_extension() {
        assert_eq!(VaultPath::new(".gitignore").unwrap().extension(), None);
    }

    #[test]
    fn portable_names() {
        assert!(is_portable_file_name("Weekly review 2026-W48.md"));
        for bad in ["a:b.md", "CON.md", "trailing.", "q?.md", "tab\t.md"] {
            assert!(!is_portable_file_name(bad), "{bad}");
        }
        assert_eq!(sanitize_file_stem("What? A/B: test."), "What- A-B- test");
        assert_eq!(sanitize_file_stem("  "), "Untitled");
        assert_eq!(sanitize_file_stem("con"), "con_");
    }

    proptest! {
        #[test]
        fn any_accepted_path_is_confined_and_stable(raw in "[a-zA-Z0-9 ._/\\\\-]{0,40}") {
            if let Ok(p) = VaultPath::new(&raw) {
                let s = p.as_str();
                prop_assert!(!s.starts_with('/'));
                prop_assert!(!s.split('/').any(|seg| seg == ".." || seg == "." || seg.is_empty()));
                // normalising twice is a no-op
                prop_assert_eq!(VaultPath::new(s).unwrap(), p.clone());
                // the filesystem path stays under the root
                let root = Path::new("/root/vault");
                prop_assert!(p.to_fs_path(root).starts_with(root));
            }
        }
    }
}
