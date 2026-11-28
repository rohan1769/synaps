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

## In the window (results autosave every 5 s; nothing to click)

1. **Leave it alone for ~30 s**: the automated edit + scroll test starts by itself after 2 s and the
   log says "Automated tests done ✓".
2. **Type** normally in the note for ~30 s (top, middle, end). The top bar shows live p95.
3. **Shortcut:** if KDE shows a permission dialog for "Synapse: quick capture", allow it. Then switch
   to another app and press the shortcut (suggested Ctrl+Alt+Space) a few times.
4. Close the window. Results are in `results-<launch-time>.json` in this folder.

Pass criterion (ADR-001): typing p95 < 16 ms.
