# ADR-001: Desktop framework — Tauri 2 with a Rust core

- **Status:** Accepted (2026-11-28, M0 approval)
- **Date:** 2026-11-28
- **Evidence:** [technology-evaluation §1, §8](../research/technology-evaluation.md)

## Context
Synapse needs a desktop app on Linux (primary: CachyOS, KDE Wayland), Windows and macOS. It needs heavy background work (indexing, sync, embeddings), a supervised child process (Qdrant), secure OS-keyring access, a rich web-based editor (CodeMirror 6), a small footprint and a future path to mobile.

## Decision
Use **Tauri 2.12.x** with a **Rust** backend organised as Tauri-independent library crates and a **React + TypeScript** UI (Vite, pnpm). The Tauri CLI comes from the project-local `@tauri-apps/cli` (Arch's `cargo-tauri` lags).

## Alternatives considered
| Option | Why not |
|---|---|
| Electron | Consistent Chromium rendering (it would avoid the WebKitGTK risk), but ~150 MB+ per install, Node backend for heavy work, weaker default security posture. Kept as a **fallback** only if WebKitGTK proves unusable. |
| Wails (Go) / native Rust GUI (egui, Slint, Iced) | Either the same WebKitGTK issue or no mature rich-text/Markdown editor ecosystem |
| Flutter | Weak story for a Markdown-source editor and for the Rust core |

## Consequences
- **+** Small binaries, a Rust core shared with CLI and future mobile, a capability-based permission system, a first-class sidecar bundling mechanism.
- **−** Linux uses WebKitGTK: known rendering issues on NVIDIA + Wayland (the dev machine). Mitigation: conditional env-var workarounds at startup, a user toggle, and testing on X11/non-NVIDIA.
- **−** The global-shortcut plugin is X11-only on Linux. Mitigation: XDG GlobalShortcuts portal (`ashpd`) on Wayland plus a `synapse --capture` CLI entry.
- **−** Sidecars are not killed automatically. Mitigation: own process supervisor (see system-architecture §6).
- **Exit criterion (restated after the spike):** keystrokes in a 5k-line note must be presented within one frame interval at p95 (no missed frames) on the reference Linux machine. **Spike result (2026-11-28): met**: keydown→frame p50 9 ms, p95 16 ms, max 17 ms at 60 Hz; scrolling 0 dropped frames; no WebKitGTK/NVIDIA workaround needed; Wayland quick-capture shortcut works via the XDG portal. See [spike](../implementation/spikes/editor-latency.md). Electron fallback not needed.
