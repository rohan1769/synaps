// Fast replacements for d3's many-body and collision forces, on flat typed arrays.
//
// d3-force builds an object-per-node quadtree every tick; at 20k notes that alone costs
// ~140 ms (repulsion) + ~50 ms (collision) per tick, so big vaults took a minute to settle.
// These keep d3's exact force formulas (so the feel and all tuning stay the same) but:
//  * repulsion: Barnes–Hut over a quadtree built by in-place partitioning of an index array
//    (no allocation per tick, leaves hold up to 8 notes);
//  * collision: a uniform grid sized to the largest node, checking only the 3×3 neighbourhood.
// Both implement d3's `Force` interface, so the simulation, links and gravity are unchanged.

import type { Force } from "d3-force";
import type { SimNode } from "./simulation";

const LEAF = 8;
const MAX_DEPTH = 24;

/** Deterministic tiny offset for coincident points (d3 uses random jiggle). */
const jiggle = (i: number) => ((((i * 2654435761) >>> 0) / 2 ** 32) - 0.5) * 1e-6;

export interface ManyBody extends Force<SimNode, never> {
  strength(s: number): ManyBody;
  theta(t: number): ManyBody;
  distanceMax(d: number): ManyBody;
}

export function fastManyBody(): ManyBody {
  let nodes: SimNode[] = [];
  let strength = -30;
  let theta2 = 0.81;
  let distanceMax2 = Infinity;
  const distanceMin2 = 1;
  // tree storage (grown as needed)
  let idx = new Int32Array(0);
  let cellStart = new Int32Array(0); // range of `idx` covered by the cell
  let cellEnd = new Int32Array(0);
  let cellChild = new Int32Array(0); // first child cell (4 consecutive), -1 for a leaf
  let cellSize = new Float64Array(0);
  let cellX = new Float64Array(0); // centre of mass
  let cellY = new Float64Array(0);
  let cellCount = new Float64Array(0);
  let cells = 0;
  let stack = new Int32Array(0);

  function ensure(n: number) {
    const maxCells = Math.max(16, n * 2 + 64);
    if (idx.length < n) idx = new Int32Array(n);
    if (cellStart.length < maxCells) {
      cellStart = new Int32Array(maxCells);
      cellEnd = new Int32Array(maxCells);
      cellChild = new Int32Array(maxCells);
      cellSize = new Float64Array(maxCells);
      cellX = new Float64Array(maxCells);
      cellY = new Float64Array(maxCells);
      cellCount = new Float64Array(maxCells);
      stack = new Int32Array(maxCells);
    }
  }

  function newCell(start: number, end: number, size: number): number {
    if (cells >= cellStart.length) {
      // pathological clustering: grow
      const grow = <T extends Int32Array | Float64Array>(a: T): T => {
        const b = new (a.constructor as new (n: number) => T)(a.length * 2);
        b.set(a);
        return b;
      };
      cellStart = grow(cellStart);
      cellEnd = grow(cellEnd);
      cellChild = grow(cellChild);
      cellSize = grow(cellSize);
      cellX = grow(cellX);
      cellY = grow(cellY);
      cellCount = grow(cellCount);
      stack = new Int32Array(cellStart.length);
    }
    const c = cells++;
    cellStart[c] = start;
    cellEnd[c] = end;
    cellSize[c] = size;
    cellChild[c] = -1;
    return c;
  }

  /** Partition idx[start, end) into 4 quadrants around (mx, my); returns the 3 split points. */
  function split(start: number, end: number, mx: number, my: number): [number, number, number] {
    const part = (s: number, e: number, pred: (i: number) => boolean) => {
      let i = s;
      let j = e - 1;
      while (i <= j) {
        if (pred(idx[i])) i++;
        else {
          const t = idx[i];
          idx[i] = idx[j];
          idx[j] = t;
          j--;
        }
      }
      return i;
    };
    const top = part(start, end, (k) => nodes[k].y! < my);
    const a = part(start, top, (k) => nodes[k].x! < mx);
    const b = part(top, end, (k) => nodes[k].x! < mx);
    return [a, top, b];
  }

  function build(c: number, x0: number, y0: number, size: number, depth: number) {
    const start = cellStart[c];
    const end = cellEnd[c];
    const count = end - start;
    if (count <= LEAF || depth >= MAX_DEPTH) {
      let sx = 0;
      let sy = 0;
      for (let k = start; k < end; k++) {
        sx += nodes[idx[k]].x!;
        sy += nodes[idx[k]].y!;
      }
      cellCount[c] = count;
      cellX[c] = sx / count;
      cellY[c] = sy / count;
      return;
    }
    const h = size / 2;
    const [a, top, b] = split(start, end, x0 + h, y0 + h);
    const ranges: [number, number, number, number][] = [
      [start, a, x0, y0],
      [a, top, x0 + h, y0],
      [top, b, x0, y0 + h],
      [b, end, x0 + h, y0 + h],
    ];
    const first = cells;
    for (const [s, e] of ranges) newCell(s, e, h);
    cellChild[c] = first;
    let sx = 0;
    let sy = 0;
    for (let q = 0; q < 4; q++) {
      const child = first + q;
      if (cellEnd[child] === cellStart[child]) {
        cellCount[child] = 0;
        continue;
      }
      build(child, ranges[q][2], ranges[q][3], h, depth + 1);
      sx += cellX[child] * cellCount[child];
      sy += cellY[child] * cellCount[child];
    }
    cellCount[c] = count;
    cellX[c] = sx / count;
    cellY[c] = sy / count;
  }

  const force = ((alpha: number) => {
    const n = nodes.length;
    if (!n) return;
    ensure(n);
    let x0 = Infinity;
    let y0 = Infinity;
    let x1 = -Infinity;
    let y1 = -Infinity;
    for (let i = 0; i < n; i++) {
      idx[i] = i;
      const { x, y } = nodes[i];
      if (x! < x0) x0 = x!;
      if (y! < y0) y0 = y!;
      if (x! > x1) x1 = x!;
      if (y! > y1) y1 = y!;
    }
    const size = Math.max(x1 - x0, y1 - y0, 1e-6) * 1.0001;
    cells = 0;
    newCell(0, n, size);
    build(0, x0, y0, size, 0);
    const k = strength * alpha;
    for (let i = 0; i < n; i++) {
      const node = nodes[i];
      const nx = node.x!;
      const ny = node.y!;
      let vx = 0;
      let vy = 0;
      let sp = 0;
      stack[sp++] = 0;
      while (sp) {
        const c = stack[--sp];
        const cnt = cellCount[c];
        if (!cnt) continue;
        let dx = cellX[c] - nx;
        let dy = cellY[c] - ny;
        let l = dx * dx + dy * dy;
        const w = cellSize[c];
        if (cellChild[c] >= 0 && (w * w) / theta2 >= l) {
          // too close to approximate: open the cell
          const f = cellChild[c];
          stack[sp++] = f;
          stack[sp++] = f + 1;
          stack[sp++] = f + 2;
          stack[sp++] = f + 3;
          continue;
        }
        if (cellChild[c] < 0 && (w * w) / theta2 >= l) {
          // a nearby leaf: exact pairwise
          for (let m = cellStart[c]; m < cellEnd[c]; m++) {
            const j = idx[m];
            if (j === i) continue;
            dx = nodes[j].x! - nx;
            dy = nodes[j].y! - ny;
            l = dx * dx + dy * dy;
            if (l >= distanceMax2) continue;
            if (dx === 0) {
              dx = jiggle(i + j);
              l += dx * dx;
            }
            if (dy === 0) {
              dy = jiggle(i * 31 + j);
              l += dy * dy;
            }
            if (l < distanceMin2) l = Math.sqrt(distanceMin2 * l);
            vx += (dx * k) / l;
            vy += (dy * k) / l;
          }
          continue;
        }
        // far enough: the whole cell acts as one body at its centre of mass
        if (l >= distanceMax2) continue;
        if (l < distanceMin2) l = Math.sqrt(distanceMin2 * l);
        vx += (dx * k * cnt) / l;
        vy += (dy * k * cnt) / l;
      }
      node.vx! += vx;
      node.vy! += vy;
    }
  }) as ManyBody;

  force.initialize = (ns: SimNode[]) => {
    nodes = ns;
  };
  force.strength = (s: number) => ((strength = s), force);
  force.theta = (t: number) => ((theta2 = t * t), force);
  force.distanceMax = (d: number) => ((distanceMax2 = d * d), force);
  return force;
}

export interface Collide extends Force<SimNode, never> {
  strength(s: number): Collide;
  padding(p: number): Collide;
}

/** Keeps nodes from overlapping (radius = node.r + padding), d3-collide's formula on a grid. */
export function fastCollide(): Collide {
  let nodes: SimNode[] = [];
  let strength = 0.7;
  let padding = 3;
  let px = new Float64Array(0);
  let py = new Float64Array(0);
  let order = new Int32Array(0);
  let cellOf = new Int32Array(0);

  const force = (() => {
    const n = nodes.length;
    if (!n) return;
    if (px.length < n) {
      px = new Float64Array(n);
      py = new Float64Array(n);
      order = new Int32Array(n);
      cellOf = new Int32Array(n);
    }
    let maxR = 0;
    let x0 = Infinity;
    let y0 = Infinity;
    let x1 = -Infinity;
    let y1 = -Infinity;
    for (let i = 0; i < n; i++) {
      const d = nodes[i];
      px[i] = d.x! + d.vx!;
      py[i] = d.y! + d.vy!;
      maxR = Math.max(maxR, d.r + padding);
      if (px[i] < x0) x0 = px[i];
      if (py[i] < y0) y0 = py[i];
      if (px[i] > x1) x1 = px[i];
      if (py[i] > y1) y1 = py[i];
    }
    // cells at least as wide as the largest possible overlap (2 × max radius), so checking the
    // 3×3 neighbourhood finds every pair; grown if needed to keep the grid ≤ ~4 cells per node
    const w = x1 - x0;
    const h = y1 - y0;
    const cell = Math.max(maxR * 2, Math.sqrt((w * h) / (4 * n)));
    const cols = Math.floor(w / cell) + 1;
    const rows = Math.floor(h / cell) + 1;
    const cellW = cell;
    const cellH = cell;
    // counting sort of nodes by cell
    const counts = new Int32Array(cols * rows + 1);
    for (let i = 0; i < n; i++) {
      const c = Math.min(cols - 1, Math.floor((px[i] - x0) / cellW)) + Math.min(rows - 1, Math.floor((py[i] - y0) / cellH)) * cols;
      cellOf[i] = c;
      counts[c + 1]++;
    }
    for (let c = 0; c < cols * rows; c++) counts[c + 1] += counts[c];
    const fill = counts.slice(0, cols * rows);
    for (let i = 0; i < n; i++) order[fill[cellOf[i]]++] = i;

    for (let i = 0; i < n; i++) {
      const a = nodes[i];
      const ri = a.r + padding;
      const ri2 = ri * ri;
      const xi = a.x! + a.vx!;
      const yi = a.y! + a.vy!;
      const cx = cellOf[i] % cols;
      const cy = (cellOf[i] - cx) / cols;
      for (let gy = Math.max(0, cy - 1); gy <= Math.min(rows - 1, cy + 1); gy++) {
        for (let gx = Math.max(0, cx - 1); gx <= Math.min(cols - 1, cx + 1); gx++) {
          const c = gx + gy * cols;
          for (let m = counts[c]; m < counts[c + 1]; m++) {
            const j = order[m];
            if (j <= i) continue; // each pair once
            const b = nodes[j];
            let rj = b.r + padding;
            const r = ri + rj;
            let x = xi - b.x! - b.vx!;
            let y = yi - b.y! - b.vy!;
            let l = x * x + y * y;
            if (l >= r * r) continue;
            if (x === 0) {
              x = jiggle(i + j);
              l += x * x;
            }
            if (y === 0) {
              y = jiggle(i * 31 + j);
              l += y * y;
            }
            l = Math.sqrt(l);
            l = ((r - l) / l) * strength;
            x *= l;
            y *= l;
            rj *= rj;
            const share = rj / (ri2 + rj);
            a.vx! += x * share;
            a.vy! += y * share;
            b.vx! -= x * (1 - share);
            b.vy! -= y * (1 - share);
          }
        }
      }
    }
  }) as unknown as Collide;

  force.initialize = (ns: SimNode[]) => {
    nodes = ns;
  };
  force.strength = (s: number) => ((strength = s), force);
  force.padding = (p: number) => ((padding = p), force);
  return force;
}
