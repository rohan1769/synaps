// Home: what needs attention today. One backend query (Rust `VaultSession::home`) using the
// same rules as the Tasks and Decisions views, refreshed whenever the vault changes.

import { useCallback, useEffect, useState } from "react";
import { AlertTriangle, CalendarDays, FolderKanban, History, Inbox as InboxIcon, ListChecks, Scale } from "lucide-react";
import { asApiError, commands, events } from "../api";
import { openToday } from "../actions";
import type { HomeData, TaskItem } from "../bindings";
import { useApp } from "../store";
import { localNow } from "../time";
import { TaskRow } from "./Tasks";
import { CAPTURE_KEY, keys } from "../platform";

/** "3 min ago", "yesterday", "12 Mar". */
export function relativeTime(ms: number, now = Date.now()): string {
  const s = Math.max(0, (now - ms) / 1000);
  if (s < 60) return "just now";
  if (s < 3600) return `${Math.floor(s / 60)} min ago`;
  if (s < 86400) return `${Math.floor(s / 3600)} h ago`;
  if (s < 2 * 86400) return "yesterday";
  if (s < 7 * 86400) return `${Math.floor(s / 86400)} days ago`;
  return new Date(ms).toLocaleDateString(undefined, { day: "numeric", month: "short" });
}

/** Days from `today` to `date` (both YYYY-MM-DD). */
const daysUntil = (date: string, today: string) => Math.round((Date.parse(`${date}T00:00:00Z`) - Date.parse(`${today}T00:00:00Z`)) / 86400000);

function greeting(hour: number) {
  return hour < 5 ? "Good night" : hour < 12 ? "Good morning" : hour < 18 ? "Good afternoon" : "Good evening";
}

export function HomeView() {
  const { openNote, openProject, setMainView, flash } = useApp();
  const [data, setData] = useState<HomeData | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const now = localNow();

  const load = useCallback(() => {
    commands
      .homeOverview(localNow().date)
      .then((d) => (setData(d), setError(null)))
      .catch((e) => setError(asApiError(e).message));
  }, []);
  useEffect(() => {
    load();
    let t: ReturnType<typeof setTimeout> | undefined;
    const un = events.vaultChanged.listen(() => {
      clearTimeout(t);
      t = setTimeout(load, 250); // coalesce bursts of file events
    });
    return () => {
      clearTimeout(t);
      void un.then((f) => f());
    };
  }, [load]);

  async function toggle(t: TaskItem) {
    const key = `${t.path}:${t.line}`;
    setBusy(key);
    try {
      await commands.setTaskDone(t.path, t.line, t.text, t.status !== "done", now.date);
      if (t.recurrence) flash(`Done. Next “${t.text}” scheduled (🔁 ${t.recurrence})`);
    } catch (e) {
      flash(asApiError(e).message);
    } finally {
      setBusy(null);
      load();
    }
  }

  const taskGroup = (title: string, items: TaskItem[], total: number, cls = "") =>
    items.length > 0 && (
      <section>
        <h3 className={`group-title ${cls}`}>
          {title} <span className="count">{total}</span>
        </h3>
        <ul className="rows tasks">
          {items.map((t) => (
            <TaskRow key={`${t.path}:${t.line}`} t={t} busy={busy === `${t.path}:${t.line}`} onToggle={toggle} onOpen={openNote} />
          ))}
        </ul>
      </section>
    );

  const date = new Date().toLocaleDateString(undefined, { weekday: "long", day: "numeric", month: "long", year: "numeric" });
  if (error) return <div className="page"><p className="error">{error}</p></div>;
  if (!data) return <div className="page" aria-busy="true" />;

  const nothingDue = data.overdue_total + data.due_today_total + data.upcoming_total === 0;
  const moreTasks = data.overdue_total + data.due_today_total + data.upcoming_total > data.overdue.length + data.due_today.length + data.upcoming.length;

  return (
    <div className="page home">
      <header className="home-head">
        <h1>{greeting(new Date().getHours())}</h1>
        <p className="muted">{date}</p>
      </header>

      <div className="home-today">
        <button className="home-tile" onClick={() => void openToday()}>
          <CalendarDays size={18} aria-hidden />
          <span>
            <strong>{data.daily_exists ? "Today's note" : "Start today's note"}</strong>
            <span className="muted">{data.daily_exists ? "Continue where you left off" : "Creates it from your daily template"}</span>
          </span>
        </button>
        {data.inbox_count > 0 ? (
          <button className="home-tile attention" onClick={() => setMainView("inbox")}>
            <InboxIcon size={18} aria-hidden />
            <span>
              <strong>
                {data.inbox_count} in the inbox
              </strong>
              <span className="muted">Process captures into notes and tasks</span>
            </span>
          </button>
        ) : (
          <div className="home-tile calm">
            <InboxIcon size={18} aria-hidden />
            <span>
              <strong>Inbox zero</strong>
              <span className="muted">Capture anything with {CAPTURE_KEY}</span>
            </span>
          </div>
        )}
      </div>

      <div className="home-grid">
        <section className="home-card home-tasks" aria-labelledby="home-tasks">
          <h2 id="home-tasks">
            <ListChecks size={16} aria-hidden /> Tasks
          </h2>
          {nothingDue ? (
            <p className="muted">Nothing due in the next 7 days.</p>
          ) : (
            <>
              {taskGroup("Overdue", data.overdue, data.overdue_total, "overdue")}
              {taskGroup("Today", data.due_today, data.due_today_total)}
              {taskGroup("Next 7 days", data.upcoming, data.upcoming_total)}
            </>
          )}
          {moreTasks && (
            <button className="link" onClick={() => setMainView("tasks")}>
              All tasks →
            </button>
          )}
        </section>

        {data.decisions.length > 0 && (
          <section className="home-card" aria-labelledby="home-decisions">
            <h2 id="home-decisions">
              <Scale size={16} aria-hidden /> Decisions to review
            </h2>
            <ul className="rows">
              {data.decisions.map((d) => {
                const days = d.review_on ? daysUntil(d.review_on, data.today) : 0;
                return (
                  <li key={d.path}>
                    <button className="row-button" onClick={() => openNote(d.path)}>
                      <span>
                        {days <= 0 && <AlertTriangle size={13} className="warn-icon" aria-label="Due" />} {d.title}
                      </span>
                      <span className={days <= 0 ? "warn" : "muted"}>{days < 0 ? `${-days} d overdue` : days === 0 ? "due today" : `in ${days} d`}</span>
                    </button>
                  </li>
                );
              })}
            </ul>
          </section>
        )}

        <section className="home-card" aria-labelledby="home-projects">
          <h2 id="home-projects">
            <FolderKanban size={16} aria-hidden /> Active projects
          </h2>
          {data.active_projects.length === 0 ? (
            <p className="muted">No active projects. Set a project's status to “active” to see it here.</p>
          ) : (
            <ul className="rows">
              {data.active_projects.map((p) => (
                <li key={p.path}>
                  <button className="row-button" onClick={() => openProject(p.path)}>
                    <span>{p.title}</span>
                    <span className="muted">
                      {p.open_tasks > 0 ? `${p.open_tasks} open · ` : ""}
                      {p.last_activity ? relativeTime(p.last_activity) : "no activity"}
                    </span>
                  </button>
                </li>
              ))}
            </ul>
          )}
          {data.active_projects_total > data.active_projects.length && (
            <button className="link" onClick={() => openProject(null)}>
              All {data.active_projects_total} active projects →
            </button>
          )}
        </section>

        <section className="home-card" aria-labelledby="home-recent">
          <h2 id="home-recent">
            <History size={16} aria-hidden /> Recently edited
          </h2>
          {data.recent.length === 0 ? (
            <p className="muted">Nothing yet. Create a note with “+ New note” in the file panel.</p>
          ) : (
            <ul className="rows">
              {data.recent.map((r) => (
                <li key={r.path}>
                  <button className="row-button" onClick={() => openNote(r.path)} title={r.path}>
                    <span>{r.title}</span>
                    <span className="muted">{r.mtime ? relativeTime(r.mtime) : ""}</span>
                  </button>
                </li>
              ))}
            </ul>
          )}
        </section>
      </div>
      <p className="muted home-keys">{keys("Ctrl+T")} today's note · {keys("Ctrl+I")} inbox · {keys("Ctrl+O")} go to note · {keys("Ctrl+P")} all commands · {CAPTURE_KEY} capture from anywhere</p>
    </div>
  );
}
