// Graph insight algorithms (pure, unit-tested): shortest path between notes, topic clusters
// (Louvain community detection) with human-readable names, and the time-lapse range.

import Graph from "graphology";
import louvain from "graphology-communities-louvain";
import type { GraphData } from "../bindings";

/** Shortest path (fewest links, any direction) from `from` to `to`; empty if unconnected. */
export function shortestPath(data: GraphData, from: string, to: string): string[] {
  if (from === to) return [from];
  const adj = new Map<string, string[]>();
  for (const e of data.edges) {
    (adj.get(e.source) ?? adj.set(e.source, []).get(e.source)!).push(e.target);
    (adj.get(e.target) ?? adj.set(e.target, []).get(e.target)!).push(e.source);
  }
  const prev = new Map<string, string>([[from, from]]);
  const queue = [from];
  while (queue.length) {
    const cur = queue.shift()!;
    for (const next of adj.get(cur) ?? []) {
      if (prev.has(next)) continue;
      prev.set(next, cur);
      if (next === to) {
        const path = [to];
        let p = to;
        while (p !== from) {
          p = prev.get(p)!;
          path.unshift(p);
        }
        return path;
      }
      queue.push(next);
    }
  }
  return [];
}

/** How each consecutive pair on a path is connected (for the step-by-step explanation). */
export function pathSteps(data: GraphData, path: string[]): { from: string; to: string; kind: string; reversed: boolean }[] {
  const steps = [];
  for (let i = 0; i + 1 < path.length; i++) {
    const a = path[i];
    const b = path[i + 1];
    const fwd = data.edges.find((e) => e.source === a && e.target === b);
    const back = fwd ? null : data.edges.find((e) => e.source === b && e.target === a);
    steps.push({ from: a, to: b, kind: (fwd ?? back)?.kind ?? "link", reversed: !fwd });
  }
  return steps;
}

export interface Clusters {
  /** node id → cluster name */
  of: Map<string, string>;
  /** cluster name → member ids (clusters with ≥ 3 notes; smaller ones are "unclustered") */
  members: Map<string, string[]>;
}

/**
 * Topic clusters by Louvain modularity. Each cluster is named after its best-connected note
 * (ties broken alphabetically) so names are stable and meaningful.
 */
export function findClusters(data: GraphData, minSize = 3): Clusters {
  const g = new Graph({ type: "undirected", multi: false });
  for (const n of data.nodes) g.addNode(n.id);
  for (const e of data.edges) if (e.source !== e.target && !g.hasEdge(e.source, e.target) && g.hasNode(e.source) && g.hasNode(e.target)) g.addEdge(e.source, e.target);
  const of = new Map<string, string>();
  const members = new Map<string, string[]>();
  if (g.size === 0) return { of, members };
  const community: Record<string, number> = louvain(g, { rng: seededRandom(7) });
  const groups = new Map<number, string[]>();
  for (const [id, c] of Object.entries(community)) (groups.get(c) ?? groups.set(c, []).get(c)!).push(id);
  const title = new Map(data.nodes.map((n) => [n.id, n.title]));
  const degree = new Map(data.nodes.map((n) => [n.id, n.degree]));
  const used = new Set<string>();
  for (const ids of groups.values()) {
    if (ids.length < minSize) continue;
    const hub = [...ids].sort((a, b) => (degree.get(b) ?? 0) - (degree.get(a) ?? 0) || (title.get(a) ?? a).localeCompare(title.get(b) ?? b))[0];
    let name = title.get(hub) ?? hub;
    while (used.has(name)) name += "′";
    used.add(name);
    members.set(name, ids);
    for (const id of ids) of.set(id, name);
  }
  return { of, members };
}

/** Deterministic RNG so clusters don't change between renders. */
function seededRandom(seed: number) {
  let s = seed;
  return () => ((s = (s * 1664525 + 1013904223) >>> 0) / 2 ** 32);
}

/** [earliest, latest] creation time (unix ms) across nodes, or null if none are dated. */
export function timeRange(data: GraphData): [number, number] | null {
  let lo = Infinity;
  let hi = -Infinity;
  for (const n of data.nodes) {
    if (n.created == null) continue;
    lo = Math.min(lo, n.created);
    hi = Math.max(hi, n.created);
  }
  return Number.isFinite(lo) ? [lo, hi] : null;
}
