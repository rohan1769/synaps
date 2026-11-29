// Graph v2 benchmarks over real `synapse graph --json` output (see `just bench-graph`).
// Runs in Node: measures the CPU side (parsing, preparation, physics, insight, picking, labels).
// GPU rendering FPS can only be measured in the app (the graph view's FPS readout).
import { readFileSync, existsSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { it } from "vitest";
import type { GraphData } from "../src/bindings";
import { worldToScreen } from "../src/graph/camera";
import { buildLegend } from "../src/graph/display";
import { findClusters, shortestPath, timeRange } from "../src/graph/insight";
import { pickNode, placeLabels } from "../src/graph/picking";
import { prepareGraph } from "../src/graph/prepare";
import { createSimulation, DEFAULT_FORCES, writePositions } from "../src/graph/simulation";

const dir = process.env.GRAPH_BENCH_DIR ?? "";
const sizes = (process.env.GRAPH_BENCH_SIZES ?? "1000,5000,20000").split(",");

function time<T>(f: () => T, reps = 1): [T, number] {
  let out!: T;
  const t0 = performance.now();
  for (let i = 0; i < reps; i++) out = f();
  return [out, (performance.now() - t0) / reps];
}
const ms = (x: number) => (x < 10 ? x.toFixed(2) : x.toFixed(0));

it("graph benchmarks", { timeout: 600_000 }, () => {
  if (!dir) throw new Error("set GRAPH_BENCH_DIR (run `just bench-graph`)");
  const rows: Record<string, string | number>[] = [];
  for (const size of sizes) {
    const file = join(dir, `g${size}.json`);
    if (!existsSync(file)) continue;
    const raw = readFileSync(file, "utf8");
    const [data, parse] = time(() => JSON.parse(raw) as GraphData);
    const n = data.nodes.length;
    const [prep, prepMs] = time(() => prepareGraph(data));
    const m = prep.edges.length / 2;
    const init = {
      nodes: data.nodes.map((d, i) => ({ id: d.id, r: prep.radii[i] })),
      links: Array.from({ length: m }, (_, i) => ({ source: prep.edges[2 * i], target: prep.edges[2 * i + 1], strength: prep.derived[i] ? 0.4 : 1 })),
      params: DEFAULT_FORCES,
    };
    const [sim, createMs] = time(() => createSimulation(init));
    sim.alpha(1);
    // "readable": the big structure has formed (alpha < 0.2); "settled": alpha < alphaMin (sim stops)
    let ticks = 0;
    const t0 = performance.now();
    while (sim.alpha() > 0.2) {
      sim.tick();
      ticks++;
    }
    const readableCpu = performance.now() - t0;
    const perTick = readableCpu / ticks;
    const settleTicks = Math.ceil(Math.log(sim.alphaMin()) / Math.log(1 - sim.alphaDecay()));
    // the worker ticks every 16 ms (back to back when a tick takes longer); while the layout
    // forms it runs up to 3 ticks per frame within an 8 ms budget (sim.worker.ts)
    const perFrame = Math.max(1, Math.min(3, Math.floor(8 / perTick)));
    const wall = (t: number, warm = true) => (warm ? Math.ceil(t / perFrame) : t) * Math.max(16, perTick);
    const pos = new Float32Array(n * 2);
    writePositions(sim.nodes(), pos);

    const cam = { x: 0, y: 0, k: 0.5 };
    const [, pickMs] = time(() => pickNode(pos, prep.radii, cam, 1600, 1000, 800, 500), 50);
    const cands = Array.from({ length: n }, (_, i) => {
      const [sx, sy] = worldToScreen(cam, 1600, 1000, pos[2 * i], pos[2 * i + 1]);
      return { index: i, sx, sy, width: 70, height: 15, priority: data.nodes[i].degree };
    }).filter((c) => c.sx > 0 && c.sx < 1600 && c.sy > 0 && c.sy < 1000);
    const [, labelsMs] = time(() => placeLabels(cands), 10);
    // JS side of one frame without Pixi: project every node + walk all edges three times
    const [, frameJs] = time(() => {
      const sx = new Float32Array(n);
      const sy = new Float32Array(n);
      for (let i = 0; i < n; i++) [sx[i], sy[i]] = worldToScreen(cam, 1600, 1000, pos[2 * i], pos[2 * i + 1]);
      let acc = 0;
      for (let pass = 0; pass < 3; pass++) for (let e = 0; e < m; e++) acc += sx[prep.edges[2 * e]] - sy[prep.edges[2 * e + 1]];
      return acc;
    }, 20);
    const [clusters, clusterMs] = time(() => findClusters(data));
    const far = data.nodes.reduce((best, d, i) => (d.degree === 1 ? i : best), n - 1);
    const [path, pathMs] = time(() => shortestPath(data, data.nodes[0].id, data.nodes[far].id), 5);
    const [, legendMs] = time(() => buildLegend(data.nodes, "cluster", clusters.of));
    const [, rangeMs] = time(() => timeRange(data), 10);

    rows.push({
      notes: n,
      edges: m,
      "payload MB": +(raw.length / 1e6).toFixed(2),
      "JSON.parse ms": ms(parse),
      "prepare ms": ms(prepMs),
      "sim create ms": ms(createMs),
      "ms/tick": ms(perTick),
      "readable s": +(wall(ticks) / 1000).toFixed(2),
      "settled s": +((wall(ticks) + wall(settleTicks - ticks, false)) / 1000).toFixed(1),
      "frame JS ms": ms(frameJs),
      "pick ms": ms(pickMs),
      [`labels ms (${cands.length} on screen)`]: ms(labelsMs),
      "clusters ms": ms(clusterMs),
      clusters: clusters.members.size,
      "path ms": ms(pathMs),
      "path len": path.length,
      "legend ms": ms(legendMs),
      "timeRange ms": ms(rangeMs),
    });
  }
  if (!rows.length) throw new Error(`no g<size>.json files in ${dir}`);
  const keys = [...new Set(rows.flatMap(Object.keys))];
  const table = [`| metric | ${rows.map((r) => r.notes).join(" | ")} |`, `|---|${rows.map(() => "---:").join("|")}|`, ...keys.map((k) => `| ${k} | ${rows.map((r) => r[k] ?? "–").join(" | ")} |`)].join("\n");
  console.log(`\n${table}\n`);
  writeFileSync(join(dir, "ui-bench.md"), table + "\n");
});
