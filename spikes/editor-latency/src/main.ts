// Spike M1.0(a): CodeMirror 6 latency inside Tauri's WebView (WebKitGTK on Linux).
// ADR-001 exit criterion: typing latency p95 < 16 ms on a 5k-line note.
//
// Measurements
//  1. Real typing: keydown event timestamp → the next animation frame (the frame that will show the
//     keystroke). This is the latency a user perceives, minus display scan-out.
//  2. Automated edits: 600 single-character inserts at random positions, each followed by a forced
//     layout and a frame; reports synchronous update cost and input→frame time.
//  3. Scrolling: 300 frames of programmatic scrolling; reports frame-time p95 and dropped frames.

import { basicSetup } from "codemirror";
import { EditorView, Decoration, type DecorationSet, ViewPlugin, type ViewUpdate } from "@codemirror/view";
import { RangeSetBuilder } from "@codemirror/state";
import { markdown } from "@codemirror/lang-markdown";
import { syntaxTree } from "@codemirror/language";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { sampleNote } from "./sample";

const isTauri = "__TAURI_INTERNALS__" in window;
const $ = (id: string) => document.getElementById(id)!;
const log = (msg: string, cls = "") => {
  const line = document.createElement("div");
  line.textContent = `${new Date().toLocaleTimeString()}  ${msg}`;
  if (cls) line.className = cls;
  $("log").prepend(line);
};

// ---------- live-preview approximation (decoration cost similar to the real editor) ----------
const hide = Decoration.replace({});
const wikilink = Decoration.mark({ class: "cm-wikilink" });
const headingLine = [1, 2, 3].map((l) => Decoration.line({ class: `cm-h${l}` }));

function buildDecorations(view: EditorView): DecorationSet {
  const builder = new RangeSetBuilder<Decoration>();
  const cursorLine = view.state.doc.lineAt(view.state.selection.main.head).number;
  const decos: { from: number; to: number; deco: Decoration }[] = [];
  for (const { from, to } of view.visibleRanges) {
    syntaxTree(view.state).iterate({
      from,
      to,
      enter: (node) => {
        const m = /^ATXHeading(\d)$/.exec(node.name);
        if (m) {
          const line = view.state.doc.lineAt(node.from);
          const level = Math.min(Number(m[1]), 3);
          decos.push({ from: line.from, to: line.from, deco: headingLine[level - 1] });
        }
        if (node.name === "HeaderMark") {
          const line = view.state.doc.lineAt(node.from);
          if (line.number !== cursorLine) decos.push({ from: node.from, to: Math.min(node.to + 1, line.to), deco: hide });
        }
      },
    });
    const text = view.state.doc.sliceString(from, to);
    for (const m of text.matchAll(/\[\[([^\[\]]+)\]\]/g)) {
      const start = from + m.index!;
      const end = start + m[0].length;
      const onCursor = view.state.doc.lineAt(start).number === cursorLine;
      if (!onCursor) decos.push({ from: start, to: start + 2, deco: hide });
      decos.push({ from: start + 2, to: end - 2, deco: wikilink });
      if (!onCursor) decos.push({ from: end - 2, to: end, deco: hide });
    }
  }
  decos.sort((a, b) => a.from - b.from || a.to - b.to);
  for (const d of decos) builder.add(d.from, d.to, d.deco);
  return builder.finish();
}

const livePreview = ViewPlugin.fromClass(
  class {
    decorations: DecorationSet;
    constructor(view: EditorView) {
      this.decorations = buildDecorations(view);
    }
    update(u: ViewUpdate) {
      if (u.docChanged || u.viewportChanged || u.selectionSet) this.decorations = buildDecorations(u.view);
    }
  },
  { decorations: (v) => v.decorations },
);

// ---------- editor ----------
const view = new EditorView({
  doc: sampleNote(5000),
  extensions: [basicSetup, markdown(), livePreview, EditorView.lineWrapping],
  parent: $("editor"),
});
log(`Loaded note: ${view.state.doc.lines} lines, ${view.state.doc.length} chars`);

// ---------- stats helpers ----------
const pct = (xs: number[], p: number) => {
  if (!xs.length) return NaN;
  const s = [...xs].sort((a, b) => a - b);
  return s[Math.min(s.length - 1, Math.floor((p / 100) * s.length))];
};
const summary = (xs: number[]) => ({
  n: xs.length,
  p50: +pct(xs, 50).toFixed(2),
  p95: +pct(xs, 95).toFixed(2),
  p99: +pct(xs, 99).toFixed(2),
  max: +Math.max(...xs).toFixed(2),
});
const nextFrame = () => new Promise<number>((r) => requestAnimationFrame(r));

// ---------- 1. real typing ----------
// Captured at the window (earliest point, before CodeMirror's own handlers). `beforeinput` is a
// fallback for input paths that don't produce a usable keydown (IME, WebKitGTK quirks).
const typing: number[] = [];
const typingViaInput: number[] = [];
let lastKeydown = -1;
const inEditor = () => view.hasFocus;

function recordFrom(t0: number, into: number[]) {
  requestAnimationFrame((frameTs) => {
    into.push(Math.max(0, frameTs - t0));
    const all = typing.length ? typing : typingViaInput;
    if (all.length % 10 === 0) {
      const s = summary(all);
      const el = $("typing");
      el.textContent = `Typing: ${s.n} keys · p50 ${s.p50} ms · p95 ${s.p95} ms · max ${s.max} ms`;
      el.className = s.p95 < 16 ? "ok" : "bad";
    }
  });
}

window.addEventListener(
  "keydown",
  (e) => {
    if (!inEditor() || e.isComposing) return;
    if (e.key.length !== 1 && e.key !== "Backspace" && e.key !== "Enter") return;
    lastKeydown = e.timeStamp;
    recordFrom(e.timeStamp, typing);
  },
  { capture: true },
);
window.addEventListener(
  "beforeinput",
  (e) => {
    if (!inEditor()) return;
    // only count inputs that did not come with a keydown we already measured
    if (e.timeStamp - lastKeydown > 50) recordFrom(e.timeStamp, typingViaInput);
  },
  { capture: true },
);

// ---------- 2 + 3. automated ----------
const results: Record<string, unknown> = {};

let automatedState = "not started";
async function runAutomated() {
  if (automatedState !== "not started") return;
  automatedState = "running";
  $("auto").setAttribute("disabled", "");
  log("Automated edit test: 600 inserts at random positions… (don't touch the window)");
  const original = view.state.doc.toString();
  const sync: number[] = [];
  const frame: number[] = [];
  let seed = 7;
  const rnd = () => ((seed = (seed * 1664525 + 1013904223) >>> 0) / 2 ** 32);
  for (let i = 0; i < 600; i++) {
    const pos = Math.floor(rnd() * view.state.doc.length);
    const t0 = performance.now();
    view.dispatch({ changes: { from: pos, insert: "x" }, selection: { anchor: pos + 1 }, scrollIntoView: true });
    view.coordsAtPos(pos + 1); // force layout synchronously
    sync.push(performance.now() - t0);
    const ts = await nextFrame();
    frame.push(ts - t0);
  }
  view.dispatch({ changes: { from: 0, to: view.state.doc.length, insert: original } });
  results.automated_edit_sync_ms = summary(sync);
  results.automated_edit_to_frame_ms = summary(frame);
  log(`Edits: sync ${JSON.stringify(summary(sync))}`);
  log(`Edits: to-frame ${JSON.stringify(summary(frame))}`);

  log("Scroll test: 300 frames…");
  view.scrollDOM.scrollTop = 0;
  await nextFrame();
  const frames: number[] = [];
  let last = await nextFrame();
  for (let i = 0; i < 300; i++) {
    view.scrollDOM.scrollTop += 300;
    const ts = await nextFrame();
    frames.push(ts - last);
    last = ts;
  }
  results.scroll_frame_ms = summary(frames);
  results.scroll_dropped_frames = frames.filter((f) => f > 20).length;
  log(`Scroll: ${JSON.stringify(summary(frames))} · dropped(>20ms)=${results.scroll_dropped_frames}`);
  automatedState = "done";
  view.scrollDOM.scrollTop = 0;
  log("Automated tests done ✓  Now click into the note and type for ~30 s, then try the shortcut.", "ok");
  void save();
}

$("auto").addEventListener("click", () => void runAutomated());
setTimeout(() => void runAutomated(), 2000);

const shortcutLog: string[] = [];

async function save(manual = false) {
  const payload = {
    at: new Date().toISOString(),
    userAgent: navigator.userAgent,
    devicePixelRatio: window.devicePixelRatio,
    viewport: `${window.innerWidth}x${window.innerHeight}`,
    doc_lines: view.state.doc.lines,
    automated_state: automatedState,
    typing_ms: summary(typing),
    typing_via_beforeinput_ms: summary(typingViaInput),
    shortcut_activations: shortcutCount,
    shortcut_log: shortcutLog,
    ...results,
    env: isTauri ? await invoke("env_info") : {},
  };
  if (!isTauri) {
    if (manual) log(JSON.stringify(payload, null, 2));
    return;
  }
  const path = await invoke<string>("save_results", { json: JSON.stringify(payload, null, 2) });
  if (manual) log(`Saved to ${path}`, "ok");
}

$("save").addEventListener("click", () => void save(true));
setInterval(() => void save(), 5000); // autosave: nothing is lost when the window is closed

// ---------- quick-capture shortcut (Rust side registers via XDG portal on Wayland) ----------
let shortcutCount = 0;
if (isTauri) {
  void listen<string>("shortcut-status", (e) => {
    $("shortcut").textContent = `Shortcut: ${e.payload}`;
    shortcutLog.push(`${new Date().toISOString()} ${e.payload}`);
    log(`shortcut: ${e.payload}`);
  });
  void listen<string>("shortcut-activated", (e) => {
    shortcutCount++;
    shortcutLog.push(`${new Date().toISOString()} activated ${e.payload}`);
    $("shortcut").textContent = `Shortcut fired ✓ (${shortcutCount}×, id=${e.payload})`;
    $("shortcut").className = "ok";
    log(`shortcut activated: ${e.payload}`, "ok");
  });
  void invoke("start_shortcut");
} else {
  $("shortcut").textContent = "Shortcut: (not in Tauri)";
}
