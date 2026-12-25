// Diagnostics (dev aid, reachable from the command palette): typing latency in the real editor,
// measured like spike M1.0(a): keydown → next animation frame.

import { CAPTURE_KEY as CAPTURE_SHORTCUT } from "./platform";

let samples: number[] = [];
let target = 0;
let done: ((s: number[]) => void) | null = null;

function onKey(e: KeyboardEvent) {
  if (!target || e.isComposing) return;
  if (!(e.target as HTMLElement).closest?.(".cm-content")) return;
  if (e.key.length !== 1 && e.key !== "Backspace" && e.key !== "Enter") return;
  const t0 = e.timeStamp;
  requestAnimationFrame((ts) => {
    samples.push(Math.max(0, ts - t0));
    if (samples.length >= target) {
      const out = samples;
      target = 0;
      samples = [];
      window.removeEventListener("keydown", onKey, true);
      done?.(out);
    }
  });
}

/** Record the next `n` keystrokes typed in an editor; resolves with the latencies (ms). */
export function measureTyping(n: number): Promise<number[]> {
  samples = [];
  target = n;
  window.addEventListener("keydown", onKey, true);
  return new Promise((r) => (done = r));
}

export function summarize(xs: number[]): string {
  const s = [...xs].sort((a, b) => a - b);
  const p = (q: number) => s[Math.min(s.length - 1, Math.floor(q * s.length))].toFixed(1);
  const frame = 1000 / 60;
  const missed = s.filter((x) => x > frame + 1.5).length;
  return `${s.length} keys · p50 ${p(0.5)} ms · p95 ${p(0.95)} ms · max ${s[s.length - 1].toFixed(1)} ms · ${missed} missed frame(s) at 60 Hz`;
}

/** A realistic 5,000-line note (same generator shape as the spike). */
export function sampleNote(lines = 5000): string {
  const words = "synapse vault note link graph qdrant embedding index sync drive markdown project area resource decision review capture inbox daily journal context memory search rust tauri editor latency".split(" ");
  let seed = 42;
  const r = () => ((seed = (seed * 1664525 + 1013904223) >>> 0) / 2 ** 32);
  const pick = () => words[Math.floor(r() * words.length)];
  const sentence = (n: number) => Array.from({ length: n }, (_, i) => (r() < 0.06 ? `[[${pick()} notes]]` : i ? pick() : pick().toUpperCase())).join(" ") + ".";
  const out = ["# Diagnostics: 5k-line note", ""];
  let sec = 1;
  while (out.length < lines) {
    const k = r();
    if (k < 0.06) out.push(`## Section ${sec++}`, "");
    else if (k < 0.5) out.push(sentence(15 + Math.floor(r() * 20)), "");
    else if (k < 0.75) out.push(`- [ ] ${sentence(6)} 📅 2026-12-0${1 + Math.floor(r() * 9)}`, `- ${sentence(8)}`, "");
    else if (k < 0.85) out.push("```rust", "fn main() { println!(\"hi\"); }", "```", "");
    else out.push("| a | b |", "|---|---|", `| ${pick()} | ${pick()} |`, "");
  }
  return out.slice(0, lines).join("\n");
}

// ---------- capture window show time (shared between windows via localStorage: same origin) ----------
const CAPTURE_KEY = "synapse.diag.captureShowMs";

export function recordCaptureShow(ms: number) {
  try {
    const xs: number[] = JSON.parse(localStorage.getItem(CAPTURE_KEY) ?? "[]");
    xs.push(Math.max(0, ms));
    localStorage.setItem(CAPTURE_KEY, JSON.stringify(xs.slice(-50)));
  } catch {
    /* diagnostics only */
  }
}

export function captureShowSummary(): string {
  try {
    const xs: number[] = JSON.parse(localStorage.getItem(CAPTURE_KEY) ?? "[]");
    if (!xs.length) return `No captures measured yet. Press ${CAPTURE_SHORTCUT} a few times, then run this again.`;
    const s = [...xs].sort((a, b) => a - b);
    const p = (q: number) => s[Math.min(s.length - 1, Math.floor(q * s.length))];
    return `Capture window show → first frame: ${s.length} opens · p50 ${p(0.5)} ms · p95 ${p(0.95)} ms · max ${s[s.length - 1]} ms (target < 300 ms; excludes the desktop's shortcut delivery)`;
  } catch {
    return "No data";
  }
}
