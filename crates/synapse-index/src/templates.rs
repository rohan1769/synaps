//! Note templates (FR-24): listing, creating notes from them, starter templates.
//!
//! Templates are Markdown files in `.synapse/templates/` (authored content, synced with the
//! vault, but never indexed as notes). If the vault is also used with Obsidian and its core
//! Templates plugin points at a folder (`.obsidian/templates.json` → `"folder"`), the templates
//! there are offered too; the placeholder syntax is compatible.

use serde::Serialize;
use synapse_core::path::sanitize_file_stem;
use synapse_core::{Date, VaultPath};
use synapse_markdown::template::{self, Prompt, TemplateVars};
use synapse_vault::{Expect, VaultError};

use crate::{LocalNow, OpError, VaultSession};

pub const TEMPLATES_DIR: &str = ".synapse/templates";

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct TemplateInfo {
    pub path: String,
    /// File stem, e.g. "Meeting".
    pub name: String,
    /// `synapse` (`.synapse/templates`) | `obsidian` (the Obsidian templates folder).
    pub source: String,
    pub prompts: Vec<(String, Option<String>)>,
}

const STARTERS: &[(&str, &str)] = &[
    (
        "Meeting",
        "---\ntype: meeting\ndate: {{date}}\nattendees: []\nproject: \"{{prompt:Project (e.g. [[Synapse]])|}}\"\n---\n# {{title}}\n\n{{date:dddd, D MMMM YYYY}} · {{time}}\n\n## Agenda\n- \n\n## Notes\n\n## Decisions\n\n## Action items\n- [ ] \n",
    ),
    (
        "Resource",
        "---\ntype: resource\nsource: \"{{prompt:Link or author}}\"\ncreated: {{date}}\ntags: []\n---\n# {{title}}\n\n## Summary\n{{prompt:One-line summary|}}\n\n## Key ideas\n- \n\n## Quotes\n\n## How I'll use this\n",
    ),
    (
        "Person",
        "---\ntype: person\nrole: \"{{prompt:Role / how you know them|}}\"\ncreated: {{date}}\n---\n# {{title}}\n\n## Context\n\n## Conversations\n- {{date}}: \n\n## Follow-ups\n- [ ] \n",
    ),
    (
        "Weekly review",
        "---\ntype: review\nweek: \"{{date:YYYY-[W]MM-DD}}\"\ncreated: {{date}}\n---\n# Weekly review · {{date:D MMM YYYY}}\n\n## Wins\n\n## What didn't go well\n\n## Inbox and projects checked\n- [ ] Inbox empty\n- [ ] Every active project has a next action\n- [ ] Decisions due for review looked at\n\n## Focus for next week\n",
    ),
];

/// A new template's starting content (shows the available placeholders).
const NEW_TEMPLATE: &str = "---\ntype: note\ncreated: {{date}}\n---\n# {{title}}\n\n<!-- Placeholders: {{title}} {{date}} {{time}} {{weekday}} {{date:D MMMM YYYY}}\n     {{prompt:A question}} asks when creating a note; {{prompt:Question|default}} pre-fills an answer. -->\n\n";

fn info(path: &VaultPath, text: &str, source: &str) -> TemplateInfo {
    TemplateInfo {
        path: path.to_string(),
        name: path.file_stem().to_owned(),
        source: source.into(),
        prompts: template::prompts(text).into_iter().map(|Prompt { question, default }| (question, default)).collect(),
    }
}

impl VaultSession {
    /// The Obsidian templates folder, if the vault configures one.
    fn obsidian_templates_folder(&self) -> Option<String> {
        let raw = std::fs::read_to_string(self.vault.root().join(".obsidian/templates.json")).ok()?;
        let v: serde_json::Value = serde_json::from_str(&raw).ok()?;
        let folder = v.get("folder")?.as_str()?.trim_matches('/').to_owned();
        (!folder.is_empty() && !folder.contains("..")).then_some(folder)
    }

    /// All templates, Synapse's first, each group sorted by name.
    pub fn list_templates(&self) -> Result<Vec<TemplateInfo>, OpError> {
        let mut out = vec![];
        for (dir, source) in
            [(Some(TEMPLATES_DIR.to_owned()), "synapse"), (self.obsidian_templates_folder(), "obsidian")]
        {
            let Some(dir) = dir else { continue };
            let Ok(entries) = std::fs::read_dir(self.vault.root().join(&dir)) else { continue };
            let mut group = vec![];
            for e in entries.flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                if !name.ends_with(".md") || name.starts_with('.') || !e.file_type().is_ok_and(|t| t.is_file()) {
                    continue;
                }
                let Ok(path) = VaultPath::new(&format!("{dir}/{name}")) else { continue };
                if let Ok(f) = self.vault.read(&path) {
                    group.push(info(&path, &String::from_utf8_lossy(&f.bytes), source));
                }
            }
            group.sort_by_key(|t| t.name.to_lowercase());
            out.extend(group);
        }
        Ok(out)
    }

    fn is_template_path(&self, path: &VaultPath) -> bool {
        let p = path.as_str();
        p.starts_with(&format!("{TEMPLATES_DIR}/"))
            || self.obsidian_templates_folder().is_some_and(|f| p.starts_with(&format!("{f}/")))
    }

    /// Create `folder/<title>.md` from a template. Never overwrites an existing note.
    pub fn create_from_template(
        &mut self,
        template_path: &VaultPath,
        folder: &str,
        title: &str,
        answers: &[(String, String)],
        now: &LocalNow,
    ) -> Result<VaultPath, OpError> {
        if !template_path.is_markdown() || !self.is_template_path(template_path) {
            return Err(OpError::Invalid(format!("{template_path} is not a template")));
        }
        now.validate()?;
        if title.trim().is_empty() {
            return Err(OpError::Invalid("give the note a title".into()));
        }
        let stem = sanitize_file_stem(title.trim());
        if stem.is_empty() {
            return Err(OpError::Invalid("give the note a title".into()));
        }
        let folder = folder.trim().trim_matches('/');
        let path =
            VaultPath::new(&if folder.is_empty() { format!("{stem}.md") } else { format!("{folder}/{stem}.md") })
                .map_err(|e| OpError::Invalid(e.to_string()))?;
        if self.scanner.rules.is_ignored(&path) {
            return Err(OpError::Invalid(format!("notes can't be created inside {folder}")));
        }
        let tpl = self.vault.read(template_path)?;
        let vars = TemplateVars {
            title: title.trim().to_owned(),
            date: Date::parse(&now.date).ok_or_else(|| OpError::Invalid("bad date".into()))?,
            time: now.time.clone(),
            weekday: now.weekday.clone(),
        };
        let text = template::render(&String::from_utf8_lossy(&tpl.bytes), &vars, answers)
            .map_err(|e| OpError::Invalid(e.to_string()))?;
        match self.vault.write_text(&path, &text, Expect::Absent) {
            Ok(hash) => {
                let _ = self.index.reindex_note(&path, &text, hash);
                Ok(path)
            }
            Err(VaultError::Conflict { .. }) => Err(OpError::Exists(path.to_string())),
            Err(e) => Err(e.into()),
        }
    }

    /// Create an empty template `.synapse/templates/<name>.md` (with a placeholder cheat-sheet).
    pub fn create_template(&mut self, name: &str) -> Result<VaultPath, OpError> {
        if name.trim().is_empty() {
            return Err(OpError::Invalid("give the template a name".into()));
        }
        let stem = sanitize_file_stem(name.trim());
        if stem.is_empty() {
            return Err(OpError::Invalid("give the template a name".into()));
        }
        let path =
            VaultPath::new(&format!("{TEMPLATES_DIR}/{stem}.md")).map_err(|e| OpError::Invalid(e.to_string()))?;
        match self.vault.write_text(&path, NEW_TEMPLATE, Expect::Absent) {
            Ok(_) => Ok(path),
            Err(VaultError::Conflict { .. }) => Err(OpError::Exists(path.to_string())),
            Err(e) => Err(e.into()),
        }
    }

    /// Add the starter templates that don't exist yet; returns the ones created.
    pub fn add_starter_templates(&mut self) -> Result<Vec<VaultPath>, OpError> {
        let mut created = vec![];
        for (name, text) in STARTERS {
            let path = VaultPath::new(&format!("{TEMPLATES_DIR}/{name}.md")).expect("valid");
            match self.vault.write_text(&path, text, Expect::Absent) {
                Ok(_) => created.push(path),
                Err(VaultError::Conflict { .. }) => {} // keep the user's version
                Err(e) => return Err(e.into()),
            }
        }
        Ok(created)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> LocalNow {
        LocalNow {
            date: "2026-11-29".into(),
            time: "14:05".into(),
            iso: "2026-11-29T14:05:00+05:30".into(),
            weekday: "Sunday".into(),
        }
    }

    fn session() -> (tempfile::TempDir, VaultSession) {
        let root = tempfile::tempdir().unwrap();
        let mut s = VaultSession::open(root.path(), true).unwrap();
        s.refresh().unwrap();
        (root, s)
    }

    #[test]
    fn starters_list_and_create_a_note() {
        let (_r, mut s) = session();
        assert!(s.list_templates().unwrap().is_empty());
        assert_eq!(s.add_starter_templates().unwrap().len(), STARTERS.len());
        assert!(s.add_starter_templates().unwrap().is_empty(), "never overwrites");
        let list = s.list_templates().unwrap();
        let meeting = list.iter().find(|t| t.name == "Meeting").unwrap();
        assert_eq!(meeting.prompts[0].0, "Project (e.g. [[Synapse]])");

        let tpl = VaultPath::new(&meeting.path).unwrap();
        let answers = [("Project (e.g. [[Synapse]])".to_owned(), "[[Synapse]]".to_owned())];
        let p = s.create_from_template(&tpl, "Meetings", "Kick-off: planning", &answers, &now()).unwrap();
        assert_eq!(p.as_str(), "Meetings/Kick-off- planning.md");
        let text = s.vault.read(&p).unwrap().text().unwrap().to_owned();
        assert!(text.contains("# Kick-off: planning") && text.contains("Sunday, 29 November 2026 · 14:05"));
        assert!(text.contains("project: \"[[Synapse]]\""));
        // indexed like any note; templates themselves are not
        assert_eq!(s.index.search("planning", 5).unwrap().len(), 1);
        assert!(s.index.search("Agenda", 5).unwrap().iter().all(|h| !h.path.starts_with(".synapse")));
        assert!(matches!(
            s.create_from_template(&tpl, "Meetings", "Kick-off: planning", &answers, &now()),
            Err(OpError::Exists(_))
        ));
    }

    #[test]
    fn only_templates_and_safe_targets() {
        let (_r, mut s) = session();
        std::fs::write(s.vault.root().join("Plain.md"), "# not a template").unwrap();
        let plain = VaultPath::new("Plain.md").unwrap();
        assert!(matches!(s.create_from_template(&plain, "", "X", &[], &now()), Err(OpError::Invalid(_))));
        let t = s.create_template("My kind").unwrap();
        assert_eq!(t.as_str(), ".synapse/templates/My kind.md");
        assert!(matches!(s.create_from_template(&t, ".synapse", "X", &[], &now()), Err(OpError::Invalid(_))));
        assert!(matches!(s.create_from_template(&t, "", "  ", &[], &now()), Err(OpError::Invalid(_))));
        let p = s.create_from_template(&t, "", "Fresh", &[], &now()).unwrap();
        assert!(s.vault.read(&p).unwrap().text().unwrap().contains("# Fresh"));
    }

    #[test]
    fn obsidian_templates_folder_is_offered() {
        let (_r, s) = session();
        let root = s.vault.root().to_path_buf();
        std::fs::create_dir_all(root.join(".obsidian")).unwrap();
        std::fs::write(root.join(".obsidian/templates.json"), r#"{"folder":"Templates/"}"#).unwrap();
        std::fs::create_dir_all(root.join("Templates")).unwrap();
        std::fs::write(root.join("Templates/Book.md"), "# {{title}} {{date:YYYY}}").unwrap();
        let list = s.list_templates().unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!((list[0].name.as_str(), list[0].source.as_str()), ("Book", "obsidian"));
    }
}
