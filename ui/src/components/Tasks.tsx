// Tasks across the vault: Overdue / Today / Upcoming (7 days) / Later / No date.
// Ticking a task edits that exact line in its note (guarded + compare-and-swap in Rust).

import { useCallback, useEffect, useMemo, useState } from "react";
import { asApiError, commands, events, stem } from "../api";
import type { TaskItem } from "../bindings";
import { useApp } from "../store";
import { localNow } from "../time";
import { CAPTURE_KEY } from "../platform";

export const addDays = (date: string, n: number) => {
  const [y, m, d] = date.split("-").map(Number);
  const t = new Date(y, m - 1, d + n);
  return `${t.getFullYear()}-${String(t.getMonth() + 1).padStart(2, "0")}-${String(t.getDate()).padStart(2, "0")}`;
};

const PRIORITY: Record<string, string> = { highest: "🔺", high: "⏫", medium: "🔼", low: "🔽", lowest: "⏬" };

type Bucket = { key: string; title: string; items: TaskItem[] };

function bucketize(tasks: TaskItem[], today: string): Bucket[] {
  const week = addDays(today, 7);
  const when = (t: TaskItem) => t.due ?? t.scheduled;
  const open = tasks.filter((t) => t.status !== "done" && t.status !== "cancelled");
  const done = tasks.filter((t) => t.status === "done" || t.status === "cancelled");
  const buckets: Bucket[] = [
    { key: "overdue", title: "Overdue", items: open.filter((t) => when(t) && when(t)! < today) },
    { key: "today", title: "Today", items: open.filter((t) => when(t) === today) },
    { key: "upcoming", title: "Next 7 days", items: open.filter((t) => when(t) && when(t)! > today && when(t)! <= week) },
    { key: "later", title: "Later", items: open.filter((t) => when(t) && when(t)! > week) },
    { key: "nodate", title: "No date", items: open.filter((t) => !when(t)) },
    { key: "done", title: "Completed", items: done },
  ];
  for (const b of buckets) b.items.sort((a, c) => (when(a) ?? "9999").localeCompare(when(c) ?? "9999") || a.path.localeCompare(c.path));
  return buckets.filter((b) => b.items.length);
}

export function TasksView() {
  const { openNote, flash } = useApp();
  const [tasks, setTasks] = useState<TaskItem[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [showDone, setShowDone] = useState(false);
  const [project, setProject] = useState("");
  const [busy, setBusy] = useState<string | null>(null);
  const today = localNow().date;

  const load = useCallback(() => {
    commands
      .listTasks(showDone)
      .then((t) => {
        setTasks(t);
        setError(null);
      })
      .catch((e) => setError(asApiError(e).message));
  }, [showDone]);

  useEffect(() => {
    load();
    const un = events.vaultChanged.listen(() => load());
    return () => void un.then((f) => f());
  }, [load]);

  // a task belongs to every project its note is in, so it shows under each of them
  const projects = useMemo(() => [...new Set((tasks ?? []).flatMap((t) => t.projects.map((p) => p.title)))].sort(), [tasks]);
  const filtered = (tasks ?? []).filter((t) => !project || (project === "(none)" ? t.projects.length === 0 : t.projects.some((p) => p.title === project)));
  const buckets = bucketize(filtered, today);

  async function toggle(t: TaskItem) {
    const key = `${t.path}:${t.line}`;
    setBusy(key);
    try {
      await commands.setTaskDone(t.path, t.line, t.text, t.status !== "done", today);
      if (t.recurrence && t.status !== "done") flash(`Done. Next “${t.text}” scheduled (🔁 ${t.recurrence})`);
      load();
    } catch (e) {
      flash(asApiError(e).message);
      load();
    } finally {
      setBusy(null);
    }
  }

  return (
    <div className="page">
      <div className="page-head">
        <h1>Tasks</h1>
        <label className="inline-field">
          <span className="muted">Project</span>
          <select aria-label="Filter by project" value={project} onChange={(e) => setProject(e.target.value)}>
            <option value="">All</option>
            {projects.map((p) => (
              <option key={p}>{p}</option>
            ))}
            <option value="(none)">No project</option>
          </select>
        </label>
        <label className="inline-field">
          <input type="checkbox" checked={showDone} onChange={(e) => setShowDone(e.target.checked)} /> <span>Show completed</span>
        </label>
      </div>
      {error && <p className="error">{error}</p>}
      {tasks && buckets.length === 0 && (
        <div className="empty-state">
          <p>
            No open tasks. Write <code>- [ ] something 📅 {addDays(today, 1)}</code> in any note, or capture <code>t something</code> with {CAPTURE_KEY}.
          </p>
        </div>
      )}
      {buckets.map((b) => (
        <section key={b.key}>
          <h2 className={`group-title${b.key === "overdue" ? " overdue" : ""}`}>
            {b.title} <span className="count">{b.items.length}</span>
          </h2>
          <ul className="rows tasks">
            {b.items.map((t) => (
              <TaskRow key={`${t.path}:${t.line}`} t={t} busy={busy === `${t.path}:${t.line}`} onToggle={toggle} onOpen={openNote} />
            ))}
          </ul>
        </section>
      ))}
    </div>
  );
}

/** One task: checkbox (completes/reopens the exact source line) + text that opens the note there. */
export function TaskRow({ t, busy, onToggle, onOpen }: { t: TaskItem; busy: boolean; onToggle: (t: TaskItem) => void; onOpen: (path: string, line: number) => void }) {
  const done = t.status === "done" || t.status === "cancelled";
  return (
    <li className={done ? "task done" : "task"}>
      <input
        type="checkbox"
        aria-label={`${done ? "Reopen" : "Complete"}: ${t.text}`}
        checked={done}
        disabled={busy || t.status === "cancelled"}
        onChange={() => void onToggle(t)}
      />
      <button className="row-button" onClick={() => onOpen(t.path, t.line)} title={`${t.path}:${t.line}`}>
        <span>
          {t.status === "in_progress" && "◐ "}
          {t.priority && PRIORITY[t.priority] ? `${PRIORITY[t.priority]} ` : ""}
          {t.text}
          {t.recurrence && <span className="muted"> 🔁 {t.recurrence}</span>}
        </span>
        <span className="muted">
          {t.due && `📅 ${t.due} · `}
          {!t.due && t.scheduled && `⏳ ${t.scheduled} · `}
          {t.projects.length ? t.projects.map((p) => p.title).join(", ") : stem(t.path)}
        </span>
      </button>
    </li>
  );
}
