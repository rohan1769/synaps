//! Home overview: what needs attention today, in one query.
//!
//! The rules match the dedicated views, so Home never disagrees with them:
//! * a task's date is `due`, else `scheduled` (Tasks view); overdue < today, today = today,
//!   upcoming = the next 7 days;
//! * a decision is due for review when it is accepted and `review_on` ≤ today (Decisions view);
//!   ones coming up within 7 days are listed too, marked as not yet due;
//! * active projects are `status: active`, most recently touched first.

use serde::Serialize;
use synapse_core::Date;

use crate::journal::InboxItem;
use crate::{DecisionSummary, ProjectSummary, Result, TaskFilter, TaskWithProject, VaultSession};

/// Each list is capped; `*_total` says how many there are in all.
const LIST_LIMIT: usize = 8;

#[derive(Debug, Clone, Serialize)]
pub struct RecentNote {
    pub path: String,
    pub title: String,
    pub note_type: Option<String>,
    /// Unix ms.
    pub mtime: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct HomeOverview {
    pub today: String,
    /// Today's daily note and whether it exists yet.
    pub daily_path: String,
    pub daily_exists: bool,
    pub inbox_count: usize,
    pub overdue: Vec<TaskWithProject>,
    pub overdue_total: usize,
    pub due_today: Vec<TaskWithProject>,
    pub due_today_total: usize,
    pub upcoming: Vec<TaskWithProject>,
    pub upcoming_total: usize,
    /// Accepted decisions with a review date up to 7 days ahead, soonest first.
    pub decisions: Vec<DecisionSummary>,
    pub active_projects: Vec<ProjectSummary>,
    pub active_projects_total: usize,
    pub recent: Vec<RecentNote>,
}

fn capped<T>(mut v: Vec<T>) -> (Vec<T>, usize) {
    let total = v.len();
    v.truncate(LIST_LIMIT);
    (v, total)
}

impl VaultSession {
    /// Everything Home shows. `today` is the user's local date (`YYYY-MM-DD`, from the UI).
    pub fn home(&self, today: &str) -> Result<HomeOverview> {
        let day = Date::parse(today).unwrap_or_else(|| Date::new(1970, 1, 1).expect("valid"));
        let week = day.add_days(7).to_string();

        let mut tasks = self.index.tasks_with_projects(&TaskFilter { open_only: true, ..Default::default() })?;
        let when = |t: &TaskWithProject| t.task.due.clone().or_else(|| t.task.scheduled.clone());
        tasks.sort_by(|a, b| {
            when(a).cmp(&when(b)).then_with(|| a.task.path.cmp(&b.task.path)).then(a.task.line.cmp(&b.task.line))
        });
        let (mut overdue, mut due_today, mut upcoming) = (vec![], vec![], vec![]);
        for t in tasks {
            match when(&t) {
                Some(d) if d.as_str() < today => overdue.push(t),
                Some(d) if d == today => due_today.push(t),
                Some(d) if d.as_str() <= week.as_str() => upcoming.push(t),
                _ => {}
            }
        }

        let mut decisions: Vec<DecisionSummary> = self
            .index
            .decisions()?
            .into_iter()
            .filter(|d| d.status == "accepted" && d.review_on.as_deref().is_some_and(|r| r <= week.as_str()))
            .collect();
        decisions.sort_by(|a, b| a.review_on.cmp(&b.review_on).then_with(|| a.title.cmp(&b.title)));

        let mut projects: Vec<ProjectSummary> =
            self.index.projects()?.into_iter().filter(|p| p.status == "active").collect();
        projects.sort_by(|a, b| b.last_activity.cmp(&a.last_activity).then_with(|| a.title.cmp(&b.title)));

        let daily_vp = Self::daily_path(today).ok();
        let daily = daily_vp.as_ref().map(|p| p.to_string()).unwrap_or_default();
        let daily_exists = match &daily_vp {
            Some(p) => self.index.indexed_state(p)?.is_some(),
            None => false,
        };
        let inbox: Vec<InboxItem> = self.inbox().unwrap_or_default();

        let (overdue, overdue_total) = capped(overdue);
        let (due_today, due_today_total) = capped(due_today);
        let (upcoming, upcoming_total) = capped(upcoming);
        let (active_projects, active_projects_total) = capped(projects);
        Ok(HomeOverview {
            today: today.to_owned(),
            daily_path: daily,
            daily_exists,
            inbox_count: inbox.len(),
            overdue,
            overdue_total,
            due_today,
            due_today_total,
            upcoming,
            upcoming_total,
            decisions,
            active_projects,
            active_projects_total,
            recent: self.index.recent_notes(10)?,
        })
    }
}

impl crate::Index {
    /// Most recently modified notes (inbox captures excluded: Home shows those as a count).
    pub fn recent_notes(&self, limit: usize) -> Result<Vec<RecentNote>> {
        let mut st = self.conn().prepare(
            "SELECT path, title, note_type, mtime FROM documents
             WHERE kind = 'markdown' AND path NOT LIKE 'Inbox/%' AND mtime IS NOT NULL
             ORDER BY mtime DESC, path LIMIT ?1",
        )?;
        let rows = st.query_map([limit as i64], |r| {
            Ok(RecentNote { path: r.get(0)?, title: r.get(1)?, note_type: r.get(2)?, mtime: r.get(3)? })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::LocalNow;

    #[test]
    fn home_groups_tasks_decisions_projects_like_the_views() {
        let root = tempfile::tempdir().unwrap();
        let files = [
            ("Projects/Syn/Syn.md", "---\ntype: project\nstatus: active\n---\n- [ ] in project 📅 2026-11-30\n"),
            ("Projects/Old/Old.md", "---\ntype: project\nstatus: paused\n---\n"),
            (
                "Work.md",
                "- [ ] late 📅 2026-11-20\n- [ ] today ⏳ 2026-11-29\n- [x] done late 📅 2026-11-01\n- [ ] far 📅 2027-01-01\n- [ ] no date\n",
            ),
            ("Decisions/A.md", "---\ntype: decision\nstatus: accepted\nreview_on: 2026-11-28\n---\n"),
            ("Decisions/B.md", "---\ntype: decision\nstatus: accepted\nreview_on: 2026-12-03\n---\n"),
            ("Decisions/C.md", "---\ntype: decision\nstatus: accepted\nreview_on: 2027-03-01\n---\n"),
            ("Decisions/D.md", "---\ntype: decision\nstatus: superseded\nreview_on: 2026-11-01\n---\n"),
        ];
        for (p, t) in files {
            let abs = root.path().join(p);
            std::fs::create_dir_all(abs.parent().unwrap()).unwrap();
            std::fs::write(abs, t).unwrap();
        }
        let mut s = VaultSession::open(root.path(), true).unwrap();
        s.refresh().unwrap();
        let now = LocalNow {
            date: "2026-11-29".into(),
            time: "09:00".into(),
            iso: "2026-11-29T09:00:00+05:30".into(),
            weekday: "Sunday".into(),
        };
        s.capture("an idea", &now, None).unwrap();

        let h = s.home("2026-11-29").unwrap();
        let texts = |v: &[TaskWithProject]| v.iter().map(|t| t.task.text.clone()).collect::<Vec<_>>();
        assert_eq!(texts(&h.overdue), ["late"]);
        assert_eq!(texts(&h.due_today), ["today"]);
        assert_eq!(texts(&h.upcoming), ["in project"]);
        assert_eq!(h.upcoming[0].project.as_ref().unwrap().0, "Syn");
        let decisions: Vec<_> = h.decisions.iter().map(|d| d.title.as_str()).collect();
        assert_eq!(decisions, ["A", "B"], "due + within a week; not later, not superseded");
        assert_eq!(h.active_projects.iter().map(|p| p.title.as_str()).collect::<Vec<_>>(), ["Syn"]);
        assert_eq!(h.inbox_count, 1);
        assert!(!h.daily_exists);
        assert_eq!(h.daily_path, "Journal/Daily/2026/2026-11-29.md");
        assert!(h.recent.iter().all(|r| !r.path.starts_with("Inbox/")));
        assert!(h.recent.iter().any(|r| r.path == "Work.md"));
        s.ensure_daily(&now).unwrap();
        assert!(s.home("2026-11-29").unwrap().daily_exists);
    }
}
