# Development Environment & Deployment Guide

> Status: **M0 draft** · Detailed rationale: [technology-evaluation §10](../research/technology-evaluation.md)

## 1. Repository location

**Done (2026-11-28):** the repo was moved from the NTFS (ntfs3) partition to btrfs at `~/dev/synapse`; the old path is a symlink. Reasons:
- pnpm's symlinked `node_modules`, exec bits, file locking and build-artifact performance are unreliable or slow on ntfs3.
- If Windows ever hibernates with that volume mounted (Fast Startup), the partition can be mounted read-only or get corrupted.
- Keep a **test vault** on the NTFS volume deliberately, to exercise the watcher and cross-OS filename handling.


## 2. Install (CachyOS / Arch)

```bash
# Tauri system prerequisites (libayatana-appindicator replaces libappindicator-gtk3 on current Arch)
sudo pacman -S --needed webkit2gtk-4.1 base-devel curl wget file openssl \
  appmenu-gtk-module libayatana-appindicator librsvg xdotool
# Rust toolchain + dev tools
sudo pacman -S --needed rustup mold clang cargo-nextest bacon pnpm
rustup default stable
rustup component add rust-analyzer clippy rustfmt
cargo install cargo-insta cargo-deny --locked
# later, for E2E on Linux:
cargo install tauri-driver --locked
```

Already present: git 2.56, Node 24, Docker 29, sqlite3 3.54, Python 3.14, KWallet 6 (Secret Service via ksecretd).

Dev-time Qdrant (until the sidecar supervisor exists):
```bash
docker run -d --name synapse-qdrant -p 127.0.0.1:6333:6333 -p 127.0.0.1:6334:6334 \
  -e QDRANT__SERVICE__API_KEY=dev-only-key -e QDRANT__TELEMETRY_DISABLED=true \
  -v ~/.local/share/synapse-dev/qdrant:/qdrant/storage qdrant/qdrant:v1.20.0   # pin the exact tag at M5
```
Note the explicit `127.0.0.1:` prefix. Docker's default `-p 6333:6333` binds to all interfaces and, on Linux, can bypass the host firewall.

NVIDIA + Wayland (this machine): if the window is blank, export `__NV_DISABLE_EXPLICIT_SYNC=1`; if still broken, `WEBKIT_DISABLE_DMABUF_RENDERER=1`. The app will apply these automatically once implemented.

## 3. Claude Code tooling (only what earns its place)

| Tool | Why | When |
|---|---|---|
| **Context7 MCP** (up-to-date library docs) | Tauri 2, CodeMirror 6, Qdrant and Drive APIs change often. Pulling current docs reduces API hallucination. | Now / M1 |
| **Playwright MCP** | Lets Claude drive and inspect the running UI (via the Vite dev server) to verify "no dead buttons" | Once the UI exists (M1) |
| `just` (task runner) | One place for dev commands (`just dev`, `just test`, `just ci`) | M1 |
| A SQLite MCP | Not needed: `sqlite3` CLI + `synapse-cli` cover inspection | Skip |

Install commands are recorded in CLAUDE.md once approved.

## 4. Packaging (M7)
- Linux: AppImage + `.deb`/`.rpm`; an AUR `PKGBUILD` for Arch. Qdrant binary per target triple via `externalBin`.
- Windows: NSIS/MSI; Qdrant `.exe` sidecar; Job Object supervision.
- macOS: `.dmg`, codesigned and notarised (sidecar must be signed too).
- Updates: Tauri updater with signed manifests (opt-in).
