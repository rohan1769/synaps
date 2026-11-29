import { useEffect, useMemo, useState } from "react";
import { asApiError, commands, events, stem, type BacklinkItem } from "../api";
import type { GraphData, GraphNodeInfo } from "../bindings";
import { GraphCanvas } from "../graph/GraphCanvas";
import { loadForces } from "../graph/display";
import { useApp } from "../store";
import { colorOf, webglAvailable } from "./GraphView";

const TAB_KEY = "synapse.rightPanelTab";
const noop = () => {};

/** Live one-hop graph around the open note (WebGL only). */
function MiniGraph({ path }: { path: string }) {
  const [data, setData] = useState<GraphData | null>(null);
  const openNote = useApp((s) => s.openNote);
  const forces = useMemo(loadForces, []);
  const matches = useMemo(() => new Set([path]), [path]);
  const colorFor = useMemo(() => (n: GraphNodeInfo) => colorOf(n.note_type), []);
  useEffect(() => {
    let alive = true;
    const load = () =>
      commands
        .graphLocal(path, 1)
        .then((g) => alive && setData(g))
        .catch(() => alive && setData(null));
    void load();
    const un = events.vaultChanged.listen(() => void load());
    return () => {
      alive = false;
      void un.then((f) => f());
    };
  }, [path]);
  if (!data) return null;
  if (data.nodes.length <= 1) return <p className="empty">“{stem(path)}” has no connections yet.</p>;
  return (
    <div className="mini-graph">
      <GraphCanvas
        data={data}
        colorFor={colorFor}
        forces={forces}
        resetToken={0}
        matches={matches}
        scale={1}
        cacheKey={`mini:${path}`}
        onOpen={(id) => id !== path && openNote(id)}
        onHover={noop}
      />
      <p className="muted mini-graph-hint">{data.nodes.length - 1} connected · click a note to open it</p>
    </div>
  );
}

export function RightPanel({ path }: { path: string }) {
  const hasWebgl = useMemo(webglAvailable, []);
  const [tab, setTab] = useState<"backlinks" | "graph">(() => {
    try {
      return localStorage.getItem(TAB_KEY) === "graph" ? "graph" : "backlinks";
    } catch {
      return "backlinks";
    }
  });
  const choose = (t: "backlinks" | "graph") => {
    setTab(t);
    try {
      localStorage.setItem(TAB_KEY, t);
    } catch {
      /* per-device convenience only */
    }
  };
  if (!hasWebgl) return <Backlinks path={path} />;
  return (
    <aside className="right-panel" aria-label={tab === "graph" ? "Local graph" : "Backlinks"}>
      <div className="panel-tabs" role="tablist">
        <button role="tab" aria-selected={tab === "backlinks"} aria-current={tab === "backlinks" ? "true" : undefined} className={tab === "backlinks" ? "on" : ""} onClick={() => choose("backlinks")}>
          Backlinks
        </button>
        <button role="tab" aria-selected={tab === "graph"} aria-current={tab === "graph" ? "true" : undefined} className={tab === "graph" ? "on" : ""} onClick={() => choose("graph")}>
          Graph
        </button>
      </div>
      {tab === "graph" ? <MiniGraph path={path} /> : <Backlinks path={path} embedded />}
    </aside>
  );
}

export function Backlinks({ path, embedded = false }: { path: string; embedded?: boolean }) {
  const [links, setLinks] = useState<BacklinkItem[]>([]);
  const [error, setError] = useState<string | null>(null);
  const openNote = useApp((s) => s.openNote);

  useEffect(() => {
    let alive = true;
    const load = () =>
      commands
        .backlinks(path)
        .then((l) => alive && (setLinks(l), setError(null)))
        .catch((e) => alive && setError(asApiError(e).message));
    void load();
    const un = events.vaultChanged.listen(() => void load());
    return () => {
      alive = false;
      void un.then((f) => f());
    };
  }, [path]);

  const body = (
    <>
      <div className="panel-head">
        <span>Backlinks</span>
        <span className="count">{links.length}</span>
      </div>
      {error && <p className="empty">{error}</p>}
      {!error && links.length === 0 && <p className="empty">No other notes link to “{stem(path)}” yet.</p>}
      <ul className="results">
        {links.map((l, i) => (
          <li key={`${l.from}:${l.line}:${i}`}>
            <button className="result" onClick={() => openNote(l.from)}>
              <span className="result-title">{stem(l.from)}</span>
              <span className="result-path">
                {l.from}:{l.line}
                {l.property ? ` · via “${l.property}”` : l.kind.includes("embed") ? " · embed" : ""}
              </span>
            </button>
          </li>
        ))}
      </ul>
    </>
  );
  return embedded ? body : (
    <aside className="right-panel" aria-label="Backlinks">
      {body}
    </aside>
  );
}
