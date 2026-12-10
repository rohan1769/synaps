//! Projects and Areas (PARA; docs/product/information-architecture.md §2).
//!
//! * A **project** is a note with `type: project`; an **area** is a note with `type: area`.
//! * A note belongs to a project **explicitly** via a `project:` property link (several allowed),
//!   or **implicitly** by living in the project's folder (`Projects/X/X.md` owns `Projects/X/**`).
//! * A project belongs to an area via an `area:` property link.
//! * Status changes update `status:` surgically and append a dated line to the note's `## Log`
//!   section, so history stays readable as plain Markdown.

use std::collections::BTreeMap;

use rusqlite::{OptionalExtension, params};
use serde::Serialize;
use serde_json::Value;
use synapse_core::VaultPath;
use synapse_core::path::sanitize_file_stem;
use synapse_markdown::frontmatter;
use synapse_vault::{Expect, VaultError};

use crate::journal::LocalNow;
use crate::ops::OpError;
use crate::{Index, Result, TaskFilter, TaskRow, VaultSession};

/// Open tasks in `path` itself or (if it is a folder) anywhere below it: the same files the
/// `tasks` filter's `path_prefix` selects.
fn open_under(open: &BTreeMap<String, usize>, path: &str) -> usize {
    // '0' is the character after '/', so this range is exactly the keys starting with "path/"
    let below = open.range(format!("{path}/")..format!("{path}0")).map(|(_, n)| n).sum::<usize>();
    open.get(path).copied().unwrap_or(0) + below
}

pub const PROJECT_STATUSES: [&str; 6] = ["idea", "planned", "active", "paused", "completed", "abandoned"];
pub const PROJECTS_FOLDER: &str = "Projects";
pub const AREAS_FOLDER: &str = "Areas";

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ProjectSummary {
    pub path: String,
    pub title: String,
    pub status: String,
    pub objective: Option<String>,
    /// Resolved area note path, if the `area:` link resolves.
    pub area: Option<String>,
    pub start: Option<String>,
    pub target: Option<String>,
    pub notes: usize,
    pub open_tasks: usize,
    /// Latest file modification (unix ms) of the project note or any member.
    pub last_activity: Option<i64>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Member {
    pub path: String,
    pub title: String,
    pub note_type: Option<String>,
    pub mtime: Option<i64>,
    /// `property` (explicit link) | `folder` (inside the project folder)
    pub via: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ProjectOverview {
    pub summary: ProjectSummary,
    pub members: Vec<Member>,
    pub tasks: Vec<TaskRow>,
    pub decisions: Vec<Member>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct AreaSummary {
    pub path: String,
    pub title: String,
    pub status: String,
    pub projects: Vec<ProjectSummary>,
    /// Non-project notes linked to the area via `area:`.
    pub notes: Vec<Member>,
    pub last_activity: Option<i64>,
}

fn prop_str(props: &serde_json::Map<String, Value>, key: &str) -> Option<String> {
    match props.get(key)? {
        Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_owned()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

impl Index {
    fn props_of(&self, path: &str) -> Result<serde_json::Map<String, Value>> {
        let raw: Option<String> = self
            .conn()
            .query_row("SELECT properties FROM documents WHERE path = ?1", [path], |r| r.get(0))
            .optional()?
            .flatten();
        Ok(raw.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default())
    }

    /// Resolved target of a property link (e.g. `area`) from `path`.
    fn property_target(&self, path: &str, property: &str) -> Result<Option<String>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT target_path FROM links WHERE path = ?1 AND kind = 'property' AND property = ?2 AND target_path IS NOT NULL ORDER BY ord LIMIT 1",
                params![path, property],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Notes belonging to a project (explicit `project:` links + implicit project folder).
    pub fn project_members(&self, project: &VaultPath) -> Result<Vec<Member>> {
        let mut out: Vec<Member> = vec![];
        let mut st = self.conn().prepare(
            "SELECT DISTINCT d.path, d.title, d.note_type, d.mtime FROM links l JOIN documents d ON d.path = l.path
             WHERE l.kind = 'property' AND l.property IN ('project', 'projects') AND l.target_path = ?1 AND l.path != ?1",
        )?;
        let rows = st.query_map([project.as_str()], |r| {
            Ok(Member {
                path: r.get(0)?,
                title: r.get(1)?,
                note_type: r.get(2)?,
                mtime: r.get(3)?,
                via: "property".into(),
            })
        })?;
        for m in rows {
            out.push(m?);
        }
        // implicit: Projects/X/X.md owns everything under Projects/X/
        if let Some(dir) = project.parent()
            && dir.file_name() == project.file_stem()
        {
            let mut st = self.conn().prepare(
                // a range on the primary key (not `LIKE 'dir/%'`, which scans every document per project)
                "SELECT path, title, note_type, mtime FROM documents
                 WHERE path >= ?1 || '/' AND path < ?1 || '0' AND path != ?2 AND kind = 'markdown'",
            )?;
            let rows = st.query_map(params![dir.as_str(), project.as_str()], |r| {
                Ok(Member {
                    path: r.get(0)?,
                    title: r.get(1)?,
                    note_type: r.get(2)?,
                    mtime: r.get(3)?,
                    via: "folder".into(),
                })
            })?;
            for m in rows {
                let m = m?;
                if !out.iter().any(|o| o.path == m.path) {
                    out.push(m);
                }
            }
        }
        out.sort_by(|a, b| b.mtime.cmp(&a.mtime).then(a.path.cmp(&b.path)));
        Ok(out)
    }

    /// Open tasks per file, from one grouped query. Callers count a project's tasks with
    /// [`open_under`] instead of one `tasks` query per project and member: that was
    /// projects x members full scans and froze Home for about a minute on a 26k-note vault.
    fn open_task_counts(&self) -> Result<BTreeMap<String, usize>> {
        let mut st = self
            .conn()
            .prepare("SELECT path, COUNT(*) FROM tasks WHERE status IN ('todo', 'in_progress') GROUP BY path")?;
        let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)? as usize)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn summarize_project(
        &self,
        path: &str,
        title: String,
        mtime: Option<i64>,
        open: &BTreeMap<String, usize>,
    ) -> Result<ProjectSummary> {
        let vp = VaultPath::new(path).map_err(|e| crate::IndexError::Vault(VaultError::Watch(e.to_string())))?;
        let props = self.props_of(path)?;
        let members = self.project_members(&vp)?;
        let open_tasks = open_under(open, path) + members.iter().map(|m| open_under(open, &m.path)).sum::<usize>();
        let last_activity = members.iter().filter_map(|m| m.mtime).chain(mtime).max();
        Ok(ProjectSummary {
            path: path.into(),
            title,
            status: prop_str(&props, "status").unwrap_or_else(|| "active".into()),
            objective: prop_str(&props, "objective"),
            area: self.property_target(path, "area")?,
            start: prop_str(&props, "start"),
            target: prop_str(&props, "target"),
            notes: members.len(),
            open_tasks,
            last_activity,
        })
    }

    /// Every project, most recently active first.
    pub fn projects(&self) -> Result<Vec<ProjectSummary>> {
        let rows: Vec<(String, String, Option<i64>)> = self
            .conn()
            .prepare("SELECT path, title, mtime FROM documents WHERE note_type = 'project' ORDER BY path")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let open = self.open_task_counts()?;
        let mut out = vec![];
        for (path, title, mtime) in rows {
            out.push(self.summarize_project(&path, title, mtime, &open)?);
        }
        out.sort_by(|a, b| b.last_activity.cmp(&a.last_activity).then(a.title.cmp(&b.title)));
        Ok(out)
    }

    pub fn project_overview(&self, project: &VaultPath) -> Result<Option<ProjectOverview>> {
        let row: Option<(String, Option<i64>)> = self
            .conn()
            .query_row(
                "SELECT title, mtime FROM documents WHERE path = ?1 AND note_type = 'project'",
                [project.as_str()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((title, mtime)) = row else { return Ok(None) };
        let summary = self.summarize_project(project.as_str(), title, mtime, &self.open_task_counts()?)?;
        let members = self.project_members(project)?;
        let mut tasks =
            self.tasks(&TaskFilter { open_only: true, path_prefix: Some(project.to_string()), ..Default::default() })?;
        for m in &members {
            tasks.extend(self.tasks(&TaskFilter {
                open_only: true,
                path_prefix: Some(m.path.clone()),
                ..Default::default()
            })?);
        }
        tasks.sort_by(|a, b| a.due.is_none().cmp(&b.due.is_none()).then(a.due.cmp(&b.due)).then(a.path.cmp(&b.path)));
        let decisions = members.iter().filter(|m| m.note_type.as_deref() == Some("decision")).cloned().collect();
        Ok(Some(ProjectOverview { summary, members, tasks, decisions }))
    }

    /// Every area with its projects and linked notes.
    pub fn areas(&self) -> Result<Vec<AreaSummary>> {
        let areas: Vec<(String, String, Option<i64>)> = self
            .conn()
            .prepare("SELECT path, title, mtime FROM documents WHERE note_type = 'area' ORDER BY title")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let projects = self.projects()?;
        let mut out = vec![];
        for (path, title, mtime) in areas {
            let props = self.props_of(&path)?;
            let in_area: Vec<ProjectSummary> =
                projects.iter().filter(|p| p.area.as_deref() == Some(path.as_str())).cloned().collect();
            let mut st = self.conn().prepare(
                "SELECT DISTINCT d.path, d.title, d.note_type, d.mtime FROM links l JOIN documents d ON d.path = l.path
                 WHERE l.kind = 'property' AND l.property IN ('area', 'areas') AND l.target_path = ?1
                   AND COALESCE(d.note_type, 'note') != 'project' ORDER BY d.mtime DESC",
            )?;
            let notes: Vec<Member> = st
                .query_map([path.as_str()], |r| {
                    Ok(Member {
                        path: r.get(0)?,
                        title: r.get(1)?,
                        note_type: r.get(2)?,
                        mtime: r.get(3)?,
                        via: "property".into(),
                    })
                })?
                .collect::<rusqlite::Result<_>>()?;
            let last_activity = in_area
                .iter()
                .filter_map(|p| p.last_activity)
                .chain(notes.iter().filter_map(|n| n.mtime))
                .chain(mtime)
                .max();
            out.push(AreaSummary {
                path,
                title,
                status: prop_str(&props, "status").unwrap_or_else(|| "active".into()),
                projects: in_area,
                notes,
                last_activity,
            });
        }
        Ok(out)
    }
}

/// Insert `line` at the end of the `## Log` section (creating the section at the end if missing).
pub fn append_log_line(text: &str, line: &str) -> String {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let heading = lines.iter().position(|l| {
        let t = l.trim();
        t.eq_ignore_ascii_case("## log") || t.eq_ignore_ascii_case("## log:")
    });
    match heading {
        Some(h) => {
            // section ends at the next heading of level <= 2
            let end = lines[h + 1..]
                .iter()
                .position(|l| l.starts_with("# ") || l.starts_with("## "))
                .map_or(lines.len(), |i| h + 1 + i);
            // insert after the last non-blank line of the section
            let mut at = end;
            while at > h + 1 && lines[at - 1].trim().is_empty() {
                at -= 1;
            }
            let mut out: String = lines[..at].concat();
            if !out.ends_with('\n') {
                out.push('\n');
            }
            out.push_str(line);
            out.push('\n');
            out.push_str(&lines[at..].concat());
            out
        }
        None => {
            let sep = if text.is_empty() || text.ends_with("\n\n") {
                ""
            } else if text.ends_with('\n') {
                "\n"
            } else {
                "\n\n"
            };
            format!("{text}{sep}## Log\n{line}\n")
        }
    }
}

impl VaultSession {
    /// Create `Projects/<Name>/<Name>.md` from the project template. Never overwrites.
    pub fn create_project(
        &mut self,
        name: &str,
        objective: &str,
        area: Option<&str>,
        status: &str,
        now: &LocalNow,
    ) -> std::result::Result<VaultPath, OpError> {
        if !PROJECT_STATUSES.contains(&status) {
            return Err(OpError::Invalid(format!("unknown status {status:?}")));
        }
        let stem = sanitize_file_stem(name.trim());
        let path = VaultPath::new(&format!("{PROJECTS_FOLDER}/{stem}/{stem}.md"))
            .map_err(|e| OpError::Invalid(e.to_string()))?;
        let q = |s: &str| serde_json::to_string(s).expect("string");
        let mut fm = format!(
            "---\ntype: project\nstatus: {status}\nobjective: {}\nstart: \"{}\"\n",
            q(objective.trim()),
            now.date
        );
        if let Some(a) = area.filter(|a| !a.trim().is_empty()) {
            fm.push_str(&format!("area: {}\n", q(&format!("[[{}]]", a.trim()))));
        }
        fm.push_str("---\n");
        let body = format!(
            "# {name}\n\n## Objective\n{objective}\n\n## Notes\n\n## Tasks\n\n## Log\n- {} — created ({status})\n",
            now.date,
            name = name.trim(),
            objective = objective.trim()
        );
        let text = fm + &body;
        match self.vault.write_text(&path, &text, Expect::Absent) {
            Ok(hash) => {
                let _ = self.index.reindex_note(&path, &text, hash);
                Ok(path)
            }
            Err(VaultError::Conflict { .. }) => Err(OpError::Exists(path.to_string())),
            Err(e) => Err(e.into()),
        }
    }

    /// Create `Areas/<Name>.md`. Never overwrites.
    pub fn create_area(&mut self, name: &str, description: &str) -> std::result::Result<VaultPath, OpError> {
        let stem = sanitize_file_stem(name.trim());
        let path = VaultPath::new(&format!("{AREAS_FOLDER}/{stem}.md")).map_err(|e| OpError::Invalid(e.to_string()))?;
        let text = format!(
            "---\ntype: area\nstatus: active\n---\n# {}\n\n{}\n\n## Standards & responsibilities\n\n",
            name.trim(),
            description.trim()
        );
        match self.vault.write_text(&path, &text, Expect::Absent) {
            Ok(hash) => {
                let _ = self.index.reindex_note(&path, &text, hash);
                Ok(path)
            }
            Err(VaultError::Conflict { .. }) => Err(OpError::Exists(path.to_string())),
            Err(e) => Err(e.into()),
        }
    }

    /// Change a project's status: surgical `status:` edit + dated `## Log` line, compare-and-swap.
    pub fn set_project_status(
        &mut self,
        project: &VaultPath,
        status: &str,
        now: &LocalNow,
    ) -> std::result::Result<(), OpError> {
        if !PROJECT_STATUSES.contains(&status) {
            return Err(OpError::Invalid(format!("unknown status {status:?}")));
        }
        let file = self.vault.read(project)?;
        let text = file.text().map_err(OpError::from)?.to_owned();
        let props = frontmatter::split(&text).frontmatter.and_then(|f| f.values).unwrap_or_default();
        let old = prop_str(&props, "status").unwrap_or_else(|| "none".into());
        if old == status {
            return Ok(());
        }
        let with_status = frontmatter::set_key(&text, "status", &Value::String(status.into()))
            .map_err(|e| OpError::Invalid(e.to_string()))?;
        let mut new = append_log_line(&with_status, &format!("- {} — status: {old} → {status}", now.date));
        if status == "completed" || status == "abandoned" {
            new = frontmatter::set_key(&new, "completed", &Value::String(now.date.clone()))
                .map_err(|e| OpError::Invalid(e.to_string()))?;
        }
        let hash = self.vault.write_text(project, &new, Expect::Hash(file.hash))?;
        let _ = self.index.reindex_note(project, &new, hash);
        Ok(())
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

    fn p(s: &str) -> VaultPath {
        VaultPath::new(s).unwrap()
    }

    #[test]
    fn open_under_matches_the_file_or_folder_only() {
        let open: BTreeMap<String, usize> = [
            ("Projects/A.md", 1),
            ("Projects/A/x.md", 2),
            ("Projects/A/sub/y.md", 4),
            ("Projects/AB.md", 8),
            ("Projects/A0.md", 16),
        ]
        .into_iter()
        .map(|(p, n)| (p.to_owned(), n))
        .collect();
        assert_eq!(open_under(&open, "Projects/A.md"), 1);
        assert_eq!(open_under(&open, "Projects/A"), 6, "folder: everything below, not A.md, AB.md or A0.md");
        assert_eq!(open_under(&open, "Projects/missing.md"), 0);
    }

    #[test]
    fn membership_explicit_and_folder_and_area() {
        let (_r, s) = session(&[
            ("Areas/Engineering.md", "---\ntype: area\n---\n# Engineering\n"),
            (
                "Projects/Synapse/Synapse.md",
                "---\ntype: project\nstatus: active\nobjective: Build it\narea: \"[[Engineering]]\"\n---\n- [ ] ship M2\n",
            ),
            ("Projects/Synapse/research.md", "notes\n- [ ] read paper 📅 2026-12-01\n"),
            ("Resources/Qdrant.md", "---\nproject: [\"[[Synapse]]\", \"[[Other]]\"]\n---\nvector db\n"),
            ("Decisions/Use Qdrant.md", "---\ntype: decision\nproject: \"[[Synapse]]\"\n---\n"),
            ("Areas notes.md", "---\narea: \"[[Engineering]]\"\n---\nstandards\n"),
            ("Unrelated.md", "x"),
        ]);
        let ov = s.index.project_overview(&p("Projects/Synapse/Synapse.md")).unwrap().unwrap();
        let mut members: Vec<(&str, &str)> = ov.members.iter().map(|m| (m.path.as_str(), m.via.as_str())).collect();
        members.sort();
        assert_eq!(
            members,
            vec![
                ("Decisions/Use Qdrant.md", "property"),
                ("Projects/Synapse/research.md", "folder"),
                ("Resources/Qdrant.md", "property")
            ]
        );
        assert_eq!(ov.tasks.len(), 2, "tasks from the project note and its members");
        assert_eq!(ov.summary.open_tasks, 2, "summary counts the same tasks");
        assert_eq!(s.index.projects().unwrap()[0].open_tasks, 2);
        assert_eq!(ov.tasks[0].text, "read paper", "dated tasks first");
        assert_eq!(ov.decisions.len(), 1);
        assert_eq!(ov.summary.area.as_deref(), Some("Areas/Engineering.md"));
        assert_eq!(ov.summary.objective.as_deref(), Some("Build it"));
        assert!(ov.summary.last_activity.is_some(), "mtimes are recorded");

        let areas = s.index.areas().unwrap();
        assert_eq!(areas.len(), 1);
        assert_eq!(areas[0].projects.len(), 1);
        assert_eq!(areas[0].notes.iter().map(|n| n.path.as_str()).collect::<Vec<_>>(), vec!["Areas notes.md"]);
        assert!(s.index.project_overview(&p("Unrelated.md")).unwrap().is_none());
    }

    #[test]
    fn create_project_and_area_then_change_status_with_log() {
        let (_r, mut s) = session(&[]);
        let area = s.create_area("Engineering", "Ongoing technical work").unwrap();
        assert_eq!(area.as_str(), "Areas/Engineering.md");
        let proj = s.create_project("Synapse", "Build a second brain", Some("Engineering"), "planned", &now()).unwrap();
        assert_eq!(proj.as_str(), "Projects/Synapse/Synapse.md");
        assert!(matches!(s.create_project("Synapse", "", None, "active", &now()), Err(OpError::Exists(_))));
        assert_eq!(s.index.projects().unwrap()[0].area.as_deref(), Some("Areas/Engineering.md"));

        s.set_project_status(&proj, "active", &now()).unwrap();
        s.set_project_status(&proj, "completed", &now()).unwrap();
        let text = s.vault.read(&proj).unwrap().text().unwrap().to_owned();
        assert!(text.contains("status: completed"));
        assert!(text.contains("completed: \"2026-11-29\""));
        assert!(text.contains("## Log\n- 2026-11-29 — created (planned)\n- 2026-11-29 — status: planned → active\n- 2026-11-29 — status: active → completed\n"));
        assert!(s.set_project_status(&proj, "bogus", &now()).is_err());
    }

    #[test]
    fn log_line_goes_into_existing_section_before_next_heading() {
        let t = "# P\n\n## Log\n- a\n\n## Later\ntext\n";
        assert_eq!(append_log_line(t, "- b"), "# P\n\n## Log\n- a\n- b\n\n## Later\ntext\n");
        assert_eq!(append_log_line("# P\n", "- x"), "# P\n\n## Log\n- x\n");
        assert_eq!(append_log_line("# P\n## Log\n", "- x"), "# P\n## Log\n- x\n");
    }
}

// ---------- tasks across the vault ----------

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct TaskWithProject {
    pub task: TaskRow,
    /// Main project of the task's note (title, path), if any: the first of `projects`.
    pub project: Option<(String, String)>,
    /// Every project the note belongs to (a note can be in several).
    pub projects: Vec<(String, String)>,
}

impl Index {
    /// The project a note belongs to (the first of [`Self::projects_of`]).
    pub fn project_of(&self, path: &str) -> Result<Option<(String, String)>> {
        Ok(self.projects_of(path)?.into_iter().next())
    }

    /// Every project a note belongs to, as (title, path), in order of precedence: the note itself
    /// (if it is a project), its `project:`/`projects:` links, then an enclosing project folder.
    pub fn projects_of(&self, path: &str) -> Result<Vec<(String, String)>> {
        let mut out: Vec<(String, String)> = vec![];
        let title_of = |p: &str| -> Result<Option<String>> {
            Ok(self.conn().query_row("SELECT title FROM documents WHERE path = ?1", [p], |r| r.get(0)).optional()?)
        };
        let own: Option<String> = self
            .conn()
            .query_row("SELECT title FROM documents WHERE path = ?1 AND note_type = 'project'", [path], |r| r.get(0))
            .optional()?;
        if let Some(t) = own {
            out.push((t, path.to_owned()));
        }
        let targets: Vec<String> = self
            .conn()
            .prepare(
                "SELECT target_path FROM links WHERE path = ?1 AND kind = 'property'
                 AND property IN ('project', 'projects') AND target_path IS NOT NULL ORDER BY ord",
            )?
            .query_map([path], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        for target in targets {
            if !out.iter().any(|(_, p)| *p == target) {
                let title = title_of(&target)?.unwrap_or_else(|| target.clone());
                out.push((title, target));
            }
        }
        // enclosing folder Projects/X/ owned by Projects/X/X.md
        let mut dir = VaultPath::new(path).ok().and_then(|p| p.parent());
        while let Some(d) = dir {
            let candidate = format!("{}/{}.md", d.as_str(), d.file_name());
            let title: Option<String> = self
                .conn()
                .query_row(
                    "SELECT title FROM documents WHERE path = ?1 AND note_type = 'project'",
                    [candidate.as_str()],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(t) = title {
                if !out.iter().any(|(_, p)| *p == candidate) {
                    out.push((t, candidate));
                }
                break;
            }
            dir = d.parent();
        }
        Ok(out)
    }

    /// Tasks across the vault with their project (cached per note).
    pub fn tasks_with_projects(&self, filter: &TaskFilter) -> Result<Vec<TaskWithProject>> {
        let mut cache: std::collections::HashMap<String, Vec<(String, String)>> = std::collections::HashMap::new();
        let mut out = vec![];
        for t in self.tasks(filter)? {
            let projects = match cache.get(&t.path) {
                Some(p) => p.clone(),
                None => {
                    let p = self.projects_of(&t.path)?;
                    cache.insert(t.path.clone(), p.clone());
                    p
                }
            };
            out.push(TaskWithProject { task: t, project: projects.first().cloned(), projects });
        }
        Ok(out)
    }
}

impl VaultSession {
    /// Mark the task on line `line` (1-based) of `path` done/open. `expected_text` (the task's text
    /// as indexed) guards against stale line numbers; the write is compare-and-swap.
    /// Returns the note's new content hash.
    pub fn set_task_done(
        &mut self,
        path: &VaultPath,
        line: usize,
        expected_text: &str,
        done: bool,
        today: &str,
    ) -> std::result::Result<String, OpError> {
        self.set_task_done_guarded(path, line, Some(expected_text), None, done, today)
    }

    /// Like [`Self::set_task_done`], but guarded by the content hash of the version the caller
    /// showed (reading mode) instead of the task text.
    pub fn set_task_done_at(
        &mut self,
        path: &VaultPath,
        line: usize,
        expected_hash: synapse_core::ContentHash,
        done: bool,
        today: &str,
    ) -> std::result::Result<String, OpError> {
        self.set_task_done_guarded(path, line, None, Some(expected_hash), done, today)
    }

    fn set_task_done_guarded(
        &mut self,
        path: &VaultPath,
        line: usize,
        expected_text: Option<&str>,
        expected_hash: Option<synapse_core::ContentHash>,
        done: bool,
        today: &str,
    ) -> std::result::Result<String, OpError> {
        let today = synapse_core::Date::parse(today).ok_or_else(|| OpError::Invalid(format!("bad date {today:?}")))?;
        let file = self.vault.read(path)?;
        if expected_hash.is_some_and(|h| h != file.hash) {
            return Err(OpError::Invalid(
                "the note changed since it was shown; it has been refreshed, try again".into(),
            ));
        }
        let text = file.text().map_err(OpError::from)?.to_owned();
        let mut lines: Vec<&str> = text.split_inclusive('\n').collect();
        let idx = line
            .checked_sub(1)
            .filter(|i| *i < lines.len())
            .ok_or_else(|| OpError::Invalid("the task moved; refresh and try again".into()))?;
        let raw = lines[idx];
        let (content, ending) = match raw.strip_suffix("\r\n") {
            Some(c) => (c, "\r\n"),
            None => raw.strip_suffix('\n').map_or((raw, ""), |c| (c, "\n")),
        };
        if let Some(expected) = expected_text {
            let parsed = synapse_markdown::parse_note(content);
            if parsed.tasks.first().map(|t| t.text.as_str()) != Some(expected) {
                return Err(OpError::Invalid(
                    "the task changed or moved since it was listed; refresh and try again".into(),
                ));
            }
        }
        let replacement = synapse_markdown::tasks::set_task_done(content, done, today)
            .ok_or_else(|| OpError::Invalid("that line is not a task".into()))?;
        let new_line = format!("{}{ending}", replacement.replace('\n', if ending.is_empty() { "\n" } else { ending }));
        lines[idx] = &new_line;
        let new_text = lines.concat();
        let hash = self.vault.write_text(path, &new_text, Expect::Hash(file.hash))?;
        let _ = self.index.reindex_note(path, &new_text, hash);
        Ok(hash.to_hex())
    }
}

#[cfg(test)]
mod task_tests {
    use super::*;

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

    #[test]
    fn toggle_task_in_file_with_guard_and_recurrence() {
        let (_r, mut s) = session(&[(
            "Projects/P/P.md",
            "---\ntype: project\n---\n# P\r\n- [ ] first 📅 2026-12-01\r\n- [ ] weekly 🔁 every week 📅 2026-11-29\r\n",
        )]);
        let p = VaultPath::new("Projects/P/P.md").unwrap();
        s.set_task_done(&p, 5, "first", true, "2026-11-29").unwrap();
        let text = s.vault.read(&p).unwrap().text().unwrap().to_owned();
        assert!(text.contains("- [x] first 📅 2026-12-01 ✅ 2026-11-29\r\n"), "CRLF preserved: {text:?}");
        // stale line / text → refused, nothing written
        assert!(s.set_task_done(&p, 5, "something else", false, "2026-11-29").is_err());
        assert!(s.set_task_done(&p, 99, "first", false, "2026-11-29").is_err());
        // recurring: next occurrence inserted above
        s.set_task_done(&p, 6, "weekly", true, "2026-11-29").unwrap();
        let text = s.vault.read(&p).unwrap().text().unwrap().to_owned();
        assert!(
            text.ends_with(
                "- [ ] weekly 🔁 every week 📅 2026-12-06\r\n- [x] weekly 🔁 every week 📅 2026-11-29 ✅ 2026-11-29\r\n"
            ),
            "{text:?}"
        );
        let open = s.index.tasks_with_projects(&TaskFilter { open_only: true, ..Default::default() }).unwrap();
        assert_eq!(open.len(), 1);
        assert_eq!(open[0].project.as_ref().map(|p| p.0.as_str()), Some("P"));
    }

    #[test]
    fn a_note_can_belong_to_several_projects() {
        let (_r, s) = session(&[
            ("Projects/A/A.md", "---\ntype: project\n---\n"),
            ("B.md", "---\ntype: project\n---\n"),
            ("C.md", "---\ntype: project\n---\n"),
            ("Projects/A/shared.md", "---\nprojects: [\"[[B]]\", \"[[C]]\"]\n---\n- [ ] shared task\n"),
        ]);
        let titles = |v: Vec<(String, String)>| v.into_iter().map(|p| p.0).collect::<Vec<_>>();
        assert_eq!(
            titles(s.index.projects_of("Projects/A/shared.md").unwrap()),
            ["B", "C", "A"],
            "links first, then folder"
        );
        let t = &s.index.tasks_with_projects(&TaskFilter::default()).unwrap()[0];
        assert_eq!(t.projects.len(), 3);
        assert_eq!(t.project.as_ref().unwrap().0, "B");
        for p in ["B.md", "C.md", "Projects/A/A.md"] {
            let members = s.index.project_members(&VaultPath::new(p).unwrap()).unwrap();
            assert!(members.iter().any(|m| m.path == "Projects/A/shared.md"), "member of {p}");
        }
    }
}
