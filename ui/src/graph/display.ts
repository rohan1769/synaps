// "Colour by" grouping and force presets for the graph view.

import type { GraphNodeInfo } from "../bindings";
import { DEFAULT_FORCES, type ForceParams } from "./simulation";

export type ColourBy = "type" | "project" | "area" | "folder" | "tag" | "cluster";
export const COLOUR_BY: { key: ColourBy; label: string }[] = [
  { key: "type", label: "Note type" },
  { key: "project", label: "Project" },
  { key: "area", label: "Area" },
  { key: "folder", label: "Top folder" },
  { key: "tag", label: "First tag" },
  { key: "cluster", label: "Topic cluster" },
];

/** The group a node belongs to under a "colour by" mode (null = none). */
export function groupOf(n: GraphNodeInfo, by: ColourBy, clusterOf?: Map<string, string>): string | null {
  switch (by) {
    case "cluster":
      return clusterOf?.get(n.id) ?? null;
    case "type":
      return n.note_type;
    case "project":
      return n.project ?? null;
    case "area":
      return n.area ?? null;
    case "folder":
      return n.folder || "(vault root)";
    case "tag":
      return n.tags[0] ?? null;
  }
}

/** Categorical slots reuse the theme's colour-blind-safe type colours, in a high-contrast order. */
const SLOTS = ["project", "area", "decision", "resource", "concept", "review", "person", "inbox", "note", "daily"];
const token = (name: string, fallback: string) =>
  getComputedStyle(document.documentElement).getPropertyValue(name).trim() || fallback;

export interface Legend {
  colorFor: (n: GraphNodeInfo) => string;
  entries: { group: string; color: string; count: number }[];
  other: number;
}

/** Assign colours to the most common groups (by count); the rest share a neutral "other". */
export function buildLegend(nodes: GraphNodeInfo[], by: ColourBy, clusterOf?: Map<string, string>): Legend {
  const neutral = token("--fg-faint", "#a3a39d");
  if (by === "type") {
    const counts = new Map<string, number>();
    for (const n of nodes) counts.set(n.note_type, (counts.get(n.note_type) ?? 0) + 1);
    const color = (t: string) => token(`--type-${t}`, token("--type-note", "#6f8fb5"));
    return {
      colorFor: (n) => color(n.note_type),
      entries: [...counts].sort((a, b) => b[1] - a[1]).map(([group, count]) => ({ group, color: color(group), count })),
      other: 0,
    };
  }
  const counts = new Map<string, number>();
  let none = 0;
  for (const n of nodes) {
    const g = groupOf(n, by, clusterOf);
    if (g === null) none++;
    else counts.set(g, (counts.get(g) ?? 0) + 1);
  }
  const ranked = [...counts].sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0]));
  const assigned = new Map(ranked.slice(0, SLOTS.length).map(([g], i) => [g, token(`--type-${SLOTS[i]}`, "#6f8fb5")]));
  const other = ranked.slice(SLOTS.length).reduce((a, [, c]) => a + c, 0) + none;
  return {
    colorFor: (n) => {
      const g = groupOf(n, by, clusterOf);
      return (g !== null && assigned.get(g)) || neutral;
    },
    entries: ranked.slice(0, SLOTS.length).map(([group, count]) => ({ group, color: assigned.get(group)!, count })),
    other,
  };
}

export const PRESETS: { key: string; label: string; forces: ForceParams }[] = [
  { key: "balanced", label: "Balanced", forces: DEFAULT_FORCES },
  { key: "compact", label: "Compact", forces: { linkDistance: 30, linkStrength: 1.2, repel: 80, gravity: 0.12, velocityDecay: 0.4 } },
  { key: "spacious", label: "Spacious", forces: { linkDistance: 80, linkStrength: 0.8, repel: 260, gravity: 0.03, velocityDecay: 0.3 } },
  { key: "clusters", label: "Clusters", forces: { linkDistance: 35, linkStrength: 1.8, repel: 200, gravity: 0.02, velocityDecay: 0.35 } },
];

export const FORCE_SLIDERS: { key: keyof ForceParams; label: string; min: number; max: number; step: number; hint: string }[] = [
  { key: "repel", label: "Repel", min: 20, max: 500, step: 10, hint: "How strongly notes push each other apart" },
  { key: "linkDistance", label: "Link distance", min: 15, max: 160, step: 1, hint: "Preferred length of a link" },
  { key: "linkStrength", label: "Link strength", min: 0.2, max: 2.5, step: 0.1, hint: "How tightly links pull notes together" },
  { key: "gravity", label: "Gravity", min: 0, max: 0.3, step: 0.01, hint: "Pull toward the centre (keeps islands close)" },
  { key: "velocityDecay", label: "Flow", min: 0.15, max: 0.7, step: 0.01, hint: "Lower = floatier, more momentum; higher = settles faster" },
];

const FORCES_KEY = "synapse.graph.forces";
export function loadForces(): ForceParams {
  try {
    return { ...DEFAULT_FORCES, ...JSON.parse(localStorage.getItem(FORCES_KEY) ?? "{}") };
  } catch {
    return DEFAULT_FORCES;
  }
}
export function saveForces(f: ForceParams) {
  try {
    localStorage.setItem(FORCES_KEY, JSON.stringify(f));
  } catch {
    /* optional */
  }
}
