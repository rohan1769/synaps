// Which node is under the pointer, and which labels fit without overlapping. Pure, unit-tested.

import { type Camera, worldToScreen } from "./camera";

/** Index of the nearest node whose (screen) circle, plus `slop` pixels, contains (sx, sy); -1 if none. */
export function pickNode(
  positions: Float32Array,
  radii: Float32Array,
  cam: Camera,
  w: number,
  h: number,
  sx: number,
  sy: number,
  slop = 4,
): number {
  let best = -1;
  let bestD = Infinity;
  for (let i = 0; i < radii.length; i++) {
    const [px, py] = worldToScreen(cam, w, h, positions[2 * i], positions[2 * i + 1]);
    const r = radii[i] * screenRadiusScale(cam.k) + slop;
    const d = (px - sx) ** 2 + (py - sy) ** 2;
    if (d <= r * r && d < bestD) {
      bestD = d;
      best = i;
    }
  }
  return best;
}

/**
 * Nodes keep a readable on-screen size: they grow when you zoom in, but sub-linearly
 * (like Obsidian), so zooming out never shrinks them to invisible dots or blows them up.
 */
export function screenRadiusScale(k: number): number {
  return Math.min(2.5, Math.max(0.6, Math.sqrt(k)));
}

export interface LabelCandidate {
  index: number;
  sx: number; // label anchor (screen), text centred horizontally below the node
  sy: number;
  width: number;
  height: number;
  priority: number; // higher wins (hovered/selected/degree)
}

/**
 * Greedy label placement: highest priority first, skip any label whose box overlaps an already
 * placed one. A uniform grid keeps it near O(n) per frame.
 */
export function placeLabels(cands: LabelCandidate[], cell = 64): number[] {
  const sorted = [...cands].sort((a, b) => b.priority - a.priority);
  const grid = new Map<string, { x0: number; y0: number; x1: number; y1: number }[]>();
  const placed: number[] = [];
  for (const c of sorted) {
    const box = { x0: c.sx - c.width / 2 - 2, y0: c.sy - 1, x1: c.sx + c.width / 2 + 2, y1: c.sy + c.height + 1 };
    const cx0 = Math.floor(box.x0 / cell);
    const cx1 = Math.floor(box.x1 / cell);
    const cy0 = Math.floor(box.y0 / cell);
    const cy1 = Math.floor(box.y1 / cell);
    let hit = false;
    for (let gx = cx0; gx <= cx1 && !hit; gx++) {
      for (let gy = cy0; gy <= cy1 && !hit; gy++) {
        for (const b of grid.get(`${gx},${gy}`) ?? []) {
          if (box.x0 < b.x1 && box.x1 > b.x0 && box.y0 < b.y1 && box.y1 > b.y0) {
            hit = true;
            break;
          }
        }
      }
    }
    if (hit) continue;
    placed.push(c.index);
    for (let gx = cx0; gx <= cx1; gx++) {
      for (let gy = cy0; gy <= cy1; gy++) {
        const key = `${gx},${gy}`;
        const list = grid.get(key) ?? [];
        list.push(box);
        grid.set(key, list);
      }
    }
  }
  return placed;
}
