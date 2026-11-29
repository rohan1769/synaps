// The physics worker's message protocol, driven directly (no real Worker in jsdom).
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { DEFAULT_FORCES, type FromWorker, type ToWorker } from "./simulation";

const posted: FromWorker[] = [];
let send: (m: ToWorker) => void;

beforeAll(async () => {
  vi.useFakeTimers();
  (self as unknown as { postMessage: (m: FromWorker) => void }).postMessage = (m) => posted.push(m);
  await import("./sim.worker");
  send = (m) => (self.onmessage as (e: { data: ToWorker }) => void)({ data: m });
});
afterEach(() => {
  send({ type: "stop" });
  posted.length = 0;
});

const chain = (n: number) => ({
  nodes: Array.from({ length: n }, (_, i) => ({ id: `n${i}`, r: 4 })),
  links: Array.from({ length: n - 1 }, (_, i) => ({ source: i, target: i + 1 })),
  params: DEFAULT_FORCES,
});
const last = () => posted[posted.length - 1];

describe("physics worker", () => {
  it("reduced motion: computes the layout and posts it once", () => {
    send({ type: "init", init: chain(20), instant: true });
    expect(posted).toHaveLength(1);
    expect(last().positions).toHaveLength(40);
    vi.advanceTimersByTime(1000);
    expect(posted).toHaveLength(1);
  });

  it("streams positions about every frame, then stops when settled", () => {
    send({ type: "init", init: chain(20), instant: false });
    vi.advanceTimersByTime(16 * 10);
    expect(posted.length).toBeGreaterThanOrEqual(9);
    vi.advanceTimersByTime(16 * 2000); // far beyond settling
    const settled = posted.length;
    expect(last().alpha).toBeLessThan(0.01);
    vi.advanceTimersByTime(1000);
    expect(posted.length).toBe(settled); // idle: no CPU used once still
  });

  it("dragging holds the node under the pointer and wakes the simulation; Shift-pin keeps it", () => {
    send({ type: "init", init: chain(10), instant: true });
    posted.length = 0;
    send({ type: "drag", index: 3, x: 500, y: -200 });
    vi.advanceTimersByTime(16 * 5);
    expect(posted.length).toBeGreaterThan(0);
    expect(last().positions[6]).toBeCloseTo(500);
    expect(last().positions[7]).toBeCloseTo(-200);
    send({ type: "dragEnd", index: 3, pin: true });
    vi.advanceTimersByTime(16 * 400);
    expect(last().positions[6]).toBeCloseTo(500); // pinned
  });

  it("stop ends the stream", () => {
    send({ type: "init", init: chain(10), instant: false });
    vi.advanceTimersByTime(48);
    send({ type: "stop" });
    const n = posted.length;
    vi.advanceTimersByTime(500);
    expect(posted.length).toBe(n);
  });
});
