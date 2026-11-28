# Spike M1.0(a)+(b): editor latency in Tauri/WebKitGTK & Wayland global shortcut

> Code: `spikes/editor-latency/` · Machine: CachyOS, KDE Plasma 6 **Wayland**, NVIDIA GTX 1050 Ti (driver 580.196.07, legacy branch), 60 Hz, DPR 1 · Tauri 2.13, WebKitGTK 4.1 (2.54) · CodeMirror 6.44 · 2026-11-28

## Setup
Generated 5,000-line Markdown note (headings, paragraphs, lists, tasks, wikilinks, code, tables) in CodeMirror 6 with `basicSetup`, Markdown language, line wrapping and a live-preview-like plugin (heading marks and `[[ ]]` hidden off the cursor line, styled headings and links), so decoration cost resembles the real editor.

## Results

| Measure | n | p50 | p95 | p99 | max |
|---|---|---|---|---|---|
| **Real typing**: keydown → next animation frame | 169 | 9 ms | 16 ms | 17 ms | **17 ms** |
| Automated random-position insert: synchronous update + forced layout | 600 | 8 ms | 13 ms | 18 ms | 40 ms |
| Automated insert → next frame | 600 | 16 ms | 18 ms | 23 ms | 48 ms |
| Scroll frame time (300 frames) | 300 | 17 ms | 18 ms | 18 ms | 20 ms, **0 dropped** |

- **Rendering:** correct with **no** WebKitGTK/NVIDIA workaround variables set.
- **Shortcut (XDG GlobalShortcuts portal via `ashpd` 0.14):** bound immediately as `Ctrl+Alt+Space`; **5/5 activations** received while other applications had focus.

## Interpretation
- "keydown → next frame" is quantised by the 60 Hz refresh (16.7 ms): even a zero-cost editor shows p50 ≈ 8 ms and max ≈ 17 ms. The measured **max of 17 ms means every keystroke was presented in the immediately following frame**. This is the best achievable on this display.
- ADR-001's original exit criterion ("p95 < 16 ms") was mis-specified for this metric; it is restated as **"keystroke presented within one frame interval at p95 (no missed frames)"**, which is met.
- Random-position edits (jumping across a 5k-line document) occasionally take a second frame (p99 23 ms, max 48 ms). This is harder than typing, so not a blocker, but the real live-preview implementation keeps a performance budget: decoration building must stay incremental and viewport-limited. Re-measure in M1.2 with the real editor.
- Quick capture on Wayland works via the portal, as planned in system-architecture §9.

## Decisions
- **ADR-001 confirmed:** Tauri 2 + CodeMirror 6. Electron fallback not needed.
- NVIDIA/Wayland env workarounds remain as a **conditional fallback + user toggle**, but are not applied by default (not needed here).
- Quick capture: XDG GlobalShortcuts portal on Wayland (`ashpd`), Tauri global-shortcut plugin on X11/Windows/macOS, plus the `synapse --capture` CLI entry.
- Performance regression check: this bench is re-run against the real editor at the end of M1.2 (same machine, same metrics).
