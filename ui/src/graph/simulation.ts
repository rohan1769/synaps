// Force simulation (d3-force), shared by the Web Worker and tests. Pure: no DOM, no Pixi.
//
// Forces (Obsidian-like feel):
//  * link    springs pull connected notes together (distance/strength tunable)
//  * charge  many-body repulsion (Barnes–Hut, theta 0.9) spreads the graph out (forces.ts)
//  * x/y     weak gravity toward the centre keeps islands from drifting away
//  * collide prevents overlapping nodes
// Velocity decay controls "flow": lower = floatier and more momentum.

import { forceLink, forceSimulation, forceX, forceY, type Simulation, type SimulationLinkDatum, type SimulationNodeDatum } from "d3-force";
import { fastCollide, fastManyBody } from "./forces";

export interface SimNode extends SimulationNodeDatum {
  id: string;
  r: number;
}
export type SimLink = SimulationLinkDatum<SimNode> & { strength?: number };

export interface ForceParams {
  linkDistance: number;
  linkStrength: number; // multiplier on d3's default degree-based strength
  repel: number; // magnitude of many-body charge (positive number)
  gravity: number; // strength of x/y centering
  velocityDecay: number;
}

export const DEFAULT_FORCES: ForceParams = { linkDistance: 46, linkStrength: 1, repel: 140, gravity: 0.06, velocityDecay: 0.32 };

export interface SimInit {
  nodes: { id: string; r: number; x?: number; y?: number }[];
  links: { source: number; target: number; strength?: number }[];
  params: ForceParams;
}

export function createSimulation(init: SimInit): Simulation<SimNode, SimLink> {
  const nodes: SimNode[] = init.nodes.map((n, i) => {
    // unseen nodes start on a phyllotaxis spiral (stable, no random jitter)
    const angle = i * 2.399963;
    const radius = 8 * Math.sqrt(i + 0.5);
    return { id: n.id, r: n.r, x: n.x ?? radius * Math.cos(angle), y: n.y ?? radius * Math.sin(angle) };
  });
  const degree = new Uint32Array(nodes.length);
  for (const l of init.links) {
    degree[l.source]++;
    degree[l.target]++;
  }
  const links: SimLink[] = init.links.map((l) => ({ source: l.source, target: l.target, strength: l.strength }));
  const sim = forceSimulation<SimNode, SimLink>(nodes).stop();
  applyForces(sim, links, degree, init.params);
  return sim;
}

export function applyForces(sim: Simulation<SimNode, SimLink>, links: SimLink[] | null, degree: Uint32Array | null, p: ForceParams) {
  const existing = sim.force("link") as ReturnType<typeof forceLink<SimNode, SimLink>> | undefined;
  const linkForce = existing ?? forceLink<SimNode, SimLink>(links ?? []);
  if (links && existing) linkForce.links(links);
  const deg = degree;
  linkForce
    .distance(p.linkDistance)
    .strength((l) => {
      const s = l.source as SimNode & { index: number };
      const t = l.target as SimNode & { index: number };
      const base = deg ? 1 / Math.max(1, Math.min(deg[s.index], deg[t.index])) : 0.5;
      return Math.min(1, base * p.linkStrength * (l.strength ?? 1));
    });
  sim
    .force("link", linkForce)
    .force("charge", fastManyBody().strength(-p.repel).theta(0.9).distanceMax(800))
    .force("x", forceX<SimNode>(0).strength(p.gravity))
    .force("y", forceY<SimNode>(0).strength(p.gravity))
    .force("collide", fastCollide().strength(0.7).padding(3))
    .velocityDecay(p.velocityDecay);
}

/** Copy node positions into `out` (x0, y0, x1, y1, …). */
export function writePositions(nodes: SimNode[], out: Float32Array) {
  for (let i = 0; i < nodes.length; i++) {
    out[2 * i] = nodes[i].x ?? 0;
    out[2 * i + 1] = nodes[i].y ?? 0;
  }
}

/** Messages between the UI thread and the simulation worker. */
export type ToWorker =
  | { type: "init"; init: SimInit; instant: boolean }
  | { type: "drag"; index: number; x: number; y: number }
  | { type: "dragEnd"; index: number; pin: boolean }
  | { type: "params"; params: ForceParams }
  | { type: "reheat"; alpha?: number }
  | { type: "stop" };

export type FromWorker = { type: "positions"; positions: Float32Array; alpha: number };
