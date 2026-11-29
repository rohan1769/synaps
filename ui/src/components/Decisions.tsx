// Decision Journal: due-for-review first, then all decisions (filter by status/project);
// detail panel with the supersession chain, status changes and "supersede with a new decision".

import { useCallback, useEffect, useMemo, useState } from "react";
import { asApiError, commands, events } from "../api";
import type { DecisionInfo, ProjectInfo } from "../bindings";
import { relativeTime } from "../format";
import { useApp } from "../store";
import { localNow } from "../time";
import { Modal } from "./Modal";

const STATUSES = ["proposed", "accepted", "superseded", "reversed", "expired"] as const;

export const isDueForReview = (d: DecisionInfo, today: string) => d.status === "accepted" && !!d.review_on && d.review_on <= today;

export function NewDecisionDialog({
  onClose,
  defaultProject,
  supersedes,
}: {
  onClose: () => void;
  defaultProject?: string | null;
  /** When set, the new decision supersedes this one (same project). */
  supersedes?: DecisionInfo;
}) {
  const { openNote, refreshFiles, flash } = useApp();
  const [title, setTitle] = useState("");
  const [project, setProject] = useState(defaultProject ?? "");
  const [status, setStatus] = useState("proposed");
  const [projects, setProjects] = useState<ProjectInfo[]>([]);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    if (!supersedes) void commands.listProjects().then(setProjects).catch(() => setProjects([]));
  }, [supersedes]);

  async function create() {
    if (!title.trim()) return setError("Give the decision a title, e.g. “Use SQLite for the index”");
    try {
      const path = supersedes
        ? await commands.supersedeDecision(supersedes.path, title, localNow())
        : await commands.createDecision(title, project || null, status, localNow());
      await refreshFiles();
      flash(supersedes ? `“${supersedes.title}” is now superseded by “${title.trim()}”` : `Decision created: fill in the options and reasoning`);
      openNote(path);
      onClose();
    } catch (e) {
      setError(asApiError(e).message);
    }
  }

  return (
    <Modal title={supersedes ? "Supersede decision" : "New decision"} onClose={onClose}>
      <h2>{supersedes ? `Supersede “${supersedes.title}”` : "New decision"}</h2>
      <form
        className="form"
        onSubmit={(e) => {
          e.preventDefault();
          void create();
        }}
      >
        <label className="field">
          <span>What was (or needs to be) decided?</span>
          <input value={title} onChange={(e) => setTitle(e.target.value)} placeholder="e.g. Use Qdrant as the vector database" />
        </label>
        {!supersedes && (
          <div className="row">
            <label className="field grow">
              <span>Project</span>
              <select value={project} onChange={(e) => setProject(e.target.value)}>
                <option value="">(none)</option>
                {projects.map((p) => (
                  <option key={p.path} value={p.path}>
                    {p.title}
                  </option>
                ))}
              </select>
            </label>
            <label className="field">
              <span>Status</span>
              <select value={status} onChange={(e) => setStatus(e.target.value)}>
                <option>proposed</option>
                <option>accepted</option>
              </select>
            </label>
          </div>
        )}
        <p className="muted">
          {supersedes
            ? "The old decision is kept and marked superseded, linked both ways so the history stays navigable."
            : "Creates a note with sections for context, options, reasoning, assumptions and consequences. Review date: 90 days (editable)."}
        </p>
        {error && <p className="error" role="alert">{error}</p>}
        <div className="row">
          <button className="primary" type="submit">
            {supersedes ? "Create superseding decision" : "Create decision"}
          </button>
          <button type="button" onClick={onClose}>
            Cancel
          </button>
        </div>
      </form>
    </Modal>
  );
}

function DecisionDetail({ d, onChanged }: { d: DecisionInfo; onChanged: () => void }) {
  const { openNote, openProject, flash } = useApp();
  const [chain, setChain] = useState<DecisionInfo[]>([]);
  const [superseding, setSuperseding] = useState(false);
  const today = localNow().date;

  useEffect(() => {
    void commands.decisionChain(d.path).then(setChain).catch(() => setChain([]));
  }, [d]);

  async function setStatus(status: string) {
    try {
      await commands.setDecisionStatus(d.path, status, localNow());
      flash(`Decision ${status} (logged in the note)`);
      onChanged();
    } catch (e) {
      flash(asApiError(e).message);
    }
  }

  return (
    <div className="decision-detail">
      <div className="page-head">
        <h2 className="detail-title">⚖ {d.title}</h2>
        <button onClick={() => openNote(d.path)}>Open note</button>
      </div>
      <div className="facts">
        <label className="inline-field">
          <span className="muted">Status</span>
          <select aria-label="Decision status" value={d.status} onChange={(e) => void setStatus(e.target.value)}>
            {STATUSES.map((s) => (
              <option key={s}>{s}</option>
            ))}
            {!STATUSES.includes(d.status as (typeof STATUSES)[number]) && <option>{d.status}</option>}
          </select>
        </label>
        {d.decided && <span>Decided {d.decided}</span>}
        {d.review_on && <span className={isDueForReview(d, today) ? "warn" : ""}>Review {d.review_on}</span>}
        {d.project && d.project_path && (
          <button className="link" onClick={() => openProject(d.project_path!)}>
            ▣ {d.project}
          </button>
        )}
      </div>
      {isDueForReview(d, today) && (
        <div className="banner">
          <strong>Due for review.</strong> Open the note, fill in <em>Outcome &amp; Retrospective</em>, then keep it accepted (and push the review date),
          mark it reversed, or supersede it.
        </div>
      )}
      {chain.length > 1 && (
        <section>
          <h3 className="group-title">History</h3>
          <ol className="chain">
            {chain.map((c) => (
              <li key={c.path} className={c.path === d.path ? "current" : ""}>
                {c.path === d.path ? (
                  <span aria-current="true">
                    {c.title} <span className={`status status-${c.status}`}>{c.status}</span>
                  </span>
                ) : (
                  <button className="link" onClick={() => openNote(c.path)}>
                    {c.title} <span className={`status status-${c.status}`}>{c.status}</span>
                  </button>
                )}
                {c.decided && <span className="muted"> · {c.decided}</span>}
              </li>
            ))}
          </ol>
        </section>
      )}
      {d.status !== "superseded" && (
        <button onClick={() => setSuperseding(true)} title="Replace this decision with a new one, keeping the history">
          Supersede with a new decision…
        </button>
      )}
      {superseding && <NewDecisionDialog supersedes={d} onClose={() => setSuperseding(false)} />}
    </div>
  );
}

export function DecisionsView() {
  const [decisions, setDecisions] = useState<DecisionInfo[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [status, setStatus] = useState("open");
  const [project, setProject] = useState("");
  const [selected, setSelected] = useState<string | null>(null);
  const [creating, setCreating] = useState(false);
  const today = localNow().date;

  const load = useCallback(() => {
    commands
      .listDecisions()
      .then((d) => {
        setDecisions(d);
        setError(null);
      })
      .catch((e) => setError(asApiError(e).message));
  }, []);
  useEffect(() => {
    load();
    const un = events.vaultChanged.listen(() => load());
    return () => void un.then((f) => f());
  }, [load]);

  const projects = useMemo(() => [...new Set((decisions ?? []).map((d) => d.project).filter((p): p is string => !!p))].sort(), [decisions]);
  const all = decisions ?? [];
  const due = all.filter((d) => isDueForReview(d, today));
  const filtered = all.filter(
    (d) =>
      (status === "all" || (status === "open" ? d.status === "proposed" || d.status === "accepted" : d.status === status)) &&
      (!project || d.project === project),
  );
  const current = all.find((d) => d.path === selected) ?? filtered[0] ?? null;

  const row = (d: DecisionInfo) => (
    <li key={d.path}>
      <button
        className={`result${current?.path === d.path ? " sel" : ""}`}
        aria-current={current?.path === d.path ? "true" : undefined}
        onClick={() => setSelected(d.path)}
      >
        <span className="result-title">
          {d.title} <span className={`status status-${d.status}`}>{d.status}</span>
        </span>
        <span className="result-path">
          {d.decided ? `decided ${d.decided}` : `updated ${relativeTime(d.mtime)}`}
          {d.project && ` · ${d.project}`}
          {d.review_on && ` · review ${d.review_on}`}
        </span>
      </button>
    </li>
  );

  return (
    <div className="inbox">
      <div className="inbox-list">
        <div className="panel-head">
          <span>Decisions</span>
          <button className="primary small" onClick={() => setCreating(true)}>
            + New
          </button>
        </div>
        <div className="filters">
          <select aria-label="Filter by status" value={status} onChange={(e) => setStatus(e.target.value)}>
            <option value="open">Proposed & accepted</option>
            <option value="all">All</option>
            {STATUSES.map((s) => (
              <option key={s} value={s}>
                {s}
              </option>
            ))}
          </select>
          <select aria-label="Filter by project" value={project} onChange={(e) => setProject(e.target.value)}>
            <option value="">All projects</option>
            {projects.map((p) => (
              <option key={p}>{p}</option>
            ))}
          </select>
        </div>
        {error && <p className="error">{error}</p>}
        {due.length > 0 && (
          <>
            <h3 className="group-title overdue">Due for review ({due.length})</h3>
            <ul className="results">{due.map(row)}</ul>
            <h3 className="group-title">Decisions</h3>
          </>
        )}
        {decisions && all.length === 0 && (
          <p className="empty">
            No decisions yet. Record important choices (technical, business, personal) so you can later answer “why did I decide this?”
          </p>
        )}
        {decisions && all.length > 0 && filtered.length === 0 && <p className="empty">No decisions match these filters.</p>}
        <ul className="results">{filtered.map(row)}</ul>
      </div>
      <div className="inbox-detail">
        {current ? <DecisionDetail d={current} onChanged={load} /> : <div className="empty-main"><p>Select a decision.</p></div>}
      </div>
      {creating && <NewDecisionDialog onClose={() => setCreating(false)} />}
    </div>
  );
}
