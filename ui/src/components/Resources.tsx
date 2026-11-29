// The rest of PARA: Resources (reference material by topic) and Archive (finished projects,
// inactive areas, everything under Archive/).

import { useMemo, useState } from "react";
import { asApiError, commands } from "../api";
import type { ResourceInfo } from "../bindings";
import { relativeTime } from "../format";
import { useApp } from "../store";
import { localNow } from "../time";
import { useLive } from "./Projects";

const host = (src: string) => {
  try {
    return new URL(src).host.replace(/^www\./, "");
  } catch {
    return src;
  }
};

export function ResourcesView() {
  const { openNote, refreshFiles, flash } = useApp();
  const [items, error] = useLive(() => commands.listResources(), []);
  const [q, setQ] = useState("");
  const [adding, setAdding] = useState(false);
  const [name, setName] = useState("");
  const [topic, setTopic] = useState("");

  const groups = useMemo(() => {
    const ql = q.trim().toLowerCase();
    const match = (r: ResourceInfo) => !ql || r.title.toLowerCase().includes(ql) || r.topic.toLowerCase().includes(ql) || r.tags.some((t) => t.includes(ql));
    const by = new Map<string, ResourceInfo[]>();
    for (const r of (items ?? []).filter(match)) (by.get(r.topic) ?? by.set(r.topic, []).get(r.topic)!).push(r);
    return [...by.entries()].sort(([a], [b]) => (a === "" ? 1 : b === "" ? -1 : a.localeCompare(b)));
  }, [items, q]);
  const topics = useMemo(() => [...new Set((items ?? []).filter((r) => r.path.startsWith("Resources/") && r.path.split("/").length > 2).map((r) => r.topic))].sort(), [items]);

  async function create() {
    const title = name.trim().replace(/[\\/:*?"<>|]/g, "-");
    if (!title) return;
    const folder = `Resources${topic.trim() ? `/${topic.trim().replace(/[\\:*?"<>|]/g, "-")}` : ""}`;
    const path = `${folder}/${title}.md`;
    try {
      await commands.createNote(path, `---\ntype: resource\ncreated: ${localNow().date}\nsource: ""\ntags: []\n---\n# ${title}\n\n## Summary\n\n## Key ideas\n- \n`);
      await refreshFiles();
      openNote(path);
    } catch (e) {
      flash(asApiError(e).message);
    }
  }

  return (
    <div className="page">
      <div className="page-head">
        <h1>Resources</h1>
        <input className="search-input" aria-label="Filter resources" placeholder="Filter by title, topic or tag" value={q} onChange={(e) => setQ(e.target.value)} />
        {!adding && (
          <button className="primary small" onClick={() => setAdding(true)}>
            + Resource
          </button>
        )}
      </div>
      {adding && (
        <form
          className="row resource-new"
          onSubmit={(e) => {
            e.preventDefault();
            void create();
          }}
        >
          <input autoFocus aria-label="Resource title" placeholder="Title, e.g. Vector databases" value={name} onChange={(e) => setName(e.target.value)} />
          <input list="resource-topics" aria-label="Topic (folder)" placeholder="Topic (optional)" value={topic} onChange={(e) => setTopic(e.target.value)} />
          <datalist id="resource-topics">
            {topics.map((t) => (
              <option key={t} value={t} />
            ))}
          </datalist>
          <button className="primary small" type="submit">
            Create
          </button>
          <button type="button" className="small" onClick={() => setAdding(false)}>
            Cancel
          </button>
        </form>
      )}
      {error && <p className="error">{error}</p>}
      {items && items.length === 0 && (
        <div className="empty-state">
          <p>
            Resources are reference material not tied to a project or area: notes with <code>type: resource</code> or <code>type: concept</code>, or anything in the{" "}
            <code>Resources/</code> folder. Subfolders become topics.
          </p>
        </div>
      )}
      {items && items.length > 0 && groups.length === 0 && <p className="muted">Nothing matches “{q}”.</p>}
      <div className="resource-groups">
        {groups.map(([t, rs]) => (
          <section key={t || "(none)"} className="home-card">
            <h2>
              {t || "Ungrouped"} <span className="count">{rs.length}</span>
            </h2>
            <ul className="rows">
              {rs.map((r) => (
                <li key={r.path}>
                  <button className="row-button" onClick={() => openNote(r.path)} title={r.path}>
                    <span>
                      {r.title}
                      {r.note_type === "concept" && <span className="type-badge">concept</span>}
                    </span>
                    <span className="muted">
                      {r.source ? `${host(r.source)} · ` : ""}
                      {relativeTime(r.mtime)}
                    </span>
                  </button>
                </li>
              ))}
            </ul>
          </section>
        ))}
      </div>
    </div>
  );
}

export function ArchiveView() {
  const { openNote, openProject, flash } = useApp();
  const [data, error, reload] = useLive(() => commands.archiveOverview(), []);

  async function reactivate(path: string) {
    try {
      await commands.setProjectStatus(path, "active", localNow());
      flash("Project is active again");
      reload();
    } catch (e) {
      flash(asApiError(e).message);
    }
  }

  const groups = useMemo(() => {
    const by = new Map<string, NonNullable<typeof data>["notes"]>();
    for (const n of data?.notes ?? []) (by.get(n.group) ?? by.set(n.group, []).get(n.group)!).push(n);
    return [...by.entries()].sort(([a], [b]) => a.localeCompare(b));
  }, [data]);

  const empty = data && data.projects.length + data.areas.length + data.notes.length === 0;
  return (
    <div className="page">
      <div className="page-head">
        <h1>Archive</h1>
      </div>
      {error && <p className="error">{error}</p>}
      {empty && (
        <div className="empty-state">
          <p>
            Nothing archived yet. Completed or abandoned projects, inactive areas and notes moved into <code>Archive/</code> show up here. They stay searchable.
          </p>
        </div>
      )}
      {data && data.projects.length > 0 && (
        <section>
          <h2 className="group-title">
            Finished projects <span className="count">{data.projects.length}</span>
          </h2>
          <ul className="rows">
            {data.projects.map((p) => (
              <li key={p.path} className="row-with-action">
                <button className="row-button" onClick={() => openProject(p.path)}>
                  <span>
                    {p.title} <span className="type-badge">{p.status}</span>
                  </span>
                  <span className="muted">{relativeTime(p.last_activity)}</span>
                </button>
                <button className="small" onClick={() => void reactivate(p.path)} title="Set status back to active">
                  Reactivate
                </button>
              </li>
            ))}
          </ul>
        </section>
      )}
      {data && data.areas.length > 0 && (
        <section>
          <h2 className="group-title">
            Inactive areas <span className="count">{data.areas.length}</span>
          </h2>
          <ul className="rows">
            {data.areas.map((a) => (
              <li key={a.path}>
                <button className="row-button" onClick={() => openNote(a.path)}>
                  <span>{a.title}</span>
                  <span className="muted">{a.status}</span>
                </button>
              </li>
            ))}
          </ul>
        </section>
      )}
      {groups.map(([g, notes]) => (
        <section key={g || "(root)"}>
          <h2 className="group-title">
            Archive/{g} <span className="count">{notes.length}</span>
          </h2>
          <ul className="rows">
            {notes.map((n) => (
              <li key={n.path}>
                <button className="row-button" onClick={() => openNote(n.path)} title={n.path}>
                  <span>
                    {n.title}
                    {n.note_type && n.note_type !== "note" && <span className="type-badge">{n.note_type}</span>}
                  </span>
                  <span className="muted">{relativeTime(n.mtime)}</span>
                </button>
              </li>
            ))}
          </ul>
        </section>
      ))}
    </div>
  );
}
