//! The rest of PARA: Resources and Archive views, and a project's activity timeline.
//!
//! * **Resources**: notes typed `resource` or `concept`, or living under `Resources/`, grouped
//!   by topic (their subfolder of `Resources/`, else their first tag).
//! * **Archive**: projects that are `completed`/`abandoned`, areas that are `inactive`/`archived`,
//!   and everything under `Archive/` (grouped by subfolder).
//! * **Project timeline**: status-log lines from the project note (`- YYYY-MM-DD — …`),
//!   decisions made, member notes created and last edited, and tasks completed in them.

use serde::Serialize;
use synapse_core::{Date, VaultPath};

use crate::{Index, OpError, ProjectSummary, Result, VaultSession};

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ResourceItem {
    pub path: String,
    pub title: String,
    pub note_type: Option<String>,
    /// Subfolder of `Resources/`, else first tag, else "" (ungrouped).
    pub topic: String,
    pub tags: Vec<String>,
    pub source: Option<String>,
    pub mtime: Option<i64>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ArchivedNote {
    pub path: String,
    pub title: String,
    pub note_type: Option<String>,
    /// Folder inside `Archive/` ("" = directly in it).
    pub group: String,
    pub mtime: Option<i64>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ArchivedArea {
    pub path: String,
    pub title: String,
    pub status: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ArchiveOverview {
    pub projects: Vec<ProjectSummary>,
    pub areas: Vec<ArchivedArea>,
    pub notes: Vec<ArchivedNote>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct TimelineEvent {
    /// `log` | `decision` | `created` | `edited` | `task_done`
    pub kind: String,
    /// Local date (`YYYY-MM-DD`) for dated events; empty for edits (use `mtime`).
    pub date: String,
    pub mtime: Option<i64>,
    pub text: String,
    pub path: String,
    /// 1-based line for tasks and log lines.
    pub line: Option<i64>,
}

fn props(index: &Index, path: &str) -> Result<serde_json::Map<String, serde_json::Value>> {
    let raw: Option<String> = index
        .conn()
        .query_row("SELECT properties FROM documents WHERE path = ?1", [path], |r| r.get(0))
        .unwrap_or(None);
    Ok(raw.and_then(|r| serde_json::from_str(&r).ok()).unwrap_or_default())
}

fn str_prop(p: &serde_json::Map<String, serde_json::Value>, k: &str) -> Option<String> {
    p.get(k)?.as_str().map(|s| s.trim().to_owned()).filter(|s| !s.is_empty())
}

fn local_date(p: &serde_json::Map<String, serde_json::Value>) -> Option<String> {
    ["created", "date", "captured"].iter().find_map(|k| {
        let s = p.get(*k)?.as_str()?.get(..10)?;
        Date::parse(s).map(|_| s.to_owned())
    })
}

impl Index {
    pub fn resources(&self) -> Result<Vec<ResourceItem>> {
        let rows: Vec<(String, String, Option<String>, Option<i64>)> = self
            .conn()
            .prepare(
                "SELECT path, title, note_type, mtime FROM documents WHERE kind = 'markdown'
                 AND (note_type IN ('resource', 'concept') OR path LIKE 'Resources/%') AND path NOT LIKE 'Archive/%'
                 ORDER BY title",
            )?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let mut tag_st =
            self.conn().prepare("SELECT lower(tag) FROM tags WHERE path = ?1 ORDER BY COALESCE(line, 0), tag")?;
        let mut out = vec![];
        for (path, title, note_type, mtime) in rows {
            let mut tags: Vec<String> = tag_st.query_map([&path], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
            tags.dedup();
            let folder_topic =
                path.strip_prefix("Resources/").and_then(|r| r.split_once('/')).map(|(t, _)| t.to_owned());
            let topic = folder_topic.or_else(|| tags.first().cloned()).unwrap_or_default();
            let p = props(self, &path)?;
            out.push(ResourceItem {
                source: str_prop(&p, "source").or_else(|| str_prop(&p, "url")),
                path,
                title,
                note_type,
                topic,
                tags,
                mtime,
            });
        }
        Ok(out)
    }

    /// (line, text, done date) of completed tasks in one note.
    fn done_tasks_in(&self, path: &str) -> Result<Vec<(i64, String, String)>> {
        let mut st = self
            .conn()
            .prepare("SELECT line, text, done FROM tasks WHERE path = ?1 AND status = 'done' AND done IS NOT NULL")?;
        let rows = st.query_map([path], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn archive(&self) -> Result<ArchiveOverview> {
        let projects =
            self.projects()?.into_iter().filter(|p| p.status == "completed" || p.status == "abandoned").collect();
        let mut areas = vec![];
        let area_rows: Vec<(String, String)> = self
            .conn()
            .prepare("SELECT path, title FROM documents WHERE note_type = 'area' ORDER BY title")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        for (path, title) in area_rows {
            let status = str_prop(&props(self, &path)?, "status").unwrap_or_default().to_lowercase();
            if status == "inactive" || status == "archived" {
                areas.push(ArchivedArea { path, title, status });
            }
        }
        let notes = self
            .conn()
            .prepare(
                "SELECT path, title, note_type, mtime FROM documents WHERE kind = 'markdown' AND path LIKE 'Archive/%'
                 ORDER BY path",
            )?
            .query_map([], |r| {
                let path: String = r.get(0)?;
                let rest = path.trim_start_matches("Archive/");
                let group = rest.rsplit_once('/').map(|(g, _)| g.to_owned()).unwrap_or_default();
                Ok(ArchivedNote { title: r.get(1)?, note_type: r.get(2)?, group, mtime: r.get(3)?, path })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(ArchiveOverview { projects, areas, notes })
    }
}

/// `- 2026-11-29 — status: active → paused` (also `:` or `-` instead of the dash).
fn log_line(line: &str) -> Option<(String, String)> {
    let rest = line.trim().strip_prefix("- ")?;
    let date = rest.get(..10)?;
    Date::parse(date)?;
    let text = rest[10..].trim_start().trim_start_matches(['—', '–', '-', ':']).trim();
    Some((date.to_owned(), text.to_owned()))
}

impl VaultSession {
    /// Newest first. Edits use the file time; everything else its date.
    pub fn project_timeline(&self, project: &VaultPath) -> std::result::Result<Vec<TimelineEvent>, OpError> {
        let ov = self.index.project_overview(project)?.ok_or_else(|| OpError::NotFound(project.to_string()))?;
        let mut ev: Vec<TimelineEvent> = vec![];
        // status log in the project note
        if let Ok(f) = self.vault.read(project) {
            let text = String::from_utf8_lossy(&f.bytes);
            let mut in_log = false;
            for (i, l) in text.lines().enumerate() {
                let t = l.trim();
                if t.starts_with('#') {
                    in_log = t.trim_start_matches('#').trim().trim_end_matches(':').eq_ignore_ascii_case("log");
                    continue;
                }
                if in_log && let Some((date, text)) = log_line(l) {
                    ev.push(TimelineEvent {
                        kind: "log".into(),
                        date,
                        mtime: None,
                        text,
                        path: project.to_string(),
                        line: Some(i as i64 + 1),
                    });
                }
            }
        }
        for d in self.index.decisions()? {
            if d.project.as_ref().map(|p| p.0.as_str()) == Some(project.as_str())
                && let Some(date) = d.decided.clone()
            {
                ev.push(TimelineEvent {
                    kind: "decision".into(),
                    date,
                    mtime: None,
                    text: format!("{} ({})", d.title, d.status),
                    path: d.path,
                    line: None,
                });
            }
        }
        let mut notes: Vec<(String, String, Option<i64>)> = vec![(project.to_string(), ov.summary.title.clone(), None)];
        notes.extend(ov.members.iter().map(|m| (m.path.clone(), m.title.clone(), m.mtime)));
        for (path, title, mtime) in &notes {
            let p = props(&self.index, path)?;
            if let Some(date) = local_date(&p) {
                ev.push(TimelineEvent {
                    kind: "created".into(),
                    date,
                    mtime: None,
                    text: title.clone(),
                    path: path.clone(),
                    line: None,
                });
            }
            if mtime.is_some() {
                ev.push(TimelineEvent {
                    kind: "edited".into(),
                    date: String::new(),
                    mtime: *mtime,
                    text: title.clone(),
                    path: path.clone(),
                    line: None,
                });
            }
        }
        for (path, _, _) in &notes {
            for (line, text, done) in self.index.done_tasks_in(path)? {
                ev.push(TimelineEvent {
                    kind: "task_done".into(),
                    date: done,
                    mtime: None,
                    text,
                    path: path.clone(),
                    line: Some(line),
                });
            }
        }
        // newest first: dated events by date; edits sort by their instant converted to a UTC date
        // (only for ordering; the UI shows them in local time)
        let key = |e: &TimelineEvent| -> String {
            if !e.date.is_empty() {
                format!("{}T99", e.date)
            } else {
                let days = e.mtime.unwrap_or(0).div_euclid(86_400_000);
                format!("{}T{:02}", Date::from_days(days), (e.mtime.unwrap_or(0).rem_euclid(86_400_000)) / 3_600_000)
            }
        };
        ev.sort_by_key(|e| std::cmp::Reverse(key(e)));
        ev.truncate(300);
        Ok(ev)
    }
}

#[cfg(test)]
mod tests {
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
    fn resources_and_archive() {
        let (_r, s) = session(&[
            ("Resources/Databases/Qdrant.md", "---\ntype: resource\nsource: https://qdrant.tech\n---\n#vectors\n"),
            ("Ideas/Zettel.md", "---\ntype: concept\n---\n#method\n"),
            ("Resources/Loose.md", "plain\n"),
            ("Archive/Projects/Old.md", "---\ntype: project\nstatus: completed\n---\n"),
            ("Archive/note.md", "old\n"),
            ("Done.md", "---\ntype: project\nstatus: abandoned\n---\n"),
            ("Live.md", "---\ntype: project\nstatus: active\n---\n"),
            ("Areas/Gone.md", "---\ntype: area\nstatus: inactive\n---\n"),
            ("Areas/Here.md", "---\ntype: area\nstatus: active\n---\n"),
        ]);
        let r = s.index.resources().unwrap();
        let topics: Vec<_> = r.iter().map(|x| (x.title.as_str(), x.topic.as_str())).collect();
        assert_eq!(topics, [("Loose", ""), ("Qdrant", "Databases"), ("Zettel", "method")]);
        assert_eq!(r[1].source.as_deref(), Some("https://qdrant.tech"));
        let a = s.index.archive().unwrap();
        let mut projects: Vec<_> = a.projects.iter().map(|p| p.title.as_str()).collect();
        projects.sort();
        assert_eq!(projects, ["Done", "Old"]);
        assert_eq!(a.areas.iter().map(|x| x.title.as_str()).collect::<Vec<_>>(), ["Gone"]);
        assert_eq!(
            a.notes.iter().map(|n| (n.path.as_str(), n.group.as_str())).collect::<Vec<_>>(),
            [("Archive/Projects/Old.md", "Projects"), ("Archive/note.md", "")]
        );
    }

    #[test]
    fn project_timeline_merges_log_decisions_notes_tasks() {
        let (_r, s) = session(&[
            (
                "Projects/Syn/Syn.md",
                "---\ntype: project\nstatus: active\ncreated: 2026-01-05\n---\n# Syn\n\n## Log\n- 2026-02-01 — status: planned → active\n- not a log line\n\n## Notes\n- 2026-03-03 — not in the log section\n",
            ),
            (
                "Projects/Syn/spec.md",
                "---\ncreated: 2026-01-10\n---\n- [x] write spec ✅ 2026-01-20\n- [ ] open task\n",
            ),
            (
                "Decisions/Pick.md",
                "---\ntype: decision\nstatus: accepted\ndecided: 2026-02-10\nproject: \"[[Syn]]\"\n---\n",
            ),
        ]);
        let t = s.project_timeline(&VaultPath::new("Projects/Syn/Syn.md").unwrap()).unwrap();
        let dated: Vec<_> = t
            .iter()
            .filter(|e| e.kind != "edited")
            .map(|e| (e.kind.as_str(), e.date.as_str(), e.text.as_str()))
            .collect();
        assert_eq!(
            dated,
            [
                ("decision", "2026-02-10", "Pick (accepted)"),
                ("log", "2026-02-01", "status: planned → active"),
                ("task_done", "2026-01-20", "write spec"),
                ("created", "2026-01-10", "spec"),
                ("created", "2026-01-05", "Syn"),
            ]
        );
        assert!(t.iter().any(|e| e.kind == "edited" && e.path == "Projects/Syn/spec.md"));
        assert_eq!(t.iter().find(|e| e.kind == "log").unwrap().line, Some(9));
    }
}
