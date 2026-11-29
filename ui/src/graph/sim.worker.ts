// Runs the force simulation off the UI thread and streams positions (~60/s) as transferable buffers.
/// <reference lib="webworker" />

import { applyForces, createSimulation, type FromWorker, type SimLink, type SimNode, type ToWorker, writePositions } from "./simulation";
import type { Simulation } from "d3-force";

let sim: Simulation<SimNode, SimLink> | null = null;
let timer: ReturnType<typeof setInterval> | null = null;
let alphaTarget = 0;

function post() {
  if (!sim) return;
  const nodes = sim.nodes();
  const buf = new Float32Array(nodes.length * 2);
  writePositions(nodes, buf);
  const msg: FromWorker = { type: "positions", positions: buf, alpha: sim.alpha() };
  (self as unknown as Worker).postMessage(msg, [buf.buffer]);
}

function run() {
  if (timer) return;
  timer = setInterval(() => {
    if (!sim) return;
    sim.alphaTarget(alphaTarget);
    if (sim.alpha() < sim.alphaMin() && alphaTarget === 0) {
      clearInterval(timer!);
      timer = null;
      post();
      return;
    }
    // warm-up: while the layout is still forming (and nobody is dragging), run several cheap
    // ticks per frame within an 8 ms budget so small graphs unfold fast but still visibly
    const t0 = performance.now();
    let n = 0;
    do {
      sim.tick();
      n++;
    } while (alphaTarget === 0 && sim.alpha() > 0.2 && n < 3 && (performance.now() - t0) * ((n + 1) / n) < 8);
    post();
  }, 16);
}

self.onmessage = (e: MessageEvent<ToWorker>) => {
  const m = e.data;
  switch (m.type) {
    case "init": {
      if (timer) clearInterval(timer);
      timer = null;
      sim = createSimulation(m.init);
      const hasCache = m.init.nodes.some((n) => n.x !== undefined);
      sim.alpha(hasCache ? 0.3 : 1); // cached layouts start nearly settled
      if (m.instant) {
        // reduced motion: compute the layout, then show it once
        for (let i = 0; i < 300 && sim.alpha() > sim.alphaMin(); i++) sim.tick();
        post();
      } else run();
      break;
    }
    case "drag": {
      const n = sim?.nodes()[m.index];
      if (!sim || !n) return;
      n.fx = m.x;
      n.fy = m.y;
      alphaTarget = 0.25;
      if (sim.alpha() < 0.25) sim.alpha(0.25);
      run();
      break;
    }
    case "dragEnd": {
      const n = sim?.nodes()[m.index];
      if (!sim || !n) return;
      if (!m.pin) {
        n.fx = null;
        n.fy = null;
      }
      alphaTarget = 0;
      run();
      break;
    }
    case "params":
      if (!sim) return;
      applyForces(sim, null, null, m.params);
      sim.alpha(Math.max(sim.alpha(), 0.5));
      run();
      break;
    case "reheat":
      if (!sim) return;
      sim.alpha(Math.max(sim.alpha(), m.alpha ?? 0.6));
      run();
      break;
    case "stop":
      if (timer) clearInterval(timer);
      timer = null;
      sim = null;
      break;
  }
};
