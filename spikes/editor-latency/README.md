# Spike M1.0(a)+(b): editor latency & Wayland quick-capture shortcut

Throwaway Tauri 2 app: CodeMirror 6 + a live-preview-like decoration plugin on a generated
5,000-line note, plus a global shortcut registered through the XDG GlobalShortcuts portal.

## Run

```bash
cd ~/dev/synapse/spikes/editor-latency
pnpm install            # once
pnpm tauri dev          # first run compiles Tauri (several minutes)
```

If the window is **blank or white** (known WebKitGTK + NVIDIA + Wayland issue), quit and retry with
the workarounds, one step at a time, noting which one was needed:

```bash
__NV_DISABLE_EXPLICIT_SYNC=1 pnpm tauri dev
__NV_DISABLE_EXPLICIT_SYNC=1 WEBKIT_DISABLE_DMABUF_RENDERER=1 pnpm tauri dev
```

## In the window

1. **Shortcut:** KDE may show a dialog asking to allow "Synapse: quick capture" (suggested
   Ctrl+Alt+Space). Accept it, switch to another app and press the shortcut a few times. The top bar
   should show "Shortcut fired ✓ (n×)".
2. Click **Run automated tests** and don't touch anything for ~30 s (600 edits + a scroll test).
3. Click into the note and **type normally for ~30 s** in a few places (start, middle, end); the top
   bar shows live typing p95.
4. Click **Save results**: a `results-<timestamp>.json` is written in this folder.

Pass criterion (ADR-001): typing p95 < 16 ms.
