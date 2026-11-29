//! Completing / reopening a task line, Obsidian Tasks-plugin compatible.
//!
//! * Done: `[ ]` → `[x]` and append `✅ YYYY-MM-DD`.
//! * Reopen: `[x]` → `[ ]` and remove the `✅` date.
//! * Recurring (`🔁 every …`): completing inserts the **next occurrence above** the completed line
//!   (as the Tasks plugin does), with its dates moved forward; the block ID stays on the original.
//!
//! Pure functions over one line of text; callers handle files (compare-and-swap) or the editor.

use std::sync::LazyLock;

use regex::Regex;
use synapse_core::Date;

static TASK_LINE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(\s*(?:[-*+]|\d+[.)])\s+\[)(.)(\].*)$").unwrap());
static DONE_DATE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s*✅️?\s*\d{4}-\d{2}-\d{2}").unwrap());
static RECUR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"🔁️?\s*every\s+(?:(\d+)\s+)?(weekday|days?|weeks?|months?|years?)\b(\s+when done)?").unwrap()
});
static DATED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(📅|⏳|🛫)(️?\s*)(\d{4}-\d{2}-\d{2})").unwrap());
static BLOCK_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+\^[A-Za-z0-9-]+\s*$").unwrap());

/// Is this line a task, and is it done?
pub fn task_state(line: &str) -> Option<bool> {
    TASK_LINE.captures(line).map(|c| matches!(&c[2], "x" | "X"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unit {
    Day,
    Week,
    Month,
    Year,
    Weekday,
}

struct Recurrence {
    n: i64,
    unit: Unit,
    when_done: bool,
}

fn recurrence(line: &str) -> Option<Recurrence> {
    let c = RECUR.captures(line)?;
    let n = c.get(1).and_then(|m| m.as_str().parse().ok()).unwrap_or(1).max(1);
    let unit = match &c[2] {
        "day" | "days" => Unit::Day,
        "week" | "weeks" => Unit::Week,
        "month" | "months" => Unit::Month,
        "year" | "years" => Unit::Year,
        _ => Unit::Weekday,
    };
    Some(Recurrence { n, unit, when_done: c.get(3).is_some() })
}

fn advance(d: Date, r: &Recurrence) -> Date {
    match r.unit {
        Unit::Day => d.add_days(r.n),
        Unit::Week => d.add_days(7 * r.n),
        Unit::Month => d.add_months(r.n as i32),
        Unit::Year => d.add_months(12 * r.n as i32),
        Unit::Weekday => {
            let mut next = d.add_days(1);
            while next.weekday() >= 5 {
                next = next.add_days(1);
            }
            next
        }
    }
}

/// Next occurrence of a recurring task line (unchecked, dates moved, no ✅/block id), or `None`.
///
/// One rule for every date: find the anchor (due 📅, else scheduled ⏳, else start 🛫), compute the
/// anchor's next date (from the anchor itself, or from today for `when done`), and shift every
/// date on the line by that same number of days, so their spacing is preserved.
fn next_occurrence(line: &str, today: Date) -> Option<String> {
    let r = recurrence(line)?;
    let date_of = |emoji: &str| DATED.captures_iter(line).find(|c| &c[1] == emoji).and_then(|c| Date::parse(&c[3]));
    let anchor = date_of("📅").or_else(|| date_of("⏳")).or_else(|| date_of("🛫"));
    let mut out = DONE_DATE.replace_all(line, "").into_owned();
    out = BLOCK_ID.replace(&out, "").into_owned();
    match anchor {
        Some(a) => {
            let next = advance(if r.when_done { today } else { a }, &r);
            let delta = next.to_days() - a.to_days();
            out = DATED
                .replace_all(&out, |c: &regex::Captures| match Date::parse(&c[3]) {
                    Some(d) => format!("{}{}{}", &c[1], &c[2], d.add_days(delta)),
                    None => c[0].to_owned(),
                })
                .into_owned();
        }
        None => out.push_str(&format!(" 📅 {}", advance(today, &r))),
    }
    let c = TASK_LINE.captures(&out)?;
    Some(format!("{} {}", &c[1], &c[3]))
}

/// Replacement text for `line` after marking it done (`done = true`) or open. May be two lines
/// (`next occurrence\ncompleted line`) for recurring tasks. `None` if `line` is not a task.
pub fn set_task_done(line: &str, done: bool, today: Date) -> Option<String> {
    let c = TASK_LINE.captures(line)?;
    let currently_done = matches!(&c[2], "x" | "X");
    if currently_done == done {
        return Some(line.to_owned());
    }
    if done {
        let base = format!("{}x{}", &c[1], &c[3]);
        let base = DONE_DATE.replace_all(&base, "").into_owned();
        let (body, block) = match BLOCK_ID.find(&base) {
            Some(m) => (base[..m.start()].to_owned(), base[m.start()..].to_owned()),
            None => (base, String::new()),
        };
        let completed = format!("{} ✅ {today}{block}", body.trim_end());
        Some(match next_occurrence(line, today) {
            Some(next) => format!("{next}\n{completed}"),
            None => completed,
        })
    } else {
        let reopened = format!("{} {}", &c[1], &c[3]);
        Some(DONE_DATE.replace_all(&reopened, "").into_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn today() -> Date {
        Date::parse("2026-11-29").unwrap()
    }

    #[test]
    fn complete_and_reopen_plain_task() {
        let done = set_task_done("- [ ] write report 📅 2026-12-01 ⏫", true, today()).unwrap();
        assert_eq!(done, "- [x] write report 📅 2026-12-01 ⏫ ✅ 2026-11-29");
        assert_eq!(set_task_done(&done, false, today()).unwrap(), "- [ ] write report 📅 2026-12-01 ⏫");
        assert_eq!(task_state(&done), Some(true));
        assert_eq!(task_state("not a task"), None);
    }

    #[test]
    fn block_id_stays_last_and_indent_kept() {
        let done = set_task_done("    * [ ] nested ^t-abc1", true, today()).unwrap();
        assert_eq!(done, "    * [x] nested ✅ 2026-11-29 ^t-abc1");
        assert_eq!(set_task_done("1. [/] numbered", true, today()).unwrap(), "1. [x] numbered ✅ 2026-11-29");
    }

    #[test]
    fn idempotent_and_non_tasks() {
        assert_eq!(set_task_done("- [x] done ✅ 2026-11-01", true, today()).unwrap(), "- [x] done ✅ 2026-11-01");
        assert!(set_task_done("just text", true, today()).is_none());
        assert!(set_task_done("- not [ ] a task", true, today()).is_none());
    }

    #[test]
    fn recurring_weekly_inserts_next_occurrence_above() {
        let out = set_task_done("- [ ] weekly review 🔁 every week 📅 2026-11-29 ^t-rev", true, today()).unwrap();
        assert_eq!(
            out,
            "- [ ] weekly review 🔁 every week 📅 2026-12-06\n- [x] weekly review 🔁 every week 📅 2026-11-29 ✅ 2026-11-29 ^t-rev"
        );
    }

    #[test]
    fn recurring_month_end_and_multiple_dates() {
        let out = set_task_done("- [ ] pay rent 🔁 every month ⏳ 2027-01-25 📅 2027-01-31", true, today()).unwrap();
        let next = out.lines().next().unwrap();
        // shifted by the due date's step (Jan 31 → Feb 28 = 28 days)
        assert_eq!(next, "- [ ] pay rent 🔁 every month ⏳ 2027-02-22 📅 2027-02-28");
    }

    #[test]
    fn recurring_when_done_and_weekday_and_undated() {
        let late = set_task_done("- [ ] water plants 🔁 every 3 days when done 📅 2026-11-01", true, today()).unwrap();
        assert!(late.starts_with("- [ ] water plants 🔁 every 3 days when done 📅 2026-12-02\n"), "{late}");
        // Friday 2026-12-04 → next weekday Monday 2026-12-07
        let fri = Date::parse("2026-12-04").unwrap();
        let wd = set_task_done("- [ ] standup 🔁 every weekday 📅 2026-12-04", true, fri).unwrap();
        assert!(wd.starts_with("- [ ] standup 🔁 every weekday 📅 2026-12-07\n"), "{wd}");
        let undated = set_task_done("- [ ] stretch 🔁 every day", true, today()).unwrap();
        assert!(undated.starts_with("- [ ] stretch 🔁 every day 📅 2026-11-30\n"), "{undated}");
    }
}
