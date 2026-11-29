//! Journal data (FR-17/18): daily notes, what was created, edited and completed in a date range,
//! and "on this day" from earlier years.
//!
//! Dates are the user's local calendar dates. Creation dates come from frontmatter (`created`,
//! `date`, `captured`: written in local time, so their first 10 characters are the local date)
//! and task completion from `✅ YYYY-MM-DD`. Edit times are file modification instants (unix ms);
//! the UI passes the local day boundaries as instants and buckets them itself, so time zones and
//! DST are handled where the local time zone is known.

use std::collections::HashMap;

use serde::Serialize;
use synapse_core::Date;

use crate::{Index, Result};

/// Lists are capped so a huge, freshly synced vault can't produce a giant payload.
const CAP: usize = 2000;

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct DailyRef {
    pub date: String,
    pub path: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct NoteActivity {
    pub path: String,
    pub title: String,
    pub note_type: Option<String>,
    /// Local date (`YYYY-MM-DD`) for created notes; empty for edits (use `mtime`).
    pub date: String,
    /// Unix ms (last modification).
    pub mtime: Option<i64>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct DoneTask {
    pub path: String,
    pub line: i64,
    pub text: String,
    pub done: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Default)]
pub struct Activity {
    pub daily: Vec<DailyRef>,
    pub created: Vec<NoteActivity>,
    pub edited: Vec<NoteActivity>,
    pub tasks_done: Vec<DoneTask>,
    /// True if any list hit the cap.
    pub truncated: bool,
}

/// `Journal/Daily/YYYY/YYYY-MM-DD.md` → the date.
fn daily_date(path: &str) -> Option<&str> {
    let rest = path.strip_prefix("Journal/Daily/")?;
    let (year, file) = rest.split_once('/')?;
    let date = file.strip_suffix(".md")?;
    (year.len() == 4 && date.len() == 10 && date.starts_with(year) && Date::parse(date).is_some()).then_some(date)
}

impl Index {
    /// Local creation date of every note that declares one (`created` > `date` > `captured`).
    fn created_dates(&self) -> Result<HashMap<String, String>> {
        let mut out = HashMap::new();
        let mut st = self
            .conn()
            .prepare("SELECT path, properties FROM documents WHERE kind = 'markdown' AND properties IS NOT NULL")?;
        for row in st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))? {
            let (path, props) = row?;
            let Ok(map) = serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(&props) else { continue };
            let date = ["created", "date", "captured"].iter().find_map(|k| {
                let s = map.get(*k)?.as_str()?.get(..10)?;
                Date::parse(s).map(|_| s.to_owned())
            });
            if let Some(d) = date {
                out.insert(path, d);
            }
        }
        Ok(out)
    }

    /// Activity between local dates `start`..=`end`; edits between instants `start_ms`..`end_ms`.
    pub fn activity(&self, start: &str, end: &str, start_ms: i64, end_ms: i64) -> Result<Activity> {
        let mut a = Activity::default();
        let mut docs = self
            .conn()
            .prepare("SELECT path, title, note_type, mtime FROM documents WHERE kind = 'markdown' ORDER BY path")?;
        let rows: Vec<(String, String, Option<String>, Option<i64>)> = docs
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let created = self.created_dates()?;
        for (path, title, note_type, mtime) in rows {
            if let Some(d) = daily_date(&path)
                && d >= start
                && d <= end
            {
                a.daily.push(DailyRef { date: d.to_owned(), path: path.clone() });
            }
            if let Some(d) = created.get(&path)
                && d.as_str() >= start
                && d.as_str() <= end
                && daily_date(&path).is_none()
            {
                a.created.push(NoteActivity {
                    path: path.clone(),
                    title: title.clone(),
                    note_type: note_type.clone(),
                    date: d.clone(),
                    mtime,
                });
            }
            if let Some(m) = mtime
                && m >= start_ms
                && m < end_ms
            {
                a.edited.push(NoteActivity { path, title, note_type, date: String::new(), mtime });
            }
        }
        let mut st = self.conn().prepare(
            "SELECT path, line, text, done FROM tasks WHERE status = 'done' AND done >= ?1 AND done <= ?2
             ORDER BY done, path, line",
        )?;
        a.tasks_done = st
            .query_map([start, end], |r| {
                Ok(DoneTask { path: r.get(0)?, line: r.get(1)?, text: r.get(2)?, done: r.get(3)? })
            })?
            .collect::<rusqlite::Result<_>>()?;
        a.daily.sort_by(|x, y| x.date.cmp(&y.date));
        a.created.sort_by(|x, y| x.date.cmp(&y.date).then_with(|| x.title.cmp(&y.title)));
        a.edited.sort_by_key(|x| std::cmp::Reverse(x.mtime));
        for len in [a.created.len(), a.edited.len(), a.tasks_done.len()] {
            a.truncated |= len > CAP;
        }
        a.created.truncate(CAP);
        a.edited.truncate(CAP);
        a.tasks_done.truncate(CAP);
        Ok(a)
    }

    /// Daily notes and notes created on this month-day in earlier years, newest first.
    pub fn on_this_day(&self, date: &str) -> Result<Vec<NoteActivity>> {
        let Some(today) = Date::parse(date) else { return Ok(vec![]) };
        let md = &date[4..]; // "-MM-DD"
        let created = self.created_dates()?;
        let mut out = vec![];
        let mut st =
            self.conn().prepare("SELECT path, title, note_type, mtime FROM documents WHERE kind = 'markdown'")?;
        for row in st.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, Option<i64>>(3)?,
            ))
        })? {
            let (path, title, note_type, mtime) = row?;
            let d = daily_date(&path).map(str::to_owned).or_else(|| created.get(&path).cloned());
            if let Some(d) = d
                && d.ends_with(md)
                && Date::parse(&d).is_some_and(|x| x.year < today.year)
            {
                out.push(NoteActivity { path, title, note_type, date: d, mtime });
            }
        }
        out.sort_by(|x, y| y.date.cmp(&x.date).then_with(|| x.title.cmp(&y.title)));
        out.truncate(50);
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::VaultSession;

    #[test]
    fn activity_and_on_this_day() {
        let root = tempfile::tempdir().unwrap();
        let files = [
            (
                "Journal/Daily/2026/2026-11-28.md",
                "---\ntype: daily\ndate: \"2026-11-28\"\n---\n# day\n- [x] shipped ✅ 2026-11-28\n",
            ),
            ("Journal/Daily/2026/2026-12-01.md", "# outside range\n"),
            ("Journal/Daily/2025/2025-11-29.md", "# a year ago\n"),
            ("Ideas/New.md", "---\ncreated: 2026-11-27T10:00:00+05:30\n---\n- [x] old done ✅ 2026-10-01\n"),
            ("Inbox/cap.md", "---\ntype: inbox\ncaptured: \"2026-11-29T08:00:00+05:30\"\n---\nidea\n"),
            ("Old.md", "---\ncreated: 2024-11-29\n---\n"),
            ("Journal/Daily/notadate.md", "x"),
        ];
        for (p, t) in files {
            let abs = root.path().join(p);
            std::fs::create_dir_all(abs.parent().unwrap()).unwrap();
            std::fs::write(abs, t).unwrap();
        }
        let mut s = VaultSession::open(root.path(), true).unwrap();
        s.refresh().unwrap();

        let a = s.index.activity("2026-11-23", "2026-11-29", 0, i64::MAX).unwrap();
        assert_eq!(a.daily, [DailyRef { date: "2026-11-28".into(), path: "Journal/Daily/2026/2026-11-28.md".into() }]);
        let created: Vec<_> = a.created.iter().map(|c| (c.path.as_str(), c.date.as_str())).collect();
        assert_eq!(
            created,
            [("Ideas/New.md", "2026-11-27"), ("Inbox/cap.md", "2026-11-29")],
            "daily notes aren't 'created' items"
        );
        assert_eq!(a.tasks_done.iter().map(|t| t.text.as_str()).collect::<Vec<_>>(), ["shipped"]);
        assert_eq!(a.edited.len(), files.len(), "all files were just written");
        assert!(s.index.activity("2026-11-23", "2026-11-29", 0, 1).unwrap().edited.is_empty());

        let otd: Vec<_> = s.index.on_this_day("2026-11-29").unwrap().into_iter().map(|n| (n.path, n.date)).collect();
        assert_eq!(
            otd,
            [
                ("Journal/Daily/2025/2025-11-29.md".to_owned(), "2025-11-29".to_owned()),
                ("Old.md".to_owned(), "2024-11-29".to_owned())
            ]
        );
    }
}
