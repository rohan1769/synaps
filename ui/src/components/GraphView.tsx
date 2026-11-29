// Knowledge graph: global (filterable) or local (N hops around a note).
// Rendering: live d3-force physics in a Web Worker + PixiJS (see src/graph). Where WebGL is unavailable
// (some WebKitGTK setups, tests) the view falls back to a searchable list; the Connections panel
// is always shown, as the accessible text alternative to the canvas.

import { useCallback, useEffect, useMemo, useState } from "react";
import { GraphCanvas } from "../graph/GraphCanvas";
import { buildLegend, COLOUR_BY, type ColourBy, FORCE_SLIDERS, loadForces, PRESETS, saveForces } from "../graph/display";
import type { ForceParams } from "../graph/simulation";
import { findClusters, pathSteps, shortestPath, timeRange } from "../graph/insight";
import { asApiError, commands, events, stem } from "../api";
import type { GraphData } from "../bindings";
import { useApp } from "../store";
import { fuzzyScore } from "./Modal";

/** Note-type colour from the theme tokens (--type-<name>), so light/dark and palette changes apply. */
export const colorOf = (t: string) => {
  const css = getComputedStyle(document.documentElement);
  return css.getPropertyValue(`--type-${t}`).trim() || css.getPropertyValue("--type-note").trim() || "#6f8fb5";
};

export function webglAvailable(): boolean {
  try {
    const c = document.createElement("canvas");
    return !!(c.getContext("webgl2") || c.getContext("webgl"));
  } catch {
    return false;
  }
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
  const [fps, setFps] = useState<number | null>(null);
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

  // node size slider (remembered)
  const [scale, setScale] = useState(() => {
    const v = Number(localStorage.getItem("synapse.graphNodeScale"));
    return v >= 0.5 && v <= 2 ? v : 1;
  });
  useEffect(() => localStorage.setItem("synapse.graphNodeScale", String(scale)), [scale]);
  const cacheKey = mode === "local" && center ? `local:${center}:${depth}` : "global";

  // display: colour by, forces, layout reset
  const [colourBy, setColourBy] = useState<ColourBy>(() => (localStorage.getItem("synapse.graph.colourBy") as ColourBy) || "type");
  useEffect(() => localStorage.setItem("synapse.graph.colourBy", colourBy), [colourBy]);
  const [forces, setForcesState] = useState<ForceParams>(loadForces);
  const setForces = (f: ForceParams) => {
    setForcesState(f);
    saveForces(f);
  };
  const [resetToken, setResetToken] = useState(0);
  const [showDisplay, setShowDisplay] = useState(false);
  const clusters = useMemo(() => (data && colourBy === "cluster" ? findClusters(data) : null), [data, colourBy]);
  const legend = useMemo(() => buildLegend(data?.nodes ?? [], colourBy, clusters?.of), [data, colourBy, clusters]);
  const clusterLabels = useMemo(() => (clusters ? [...clusters.members].map(([name, members]) => ({ name, members })) : undefined), [clusters]);

  // time-lapse: show notes created up to `cutoff`
  const range = useMemo(() => (data ? timeRange(data) : null), [data]);
  const [timelapse, setTimelapse] = useState(false);
  const [cutoff, setCutoff] = useState<number | null>(null);
  const [playing, setPlaying] = useState(false);
  useEffect(() => {
    if (!timelapse) {
      setPlaying(false);
      setCutoff(null);
    } else if (range && cutoff === null) setCutoff(range[1]);
  }, [timelapse, range, cutoff]);
  useEffect(() => {
    if (!playing || !range) return;
    const step = (range[1] - range[0]) / 200 || 1;
    const t = window.setInterval(() => {
      setCutoff((c) => {
        const next = (c ?? range[0]) + step;
        if (next >= range[1]) {
          setPlaying(false);
          return range[1];
        }
        return next;
      });
    }, 50);
    return () => window.clearInterval(t);
  }, [playing, range]);
  const hidden = useMemo(() => {
    if (!timelapse || cutoff === null || !data) return undefined;
    return new Set(data.nodes.filter((n) => n.created != null && n.created > cutoff).map((n) => n.id));
  }, [timelapse, cutoff, data]);

  // path: "how is A related to B?"
  const [pathFrom, setPathFrom] = useState<string | null>(null);
  const [pathTo, setPathTo] = useState<string | null>(null);
  const path = useMemo(() => (data && pathFrom && pathTo ? shortestPath(data, pathFrom, pathTo) : []), [data, pathFrom, pathTo]);
  const clearPath = () => {
    setPathFrom(null);
    setPathTo(null);
  };
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && clearPath();
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);
  /** Clicking a note opens it, unless we're choosing the end of a path. */
  const onNodeClick = (id: string) => {
    if (pathFrom && !pathTo && id !== pathFrom) setPathTo(id);
    else openNote(id);
  };
  const preset = PRESETS.find((p) => JSON.stringify(p.forces) === JSON.stringify(forces))?.key ?? "custom";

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
        {hasWebgl && range && (
          <button className={`small${timelapse ? " on" : ""}`} aria-pressed={timelapse} onClick={() => setTimelapse((v) => !v)} title="Watch the vault grow over time">
            Time-lapse
          </button>
        )}
        {hasWebgl && (
          <button className={`small${showDisplay ? " on" : ""}`} aria-pressed={showDisplay} onClick={() => setShowDisplay((v) => !v)} title="Colours, forces and layout">
            Display
          </button>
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
          {hasWebgl && fps !== null && ` · ${fps} fps`}
        </span>
      </div>
      {error && <p className="error">{error}</p>}
      <div className="graph-body">
        {hasWebgl && timelapse && range && cutoff !== null && (
          <div className="timelapse" role="group" aria-label="Time-lapse">
            <button
              className="small"
              onClick={() => {
                if (!playing && cutoff >= range[1]) setCutoff(range[0]);
                setPlaying((p) => !p);
              }}
            >
              {playing ? "Pause" : "Play"}
            </button>
            <input
              type="range"
              aria-label="Show notes created up to"
              min={range[0]}
              max={range[1]}
              step={(range[1] - range[0]) / 400 || 1}
              value={cutoff}
              onChange={(e) => {
                setPlaying(false);
                setCutoff(Number(e.target.value));
              }}
            />
            <span className="timelapse-date">{new Date(cutoff).toLocaleDateString(undefined, { year: "numeric", month: "short", day: "numeric" })}</span>
            <span className="muted">{data ? data.nodes.length - (hidden?.size ?? 0) : 0} notes</span>
          </div>
        )}
        {pathFrom && (
          <div className="path-banner" role="status">
            {!pathTo ? (
              <>
                Click another note to see how it connects to <strong>{data?.nodes.find((n) => n.id === pathFrom)?.title ?? stem(pathFrom)}</strong>.
              </>
            ) : path.length ? (
              <>
                Path found: <strong>{path.length - 1}</strong> link{path.length === 2 ? "" : "s"} (steps in the side panel).
              </>
            ) : (
              <>These notes aren't connected.</>
            )}
            <button className="link" onClick={clearPath}>
              {pathTo ? "Clear" : "Cancel"} (Esc)
            </button>
          </div>
        )}
        {hasWebgl && showDisplay && (
          <div className="graph-display" role="dialog" aria-label="Graph display settings">
            <label className="field">
              <span>Colour by</span>
              <select aria-label="Colour by" value={colourBy} onChange={(e) => setColourBy(e.target.value as ColourBy)}>
                {COLOUR_BY.map((c) => (
                  <option key={c.key} value={c.key}>
                    {c.label}
                  </option>
                ))}
              </select>
            </label>
            <ul className="legend" aria-label="Legend">
              {legend.entries.map((e) => (
                <li key={e.group}>
                  <span className="dot" style={{ background: e.color }} /> {e.group} <span className="muted">{e.count}</span>
                </li>
              ))}
              {legend.other > 0 && (
                <li>
                  <span className="dot other" /> {colourBy === "type" ? "other" : "other / none"} <span className="muted">{legend.other}</span>
                </li>
              )}
            </ul>
            <div className="field">
              <span>Forces</span>
              <span className="mode-switch presets" role="group" aria-label="Force presets">
                {PRESETS.map((p) => (
                  <button key={p.key} className={preset === p.key ? "on" : ""} aria-pressed={preset === p.key} onClick={() => setForces(p.forces)}>
                    {p.label}
                  </button>
                ))}
              </span>
            </div>
            {FORCE_SLIDERS.map((sl) => (
              <label key={sl.key} className="slider" title={sl.hint}>
                <span>{sl.label}</span>
                <input
                  type="range"
                  aria-label={sl.label}
                  min={sl.min}
                  max={sl.max}
                  step={sl.step}
                  value={forces[sl.key]}
                  onChange={(e) => setForces({ ...forces, [sl.key]: Number(e.target.value) })}
                />
                <span className="muted num">{forces[sl.key]}</span>
              </label>
            ))}
            <button className="small" onClick={() => setResetToken((t) => t + 1)} title="Forget the saved positions and lay the graph out again">
              Reset layout
            </button>
          </div>
        )}
        {hasWebgl ? (
          data && (
            <GraphCanvas
              data={data}
              colorFor={legend.colorFor}
              forces={forces}
              resetToken={resetToken}
              matches={matches}
              scale={scale}
              cacheKey={cacheKey}
              onOpen={onNodeClick}
              hidden={hidden}
              path={path}
              clusterLabels={clusterLabels}
              onHover={(id) => id && setSelected(id)}
              onFps={setFps}
            />
          )
        ) : (
          <div className="graph-fallback">
            <p className="muted">The graph canvas needs WebGL, which isn't available here. Browse connections as a list instead:</p>
            <ul className="rows">
              {listNodes.map((n) => (
                <li key={n.id}>
                  <button
                    className="row-button"
                    aria-current={selected === n.id ? "true" : undefined}
                    onClick={() => (pathFrom && !pathTo && n.id !== pathFrom ? setPathTo(n.id) : setSelected(n.id))}
                  >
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
                <button className="small" aria-pressed={pathFrom === selNode.id} onClick={() => { setPathFrom(selNode.id); setPathTo(null); }} title="Find how this note connects to another">
                  Path from here…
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
              {path.length > 1 && data && (
                <>
                  <h3 className="group-title">Path ({path.length - 1} links)</h3>
                  <ol className="path-steps">
                    {path.map((id, i) => {
                      const step = i > 0 ? pathSteps(data, [path[i - 1], id])[0] : null;
                      return (
                        <li key={id}>
                          {step && <span className="muted step-kind">{kindLabel(step.kind, step.reversed ? "in" : "out")}</span>}
                          <button className="link" onClick={() => openNote(id)}>
                            {data.nodes.find((n) => n.id === id)?.title ?? stem(id)}
                          </button>
                        </li>
                      );
                    })}
                  </ol>
                </>
              )}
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
