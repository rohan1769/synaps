# Project Synapse: Technology Evaluation

**Status:** Research complete, ready for ADRs · **Date:** 2026-11-28 · **Scope:** Checks the fixed stack choices (Tauri 2, Rust, React+TS, SQLite, Qdrant sidecar, Markdown-as-truth, Google Drive sync, modular monolith) and recommends the supporting libraries.

> Version numbers come from web searches on 2026-11-28 and from local `pacman -Si` output on the dev machine. Items marked **(verify)** came from conflicting or secondary sources, so confirm them on crates.io or npm before pinning.

**Dev machine facts checked locally:**

| Item | Value |
|---|---|
| Session | KDE Plasma 6.8.3, Wayland |
| GPU / driver | GTX 1050 Ti (Pascal), `nvidia-580xx` 580.196.07. This is the **legacy branch**: NVIDIA 590+ dropped Pascal. |
| Secret Service | `org.freedesktop.secrets` is provided by **ksecretd** (KWallet 6), and it is running |
| Repo FS | `/dev/sda4` mounted as `ntfs3` (`uid=1000,gid=1000,acl,prealloc`) |
| Arch repo versions | webkit2gtk-4.1 2.54.3 · rustup 1.29.3 · cargo-tauri 2.11.5 (**lags** tauri 2.12.6) · pnpm 12.23 · cargo-nextest 0.9.151 · bacon 3.26 · sqlite 3.54.1 |
| Missing from repos | `libappindicator-gtk3`, which Tauri's docs list. On current Arch, use **`libayatana-appindicator`**. |

---

## 1. Tauri 2: current state

**Recommendation: confirmed. Use Tauri 2.12.x** (latest stable **2.12.6**, 2026-11-16; 2.12.0 shipped 2026-09-26). Plan for WebKitGTK as the main Linux risk, and build in workarounds from day one.

Sources: [Tauri releases](https://v2.tauri.app/release/tauri/v2.12.6/), [Tauri blog](https://v2.tauri.app/blog/)

### 1.1 Linux WebKitGTK + NVIDIA + Wayland (affects this dev machine)

Tauri's [Linux Graphics Issues](https://v2.tauri.app/develop/debug/linux-graphics/) page lists these fixes. Try them **in order**:

| # | Fix | Fixes | Cost |
|---|---|---|---|
| 1 | Kernel param `nvidia_drm.modeset=1` (needed for drivers <545; usually already on with CachyOS) | General driver/WebKit mismatch | None |
| 2 | `__NV_DISABLE_EXPLICIT_SYNC=1` | Wayland `Gdk-Message: Error 71 (Protocol error)` crash | None |
| 3 | `WEBKIT_DISABLE_DMABUF_RENDERER=1` | Blank/white window, `AcceleratedSurfaceDMABuf was unable to construct a complete framebuffer`, Error 71 | Loses the fast DMABUF path |
| 4 | `WEBKIT_DISABLE_COMPOSITING_MODE=1` | Silent crash on resize (last resort) | Turns accelerated compositing off entirely |

How to apply them:
- **Development:** export them in a `scripts/dev.sh` / `.envrc`. Do not hard-code them.
- **Shipping:** in `main()`, before any thread or webview starts, set them *conditionally*: only when on Linux, `/proc/driver/nvidia/version` exists, and `WAYLAND_DISPLAY` is set. Also add a user setting ("Compatibility rendering"). In Rust 2024 `std::env::set_var` is `unsafe` and must run before any thread spawns.
- Tauri warns that unconditional overrides slow down users whose setups work fine. The [`webkit2gtk-nvidia-quirk`](https://docs.rs/crate/webkit2gtk-nvidia-quirk/latest/source/src/lib.rs) crate packages this detection.

Related risks:
- **Silent slow paths.** WebGL2 context creation can succeed on a software rasterizer, and `WEBGL_debug_renderer_info` is useless on Linux. A WebGL graph view could be slow with no error (see §7).
- **Legacy driver (surprise).** Pascal is frozen on the 580 legacy branch (security updates only, to Oct 2028). Wayland/explicit-sync fixes in newer drivers will not reach this machine. Also test in a Plasma X11 session and on one non-NVIDIA machine or a CI VM, so you don't chase bugs that only this GPU has. Sources: [Tom's Hardware](https://www.tomshardware.com/uk/pc-components/gpus/arch-linux-kills-off-pascal-gpu-support-users-still-running-gtx-10-series-graphics-cards-will-have-to-manually-install-older-drivers), [AUR nvidia-580xx-dkms](https://aur.archlinux.org/packages/nvidia-580xx-dkms)

### 1.2 WebKitGTK performance for a heavy CodeMirror editor

- No benchmark exists for CM6 on WebKitGTK. CM6 virtualises the viewport, so JS cost is rarely the bottleneck.
- WebKitGTK has a history of **typing-latency bugs in large DOM editors**: GitLab text fields ([WebKit #301066](https://bugs.webkit.org/show_bug.cgi?id=301066)), Google Docs, and compositing-related lag ([#239934](https://bugs.webkit.org/show_bug.cgi?id=239934)).
- Mitigations:
  - Keep live-preview decorations viewport-scoped.
  - Avoid very long lines (wrap them, or turn decorations off on lines over N chars).
  - Add a typing-latency smoke test (10k-line note) to the Linux E2E suite.
  - Measure once with and once without workaround #3, since DMABUF off can change performance.

### 1.3 Sidecar (Qdrant) bundling

- `bundle.externalBin: ["binaries/qdrant"]` requires per-triple files, e.g.:
  - `binaries/qdrant-x86_64-unknown-linux-gnu`
  - `qdrant-x86_64-pc-windows-msvc.exe`
  - `qdrant-aarch64-apple-darwin`

  Get the triple with `rustc --print host-tuple`. Write a `scripts/fetch-qdrant.{sh,ps1}` that downloads the pinned Qdrant release asset for each target and renames it. ([Sidecar docs](https://v2.tauri.app/develop/sidecar/))
- Qdrant latest is **v1.20.0** (2026-10-22). Release binaries exist for Linux, macOS and Windows (**verify** the asset names per tag). ([Qdrant 1.20](https://qdrant.tech/blog/qdrant-1.20.x/), [releases](https://github.com/qdrant/qdrant/releases))
- macOS: the sidecar must be code-signed and notarized along with the app. Tauri signs `externalBin` entries; check this in the first macOS build.
- Run Qdrant with:
  - `QDRANT__SERVICE__HOST=127.0.0.1`
  - a random free HTTP port chosen at startup
  - gRPC off or also bound locally
  - `QDRANT__SERVICE__API_KEY=<random per-launch>`
  - `QDRANT__TELEMETRY_DISABLED=true`
  - storage under the app data dir (never inside the vault or a Drive folder)
- On btrfs, `chattr +C` the Qdrant storage dir to avoid CoW fragmentation of mmap'd segments.

### 1.4 Process lifecycle (killing sidecars)

**Tauri v2 does not kill sidecars for you.** If the app crashes or is force-killed, the sidecar is orphaned. Two known problems:
- Calling `std::process::exit` skips cleanup.
- A running sidecar can make the Windows NSIS reinstall fail silently ([tauri#15134](https://github.com/tauri-apps/tauri/issues/15134)).

Recommended pattern: have a `qdrant_supervisor` module spawn the binary with **`std::process::Command`/`tokio::process`** rather than `tauri-plugin-shell`. Resolve the path next to `current_exe()`, which is where `externalBin` puts it. That module then needs:
- **Linux:** `pre_exec` → `prctl(PR_SET_PDEATHSIG, SIGTERM)`, so the kernel kills Qdrant if the app dies.
- **Windows:** assign the child to a Job Object with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` (`win32job` crate).
- **macOS:** no pdeathsig. Use a PID file plus a startup reaper, and optionally a tiny watchdog thread.
- **All platforms:**
  - Graceful kill on `RunEvent::ExitRequested`/`Exit`.
  - A PID+port lockfile, with stale-instance reaping on startup.
  - Health check (`/readyz`) with restart and backoff.
  - NSIS `preinstall` hook that kills `qdrant.exe`.

### 1.5 Official plugins

| Plugin | Use | Linux/Wayland notes | Verdict |
|---|---|---|---|
| **global-shortcut** | Quick capture | Backed by `global-hotkey`, which documents **"Linux (X11 Only)"**. It will **not** fire on KDE Wayland, and XWayland grabs only see keys when an X11 window has focus. ([global-hotkey](https://github.com/tauri-apps/global-hotkey)) | Use it on Win/macOS/X11. **On Wayland, implement the XDG `GlobalShortcuts` portal via the `ashpd` crate** (KDE's portal supports it). Also ship a CLI fallback, `synapse --capture`, that users can bind in KDE System Settings → Shortcuts. single-instance forwards it to the running app. |
| **single-instance** | One process per vault; forwards argv/deep links | Works. Enable feature `deep-link`, and register it **first**. | Use |
| **deep-link** | `synapse://` links | Linux registration needs an installed .desktop file (deb/rpm/AppImage). `register_all()` helps in dev. ([docs](https://v2.tauri.app/plugin/deep-linking/)) | Use for `synapse://open?...`, **not for Google OAuth** (see below) |
| notification | Job and sync alerts | Works via libnotify/portal | Use |
| autostart | Optional background start | Works (XDG autostart) | Use (opt-in) |
| updater | Self-update | Needs signing keys. Not usable for AUR/distro packages; turn it off there. | Use for AppImage/Win/macOS |
| window-state | Restore geometry | On Wayland, apps cannot set their own position, so only size restores | Use |
| Tray | Built into core (`tray-icon` feature) | Needs `libayatana-appindicator`. KDE renders it via SNI. | Use |
| stronghold | Secrets | **Deprecated; slated for removal in Tauri v3** ([discussion](https://github.com/orgs/tauri-apps/discussions/7846)) | **Avoid** |

**Google OAuth:** for a *Desktop app* client type, Google still supports the **loopback redirect `http://127.0.0.1:<ephemeral-port>`** with PKCE. Loopback is being retired only for iOS, Android and Chrome clients. Recommended flow:
1. Run a one-shot `127.0.0.1` listener in Rust.
2. Open the system browser (`tauri-plugin-opener`).
3. Exchange the code with PKCE.

This avoids depending on .desktop scheme registration. Mobile later will need the custom-scheme or reverse-DNS form. ([Google desktop OAuth](https://developers.google.com/identity/protocols/oauth2/native-app), [loopback migration](https://developers.google.com/identity/protocols/oauth2/resources/loopback-migration))

### 1.6 Mobile maturity

- Tauri 2 mobile (iOS/Android) is "production-ready but not first-class": plugin parity is incomplete. ([Tauri 2.0 RC post](https://v2.tauri.app/blog/tauri-2-0-0-release-candidate/))
- **Surprise / future blocker: a Qdrant server sidecar cannot run on iOS** (no child processes) and is impractical on Android.
- Mitigation: put vectors behind a `VectorStore` trait now. Candidate mobile backends:
  - **Qdrant Edge**, the in-process Rust crate `qdrant-edge`. It is still **beta** as of Aug 2026 and can sync with a Qdrant server. ([Qdrant Edge](https://qdrant.tech/edge/))
  - sqlite-vec.

### 1.7 Alternatives (only to confirm the choice)

| Option | Status | Verdict |
|---|---|---|
| Electron | 45.x stable (Nov 2026) ([releases](https://releases.electronjs.org/)) | Bundled Chromium removes all WebKitGTK risk, but costs ~100 MB+ bundles, more RAM, and a Node backend instead of Rust. **Not worth switching.** It stays the fallback only if WebKitGTK editor performance proves unacceptable. |
| Wails | v3 went from beta (Aug 2026) to a reported v3.0.0 (**verify**) | Go backend. It uses the same WebKitGTK on Linux, so it fixes nothing. Reject. |
| Tauri + CEF | `tauri-apps/cef-rs` bindings are active (Chromium 151, Sep 2026). No supported Tauri CEF runtime was found. | Watch item. It would be the cleanest escape hatch from WebKitGTK if it lands. |

---

## 2. Editor

**Recommendation: CodeMirror 6, with a custom live-preview layer built from `@lezer/markdown` + `ViewPlugin`/`StateField` decorations.** Obsidian itself is built on CM6. ([Obsidian editor extensions](https://docs.obsidian.md/Plugins/Editor/Editor%20extensions))

| Criterion | CodeMirror 6 | ProseMirror / TipTap / Milkdown | Lexical |
|---|---|---|---|
| Markdown is the literal buffer | **Yes, no conversion** | No. The doc model is serialised back to MD, which normalises it (lists, escapes, spacing). TipTap's `@tiptap/markdown` claims round-trip fidelity, but vendor tests compare *semantic* equality. ([TipTap](https://tiptap.dev/blog/release-notes/introducing-bidirectional-markdown-support-in-tiptap)) | No (JSON model) |
| Large docs | Viewport virtualisation, proven on 100k+ lines | Whole-doc DOM; lazy rendering is DIY | OK |
| Wikilinks, autocomplete | `@codemirror/autocomplete` + Lezer inline extension for `[[...]]` | Possible | Possible |
| Obsidian-like live preview | Decorations hide syntax off the cursor line | Native WYSIWYG, but not the source | WYSIWYG |

For a Markdown-is-truth app, byte-stable round-trips are a hard requirement. That rules out the ProseMirror family.

**CM6 live-preview implementations to learn from** (MIT unless noted; check maintenance before copying):
- [`codemirror-rich-markdoc`](https://github.com/segphault/codemirror-rich-markdoc) (segphault): a compact, readable reference for hiding markers.
- [`codemirror-live-markdown`](https://github.com/blueberrycongee/codemirror-live-markdown): modular; includes KaTeX and tables.
- [`codemirror-markdown-hybrid`](https://www.jsdelivr.com/package/npm/codemirror-markdown-hybrid) v1.2.2: rendered unfocused lines, raw active block.
- [`hybrid-mde`](https://www.npmjs.org/package/hybrid-mde)
- [`purrmd`](https://github.com/enro-ff/purrmd)
- Draftly
- Obsidian's community plugins: real CM6 extensions written against Obsidian's editor, e.g. [obsidian-cm6-zoom](https://github.com/nothingislost/obsidian-cm6-zoom).

Plan: write our own extension (≈1–2k LOC) and borrow these patterns rather than depending on an immature package. Risks:
- Decoration cost on huge notes: restrict work to `view.visibleRanges`.
- IME and selection edge cases around replaced ranges.
- WebKitGTK typing latency (§1.2).

---

## 3. Markdown parsing

**Recommendation:** use **comrak** in Rust as the single *semantic* parser. It drives indexing, link and graph extraction, chunking, and HTML rendering for read-only previews and export.

In the frontend, the only parser is **Lezer (`@lezer/markdown`)**, and it is used just for editor highlighting and decorations. **Do not add a third parser (remark/unified)** unless a JS-side feature truly needs mdast. Prove agreement between the two with shared fixtures.

| Need | comrak (0.5x; 0.59 seen, **verify**) | pulldown-cmark 0.13.x | markdown-rs (`markdown` 1.0.0) |
|---|---|---|---|
| GFM (tables, strike, autolink, tasklists) | Yes | Yes | Yes |
| Front matter | `front_matter_delimiter`; sourcepos accounts for it | YAML metadata block option | Yes (mdast `yaml`) |
| Wikilinks | Yes (`wikilinks_title_after_pipe`/`before_pipe`) | Yes (`ENABLE_WIKILINKS`, `LinkType::WikiLink`) | **No** (no syntax extensions) |
| Footnotes | Yes | Yes | Yes (GFM) |
| Source positions | AST `sourcepos` (line:col, byte columns; char option in 0.59) | **Byte ranges** via `into_offset_iter()` (event stream) | unist positions (line/col/offset) |
| Block IDs `^id` | **None natively.** Post-pass on the trailing text of a paragraph or list item. | Same | Same |
| AST for heading-aware chunking | **Yes (arena AST)** | No, events only | Yes (mdast) |
| HTML render + sanitising | Yes (`render.unsafe_=false`, plus `ammonia`) | Yes | Yes |

Why comrak:
- AST plus every needed extension.
- Active releases.
- Line:col → byte offset is a trivial line-index conversion.

pulldown-cmark is the fallback if parse speed ever matters: it is faster and gives byte ranges natively. markdown-rs's appeal (same family as micromark/remark) does not outweigh its lack of wikilinks.

**Avoiding divergence:**
1. Add `fixtures/markdown/` holding `*.md` inputs plus expected `*.expected.json` outputs (headings with byte ranges, wikilinks and aliases/anchors, tags, `^block-ids`, tasks with state, embeds, front-matter keys).
2. Rust: `insta` snapshot tests over the fixtures, with these files as the **contract**.
3. TS: Vitest runs the Lezer-based extractors (used for autocomplete and link decoration) against the same expected files, checking only the subset they produce.
4. Define Synapse syntax extensions (wikilink, `^id`, `#tag`, `![[embed]]`) **once** in a spec doc. Implement them as a comrak post-pass and as a Lezer `MarkdownConfig` extension.
5. Add a `proptest`/fuzz round-trip: parse, then re-extract, and never panic on random input.

---

## 4. SQLite in Rust

**Recommendation: `rusqlite` (0.40.x, **verify** patch) with `bundled`, plus `rusqlite_migration`.**
- Use one dedicated **writer** connection on its own thread, plus a small **reader pool** (`r2d2_sqlite` or `deadpool-sqlite`).
- Do not use `tauri-plugin-sql`: the DB belongs to the Rust core, not the webview.

| Option | Verdict |
|---|---|
| **rusqlite** | Sync, thin, full SQLite API (FTS5, hooks, backup, `load_extension`, `blob` I/O). `bundled` compiles SQLite with FTS5 enabled, and JSON is built into SQLite ≥3.38. Same SQLite version on every OS. **Chosen.** |
| sqlx | Async, but SQLite runs on a worker thread anyway. Compile-time query checks need `DATABASE_URL` or offline metadata, which is friction. Fine, but adds no value here. |
| diesel / sea-orm | ORM overhead. Poor fit for FTS5 virtual tables, triggers and recursive CTEs. Reject. |

Settings:
- `PRAGMA journal_mode=WAL; synchronous=NORMAL; foreign_keys=ON; busy_timeout=5000; temp_store=MEMORY;`
- Periodic `wal_checkpoint(TRUNCATE)` and `optimize`.

Search and graph:
- FTS5 with `content=` external-content tables plus triggers. Use the `trigram` tokenizer for substring search, or `unicode61 remove_diacritics 2`.
- Graph traversal (backlinks, n-hop neighbourhoods) uses `WITH RECURSIVE` over a `links(src, dst)` table with indexes on both columns. That is fine at 50k nodes.

Migrations:
- `rusqlite_migration`: simple, embedded, `user_version`-based.
- `refinery` is the alternative if you want file-based migrations.
- `sqlx migrate` / `sqlx-cli` is **not needed**.

The index DB lives in the app data dir **on local disk**, never in the vault or Drive. It is a rebuildable cache, except for job and sync state.

**sqlite-vec:** not needed on desktop, since Qdrant is chosen. It is worth keeping in mind as the **mobile/embedded fallback** behind the `VectorStore` trait (§1.6), or as a zero-dependency mode for tiny vaults. Spend no time on it now.

---

## 5. File watching

**Recommendation:** `notify` (8.x stable; 9.0 is in RC, **verify**) plus `notify-debouncer-full` (0.5.x stable; 0.8 RC seen). Treat the watcher as a **hint**. Truth comes from a **reconciliation scan**:
- at startup
- on a periodic timer (e.g. every 10–15 min, plus on window focus after sleep)
- whenever the debouncer reports `Rescan`/overflow

([notify](https://docs.rs/crate/notify/9.0.0-rc.4/source/README.md))

| Scenario | Behaviour | Handling |
|---|---|---|
| **ntfs3** local edits made from Linux | inotify works (VFS-level) | Normal |
| ntfs3 edits made **from Windows (dual boot)** while Linux is off | Never seen | Startup reconciliation |
| Network / FUSE mounts (rclone mount, KIO GDrive, google-drive-ocamlfuse, SMB) | inotify misses remote-originated changes | `PollWatcher`, or reconciliation only. **Recommend that the vault always be local**; Synapse syncs to Drive itself through the API. |
| Atomic saves (write `.tmp` → `rename`) by vim, VS Code, Obsidian | Create + Rename pairs, transient files | The full debouncer stitches renames. Ignore `*.tmp`, `*~`, `.*.swp`, `.#*`, `4913`, `*.sync-conflict-*`, `.synapse/`. |
| App's own writes | Echo events | Record `(path, hash)` of self-writes and suppress matching events |
| Large vaults | inotify watch limits | Check `fs.inotify.max_user_watches` and fall back to a scan warning |
| Windows ReadDirectoryChangesW buffer overflow / macOS FSEvents coalescing | Lost detail | `Rescan` → reconcile the subtree |

How the reconciliation scan works:
- Walk with the `ignore` or `walkdir` crate.
- Compare `(mtime_ns, size)` against the DB. Only when they differ, compute **BLAKE3** of the content and compare with the stored hash.
- Changed hash → enqueue a reindex job (§9).
- Store `inode`/`file_id` where available, so renames are detected as renames rather than delete+create.
- ntfs3 mtime granularity is 100 ns, which is fine.

---

## 6. Credential storage

**Recommendation:** use the `keyring` crate.
- **3.6.x** is safe to pin today, with features `apple-native`, `windows-native`, `sync-secret-service` (+ `crypto-rust`).
- The project has since split into **`keyring-core` plus per-store crates**, and new projects are advised to depend on those (**verify** current crate names before choosing). ([keyring-rs](https://github.com/open-source-cooperative/keyring-rs), [docs 3.6.3](https://docs.rs/crate/keyring/=3.6.3))

Backends:

| Platform | Backend |
|---|---|
| Linux | Secret Service over D-Bus. Served by **KWallet 6's `ksecretd`** (confirmed running on this machine) or gnome-keyring. There is no separate KWallet backend; none is needed. |
| Windows | Credential Manager |
| macOS | Keychain |

**Fallback when no Secret Service exists** (minimal WMs, headless):
- Encrypted file in the app data dir: XChaCha20-Poly1305 (`chacha20poly1305`), with the key derived via **Argon2id** from a user passphrase. Prompt once per session.
- Store **only the Google refresh token** and a vault-encryption key if one is ever added.
- Do **not** use `tauri-plugin-stronghold` (deprecated). Do not use the kernel keyutils store as the main fallback; its secrets do not survive reboot.

Risks:
- A locked wallet triggers a KWallet unlock prompt; handle `NoStorageAccess` without crashing.
- Flatpak packaging needs the Secret portal.

---

## 7. Graph visualisation

**Recommendation: sigma.js v3 + graphology.**
- Layout: `graphology-layout-forceatlas2` in a **Web Worker**, with layout positions persisted to SQLite.
- Default to a **local graph** (n-hop around the current note) and make the global graph opt-in.
- Sigma v4 is in beta; stay on v3. ([sigma.js](https://www.sigmajs.org/), [v4 performance notes](https://v4.sigmajs.org/how-to/technical/performance/))

| Library | 50k nodes | Notes |
|---|---|---|
| **sigma.js + graphology** | WebGL, designed for ~100k elements | Graphology gives metrics, communities and layouts. Best fit. |
| Cytoscape.js | Canvas struggles above ~10k. A WebGL renderer has been in *preview* since 3.31. | Richest styling and algorithms; heavier. ([blog](https://blog.js.cytoscape.org/2025/01/13/webgl-preview/)) |
| react-force-graph (2D canvas / 3D three.js) | Fine to ~10k | Quick to build; force layout runs on the main thread |
| d3-force | Layout only | Use it only for layout, not rendering, at this size |

Risk: WebGL on WebKitGTK + NVIDIA may hit a slow path (§1.1). Ship a node cap plus a "reduced graph" mode, and benchmark on this machine early.

---

## 8. Frontend stack and testing

| Concern | Recommendation | Note |
|---|---|---|
| Build | **Vite** (current major) + React 19 + TS strict | Tauri's official template |
| Package manager | **pnpm** (pin via `packageManager` in package.json) | Strict, fast, content-addressed store. Its symlinked `node_modules` is another reason to leave NTFS (§10). Bun works but adds risk; npm is fine but slower. |
| Routing | **TanStack Router** (memory history), *or none* | Desktop UI is panes/tabs. Model the workspace layout in Zustand and use the router only for top-level views (vault, settings, graph). |
| Client state | **Zustand** | UI, workspace and tab state |
| Server/IPC state | **TanStack Query** wrapping `invoke` | Invalidate from Rust events (`note-changed`, `index-progress`) |
| IPC types | `tauri-specta` (2.0 **RC**, still not stable) or `ts-rs` (stable) | Start with `ts-rs` plus hand-written command wrappers. Move to specta once it is 2.0. |
| UI primitives | **Radix UI + shadcn/ui** (copied in) + Tailwind; `cmdk` for the command palette | Accessible, unstyled, owned code |
| Virtualisation | **TanStack Virtual** | File tree, search results, backlinks |
| Unit tests | **Vitest** + Testing Library; `@tauri-apps/api/mocks` `mockIPC` | |
| Browser UI tests | **Playwright** against the Vite dev server with mocked IPC | Playwright's WebKit is close to, but not the same as, WebKitGTK |
| Real-app E2E | **tauri-driver** + WebdriverIO | **Linux and Windows only.** On Linux it drives `WebKitWebDriver`, shipped with Arch's webkit2gtk-4.1 package (**verify** with `pacman -Fl`). **No macOS support** in official tauri-driver; use the WebdriverIO embedded provider (`tauri-plugin-wdio-webdriver`) or CrabNebula's fork. CI: Ubuntu + `xvfb`. ([Tauri WebDriver](https://v2.tauri.app/develop/tests/webdriver/), [WDIO platform support](https://webdriver.io/docs/desktop-testing/tauri/platform-support)) |
| Rust tests | **cargo-nextest**, **insta** (parser/index snapshots), **proptest** (parser, path normalisation, reconciliation), `tempfile`, `assert_fs` | |

---

## 9. Background jobs

**Recommendation:** a **hand-rolled persistent job table in the same SQLite DB**, executed by **tokio workers**. Use in-memory tokio channels only for wake-ups.

Why not apalis-sqlite:
- It is 1.0 **RC**.
- It is sqlx-based, so it would add a second SQLite driver and pool next to rusqlite.
- What we need is about 300 LOC. ([apalis-sqlite](https://docs.rs/crate/apalis-sqlite/latest/source/README.md))

Schema sketch:

```sql
jobs(id, kind, key, payload_json, state CHECK(state IN ('queued','running','done','failed','dead')),
     priority, attempts, max_attempts, run_after, lease_until, last_error, created_at, updated_at,
     UNIQUE(kind, key) WHERE state IN ('queued','running'))   -- dedupe (partial index)
```

Behaviour:
- **Claim:** `UPDATE ... SET state='running', lease_until=now+60s WHERE id = (SELECT ... ORDER BY priority, run_after LIMIT 1) RETURNING *`. Heartbeat extends the lease.
- **On startup:** expired leases go back to `queued`. Use exponential backoff and a dead-letter state.
- **Idempotency:** `key = path + content_hash`. Index and embed jobs are pure functions of file content, so re-running them is safe.
- **Queues:**
  - `index` (fast, CPU)
  - `embed` (slow, rate-limited, batched)
  - `sync` (network, serial per remote file)
- Concurrency is controlled with per-kind semaphores.
- Indexing can always be regenerated by reconciliation (§5). Persistence matters most for **embedding** (expensive) and **Drive sync** (must not lose pending uploads or conflict state).

---

## 10. Repo location and dev environment

### 10.1 NTFS (ntfs3) implications

| Issue | Impact |
|---|---|
| Performance | `target/` (tens of thousands of files) and `node_modules` stress ntfs3 metadata handling. Expect noticeably slower builds and installs than btrfs, and no reflinks. |
| Exec bits / ACL | POSIX modes are emulated. `git` `core.fileMode` churn, `node_modules/.bin` and build scripts that expect `+x` can break depending on mount options (`fmask`, `noacsrules`). |
| Symlinks | pnpm relies on symlinks. ntfs3 writes WSL-style reparse points by default, which work on Linux but not from Windows. Dangling or odd links are common. |
| Case sensitivity | Linux sees it as case-sensitive. Windows does not, so files differing only by case break the repo if it is opened from Windows. |
| Locking / dirty volume | If Windows hibernates or uses Fast Startup, ntfs3 mounts read-only or refuses. Concurrent access from Windows risks corruption. |
| inotify | Works for Linux-side edits (dev watchers OK), but misses Windows-side edits |

**Recommendation: move the repo to btrfs**, e.g. `~/dev/synapse` (a subvolume if you want snapshots):

```
mv "/run/media/rohans/New Volume/synapse" ~/dev/
```

The git repo is new, so this costs nothing now. Keep a *test vault* on the NTFS drive on purpose, to exercise the watcher and reconciliation on ntfs3. If you must keep the repo on NTFS: `export CARGO_TARGET_DIR=~/.cache/synapse/target`, `git config core.fileMode false`, and accept pnpm symlink oddities. Not recommended.

### 10.2 Packages (CachyOS / Arch)

```bash
# Tauri Linux prerequisites (official list, with appindicator replaced)
sudo pacman -S --needed webkit2gtk-4.1 base-devel curl wget file openssl \
  appmenu-gtk-module libayatana-appindicator librsvg xdotool
# Rust toolchain + dev tools
sudo pacman -S --needed rustup mold clang cargo-nextest bacon pnpm
rustup default stable
rustup component add rust-analyzer clippy rustfmt
cargo install cargo-insta tauri-driver --locked     # tauri-driver only for E2E
# Optional: sccache, cargo-deny, cargo-machete, cargo-watch (bacon supersedes it), fuse2 (AppImage runs)
```

([Tauri prerequisites](https://v2.tauri.app/start/prerequisites/))

- **Tauri CLI:** use the project-local `@tauri-apps/cli` via pnpm, so its version matches the `tauri` crate. Arch's `cargo-tauri` 2.11.5 lags behind 2.12.6.
- **sqlx-cli:** not needed, since we use rusqlite.
- **Qdrant for dev:** run the same pinned release binary as the sidecar (`scripts/fetch-qdrant.sh`), not Docker, so dev matches prod. Docker 29 is still handy for throwaway experiments.
- Faster links: `~/.cargo/config.toml` → `[target.x86_64-unknown-linux-gnu] linker="clang", rustflags=["-C","link-arg=-fuse-ld=mold"]`.
- Node 24 is already installed (nvm). Pin it via `.nvmrc`/`engines`.

### 10.3 Claude Code MCP servers worth adding

| MCP | Value | Verdict |
|---|---|---|
| **Context7** (docs) | Current Tauri 2.12, CM6, sigma, comrak API docs. Reduces stale-API mistakes on fast-moving crates. | **Add** |
| **Playwright MCP** | Drive the Vite dev UI in a browser to visually check components and flows (mocked IPC) | **Add** once the UI exists |
| SQLite MCP | Inspect the index DB | Skip. The `sqlite3` CLI (3.54) already covers this. |

---

## Summary

| Component | Recommendation | Confidence | Key risk |
|---|---|---|---|
| Desktop framework | Tauri 2.12.x (2.12.6) | High | WebKitGTK on NVIDIA/Wayland: blank window and typing lag; dev GPU on legacy 580 driver |
| NVIDIA workaround | Conditional `__NV_DISABLE_EXPLICIT_SYNC=1` → `WEBKIT_DISABLE_DMABUF_RENDERER=1` → `WEBKIT_DISABLE_COMPOSITING_MODE=1`, plus a user toggle | High | Unconditional flags slow healthy systems |
| Qdrant sidecar | v1.20.x via `externalBin`, own supervisor (pdeathsig / Job Object / PID reaper), 127.0.0.1 + API key | Medium-High | Orphaned processes; macOS signing; **impossible on iOS** |
| Quick-capture hotkey | global-shortcut on Win/mac/X11; **XDG GlobalShortcuts portal (`ashpd`) on Wayland**; CLI fallback | Medium | Plugin is X11-only on Linux |
| OAuth | Loopback 127.0.0.1 + PKCE in Rust; deep-link only for `synapse://` | High | Google policy changes |
| Editor | CodeMirror 6 + custom Lezer-driven live preview | High | Decoration complexity; WebKitGTK latency |
| MD parsing | comrak (Rust, sole semantic parser) + Lezer (editor only); shared JSON fixtures | Medium-High | `^id`/embeds are custom post-passes |
| SQLite | rusqlite `bundled` + rusqlite_migration, writer thread + reader pool, WAL, FTS5 | High | Writer contention when indexing large vaults |
| sqlite-vec | Not now; mobile/embedded fallback | Medium | n/a |
| File watching | notify + debouncer-full, plus reconciliation (mtime+size → BLAKE3) | High | FUSE/Drive mounts and dual-boot edits are invisible to the watcher |
| Credentials | keyring (3.6.x now; keyring-core split later) → Secret Service/KWallet 6, WinCred, Keychain; Argon2id-encrypted file fallback | Medium-High | Crate API churn (v4 split); locked wallet UX |
| Graph | sigma.js v3 + graphology + FA2 worker; local graph default | Medium-High | WebGL slow path on WebKitGTK/NVIDIA |
| Frontend | Vite, React 19, Zustand, TanStack Query/Virtual, Radix+shadcn, light TanStack Router, pnpm | High | tauri-specta still RC |
| Testing | Vitest, Playwright (mocked IPC), tauri-driver+WDIO (Linux/Win), nextest, insta, proptest | Medium | No official macOS WebDriver |
| Jobs | Hand-rolled SQLite job table + tokio workers, leases, dedupe | High | Custom code to maintain |
| Mobile (later) | `VectorStore` trait now; Qdrant Edge (beta) or sqlite-vec on mobile | Low-Medium | Qdrant server model doesn't port |
| Repo location | Move to btrfs `~/dev/synapse`; keep an NTFS test vault | High | n/a |
