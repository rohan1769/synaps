// Turns graph data from the backend into the compact, index-based form the renderer and the
// physics worker use. Pure (shared by GraphCanvas, tests and benchmarks).

import type { GraphData } from "../bindings";

/** Node radius in world units: grows with connections, sub-linearly, capped. */
export const baseRadius = (degree: number) => Math.min(11, 3 + Math.sqrt(degree) * 1.4);

export interface PreparedGraph {
  index: Map<string, number>;
  /** Unique undirected edges as index pairs [a0, b0, a1, b1, …] (self-loops and duplicates dropped). */
  edges: Uint32Array<ArrayBuffer>;
  /** 1 where the edge is derived (e.g. project-folder membership), per edge. */
  derived: Uint8Array<ArrayBuffer>;
  neighbors: number[][];
  radii: Float32Array<ArrayBuffer>;
}

export function prepareGraph(data: GraphData): PreparedGraph {
  const index = new Map(data.nodes.map((n, i) => [n.id, i]));
  const pairs: number[] = [];
  const derived: number[] = [];
  const seen = new Set<number>();
  const n = data.nodes.length;
  const neighbors: number[][] = data.nodes.map(() => []);
  for (const e of data.edges) {
    const a = index.get(e.source);
    const b = index.get(e.target);
    if (a === undefined || b === undefined || a === b) continue;
    const key = a < b ? a * n + b : b * n + a; // numeric key: no string building per edge
    if (seen.has(key)) continue;
    seen.add(key);
    pairs.push(a, b);
    derived.push(e.origin === "derived" ? 1 : 0);
    neighbors[a].push(b);
    neighbors[b].push(a);
  }
  return {
    index,
    edges: Uint32Array.from(pairs),
    derived: Uint8Array.from(derived),
    neighbors,
    radii: Float32Array.from(data.nodes.map((d) => baseRadius(d.degree))),
  };
}
