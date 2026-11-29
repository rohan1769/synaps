// Knowledge graph: global (filterable) or local (N hops around a note).
// Rendering: sigma.js (WebGL) + graphology + ForceAtlas2 layout. Where WebGL is unavailable
// (some WebKitGTK setups, tests) the view falls back to a searchable list; the Connections panel
// is always shown, as the accessible text alternative to the canvas.

import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import Graph from "graphology";
import forceAtlas2 from "graphology-layout-forceatlas2";
import { asApiError, commands, events, stem } from "../api";
import type { GraphData } from "../bindings";
import { useApp } from "../store";
import { fuzzyScore } from "./Modal";

const TYPE_COLORS: Record<string, string> = {
  project: "#4c6ef5",
  area: "#12b886",
  decision: "#f59f00",
  daily: "#868e96",
  resource: "#ae3ec9",
  concept: "#e64980",
  inbox: "#fa5252",
  review: "#15aabf",
  person: "#fd7e14",
  note: "#74a7d9",
};
const colorOf = (t: string) => TYPE_COLORS[t] ?? TYPE_COLORS.note;
/** Node radius in screen pixels: ~3 px for an isolated note, gently growing, capped for hubs. */
const nodeSize = (degree: number) => Math.min(12, 2.5 + Math.sqrt(degree) * 1.5);

function webglAvailable(): boolean {
  try {
    const c = document.createElement("canvas");
    return !!(c.getContext("webgl2") || c.getContext("webgl"));
  } catch {
    return false;
  }
}

/** Deterministic pseudo-random positions so layouts are stable between renders. */
function seeded(id: string): [number, number] {
  let h = 2166136261;
  for (let i = 0; i < id.length; i++) h = Math.imul(h ^ id.charCodeAt(i), 16777619);
  return [((h >>> 0) % 1000) / 10, (((h >>> 0) / 1000) % 1000) / 10];
}

type Neighbor = { id: string; title: string; kind: string; direction: "out" | "in"; origin: string };

function neighborsOf(data: GraphData, id: string): Neighbor[] {
  const title = new Map(data.nodes.map((n) => [n.id, n.title]));
  const out: Neighbor[] = [];
  for (const e of data.edges) {
    if (e.source === id) out.push({ id: e.target, title: title.get(e.target) ?? stem(e.target), kind: e.kind, direction: "out", origin: e.origin });
    else if (e.target === id) out.push({ id: e.source, title: title.get(e.source) ?? stem(e.source), kind: e.kind, direction: "in", origin: e.origin });
  }
  return out.sort((a, b) => a.title.localeCompare(b.title));
}

const kindLabel = (k: string, dir: "in" | "out") =>
  k === "folder" ? (dir === "out" ? "in project folder" : "contains") : k.startsWith("property:") ? k.slice(9) : k === "embed" ? (dir === "out" ? "embeds" : "embedded by") : dir === "out" ? "links to" : "linked from";

export function GraphView() {
  const { openNote, openPath, graphCenter, setGraphCenter, flash } = useApp();
  const [mode, setMode] = useState<"global" | "local">(graphCenter ? "local" : "global");
  const [depth, setDepth] = useState(1);
  const [types, setTypes] = useState<string[]>([]);
  const [hideOrphans, setHideOrphans] = useState(true);
  const [hideArchived, setHideArchived] = useState(true);
  const [query, setQuery] = useState("");
  const [data, setData] = useState<GraphData | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [selected, setSelected] = useState<string | null>(null);
  const [allTypes, setAllTypes] = useState<string[]>([]);
  const container = useRef<HTMLDivElement>(null);
  const hasWebgl = useMemo(webglAvailable, []);
  const center = graphCenter ?? openPath;

  const load = useCallback(() => {
    const req =
      mode === "local" && center ? commands.graphLocal(center, depth) : commands.graphGlobal(types, hideOrphans, hideArchived);
    req
      .then((d) => {
        setData(d);
        setError(null);
        if (mode === "global" && types.length === 0) setAllTypes([...new Set(d.nodes.map((n) => n.note_type))].sort());
      })
      .catch((e) => setError(asApiError(e).message));
  }, [mode, center, depth, types, hideOrphans, hideArchived]);

  useEffect(() => {
    load();
    const un = events.vaultChanged.listen(() => load());
    return () => void un.then((f) => f());
  }, [load]);

  useEffect(() => {
    if (mode === "local" && center) setSelected(center);
  }, [mode, center]);

  const matches = useMemo(() => {
    if (!query.trim() || !data) return new Set<string>();
    return new Set(data.nodes.filter((n) => fuzzyScore(query, n.title) > 0).map((n) => n.id));
  }, [query, data]);

  // ---- sigma rendering ----
  const hovered = useRef<string | null>(null);
  const [scale, setScale] = useState(() => {
    const v = Number(localStorage.getItem("synapse.graphNodeScale"));
    return v >= 0.5 && v <= 2 ? v : 1;
  });
  const sizeScale = useRef(scale);
  sizeScale.current = scale;
  useEffect(() => {
    localStorage.setItem("synapse.graphNodeScale", String(scale));
    sigmaRef.current?.refresh();
  }, [scale]);
  const sigmaRef = useRef<{ refresh: () => void; kill: () => void } | null>(null);
  const stateRef = useRef({ matches, selected });
  stateRef.current = { matches, selected };

  useEffect(() => {
    if (!hasWebgl || !data || !container.current) return;
    let killed = false;
    const graph = new Graph({ multi: false, type: "directed" });
    for (const n of data.nodes) {
      const [x, y] = seeded(n.id);
      graph.addNode(n.id, { x, y, label: n.title, size: nodeSize(n.degree), color: colorOf(n.note_type), noteType: n.note_type });
    }
    for (const e of data.edges) {
      if (e.source !== e.target && graph.hasNode(e.source) && graph.hasNode(e.target) && !graph.hasEdge(e.source, e.target)) {
        graph.addEdge(e.source, e.target, { size: e.origin === "derived" ? 0.6 : 1, color: e.origin === "derived" ? "#c9cdd4" : "#9aa3b2", origin: e.origin });
      }
    }
    if (graph.order > 1) {
      forceAtlas2.assign(graph, {
        iterations: graph.order > 1500 ? 120 : 300,
        settings: { ...forceAtlas2.inferSettings(graph), barnesHutOptimize: graph.order > 400, gravity: 1, scalingRatio: 8 },
      });
    }

    void import("sigma").then(({ default: Sigma }) => {
      if (killed || !container.current) return;
      const dim = "rgba(150,150,150,0.18)";
      const sigma = new Sigma(graph, container.current, {
        // sizes are screen pixels (sigma 4 defaults to graph-position units, which made nodes huge)
        settings: { renderEdgeLabels: false, itemSizesReference: "screen", labelRenderedSizeThreshold: 6, labelDensity: 0.7 },
        nodeReducer: (key, d) => {
          const { matches: m, selected: sel } = stateRef.current;
          const focus = hovered.current ?? sel;
          const res: Record<string, unknown> = { size: d.size * sizeScale.current };
          if (m.size && !m.has(key)) Object.assign(res, { color: dim, label: null });
          if (m.has(key)) Object.assign(res, { highlighted: true, labelVisibility: "visible", zIndex: 2 });
          if (focus && graph.hasNode(focus)) {
            const near = key === focus || graph.areNeighbors(key, focus);
            if (!near) Object.assign(res, { color: dim, label: null, zIndex: 0 });
            else Object.assign(res, { labelVisibility: "visible", zIndex: key === focus ? 3 : 1, highlighted: key === focus });
          }
          return { ...d, ...res };
        },
        edgeReducer: (key, d) => {
          const focus = hovered.current ?? stateRef.current.selected;
          if (focus && graph.hasNode(focus) && !graph.hasExtremity(key, focus)) return { ...d, visibility: "hidden" };
          return d;
        },
      });
      sigma.on("enterNode", ({ node }) => {
        hovered.current = node;
        setSelected(node); // the Connections panel follows the pointer
        container.current?.style.setProperty("cursor", "pointer");
        sigma.refresh();
      });
      sigma.on("leaveNode", () => {
        hovered.current = null;
        container.current?.style.removeProperty("cursor");
        sigma.refresh();
      });
      // Obsidian-style: a single click opens the note (double-click stays camera zoom)
      sigma.on("clickNode", ({ node }) => openNote(node));
      sigma.on("clickStage", () => setSelected(null));
      sigmaRef.current = sigma;
    });
    return () => {
      killed = true;
      sigmaRef.current?.kill();
      sigmaRef.current = null;
    };
  }, [data, hasWebgl, openNote]);

  useEffect(() => sigmaRef.current?.refresh(), [matches, selected]);

  const neighbors = useMemo(() => (data && selected ? neighborsOf(data, selected) : []), [data, selected]);
  const selNode = data?.nodes.find((n) => n.id === selected) ?? null;
  const listNodes = useMemo(
    () =>
      (data?.nodes ?? [])
        .filter((n) => !query.trim() || matches.has(n.id))
        .sort((a, b) => b.degree - a.degree || a.title.localeCompare(b.title))
        .slice(0, 200),
    [data, query, matches],
  );

  return (
    <div className="graph-page">
      <div className="graph-toolbar">
        <span className="mode-switch" role="group" aria-label="Graph scope">
          <button className={mode === "global" ? "on" : ""} aria-pressed={mode === "global"} onClick={() => setMode("global")}>
            Whole vault
          </button>
          <button
            className={mode === "local" ? "on" : ""}
            aria-pressed={mode === "local"}
            disabled={!center}
            title={center ? `Around ${stem(center)}` : "Open a note first"}
            onClick={() => setMode("local")}
          >
            Around note
          </button>
        </span>
        {mode === "local" ? (
          <>
            <span className="muted">{center ? stem(center) : ""}</span>
            <label className="inline-field">
              <span className="muted">Depth</span>
              <select aria-label="Depth" value={depth} onChange={(e) => setDepth(Number(e.target.value))}>
                <option value={1}>1</option>
                <option value={2}>2</option>
                <option value={3}>3</option>
              </select>
            </label>
          </>
        ) : (
          <>
            <span className="type-chips" role="group" aria-label="Note types">
              {allTypes.map((t) => {
                const on = types.length === 0 || types.includes(t);
                return (
                  <button
                    key={t}
                    className={`chip${on ? " on" : ""}`}
                    style={{ "--chip": colorOf(t) } as React.CSSProperties}
                    aria-pressed={on}
                    onClick={() => {
                      const current = types.length === 0 ? allTypes : types;
                      const next = on ? current.filter((x) => x !== t) : [...current, t];
                      setTypes(next.length === allTypes.length || next.length === 0 ? [] : next);
                    }}
                  >
                    {t}
                  </button>
                );
              })}
            </span>
            <label className="inline-field">
              <input type="checkbox" checked={hideOrphans} onChange={(e) => setHideOrphans(e.target.checked)} /> <span>Hide unlinked</span>
            </label>
            <label className="inline-field">
              <input type="checkbox" checked={hideArchived} onChange={(e) => setHideArchived(e.target.checked)} /> <span>Hide archive</span>
            </label>
          </>
        )}
        {hasWebgl && (
        <label className="inline-field" title="Node size">
          <span className="muted">Size</span>
          <input
            type="range"
            aria-label="Node size"
            min={0.5}
            max={2}
            step={0.1}
            value={scale}
            onChange={(e) => setScale(Number(e.target.value))}
          />
        </label>
        )}
        <input className="graph-search" aria-label="Highlight notes" placeholder="Highlight…" value={query} onChange={(e) => setQuery(e.target.value)} />
        <span className="muted">
          {data ? `${data.nodes.length} notes · ${data.edges.length} links` : ""}
        </span>
      </div>
      {error && <p className="error">{error}</p>}
      <div className="graph-body">
        {hasWebgl ? (
          <div className="graph-canvas" ref={container} aria-label="Graph canvas (see Connections for a text version)" />
        ) : (
          <div className="graph-fallback">
            <p className="muted">The graph canvas needs WebGL, which isn't available here. Browse connections as a list instead:</p>
            <ul className="rows">
              {listNodes.map((n) => (
                <li key={n.id}>
                  <button className="row-button" aria-current={selected === n.id ? "true" : undefined} onClick={() => setSelected(n.id)}>
                    <span>
                      <span className="dot" style={{ background: colorOf(n.note_type) }} /> {n.title}
                    </span>
                    <span className="muted">{n.degree} links</span>
                  </button>
                </li>
              ))}
            </ul>
          </div>
        )}
        <aside className="graph-side" aria-label="Connections">
          {selNode ? (
            <>
              <div className="graph-side-head">
                <span className="dot" style={{ background: colorOf(selNode.note_type) }} />
                <strong>{selNode.title}</strong>
                <span className="badge">{selNode.note_type}</span>
              </div>
              <div className="row">
                <button className="primary small" onClick={() => openNote(selNode.id)}>
                  Open note
                </button>
                <button
                  className="small"
                  aria-pressed={mode === "local" && center === selNode.id}
                  onClick={() => {
                    setGraphCenter(selNode.id);
                    setMode("local");
                    flash(`Showing the neighbourhood of ${selNode.title}`);
                  }}
                >
                  Focus here
                </button>
              </div>
              <h3 className="group-title">Connections ({neighbors.length})</h3>
              {neighbors.length === 0 && <p className="empty">No links to or from this note.</p>}
              <ul className="rows">
                {neighbors.map((n, i) => (
                  <li key={`${n.id}:${n.kind}:${n.direction}:${i}`}>
                    <button className="row-button" onClick={() => setSelected(n.id)} title={n.id}>
                      <span>{n.title}</span>
                      <span className={`muted${n.origin === "derived" ? " derived" : ""}`}>{kindLabel(n.kind, n.direction)}</span>
                    </button>
                  </li>
                ))}
              </ul>
            </>
          ) : (
            <p className="empty">
              Hover a note to see its connections; click it to open. Thin grey lines are <em>derived</em> (a note inside a project's folder);
              darker lines are links you wrote.
            </p>
          )}
        </aside>
      </div>
    </div>
  );
}
