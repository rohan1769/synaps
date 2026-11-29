//! Decision Journal (PRD §5.6, workflow W5).
//!
//! A decision is a note with `type: decision`. Decisions are never edited away: a new decision
//! **supersedes** an old one (`supersedes:` / `superseded_by:` links), forming a navigable chain.
//! Status changes are logged in the note's `## Log`, like projects.

use rusqlite::params;
use serde::Serialize;
use serde_json::Value;
use synapse_core::path::sanitize_file_stem;
use synapse_core::{Date, VaultPath};
use synapse_markdown::frontmatter;
use synapse_vault::{Expect, VaultError};

use crate::journal::LocalNow;
use crate::ops::OpError;
use crate::para::append_log_line;
use crate::{Index, Result, VaultSession};

pub const DECISION_STATUSES: [&str; 5] = ["proposed", "accepted", "superseded", "reversed", "expired"];
pub const DECISIONS_FOLDER: &str = "Decisions";
/// Default time until a decision should be revisited.
pub const DEFAULT_REVIEW_DAYS: i64 = 90;

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct DecisionSummary {
    pub path: String,
    pub title: String,
    pub status: String,
    pub decided: Option<String>,
    pub review_on: Option<String>,
    /// Resolved `project:` link (path) and its title.
    pub project: Option<(String, String)>,
    /// Resolved `supersedes:` target path.
    pub supersedes: Option<String>,
    /// Resolved `superseded_by:` target path (or any decision whose `supersedes:` points here).
    pub superseded_by: Option<String>,
    pub mtime: Option<i64>,
}

fn prop_str(props: &serde_json::Map<String, Value>, key: &str) -> Option<String> {
    match props.get(key)? {
        Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_owned()),
        _ => None,
    }
}

impl Index {
    fn link_target(&self, path: &str, property: &str) -> Result<Option<String>> {
        let mut st = self.conn().prepare_cached(
            "SELECT target_path FROM links WHERE path = ?1 AND kind = 'property' AND property = ?2 AND target_path IS NOT NULL ORDER BY ord LIMIT 1",
        )?;
        let mut rows = st.query(params![path, property])?;
        Ok(match rows.next()? {
            Some(r) => r.get(0)?,
            None => None,
        })
    }

    /// Every decision, newest first.
    pub fn decisions(&self) -> Result<Vec<DecisionSummary>> {
        let rows: Vec<(String, String, Option<String>, Option<i64>)> = self
            .conn()
            .prepare("SELECT path, title, properties, mtime FROM documents WHERE note_type = 'decision'")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let mut out = Vec::with_capacity(rows.len());
        for (path, title, props, mtime) in rows {
            let props: serde_json::Map<String, Value> =
                props.and_then(|p| serde_json::from_str(&p).ok()).unwrap_or_default();
            let project = match self.link_target(&path, "project")? {
                Some(p) => {
                    let t: Option<String> = self
                        .conn()
                        .query_row("SELECT title FROM documents WHERE path = ?1", [p.as_str()], |r| r.get(0))
                        .ok();
                    Some((p.clone(), t.unwrap_or(p)))
                }
                None => None,
            };
            out.push(DecisionSummary {
                status: prop_str(&props, "status").unwrap_or_else(|| "proposed".into()),
                decided: prop_str(&props, "decided"),
                review_on: prop_str(&props, "review_on"),
                supersedes: self.link_target(&path, "supersedes")?,
                superseded_by: self.link_target(&path, "superseded_by")?,
                project,
                path,
                title,
                mtime,
            });
        }
        // a `supersedes:` link implies the reverse even if `superseded_by:` wasn't written
        let reverse: Vec<(String, String)> =
            out.iter().filter_map(|d| d.supersedes.clone().map(|old| (old, d.path.clone()))).collect();
        for (old, new) in reverse {
            if let Some(d) = out.iter_mut().find(|d| d.path == old)
                && d.superseded_by.is_none()
            {
                d.superseded_by = Some(new);
            }
        }
        out.sort_by(|a, b| b.decided.cmp(&a.decided).then(b.mtime.cmp(&a.mtime)).then(a.path.cmp(&b.path)));
        Ok(out)
    }

    /// The supersession chain through `path`, oldest first (cycle-safe).
    pub fn decision_chain(&self, path: &str) -> Result<Vec<DecisionSummary>> {
        let all = self.decisions()?;
        let find = |p: &str| all.iter().find(|d| d.path == p).cloned();
        let Some(start) = find(path) else { return Ok(vec![]) };
        let mut chain = vec![start.clone()];
        let mut seen = std::collections::HashSet::from([start.path.clone()]);
        let mut cur = start.clone();
        while let Some(prev) = cur.supersedes.as_deref().and_then(find) {
            if !seen.insert(prev.path.clone()) {
                break;
            }
            chain.insert(0, prev.clone());
            cur = prev;
        }
        let mut cur = start;
        while let Some(next) = cur.superseded_by.as_deref().and_then(find) {
            if !seen.insert(next.path.clone()) {
                break;
            }
            chain.push(next.clone());
            cur = next;
        }
        Ok(chain)
    }
}

fn decision_template(
    title: &str,
    status: &str,
    project: Option<&str>,
    supersedes: Option<&str>,
    now: &LocalNow,
    review_on: &str,
) -> String {
    let q = |s: &str| serde_json::to_string(s).expect("string");
    let mut fm = format!("---\ntype: decision\nstatus: {status}\nreview_on: \"{review_on}\"\n");
    if status == "accepted" {
        fm.push_str(&format!("decided: \"{}\"\n", now.date));
    }
    if let Some(p) = project {
        fm.push_str(&format!("project: {}\n", q(&format!("[[{p}]]"))));
    }
    if let Some(s) = supersedes {
        fm.push_str(&format!("supersedes: {}\n", q(&format!("[[{s}]]"))));
    }
    fm.push_str("---\n");
    let prior = supersedes.map(|s| format!("Supersedes [[{s}]]. What changed since then?\n")).unwrap_or_default();
    format!(
        "{fm}# {title}\n\n## Context\n{prior}What is the situation? What forces and constraints are at play?\n\n## Problem\nWhat exactly needs deciding?\n\n## Options considered\n### Option A\n- Pros:\n- Cons:\n\n### Option B\n- Pros:\n- Cons:\n\n## Decision\n\n## Reasoning\nWhy this option over the others?\n\n## Assumptions\nWhat must stay true for this to remain the right call?\n\n## Consequences\nWhat follows from this, good and bad?\n\n## Outcome & Retrospective\n_At the review date: what actually happened? Was it the right call? What would you do differently?_\n\n## Log\n- {} — created ({status})\n",
        now.date
    )
}

impl VaultSession {
    /// Folder for a new decision: the project's folder (`Projects/X/Decisions`) when the project uses
    /// a folder, otherwise the top-level `Decisions`.
    fn decision_folder(&self, project: Option<&VaultPath>) -> String {
        match project {
            Some(p) => match p.parent() {
                Some(dir) if dir.file_name() == p.file_stem() => format!("{}/{DECISIONS_FOLDER}", dir.as_str()),
                _ => DECISIONS_FOLDER.into(),
            },
            None => DECISIONS_FOLDER.into(),
        }
    }

    /// Create a decision note from the template. `project` is the project note's path.
    pub fn create_decision(
        &mut self,
        title: &str,
        project: Option<&VaultPath>,
        status: &str,
        now: &LocalNow,
    ) -> std::result::Result<VaultPath, OpError> {
        self.create_decision_inner(title, project, status, None, now)
    }

    fn create_decision_inner(
        &mut self,
        title: &str,
        project: Option<&VaultPath>,
        status: &str,
        supersedes: Option<&VaultPath>,
        now: &LocalNow,
    ) -> std::result::Result<VaultPath, OpError> {
        if !matches!(status, "proposed" | "accepted") {
            return Err(OpError::Invalid("new decisions start as proposed or accepted".into()));
        }
        let title = title.trim();
        if title.is_empty() {
            return Err(OpError::Invalid("a decision needs a title".into()));
        }
        let today = Date::parse(&now.date).ok_or_else(|| OpError::Invalid("bad date".into()))?;
        let review_on = today.add_days(DEFAULT_REVIEW_DAYS).to_string();
        let path = VaultPath::new(&format!("{}/{}.md", self.decision_folder(project), sanitize_file_stem(title)))
            .map_err(|e| OpError::Invalid(e.to_string()))?;
        let project_name = project.map(|p| p.file_stem().to_owned());
        let supersedes_name = supersedes.map(|p| p.file_stem().to_owned());
        let text =
            decision_template(title, status, project_name.as_deref(), supersedes_name.as_deref(), now, &review_on);
        match self.vault.write_text(&path, &text, Expect::Absent) {
            Ok(hash) => {
                let _ = self.index.reindex_note(&path, &text, hash);
                Ok(path)
            }
            Err(VaultError::Conflict { .. }) => Err(OpError::Exists(path.to_string())),
            Err(e) => Err(e.into()),
        }
    }

    /// Change a decision's status (surgical edit + `## Log` line; sets `decided:` on first acceptance).
    pub fn set_decision_status(
        &mut self,
        path: &VaultPath,
        status: &str,
        now: &LocalNow,
    ) -> std::result::Result<(), OpError> {
        if !DECISION_STATUSES.contains(&status) {
            return Err(OpError::Invalid(format!("unknown decision status {status:?}")));
        }
        let file = self.vault.read(path)?;
        let text = file.text().map_err(OpError::from)?.to_owned();
        let props = frontmatter::split(&text).frontmatter.and_then(|f| f.values).unwrap_or_default();
        let old = prop_str(&props, "status").unwrap_or_else(|| "proposed".into());
        if old == status {
            return Ok(());
        }
        let mut new = frontmatter::set_key(&text, "status", &Value::String(status.into()))
            .map_err(|e| OpError::Invalid(e.to_string()))?;
        if status == "accepted" && prop_str(&props, "decided").is_none() {
            new = frontmatter::set_key(&new, "decided", &Value::String(now.date.clone()))
                .map_err(|e| OpError::Invalid(e.to_string()))?;
        }
        new = append_log_line(&new, &format!("- {} — status: {old} → {status}", now.date));
        let hash = self.vault.write_text(path, &new, Expect::Hash(file.hash))?;
        let _ = self.index.reindex_note(path, &new, hash);
        Ok(())
    }

    /// Supersede `old` with a new decision titled `title` (same project). The new note links back
    /// via `supersedes:`; the old one gets `status: superseded` + `superseded_by:`. Returns the new path.
    pub fn supersede_decision(
        &mut self,
        old: &VaultPath,
        title: &str,
        now: &LocalNow,
    ) -> std::result::Result<VaultPath, OpError> {
        let old_file = self.vault.read(old)?;
        let old_text = old_file.text().map_err(OpError::from)?.to_owned();
        let props = frontmatter::split(&old_text).frontmatter.and_then(|f| f.values).unwrap_or_default();
        if props.get("type").and_then(Value::as_str) != Some("decision") {
            return Err(OpError::Invalid(format!("{old} is not a decision")));
        }
        let project = self.index.link_target(old.as_str(), "project")?.and_then(|p| VaultPath::new(&p).ok());
        let new_path = self.create_decision_inner(title, project.as_ref(), "proposed", Some(old), now)?;
        // mark the old decision superseded (compare-and-swap against what we read)
        let mut updated = frontmatter::set_key(&old_text, "status", &Value::String("superseded".into()))
            .map_err(|e| OpError::Invalid(e.to_string()))?;
        updated =
            frontmatter::set_key(&updated, "superseded_by", &Value::String(format!("[[{}]]", new_path.file_stem())))
                .map_err(|e| OpError::Invalid(e.to_string()))?;
        let old_status = prop_str(&props, "status").unwrap_or_else(|| "proposed".into());
        updated = append_log_line(
            &updated,
            &format!("- {} — status: {old_status} → superseded by [[{}]]", now.date, new_path.file_stem()),
        );
        match self.vault.write_text(old, &updated, Expect::Hash(old_file.hash)) {
            Ok(hash) => {
                let _ = self.index.reindex_note(old, &updated, hash);
                Ok(new_path)
            }
            Err(e) => Err(OpError::Invalid(format!(
                "created {new_path}, but could not mark {old} as superseded ({e}); edit it by hand"
            ))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> LocalNow {
        LocalNow {
            date: "2026-11-29".into(),
            time: "10:00".into(),
            iso: "2026-11-29T10:00:00+05:30".into(),
            weekday: "Sunday".into(),
        }
    }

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

    fn read(s: &VaultSession, p: &VaultPath) -> String {
        s.vault.read(p).unwrap().text().unwrap().to_owned()
    }

    #[test]
    fn create_in_project_folder_accept_and_supersede_chain() {
        let (_r, mut s) = session(&[("Projects/Synapse/Synapse.md", "---\ntype: project\n---\n# Synapse\n")]);
        let proj = VaultPath::new("Projects/Synapse/Synapse.md").unwrap();
        let d1 = s.create_decision("Use Qdrant", Some(&proj), "proposed", &now()).unwrap();
        assert_eq!(d1.as_str(), "Projects/Synapse/Decisions/Use Qdrant.md");
        let t = read(&s, &d1);
        assert!(t.contains("review_on: \"2027-02-27\""), "90 days later");
        assert!(t.contains("project: \"[[Synapse]]\""));
        assert!(t.contains("## Options considered"));

        s.set_decision_status(&d1, "accepted", &now()).unwrap();
        let t = read(&s, &d1);
        assert!(t.contains("status: accepted") && t.contains("decided: \"2026-11-29\""));
        assert!(t.contains("- 2026-11-29 — status: proposed → accepted"));

        let d2 = s.supersede_decision(&d1, "Use Qdrant Edge", &now()).unwrap();
        assert!(read(&s, &d2).contains("supersedes: \"[[Use Qdrant]]\""));
        let t = read(&s, &d1);
        assert!(t.contains("status: superseded") && t.contains("superseded_by: \"[[Use Qdrant Edge]]\""));

        let chain: Vec<String> = s.index.decision_chain(d2.as_str()).unwrap().into_iter().map(|d| d.title).collect();
        assert_eq!(chain, vec!["Use Qdrant", "Use Qdrant Edge"]);
        let all = s.index.decisions().unwrap();
        assert_eq!(all.len(), 2);
        assert_eq!(all.iter().find(|d| d.path == d1.as_str()).unwrap().superseded_by.as_deref(), Some(d2.as_str()));
        assert_eq!(all[0].project.as_ref().map(|p| p.1.as_str()), Some("Synapse"));
        // the project page sees both decisions
        assert_eq!(s.index.project_overview(&proj).unwrap().unwrap().decisions.len(), 2);
    }

    #[test]
    fn reverse_link_inferred_and_cycles_are_safe() {
        let (_r, s) = session(&[
            ("Decisions/A.md", "---\ntype: decision\nstatus: superseded\nsupersedes: \"[[B]]\"\n---\n"),
            ("Decisions/B.md", "---\ntype: decision\nstatus: superseded\nsupersedes: \"[[A]]\"\n---\n"),
            ("Decisions/C.md", "---\ntype: decision\nstatus: accepted\nsupersedes: \"[[Old]]\"\n---\n"),
            ("Decisions/Old.md", "---\ntype: decision\nstatus: superseded\n---\n"),
        ]);
        assert_eq!(s.index.decision_chain("Decisions/A.md").unwrap().len(), 2, "cycle terminates");
        let old = s.index.decisions().unwrap().into_iter().find(|d| d.path == "Decisions/Old.md").unwrap();
        assert_eq!(old.superseded_by.as_deref(), Some("Decisions/C.md"), "inferred from C's supersedes:");
    }

    #[test]
    fn rejects_bad_input() {
        let (_r, mut s) = session(&[("Note.md", "# not a decision\n")]);
        assert!(s.create_decision("  ", None, "proposed", &now()).is_err());
        assert!(s.create_decision("X", None, "superseded", &now()).is_err());
        assert!(s.supersede_decision(&VaultPath::new("Note.md").unwrap(), "Y", &now()).is_err());
        let d = s.create_decision("Pick a DB", None, "accepted", &now()).unwrap();
        assert_eq!(d.as_str(), "Decisions/Pick a DB.md");
        assert!(s.set_decision_status(&d, "bogus", &now()).is_err());
        assert!(matches!(s.create_decision("Pick a DB", None, "proposed", &now()), Err(OpError::Exists(_))));
    }
}
