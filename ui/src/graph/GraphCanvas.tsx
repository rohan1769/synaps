// Live graph renderer: PixiJS (WebGL) draws; a Web Worker runs the d3-force physics.
// Everything is drawn in screen space each frame (crisp lines and text at any zoom).
//
// Interaction: hover highlights a node's neighbourhood · click opens · drag pulls the node and its
// neighbours follow on springs (Shift+release pins it) · wheel zooms toward the pointer · drag the
// background to pan (with inertia). The layout is cached per device so the graph reopens settled.

import { useEffect, useRef } from "react";
import type { Application, Container, Graphics, Sprite, Text, Texture } from "pixi.js";
import type { GraphData, GraphNodeInfo } from "../bindings";
import { type Camera, ease, fitBounds, screenToWorld, worldToScreen, zoomAt } from "./camera";
import { pickNode, placeLabels, screenRadiusScale, type LabelCandidate } from "./picking";
import { type ForceParams, type FromWorker, type ToWorker } from "./simulation";
import { prepareGraph } from "./prepare";

export interface GraphCanvasProps {
  data: GraphData;
  /** Colour for a node (depends on the "colour by" setting); re-applied without rebuilding. */
  colorFor: (node: GraphNodeInfo) => string;
  /** Physics settings; changes apply live. */
  forces: ForceParams;
  /** Change this number to discard the cached layout and re-simulate from scratch. */
  resetToken: number;
  /** Node ids to emphasise (search matches). */
  matches: Set<string>;
  /** Multiplier for node size (toolbar slider). */
  scale: number;
  /** Distinguishes cached layouts (e.g. "global", "local:<path>"). */
  cacheKey: string;
  onOpen: (id: string) => void;
  onHover: (id: string | null) => void;
  onFps?: (fps: number) => void;
  /** Notes to hide (time-lapse); they fade out and can't be picked. */
  hidden?: Set<string>;
  /** Note ids along a path to highlight (in order). */
  path?: string[];
  /** Cluster names drawn at their members' centre when zoomed out. */
  clusterLabels?: { name: string; members: string[] }[];
}

const LAYOUT_PREFIX = "synapse.graph.layout.";
const reducedMotion = () => window.matchMedia?.("(prefers-reduced-motion: reduce)").matches ?? false;

function loadLayout(key: string): Record<string, [number, number]> {
  try {
    return JSON.parse(localStorage.getItem(LAYOUT_PREFIX + key) ?? "{}");
  } catch {
    return {};
  }
}

function cssVar(name: string, fallback: string): string {
  const v = getComputedStyle(document.documentElement).getPropertyValue(name).trim();
  return v || fallback;
}

/** Base node radius (world units) from degree: ~3 for isolated notes, capped for hubs. */

interface Scene {
  app: Application;
  edges: Graphics;
  nodes: Container;
  labels: Container;
  dot: Texture;
  TextCtor: typeof Text;
  SpriteCtor: typeof Sprite;
}

export function GraphCanvas(props: GraphCanvasProps) {
  const host = useRef<HTMLDivElement>(null);
  const propsRef = useRef(props);
  propsRef.current = props;

  // mutable engine state (kept out of React for 60 fps)
  const st = useRef({
    scene: null as Scene | null,
    worker: null as Worker | null,
    ids: [] as string[],
    nodeData: [] as GraphNodeInfo[],
    hiddenIdx: new Uint8Array(0),
    pathIdx: new Set<number>(),
    pathEdges: new Set<string>(),
    clusters: [] as { name: string; members: number[] }[],
    clusterTexts: new Map<string, Text>(),
    lastReset: 0,
    /** What the last drawn frame depended on; an identical frame is skipped (idle = no GPU work). */
    drawn: [] as unknown[],
    animating: true,
    forcesSent: null as ForceParams | null,
    types: [] as string[],
    titles: [] as string[],
    degree: new Uint32Array(0),
    radii: new Float32Array(0),
    colors: [] as string[],
    alpha: new Float32Array(0),
    edges: new Uint32Array(0),
    derived: new Uint8Array(0),
    neighbors: [] as number[][],
    sprites: [] as Sprite[],
    texts: new Map<number, Text>(),
    positions: new Float32Array(0) as Float32Array<ArrayBufferLike>,
    simAlpha: 1,
    cam: { x: 0, y: 0, k: 1 } as Camera,
    target: { x: 0, y: 0, k: 1 } as Camera,
    fittedOnce: false,
    interacted: false,
    hover: -1,
    drag: { index: -1, moved: false, startX: 0, startY: 0, startT: 0 },
    pan: { active: false, lastX: 0, lastY: 0, vx: 0, vy: 0 },
    theme: { fg: "#222", muted: "#888", accent: "#3b5bdb", bg: "#fff", edge: "#999" },
  });

  // ---- one-time setup: Pixi app, worker, pointer handling ----
  useEffect(() => {
    let destroyed = false;
    const s = st.current;
    const el = host.current!;
    s.worker = new Worker(new URL("./sim.worker.ts", import.meta.url), { type: "module" });
    s.worker.onmessage = (e: MessageEvent<FromWorker>) => {
      if (e.data.positions.length !== s.ids.length * 2) return; // stale message from a previous graph
      s.positions = e.data.positions;
      s.simAlpha = e.data.alpha;
      if (!s.fittedOnce || (!s.interacted && s.simAlpha < 0.12 && s.simAlpha > 0.05)) {
        const sc = s.scene;
        if (sc) {
          const fit = fitBounds(s.positions, sc.app.screen.width, sc.app.screen.height);
          s.target = fit;
          if (!s.fittedOnce) s.cam = fit;
          s.fittedOnce = true;
        }
      }
    };

    void (async () => {
      const PIXI = await import("pixi.js");
      // Synapse's CSP forbids eval; this official Pixi module swaps its eval-based code paths.
      await import("pixi.js/unsafe-eval");
      const app = new PIXI.Application();
      await app.init({ resizeTo: el, antialias: true, backgroundAlpha: 0, autoDensity: true, resolution: window.devicePixelRatio || 1, preference: "webgl" });
      if (destroyed) {
        app.destroy(true);
        return;
      }
      el.appendChild(app.canvas);
      const edges = new PIXI.Graphics();
      const nodes = new PIXI.Container();
      const labels = new PIXI.Container();
      app.stage.addChild(edges, nodes, labels);
      const dot = app.renderer.generateTexture(new PIXI.Graphics().circle(0, 0, 32).fill(0xffffff));
      s.theme = {
        fg: cssVar("--fg", "#1f1e1c"),
        muted: cssVar("--fg-muted", "#6b6760"),
        accent: cssVar("--accent", "#3b5bdb"),
        bg: cssVar("--bg", "#fbfaf7"),
        edge: cssVar("--graph-edge", cssVar("--border", "#dedad2")),
      };
      s.scene = { app, edges, nodes, labels, dot, TextCtor: PIXI.Text, SpriteCtor: PIXI.Sprite };
      buildSprites();
      app.ticker.add(frame);
      let lastFps = 0;
      app.ticker.add(() => {
        const now = performance.now();
        if (now - lastFps > 500) {
          lastFps = now;
          propsRef.current.onFps?.(Math.round(app.ticker.FPS));
        }
      });
    })();

    // ---- pointer interaction ----
    const local = (e: PointerEvent | WheelEvent) => {
      const r = el.getBoundingClientRect();
      return [e.clientX - r.left, e.clientY - r.top] as const;
    };
    const size = () => [el.clientWidth, el.clientHeight] as const;

    const onDown = (e: PointerEvent) => {
      if (e.button !== 0) return;
      const [sx, sy] = local(e);
      const [w, h] = size();
      const i = pickNode(s.positions, scaledRadii(), s.cam, w, h, sx, sy);
      el.setPointerCapture(e.pointerId);
      if (i >= 0) s.drag = { index: i, moved: false, startX: sx, startY: sy, startT: performance.now() };
      else s.pan = { active: true, lastX: sx, lastY: sy, vx: 0, vy: 0 };
    };
    const onMove = (e: PointerEvent) => {
      const [sx, sy] = local(e);
      const [w, h] = size();
      if (s.drag.index >= 0) {
        if (Math.hypot(sx - s.drag.startX, sy - s.drag.startY) > 4) s.drag.moved = true;
        if (s.drag.moved) {
          const [wx, wy] = screenToWorld(s.cam, w, h, sx, sy);
          post({ type: "drag", index: s.drag.index, x: wx, y: wy });
          s.interacted = true;
        }
        return;
      }
      if (s.pan.active) {
        const dx = (sx - s.pan.lastX) / s.cam.k;
        const dy = (sy - s.pan.lastY) / s.cam.k;
        s.cam = { ...s.cam, x: s.cam.x - dx, y: s.cam.y - dy };
        s.target = { ...s.target, x: s.target.x - dx, y: s.target.y - dy };
        s.pan = { active: true, lastX: sx, lastY: sy, vx: dx, vy: dy };
        s.interacted = true;
        return;
      }
      const i = pickNode(s.positions, scaledRadii(), s.cam, w, h, sx, sy);
      if (i !== s.hover) {
        s.hover = i;
        el.style.cursor = i >= 0 ? "pointer" : "grab";
        propsRef.current.onHover(i >= 0 ? s.ids[i] : null);
      }
    };
    const onUp = (e: PointerEvent) => {
      if (el.hasPointerCapture(e.pointerId)) el.releasePointerCapture(e.pointerId);
      if (s.drag.index >= 0) {
        const { index, moved, startT } = s.drag;
        if (!moved && performance.now() - startT < 600) propsRef.current.onOpen(s.ids[index]);
        else post({ type: "dragEnd", index, pin: e.shiftKey });
        s.drag = { index: -1, moved: false, startX: 0, startY: 0, startT: 0 };
      }
      if (s.pan.active) s.pan = { ...s.pan, active: false }; // keep velocity for inertia
    };
    const onWheel = (e: WheelEvent) => {
      e.preventDefault();
      const [sx, sy] = local(e);
      const [w, h] = size();
      s.target = zoomAt(s.target, w, h, sx, sy, Math.exp(-e.deltaY * 0.0016));
      s.interacted = true;
    };
    const onLeave = () => {
      if (s.hover !== -1) {
        s.hover = -1;
        propsRef.current.onHover(null);
      }
    };
    el.addEventListener("pointerdown", onDown);
    el.addEventListener("pointermove", onMove);
    el.addEventListener("pointerup", onUp);
    el.addEventListener("pointercancel", onUp);
    el.addEventListener("pointerleave", onLeave);
    el.addEventListener("wheel", onWheel, { passive: false });
    el.style.cursor = "grab";

    // follow system light/dark switches live: re-read tokens, recolour nodes, rebuild labels
    const media = window.matchMedia?.("(prefers-color-scheme: dark)");
    const onTheme = () => {
      s.theme = {
        fg: cssVar("--fg", s.theme.fg),
        muted: cssVar("--fg-muted", s.theme.muted),
        accent: cssVar("--accent", s.theme.accent),
        bg: cssVar("--bg", s.theme.bg),
        edge: cssVar("--graph-edge", s.theme.edge),
      };
      s.colors = s.nodeData.map((n) => propsRef.current.colorFor(n));
      for (const t of s.texts.values()) t.destroy();
      s.texts.clear();
      for (const t of s.clusterTexts.values()) t.destroy();
      s.clusterTexts.clear();
    };
    media?.addEventListener("change", onTheme);

    return () => {
      media?.removeEventListener("change", onTheme);
      destroyed = true;
      saveLayout();
      post({ type: "stop" });
      s.worker?.terminate();
      s.worker = null;
      el.removeEventListener("pointerdown", onDown);
      el.removeEventListener("pointermove", onMove);
      el.removeEventListener("pointerup", onUp);
      el.removeEventListener("pointercancel", onUp);
      el.removeEventListener("pointerleave", onLeave);
      el.removeEventListener("wheel", onWheel);
      s.scene?.app.destroy(true, { children: true, texture: true });
      s.scene = null;
      s.texts.clear();
      s.clusterTexts.clear();
      s.sprites = [];
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // ---- (re)load data into the engine ----
  useEffect(() => {
    const s = st.current;
    const resetting = props.resetToken !== s.lastReset;
    s.lastReset = props.resetToken;
    if (resetting) {
      try {
        localStorage.removeItem(LAYOUT_PREFIX + props.cacheKey);
      } catch {
        /* ignore */
      }
    } else saveLayout();
    const { data } = props;
    s.nodeData = data.nodes;
    const prep = prepareGraph(data);
    s.ids = data.nodes.map((n) => n.id);
    s.types = data.nodes.map((n) => n.note_type);
    s.titles = data.nodes.map((n) => n.title);
    s.degree = Uint32Array.from(data.nodes.map((n) => n.degree));
    s.radii = prep.radii;
    s.colors = data.nodes.map((n) => props.colorFor(n));
    s.alpha = new Float32Array(data.nodes.length).fill(0); // everything fades in
    s.neighbors = prep.neighbors;
    s.edges = prep.edges;
    s.derived = prep.derived;
    const pairs = prep.edges;
    const derived = prep.derived;
    const cached = loadLayout(props.cacheKey);
    // keep known notes where they were; place newly shown notes next to their (known) neighbours
    // so filtering never re-shuffles the graph
    const start: ({ x: number; y: number } | null)[] = data.nodes.map((n) => (cached[n.id] ? { x: cached[n.id][0], y: cached[n.id][1] } : null));
    const anyCached = start.some(Boolean);
    if (anyCached) {
      data.nodes.forEach((_, i) => {
        if (start[i]) return;
        const known = s.neighbors[i].map((j) => start[j]).filter((p): p is { x: number; y: number } => !!p);
        if (!known.length) return;
        const jitter = () => (Math.random() - 0.5) * 30;
        start[i] = { x: known.reduce((a, p) => a + p.x, 0) / known.length + jitter(), y: known.reduce((a, p) => a + p.y, 0) / known.length + jitter() };
      });
    }
    const init = {
      nodes: data.nodes.map((n, i) => ({ id: n.id, r: s.radii[i], x: start[i]?.x, y: start[i]?.y })),
      links: Array.from({ length: pairs.length / 2 }, (_, i) => ({ source: pairs[2 * i], target: pairs[2 * i + 1], strength: derived[i] ? 0.4 : 1 })),
      params: props.forces,
    };
    s.forcesSent = props.forces;
    s.positions = new Float32Array(data.nodes.length * 2);
    init.nodes.forEach((n, i) => {
      s.positions[2 * i] = n.x ?? 0;
      s.positions[2 * i + 1] = n.y ?? 0;
    });
    s.fittedOnce = false;
    s.interacted = false;
    s.hover = -1;
    buildSprites();
    post({ type: "init", init, instant: reducedMotion() });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [props.data, props.cacheKey, props.resetToken]);

  // ---- time-lapse / path / cluster props → index form ----
  useEffect(() => {
    const s = st.current;
    const index = new Map(s.ids.map((id, i) => [id, i]));
    s.hiddenIdx = new Uint8Array(s.ids.length);
    for (const id of props.hidden ?? []) {
      const i = index.get(id);
      if (i !== undefined) s.hiddenIdx[i] = 1;
    }
    const path = (props.path ?? []).map((id) => index.get(id)).filter((i): i is number => i !== undefined);
    s.pathIdx = new Set(path);
    s.pathEdges = new Set(path.slice(1).map((b, k) => (path[k] < b ? `${path[k]}-${b}` : `${b}-${path[k]}`)));
    s.clusters = (props.clusterLabels ?? []).map((c) => ({ name: c.name, members: c.members.map((id) => index.get(id)).filter((i): i is number => i !== undefined) }));
    for (const [name, t] of s.clusterTexts) {
      if (!s.clusters.some((c) => c.name === name)) {
        t.destroy();
        s.clusterTexts.delete(name);
      }
    }
  }, [props.hidden, props.path, props.clusterLabels, props.data]);

  // ---- colour-by changes: recolour in place ----
  useEffect(() => {
    const s = st.current;
    s.colors = s.nodeData.map((n) => props.colorFor(n));
  }, [props.colorFor]);

  // ---- forces changes: update the running simulation ----
  useEffect(() => {
    const s = st.current;
    if (s.forcesSent === props.forces) return;
    s.forcesSent = props.forces;
    post({ type: "params", params: props.forces });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [props.forces]);

  // ---- helpers (closures over the mutable state) ----
  function post(m: ToWorker) {
    st.current.worker?.postMessage(m);
  }

  function scaledRadii(): Float32Array {
    const s = st.current;
    const k = propsRef.current.scale;
    return s.radii.map((r, i) => (s.hiddenIdx[i] ? 0 : r * k));
  }

  function saveLayout() {
    const s = st.current;
    if (!s.ids.length || s.positions.length !== s.ids.length * 2) return;
    // merge: notes hidden by a filter keep their remembered positions
    const out: Record<string, [number, number]> = loadLayout(propsRef.current.cacheKey);
    s.ids.forEach((id, i) => (out[id] = [Math.round(s.positions[2 * i] * 10) / 10, Math.round(s.positions[2 * i + 1] * 10) / 10]));
    try {
      localStorage.setItem(LAYOUT_PREFIX + propsRef.current.cacheKey, JSON.stringify(out));
    } catch {
      /* storage full: layout cache is optional */
    }
  }

  function buildSprites() {
    const s = st.current;
    const sc = s.scene;
    if (!sc) return;
    sc.nodes.removeChildren().forEach((c) => c.destroy());
    sc.labels.removeChildren().forEach((c) => c.destroy());
    s.texts.clear();
    s.clusterTexts.clear();
    s.sprites = s.ids.map((_, i) => {
      const sp = new sc.SpriteCtor(sc.dot);
      sp.anchor.set(0.5);
      sp.tint = s.colors[i];
      sc.nodes.addChild(sp);
      return sp;
    });
  }

  function labelFor(i: number): Text {
    const s = st.current;
    let t = s.texts.get(i);
    if (!t && s.scene) {
      t = new s.scene.TextCtor({
        text: s.titles[i],
        style: {
          fontFamily: "Inter Variable, Inter, system-ui, sans-serif",
          fontSize: 12,
          fontWeight: "500",
          fill: s.theme.fg,
          stroke: { color: s.theme.bg, width: 4, join: "round" },
        },
        resolution: (window.devicePixelRatio || 1) * 1.5,
      });
      t.anchor.set(0.5, 0);
      s.scene.labels.addChild(t);
      s.texts.set(i, t);
    }
    return t!;
  }

  // ---- per-frame render ----
  function frame() {
    const s = st.current;
    const sc = s.scene;
    if (!sc) return;
    const w = sc.app.screen.width;
    const h = sc.app.screen.height;
    const { matches, scale } = propsRef.current;

    // camera: inertia after panning, then ease toward the target
    if (!s.pan.active && (Math.abs(s.pan.vx) > 0.01 || Math.abs(s.pan.vy) > 0.01)) {
      s.target = { ...s.target, x: s.target.x - s.pan.vx, y: s.target.y - s.pan.vy };
      s.pan.vx *= 0.9;
      s.pan.vy *= 0.9;
    }
    s.cam = ease(s.cam, s.target, 0.2);
    // snap when close, so a still camera has exactly stable values (lets idle frames be skipped)
    if (Math.abs(s.cam.k - s.target.k) < 1e-4 && Math.abs(s.cam.x - s.target.x) < 0.01 && Math.abs(s.cam.y - s.target.y) < 0.01) s.cam = s.target;
    const cam = s.cam;
    const rScale = screenRadiusScale(cam.k) * scale;

    // focus: hovered (or dragged) node and its neighbours
    const focus = s.drag.index >= 0 ? s.drag.index : s.hover;
    const near = focus >= 0 ? new Set([focus, ...s.neighbors[focus]]) : null;
    const searching = matches.size > 0;

    // skip the frame entirely when nothing it depends on changed (settled graph, still camera)
    const deps = [cam.x, cam.y, cam.k, w, h, focus, s.positions, s.colors, s.hiddenIdx, s.pathIdx, s.clusters, s.theme, matches, scale, s.sprites];
    if (!s.animating && deps.length === s.drawn.length && deps.every((d, i) => d === s.drawn[i])) return;
    s.drawn = deps;
    let animating = false;

    const n = s.ids.length;
    const sxs = new Float32Array(n);
    const sys = new Float32Array(n);
    for (let i = 0; i < n; i++) {
      const [x, y] = worldToScreen(cam, w, h, s.positions[2 * i], s.positions[2 * i + 1]);
      sxs[i] = x;
      sys[i] = y;
      const onPath = s.pathIdx.size > 0;
      const targetAlpha = s.hiddenIdx[i]
        ? 0
        : near
          ? near.has(i)
            ? 1
            : 0.12
          : onPath
            ? s.pathIdx.has(i)
              ? 1
              : 0.1
            : searching
              ? matches.has(s.ids[i])
                ? 1
                : 0.22
              : 1;
      const da = targetAlpha - s.alpha[i];
      if (Math.abs(da) > 0.004) animating = true;
      s.alpha[i] += da * 0.18;
      const sp = s.sprites[i];
      if (!sp) continue;
      const r = s.radii[i] * rScale * (i === focus ? 1.35 : 1);
      sp.position.set(x, y);
      sp.scale.set(r / 32);
      sp.alpha = s.alpha[i];
      sp.tint = i === focus || (s.pathIdx.has(i) && !near) ? s.theme.accent : s.colors[i];
      sp.visible = s.alpha[i] > 0.02 && x > -50 && x < w + 50 && y > -50 && y < h + 50;
    }

    // edges: base pass, derived (lighter) pass, highlighted pass
    const g = sc.edges;
    g.clear();
    const baseAlpha = near ? 0.06 : s.pathIdx.size ? 0.05 : searching ? 0.12 : 0.55;
    const lineW = Math.max(0.6, Math.min(1.6, 0.9 * Math.sqrt(cam.k)));
    for (const pass of [0, 1, 2]) {
      let any = false;
      for (let e = 0; e < s.derived.length; e++) {
        const a = s.edges[2 * e];
        const b = s.edges[2 * e + 1];
        if (s.hiddenIdx[a] || s.hiddenIdx[b]) continue;
        // off-screen: both ends beyond the same edge of the view (crossing edges still draw)
        if ((sxs[a] < 0 && sxs[b] < 0) || (sxs[a] > w && sxs[b] > w) || (sys[a] < 0 && sys[b] < 0) || (sys[a] > h && sys[b] > h)) continue;
        const onPathEdge = near === null && s.pathEdges.has(a < b ? `${a}-${b}` : `${b}-${a}`);
        const hot = (near !== null && (a === focus || b === focus)) || onPathEdge;
        if ((pass === 2) !== hot) continue;
        if (pass < 2 && (s.derived[e] === 1) !== (pass === 1)) continue;
        g.moveTo(sxs[a], sys[a]).lineTo(sxs[b], sys[b]);
        any = true;
      }
      if (!any) continue;
      if (pass === 2) g.stroke({ width: lineW * 1.6, color: s.theme.accent, alpha: 0.85 });
      else g.stroke({ width: lineW, color: s.theme.edge, alpha: pass === 1 ? baseAlpha * 0.6 : baseAlpha });
    }

    // labels: zoom-aware, collision-free, priority to focus/search/degree
    const cands: LabelCandidate[] = [];
    for (let i = 0; i < n; i++) {
      if (!s.sprites[i]?.visible) continue;
      if (s.hiddenIdx[i]) continue;
      const important = i === focus || (near?.has(i) ?? false) || s.pathIdx.has(i) || (searching && matches.has(s.ids[i]));
      const screenR = s.radii[i] * rScale;
      if (!important && (screenR < 4.5 || s.alpha[i] < 0.5)) continue;
      const t = labelFor(i);
      cands.push({
        index: i,
        sx: sxs[i],
        sy: sys[i] + screenR + 3,
        width: t.width,
        height: t.height,
        priority: (i === focus ? 1e6 : 0) + (important ? 1e4 : 0) + s.degree[i] * 10 + screenR,
      });
    }
    // cluster names: faint, large, at the members' centre; visible when zoomed out
    const clusterAlpha = Math.max(0, Math.min(0.55, (1.5 - cam.k) / 0.9));
    for (const c of s.clusters) {
      let t = s.clusterTexts.get(c.name);
      if (!t) {
        t = new sc.TextCtor({
          text: c.name,
          style: { fontFamily: "Inter Variable, Inter, system-ui, sans-serif", fontSize: 18, fontWeight: "700", fill: s.theme.muted, stroke: { color: s.theme.bg, width: 5, join: "round" } },
          resolution: (window.devicePixelRatio || 1) * 1.5,
        });
        t.anchor.set(0.5);
        sc.labels.addChild(t);
        s.clusterTexts.set(c.name, t);
      }
      let cx = 0;
      let cy = 0;
      let count = 0;
      for (const i of c.members) {
        if (s.hiddenIdx[i]) continue;
        cx += sxs[i];
        cy += sys[i];
        count++;
      }
      t.visible = count >= 3 && clusterAlpha > 0.02 && !near;
      if (t.visible) {
        t.position.set(cx / count, cy / count);
        t.alpha = clusterAlpha;
      }
    }

    s.animating = animating || Math.abs(s.cam.k - s.target.k) > 1e-4 || Math.abs(s.cam.x - s.target.x) > 0.01 || Math.abs(s.cam.y - s.target.y) > 0.01;
    const shown = new Set(placeLabels(cands));
    for (const [i, t] of s.texts) {
      const c = shown.has(i);
      t.visible = c;
      if (c) {
        t.position.set(sxs[i], sys[i] + s.radii[i] * rScale + 3);
        t.alpha = Math.min(1, s.alpha[i] * 1.1);
      }
    }
  }

  return <div className="graph-canvas" ref={host} aria-label="Graph canvas (see Connections for a text version)" />;
}
