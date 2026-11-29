// Projects (PARA): list grouped by status, project page, new-project dialog.

import { useCallback, useEffect, useState } from "react";
import { asApiError, commands, events, stem } from "../api";
import type { AreaInfo, ProjectInfo, ProjectPage as Page } from "../bindings";
import { relativeTime, STATUSES, STATUS_ORDER } from "../format";
import { useApp } from "../store";
import { localNow } from "../time";
import { Modal } from "./Modal";
import { NewDecisionDialog } from "./Decisions";

/** Reload `load` now and whenever files change on disk. */
export function useLive<T>(load: () => Promise<T>, deps: unknown[]): [T | null, string | null, () => void] {
  const [data, setData] = useState<T | null>(null);
  const [error, setError] = useState<string | null>(null);
  // eslint-disable-next-line react-hooks/exhaustive-deps
  const run = useCallback(() => {
    load()
      .then((d) => {
        setData(d);
        setError(null);
      })
      .catch((e) => setError(asApiError(e).message));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, deps);
  useEffect(() => {
    run();
    const un = events.vaultChanged.listen(() => run());
    return () => void un.then((f) => f());
  }, [run]);
  return [data, error, run];
}

export function NewProjectDialog({ onClose, defaultArea }: { onClose: () => void; defaultArea?: string }) {
  const { openProject, refreshFiles, flash } = useApp();
  const [name, setName] = useState("");
  const [objective, setObjective] = useState("");
  const [area, setArea] = useState(defaultArea ?? "");
  const [status, setStatus] = useState("active");
  const [areas, setAreas] = useState<AreaInfo[]>([]);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    void commands.listAreas().then(setAreas).catch(() => setAreas([]));
  }, []);

  async function create() {
    if (!name.trim()) return setError("Give the project a name");
    try {
      const path = await commands.createProject(name, objective, area || null, status, localNow());
      await refreshFiles();
      flash(`Created project ${name.trim()}`);
      openProject(path);
      onClose();
    } catch (e) {
      setError(asApiError(e).message);
    }
  }

  return (
    <Modal title="New project" onClose={onClose}>
      <h2>New project</h2>
      <form
        className="form"
        onSubmit={(e) => {
          e.preventDefault();
          void create();
        }}
      >
        <label className="field">
          <span>Name</span>
          <input value={name} onChange={(e) => setName(e.target.value)} placeholder="e.g. Synapse" />
        </label>
        <label className="field">
          <span>Objective: what does “done” look like?</span>
          <input value={objective} onChange={(e) => setObjective(e.target.value)} placeholder="e.g. Ship M2 with projects and tasks" />
        </label>
        <div className="row">
          <label className="field grow">
            <span>Area</span>
            <select value={area} onChange={(e) => setArea(e.target.value)}>
              <option value="">(none)</option>
              {areas.map((a) => (
                <option key={a.path} value={a.title}>
                  {a.title}
                </option>
              ))}
            </select>
          </label>
          <label className="field">
            <span>Status</span>
            <select value={status} onChange={(e) => setStatus(e.target.value)}>
              {STATUSES.map((s) => (
                <option key={s}>{s}</option>
              ))}
            </select>
          </label>
        </div>
        <p className="muted">Creates Projects/{name.trim() || "Name"}/{name.trim() || "Name"}.md. Notes in that folder belong to the project automatically.</p>
        {error && <p className="error" role="alert">{error}</p>}
        <div className="row">
          <button className="primary" type="submit">
            Create project
          </button>
          <button type="button" onClick={onClose}>
            Cancel
          </button>
        </div>
      </form>
    </Modal>
  );
}

function ProjectCard({ p }: { p: ProjectInfo }) {
  const openProject = useApp((s) => s.openProject);
  return (
    <li>
      <button className="card-button" onClick={() => openProject(p.path)}>
        <span className="card-title">
          {p.title} <span className={`status status-${p.status}`}>{p.status}</span>
        </span>
        {p.objective && <span className="card-sub">{p.objective}</span>}
        <span className="card-meta">
          {p.area && <span>◎ {stem(p.area)}</span>}
          <span>{p.notes} notes</span>
          <span>{p.open_tasks} open tasks</span>
          {p.target && <span>🎯 {p.target}</span>}
          <span>active {relativeTime(p.last_activity)}</span>
        </span>
      </button>
    </li>
  );
}

export function ProjectsView() {
  const projectPath = useApp((s) => s.projectPath);
  return projectPath ? <ProjectPageView path={projectPath} /> : <ProjectList />;
}

function ProjectList() {
  const [projects, error] = useLive(() => commands.listProjects(), []);
  const [showDone, setShowDone] = useState(false);
  const [creating, setCreating] = useState(false);
  const groups = STATUSES.filter((s) => showDone || (s !== "completed" && s !== "abandoned"))
    .map((s) => ({ status: s, items: (projects ?? []).filter((p) => p.status === s) }))
    .filter((g) => g.items.length);
  const unknown = (projects ?? []).filter((p) => !(p.status in STATUS_ORDER));
  const doneCount = (projects ?? []).filter((p) => p.status === "completed" || p.status === "abandoned").length;

  return (
    <div className="page">
      <div className="page-head">
        <h1>Projects</h1>
        <button className="primary" onClick={() => setCreating(true)}>
          + New project
        </button>
      </div>
      {error && <p className="error">{error}</p>}
      {projects && projects.length === 0 && (
        <div className="empty-state">
          <p>
            A <strong>project</strong> has a goal and an end. Create one, then give notes a <code>project: "[[Name]]"</code> property or put them in its
            folder.
          </p>
        </div>
      )}
      {groups.map((g) => (
        <section key={g.status}>
          <h2 className="group-title">
            {g.status} <span className="count">{g.items.length}</span>
          </h2>
          <ul className="cards">{g.items.map((p) => <ProjectCard key={p.path} p={p} />)}</ul>
        </section>
      ))}
      {unknown.length > 0 && (
        <section>
          <h2 className="group-title">other status</h2>
          <ul className="cards">{unknown.map((p) => <ProjectCard key={p.path} p={p} />)}</ul>
        </section>
      )}
      {doneCount > 0 && (
        <button className="link" onClick={() => setShowDone((v) => !v)}>
          {showDone ? "Hide" : "Show"} completed & abandoned ({doneCount})
        </button>
      )}
      {creating && <NewProjectDialog onClose={() => setCreating(false)} />}
    </div>
  );
}

function ProjectPageView({ path }: { path: string }) {
  const { openNote, openProject, setMainView, flash } = useApp();
  const [newDecision, setNewDecision] = useState(false);
  const [page, error, reload] = useLive<Page>(() => commands.projectPage(path), [path]);

  async function changeStatus(status: string) {
    try {
      await commands.setProjectStatus(path, status, localNow());
      flash(`Status → ${status} (logged in the project note)`);
      reload();
    } catch (e) {
      flash(asApiError(e).message);
    }
  }

  if (error) return <div className="page"><p className="error">{error}</p></div>;
  if (!page) return <div className="page"><p className="muted">Loading…</p></div>;
  const p = page.project;
  const notes = page.members.filter((m) => m.note_type !== "decision");

  return (
    <div className="page">
      <button className="link back" onClick={() => openProject(null)}>
        ← All projects
      </button>
      <div className="page-head">
        <h1>{p.title}</h1>
        <label className="inline-field">
          <span className="muted">Status</span>
          <select aria-label="Project status" value={p.status} onChange={(e) => void changeStatus(e.target.value)}>
            {STATUSES.map((s) => (
              <option key={s}>{s}</option>
            ))}
            {!STATUSES.includes(p.status as (typeof STATUSES)[number]) && <option>{p.status}</option>}
          </select>
        </label>
        <button onClick={() => openNote(path)}>Open project note</button>
      </div>
      <p className="lead">{p.objective ?? <span className="muted">No objective yet. Add one in the project note's properties.</span>}</p>
      <div className="facts">
        {p.area && (
          <button className="link" onClick={() => setMainView("areas")}>
            ◎ {stem(p.area)}
          </button>
        )}
        {p.start && <span>Started {p.start}</span>}
        {p.target && <span>🎯 Target {p.target}</span>}
        <span>Last activity {relativeTime(p.last_activity)}</span>
      </div>

      <div className="columns">
        <section>
          <h2 className="group-title">
            Open tasks <span className="count">{page.tasks.length}</span>
          </h2>
          {page.tasks.length === 0 ? (
            <p className="empty">No open tasks. Add <code>- [ ] …</code> lines to the project note or its notes.</p>
          ) : (
            <ul className="rows">
              {page.tasks.map((t) => (
                <li key={`${t.path}:${t.line}`}>
                  <button className="row-button" onClick={() => openNote(t.path)} title={`${t.path}:${t.line}`}>
                    <span>{t.status === "in_progress" ? "◐" : "☐"} {t.text}</span>
                    <span className="muted">
                      {t.due && `📅 ${t.due} `}
                      {t.priority && `· ${t.priority}`}
                    </span>
                  </button>
                </li>
              ))}
            </ul>
          )}
        </section>
        <section>
          <h2 className="group-title">
            Decisions <span className="count">{page.decisions.length}</span>{" "}
            <button className="link" onClick={() => setNewDecision(true)}>
              + Decision
            </button>
          </h2>
          {page.decisions.length === 0 ? (
            <p className="empty">No decisions recorded for this project yet.</p>
          ) : (
            <ul className="rows">
              {page.decisions.map((d) => (
                <li key={d.path}>
                  <button className="row-button" onClick={() => openNote(d.path)}>
                    <span>⚖ {d.title}</span>
                    <span className="muted">{relativeTime(d.mtime)}</span>
                  </button>
                </li>
              ))}
            </ul>
          )}
        </section>
      </div>

      <section>
        <h2 className="group-title">
          Notes <span className="count">{notes.length}</span>
        </h2>
        {notes.length === 0 ? (
          <p className="empty">
            No notes yet. Notes join this project via a <code>project: "[[{p.title}]]"</code> property or by living in its folder.
          </p>
        ) : (
          <ul className="rows">
            {notes.map((m) => (
              <li key={m.path}>
                <button className="row-button" onClick={() => openNote(m.path)} title={m.path}>
                  <span>
                    {m.title} {m.note_type && m.note_type !== "note" && <span className="badge">{m.note_type}</span>}
                  </span>
                  <span className="muted">
                    {m.via === "folder" ? "in folder" : "linked"} · {relativeTime(m.mtime)}
                  </span>
                </button>
              </li>
            ))}
          </ul>
        )}
      </section>
      <ProjectTimeline path={path} />
      {newDecision && <NewDecisionDialog defaultProject={path} onClose={() => setNewDecision(false)} />}
    </div>
  );
}

const KIND_ICON: Record<string, string> = { log: "◆", decision: "⚖", created: "✚", edited: "✎", task_done: "✅" };
const KIND_LABEL: Record<string, string> = { log: "Status", decision: "Decision", created: "Created", edited: "Last edited", task_done: "Completed" };

/** Project activity, newest first, grouped by day. */
function ProjectTimeline({ path }: { path: string }) {
  const { openNote } = useApp();
  const [events, error] = useLive(() => commands.projectTimeline(path), [path]);
  const [all, setAll] = useState(false);
  if (error) return <p className="error">{error}</p>;
  if (!events || events.length === 0) return null;
  const dayOf = (e: (typeof events)[number]) => {
    if (e.date) return e.date;
    const d = new Date(e.mtime ?? 0);
    return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
  };
  const shown = all ? events : events.slice(0, 25);
  const days: [string, typeof events][] = [];
  for (const e of shown) {
    const k = dayOf(e);
    if (days.length && days[days.length - 1][0] === k) days[days.length - 1][1].push(e);
    else days.push([k, [e]]);
  }
  return (
    <section>
      <h2 className="group-title">
        Activity <span className="count">{events.length}</span>
      </h2>
      <ol className="timeline">
        {days.map(([day, items]) => (
          <li key={day}>
            <span className="timeline-day">{new Date(`${day}T12:00:00`).toLocaleDateString(undefined, { day: "numeric", month: "short", year: "numeric" })}</span>
            <ul className="rows">
              {items.map((e, i) => (
                <li key={`${e.kind}:${e.path}:${e.line ?? i}`}>
                  <button className="row-button" onClick={() => openNote(e.path, e.line ?? undefined)} title={e.path}>
                    <span>
                      <span className={`timeline-icon k-${e.kind}`} aria-hidden>
                        {KIND_ICON[e.kind] ?? "•"}
                      </span>{" "}
                      {e.text}
                    </span>
                    <span className="muted">{KIND_LABEL[e.kind] ?? e.kind}</span>
                  </button>
                </li>
              ))}
            </ul>
          </li>
        ))}
      </ol>
      {events.length > 25 && !all && (
        <button className="link" onClick={() => setAll(true)}>
          Show all {events.length}
        </button>
      )}
    </section>
  );
}

export function NewAreaDialog({ onClose }: { onClose: () => void }) {
  const { refreshFiles, flash } = useApp();
  const [name, setName] = useState("");
  const [description, setDescription] = useState("");
  const [error, setError] = useState<string | null>(null);
  async function create() {
    if (!name.trim()) return setError("Give the area a name");
    try {
      await commands.createArea(name, description);
      await refreshFiles();
      flash(`Created area ${name.trim()}`);
      onClose();
    } catch (e) {
      setError(asApiError(e).message);
    }
  }
  return (
    <Modal title="New area" onClose={onClose}>
      <h2>New area</h2>
      <form
        className="form"
        onSubmit={(e) => {
          e.preventDefault();
          void create();
        }}
      >
        <label className="field">
          <span>Name</span>
          <input value={name} onChange={(e) => setName(e.target.value)} placeholder="e.g. Health, Engineering, Finances" />
        </label>
        <label className="field">
          <span>What does this responsibility cover?</span>
          <input value={description} onChange={(e) => setDescription(e.target.value)} />
        </label>
        <p className="muted">Creates Areas/{name.trim() || "Name"}.md. Projects join it via their Area field.</p>
        {error && <p className="error" role="alert">{error}</p>}
        <div className="row">
          <button className="primary" type="submit">
            Create area
          </button>
          <button type="button" onClick={onClose}>
            Cancel
          </button>
        </div>
      </form>
    </Modal>
  );
}

export function AreasView() {
  const { openNote, openProject } = useApp();
  const [areas, error] = useLive(() => commands.listAreas(), []);
  const [creating, setCreating] = useState(false);
  const [newProjectFor, setNewProjectFor] = useState<string | null>(null);
  return (
    <div className="page">
      <div className="page-head">
        <h1>Areas</h1>
        <button className="primary" onClick={() => setCreating(true)}>
          + New area
        </button>
      </div>
      {error && <p className="error">{error}</p>}
      {areas && areas.length === 0 && (
        <div className="empty-state">
          <p>
            An <strong>area</strong> is an ongoing responsibility with no end date (health, finances, a role). Projects and notes link to it with an{" "}
            <code>area</code> property.
          </p>
        </div>
      )}
      <ul className="area-list">
        {(areas ?? []).map((a) => (
          <li key={a.path} className="area">
            <div className="area-head">
              <button className="link area-title" onClick={() => openNote(a.path)}>
                ◎ {a.title}
              </button>
              <span className="muted">active {relativeTime(a.last_activity)}</span>
              <button className="small" onClick={() => setNewProjectFor(a.title)}>
                + Project
              </button>
            </div>
            {a.projects.length === 0 && a.notes.length === 0 && <p className="empty">Nothing linked to this area yet.</p>}
            {a.projects.length > 0 && (
              <ul className="rows">
                {a.projects.map((p) => (
                  <li key={p.path}>
                    <button className="row-button" onClick={() => openProject(p.path)}>
                      <span>
                        ▣ {p.title} <span className={`status status-${p.status}`}>{p.status}</span>
                      </span>
                      <span className="muted">{p.open_tasks} open tasks</span>
                    </button>
                  </li>
                ))}
              </ul>
            )}
            {a.notes.length > 0 && (
              <ul className="rows">
                {a.notes.map((n) => (
                  <li key={n.path}>
                    <button className="row-button" onClick={() => openNote(n.path)}>
                      <span>{n.title}</span>
                      <span className="muted">{relativeTime(n.mtime)}</span>
                    </button>
                  </li>
                ))}
              </ul>
            )}
          </li>
        ))}
      </ul>
      {creating && <NewAreaDialog onClose={() => setCreating(false)} />}
      {newProjectFor && <NewProjectDialog defaultArea={newProjectFor} onClose={() => setNewProjectFor(null)} />}
    </div>
  );
}
