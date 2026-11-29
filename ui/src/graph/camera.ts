// Camera math for the graph: world ↔ screen transforms, zoom toward a point, fit to bounds,
// and smooth easing toward a target. Pure functions, unit-tested.

export interface Camera {
  x: number; // world coordinate at the screen centre
  y: number;
  k: number; // zoom: screen pixels per world unit
}

export const MIN_ZOOM = 0.05;
export const MAX_ZOOM = 8;
const clampK = (k: number) => Math.min(MAX_ZOOM, Math.max(MIN_ZOOM, k));

export function worldToScreen(c: Camera, w: number, h: number, x: number, y: number): [number, number] {
  return [(x - c.x) * c.k + w / 2, (y - c.y) * c.k + h / 2];
}

export function screenToWorld(c: Camera, w: number, h: number, sx: number, sy: number): [number, number] {
  return [(sx - w / 2) / c.k + c.x, (sy - h / 2) / c.k + c.y];
}

/** Zoom by `factor` keeping the world point under (sx, sy) fixed on screen. */
export function zoomAt(c: Camera, w: number, h: number, sx: number, sy: number, factor: number): Camera {
  const k = clampK(c.k * factor);
  const [wx, wy] = screenToWorld(c, w, h, sx, sy);
  return { k, x: wx - (sx - w / 2) / k, y: wy - (sy - h / 2) / k };
}

/** Camera that fits all positions (x0,y0,x1,y1,…) into a w×h viewport with padding. */
export function fitBounds(positions: Float32Array, w: number, h: number, padding = 60): Camera {
  const n = positions.length / 2;
  if (n === 0) return { x: 0, y: 0, k: 1 };
  let minX = Infinity;
  let minY = Infinity;
  let maxX = -Infinity;
  let maxY = -Infinity;
  for (let i = 0; i < n; i++) {
    const x = positions[2 * i];
    const y = positions[2 * i + 1];
    if (x < minX) minX = x;
    if (x > maxX) maxX = x;
    if (y < minY) minY = y;
    if (y > maxY) maxY = y;
  }
  const bw = Math.max(1, maxX - minX);
  const bh = Math.max(1, maxY - minY);
  const k = clampK(Math.min((w - 2 * padding) / bw, (h - 2 * padding) / bh, 2));
  return { x: (minX + maxX) / 2, y: (minY + maxY) / 2, k };
}

/** Move `c` a fraction `t` (0..1) toward `target`; zoom eases in log space so it feels even. */
export function ease(c: Camera, target: Camera, t: number): Camera {
  const lk = Math.log(c.k) + (Math.log(target.k) - Math.log(c.k)) * t;
  return { x: c.x + (target.x - c.x) * t, y: c.y + (target.y - c.y) * t, k: Math.exp(lk) };
}

export const settled = (a: Camera, b: Camera) => Math.abs(a.x - b.x) < 0.01 && Math.abs(a.y - b.y) < 0.01 && Math.abs(a.k / b.k - 1) < 0.001;
