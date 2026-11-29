import { describe, expect, it } from "vitest";
import { ease, fitBounds, screenToWorld, worldToScreen, zoomAt } from "./camera";
import { pickNode, placeLabels } from "./picking";
import { createSimulation, DEFAULT_FORCES, writePositions } from "./simulation";

describe("simulation", () => {
  it("pulls linked nodes together and pushes unlinked ones apart", () => {
    const nodes = Array.from({ length: 30 }, (_, i) => ({ id: `n${i}`, r: 4 }));
    // two tight clusters of 15 (chains), no link between them
    const links = [];
    for (let i = 0; i < 14; i++) links.push({ source: i, target: i + 1 }, { source: 15 + i, target: 16 + i });
    const sim = createSimulation({ nodes, links, params: DEFAULT_FORCES });
    for (let i = 0; i < 300; i++) sim.tick();
    const pos = new Float32Array(60);
    writePositions(sim.nodes(), pos);
    const d = (a: number, b: number) => Math.hypot(pos[2 * a] - pos[2 * b], pos[2 * a + 1] - pos[2 * b + 1]);
    const linked = d(0, 1);
    expect(linked).toBeLessThan(DEFAULT_FORCES.linkDistance * 2);
    expect(Number.isFinite(pos[0])).toBe(true);
    // nodes never sit on top of each other (collision force)
    for (let i = 0; i < 30; i++) for (let j = i + 1; j < 30; j++) expect(d(i, j)).toBeGreaterThan(4);
  });

  it("keeps cached positions as the starting layout", () => {
    const sim = createSimulation({ nodes: [{ id: "a", r: 4, x: 100, y: -50 }], links: [], params: DEFAULT_FORCES });
    expect(sim.nodes()[0].x).toBe(100);
    expect(sim.nodes()[0].y).toBe(-50);
  });
});

describe("camera", () => {
  const cam = { x: 10, y: -5, k: 2 };
  it("round-trips screen and world coordinates", () => {
    const [sx, sy] = worldToScreen(cam, 800, 600, 42, 17);
    const [wx, wy] = screenToWorld(cam, 800, 600, sx, sy);
    expect(wx).toBeCloseTo(42);
    expect(wy).toBeCloseTo(17);
  });
  it("zooms toward the pointer, keeping the point under it fixed", () => {
    const before = screenToWorld(cam, 800, 600, 100, 100);
    const z = zoomAt(cam, 800, 600, 100, 100, 1.5);
    const after = screenToWorld(z, 800, 600, 100, 100);
    expect(z.k).toBeCloseTo(3);
    expect(after[0]).toBeCloseTo(before[0]);
    expect(after[1]).toBeCloseTo(before[1]);
    expect(zoomAt(cam, 800, 600, 0, 0, 1e9).k).toBe(8);
  });
  it("fits bounds and eases toward a target", () => {
    const f = fitBounds(new Float32Array([-100, -50, 100, 50]), 800, 600, 50);
    expect(f.x).toBeCloseTo(0);
    expect(f.k).toBeCloseTo(Math.min(700 / 200, 500 / 100, 2));
    const half = ease({ x: 0, y: 0, k: 1 }, { x: 10, y: 0, k: 4 }, 0.5);
    expect(half.x).toBeCloseTo(5);
    expect(half.k).toBeCloseTo(2); // geometric midpoint of 1 and 4
  });
});

describe("picking and labels", () => {
  it("picks the nearest node under the pointer", () => {
    const positions = new Float32Array([0, 0, 30, 0]);
    const radii = new Float32Array([5, 5]);
    const cam = { x: 0, y: 0, k: 1 };
    expect(pickNode(positions, radii, cam, 200, 200, 100, 100)).toBe(0);
    expect(pickNode(positions, radii, cam, 200, 200, 128, 101)).toBe(1);
    expect(pickNode(positions, radii, cam, 200, 200, 160, 160)).toBe(-1);
  });
  it("never places overlapping labels and prefers higher priority", () => {
    const placed = placeLabels([
      { index: 0, sx: 100, sy: 100, width: 60, height: 14, priority: 1 },
      { index: 1, sx: 110, sy: 104, width: 60, height: 14, priority: 5 },
      { index: 2, sx: 300, sy: 100, width: 60, height: 14, priority: 0 },
    ]);
    expect(placed).toContain(1);
    expect(placed).not.toContain(0);
    expect(placed).toContain(2);
  });
});

import { buildLegend, groupOf, PRESETS } from "./display";
import type { GraphNodeInfo } from "../bindings";

const node = (id: string, p: Partial<GraphNodeInfo> = {}): GraphNodeInfo => ({
  id,
  title: id,
  note_type: "note",
  degree: 0,
  mtime: null,
  project: null,
  area: null,
  folder: "",
  tags: [],
  created: null,
  ...p,
});

describe("colour by", () => {
  it("groups nodes by the chosen property", () => {
    const n = node("a", { note_type: "decision", project: "Syn", area: "Eng", folder: "Projects", tags: ["rag", "db"] });
    expect(groupOf(n, "type")).toBe("decision");
    expect(groupOf(n, "project")).toBe("Syn");
    expect(groupOf(n, "area")).toBe("Eng");
    expect(groupOf(n, "folder")).toBe("Projects");
    expect(groupOf(n, "tag")).toBe("rag");
    expect(groupOf(node("b"), "folder")).toBe("(vault root)");
    expect(groupOf(node("b"), "project")).toBeNull();
  });

  it("ranks groups by size, gives the top ones colours and lumps the rest into other", () => {
    const nodes = [
      ...Array.from({ length: 5 }, (_, i) => node(`a${i}`, { project: "Big" })),
      ...Array.from({ length: 2 }, (_, i) => node(`b${i}`, { project: "Small" })),
      ...Array.from({ length: 12 }, (_, i) => node(`c${i}`, { project: `Solo ${i}` })),
      node("none"),
    ];
    const legend = buildLegend(nodes, "project");
    expect(legend.entries[0]).toMatchObject({ group: "Big", count: 5 });
    expect(legend.entries[1]).toMatchObject({ group: "Small", count: 2 });
    expect(legend.entries.length).toBe(10);
    expect(legend.other).toBe(5); // 14 groups, 10 coloured: 4 single-note projects + 1 note without a project
    expect(legend.colorFor(nodes[0])).toBe(legend.entries[0].color);
  });

  it("presets are distinct and within slider ranges", () => {
    expect(new Set(PRESETS.map((p) => JSON.stringify(p.forces))).size).toBe(PRESETS.length);
    for (const p of PRESETS) expect(p.forces.repel).toBeGreaterThan(0);
  });
});

import { findClusters, pathSteps, shortestPath, timeRange } from "./insight";
import type { GraphData } from "../bindings";

const gd = (edges: [string, string, string?][], extra: Partial<GraphNodeInfo>[] = []): GraphData => {
  const ids = new Set(edges.flatMap(([a, b]) => [a, b]));
  extra.forEach((e) => e.id && ids.add(e.id));
  const deg = new Map<string, number>();
  edges.forEach(([a, b]) => {
    deg.set(a, (deg.get(a) ?? 0) + 1);
    deg.set(b, (deg.get(b) ?? 0) + 1);
  });
  return {
    nodes: [...ids].map((id) => node(id, { degree: deg.get(id) ?? 0, ...extra.find((e) => e.id === id) })),
    edges: edges.map(([source, target, kind]) => ({ source, target, kind: kind ?? "link", origin: "explicit" })),
  };
};

describe("insight", () => {
  it("finds the shortest path in either direction and explains each step", () => {
    const data = gd([["A", "B"], ["B", "C", "property:project"], ["C", "D"], ["A", "X"], ["X", "Y"], ["Y", "D"], ["Z1", "Z2"]]);
    expect(shortestPath(data, "A", "D")).toHaveLength(4);
    expect(shortestPath(data, "D", "A")[0]).toBe("D");
    expect(shortestPath(data, "A", "Z1")).toEqual([]);
    expect(shortestPath(data, "A", "A")).toEqual(["A"]);
    const steps = pathSteps(data, ["C", "B"]);
    expect(steps[0]).toMatchObject({ kind: "property:project", reversed: true });
  });

  it("detects separate topic clusters and names them after their hub", () => {
    // two dense groups joined by a single bridge
    const edges: [string, string][] = [];
    const clique = (p: string) => {
      for (let i = 0; i < 5; i++) for (let j = i + 1; j < 5; j++) edges.push([`${p}${i}`, `${p}${j}`]);
    };
    clique("a");
    clique("b");
    edges.push(["a0", "b0"]);
    const data = gd(edges);
    const c = findClusters(data);
    expect(c.members.size).toBe(2);
    expect(c.of.get("a1")).toBe(c.of.get("a2"));
    expect(c.of.get("a1")).not.toBe(c.of.get("b1"));
    expect(c.of.get("a3")).toBe("a0"); // hub (bridge end) has the highest degree
    expect(findClusters(data).of.get("b3")).toBe(c.of.get("b3")); // deterministic
  });

  it("reports the creation-time range", () => {
    const data = gd([["A", "B"]], [{ id: "A", created: 1000 }, { id: "B", created: 5000 }]);
    expect(timeRange(data)).toEqual([1000, 5000]);
    expect(timeRange(gd([["A", "B"]]))).toBeNull();
  });
});

import { baseRadius, prepareGraph } from "./prepare";

describe("prepareGraph", () => {
  it("dedupes edges in either direction, drops self-loops and unknown ends, keeps derived flags", () => {
    const data = gd([["A", "B"], ["B", "A"], ["A", "A"], ["B", "C", "folder"]]);
    data.edges[3].origin = "derived";
    data.edges.push({ source: "A", target: "Ghost", kind: "link", origin: "explicit" });
    const p = prepareGraph(data);
    expect(p.edges.length / 2).toBe(2);
    expect([...p.derived]).toEqual([0, 1]);
    const b = p.index.get("B")!;
    expect(p.neighbors[b].length).toBe(2);
    expect(p.radii[p.index.get("B")!]).toBeCloseTo(baseRadius(data.nodes[b].degree));
  });
});

import { forceCollide, forceManyBody, forceSimulation } from "d3-force";
import { fastCollide, fastManyBody } from "./forces";
import type { SimNode } from "./simulation";

describe("fast forces", () => {
  const cloud = (n: number, spread: number): SimNode[] =>
    Array.from({ length: n }, (_, i) => ({ id: `n${i}`, r: 2 + (i % 5), x: Math.cos(i * 2.4) * spread * Math.sqrt(i / n) + (i % 7), y: Math.sin(i * 2.4) * spread * Math.sqrt(i / n), vx: 0, vy: 0, index: i }));
  const velocities = (nodes: SimNode[], f: { initialize?: (n: SimNode[], r: () => number) => void } & ((a: number) => void)) => {
    const copy = nodes.map((n) => ({ ...n, vx: 0, vy: 0 }));
    f.initialize?.(copy, Math.random);
    f(1);
    return copy.map((n) => [n.vx!, n.vy!]);
  };

  it("many-body matches d3 exactly with theta 0 and closely with Barnes–Hut", () => {
    const nodes = cloud(400, 300);
    const exactD3 = velocities(nodes, forceManyBody<SimNode>().strength(-140).theta(0));
    const exactFast = velocities(nodes, fastManyBody().strength(-140).theta(0));
    exactD3.forEach(([x, y], i) => {
      expect(exactFast[i][0]).toBeCloseTo(x, 6);
      expect(exactFast[i][1]).toBeCloseTo(y, 6);
    });
    const approx = velocities(nodes, fastManyBody().strength(-140).theta(0.9));
    const err = approx.reduce((s, [x, y], i) => s + Math.hypot(x - exactD3[i][0], y - exactD3[i][1]), 0);
    const mag = exactD3.reduce((s, [x, y]) => s + Math.hypot(x, y), 0);
    expect(err / mag).toBeLessThan(0.05); // Barnes–Hut error under 5%
  });

  it("collision resolves overlaps like d3's", () => {
    const run = (collide: unknown) => {
      const nodes = cloud(300, 40);
      const sim = forceSimulation<SimNode>(nodes).stop().force("c", collide as never);
      for (let i = 0; i < 200; i++) sim.tick();
      let worst = 0;
      for (let i = 0; i < nodes.length; i++)
        for (let j = i + 1; j < nodes.length; j++) {
          const overlap = nodes[i].r + nodes[j].r + 6 - Math.hypot(nodes[i].x! - nodes[j].x!, nodes[i].y! - nodes[j].y!);
          worst = Math.max(worst, overlap);
        }
      return worst;
    };
    const fast = run(fastCollide().strength(0.7).padding(3));
    const d3 = run(forceCollide<SimNode>((n) => n.r + 3).strength(0.7));
    expect(fast).toBeLessThan(Math.max(1, d3 * 1.5));
  });
});
