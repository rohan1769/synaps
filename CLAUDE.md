# CLAUDE.md — Project Synapse working guide

Synapse is a local-first, Markdown-first, AI-native **personal Second Brain** desktop app (Tauri 2 + Rust core + React/TS UI, SQLite, local Qdrant sidecar, Google Drive sync). Read `docs/M0-summary.md` first.

## Current state
- **M0 approved 2026-11-28** (all ADRs accepted; ADR-003 condition, the `drive.file` spike, met 2026-12-06).
- **M1 accepted 2026-11-29** (`docs/implementation/milestone-reports/M1-report.md`). M2 (knowledge organisation) below. Week 1 carry-overs done except G2/G3 measurements (need user: palette → Diagnostics). **Projects & Areas done** (`synapse-index::para`, properties panel). **Tasks done** (`synapse-markdown::tasks`, `synapse_core::Date`, Tasks view, editor checkboxes). **Decision journal done** (`synapse-index::decisions`, Decisions view). **Reading mode + polish done. Graph v2 in progress** (ADR-007; plan `docs/architecture/graph-v2-plan.md`): G-A engine (`ui/src/graph/`: simulation/worker/camera/picking/GraphCanvas), G-B design, G-C controls (`display.ts`) done; G-D insight (`insight.ts`, mini-graph `RightPanel` in Backlinks.tsx) done; G-E benchmarks done (`docs/implementation/spikes/graph-v2.md`; fast forces `ui/src/graph/forces.ts`, index schema V3), user confirmed smooth on 1k/5k/20k. **Home done** (`synapse-index::home`, `Home.tsx`, default screen). **Search filters done** (`synapse-index::search`: `search_filtered`, `parse_query`, facets). **Templates done** (`synapse-markdown::template` engine, `synapse-index::templates`, `Templates.tsx`; templates in `.synapse/templates` are editable but never indexed). **Journal done** (`synapse-index::activity`, `Journal.tsx`, `ui/src/journal/dates.ts`). **M2 gaps closed**: Resources/Archive views + project timeline (`synapse-index::organize`, `Resources.tsx`), search everywhere (Ctrl+K, `Palettes.tsx` `SearchEverywhere`/`useCommands`), multi-project (`Index::projects_of`, `TaskItem.projects`). **M2 accepted 2026-11-29** (`docs/implementation/milestone-reports/M2-report.md`; G2/G3 numbers still to record). **Current milestone: M3** (Google Drive sync). **Done:** CI (`.github/workflows/ci.yml`, Linux full gate + Windows domain crates); `synapse-sync` crate (plan + results `docs/architecture/sync-engine-plan.md`): pure `reconcile`, `merge` (diff3 on `similar` + append union), `engine` (step-wise cycle, journal for creates/uploads, guards), `state` (`sync.db`), `vault_fs` (real vault), `testkit` (MemFs, FakeRemote with faults, multi-device simulator; `synapse sync-sim`, `just sync-sim`). **G6 Drive spike done 2026-12-06** (`docs/implementation/spikes/drive-file.md`: `drive.file` works across installs; no If-Match; trashed files accept writes, so the provider pre-check must refuse them). OAuth client JSON lives at `~/.config/synapse/google-oauth-client.json` (never in the repo; `client_secret_*.json` is gitignored). **Drive provider done 2026-12-06** (`docs/architecture/drive-provider.md`): `synapse-secrets` (keyring), `synapse-gdrive` (oauth/account/api/mapping/audit/provider; emulated CAS with pre-check, revision audit, untrash-on-race), CLI `synapse drive login|status|logout` + `synapse sync <vault>`, live tests (`cargo test -p synapse-gdrive --test live -- --ignored --test-threads 1`, need `synapse drive login`) green on real Drive. **App wiring done** (`src-tauri/src/sync.rs` worker thread + `sync_cmd.rs` commands, `ui/src/components/Sync.tsx`: status-bar indicator, Sync page with sign-in, per-vault switch, pause banner, conflict center; `VaultSession.vault` is `Arc<Vault>` shared with the engine). **User verified sync in the real app 2026-12-10** (edits auto-sync; Sync page redesigned with `ui/src/components/Switch.tsx`; Home/projects freeze on big vaults fixed: one grouped task-count query, heavy read commands are `#[tauri::command(async)]`). **Link existing Drive vault done 2026-12-19** (`synapse-gdrive::vaults`, `Vault::adopt_manifest`, `drive_vaults`/`drive_link_vault`, `ui/src/components/DriveLink.tsx` on Welcome; CLI `synapse drive vaults|link`; live test `link_existing_vault_on_a_second_device` not yet run by the user). **Picker spike done 2026-12-20** (`docs/implementation/spikes/drive-picker.md`: a picked folder grants only the folder, not its children, so existing Drive trees can't be adopted with `drive.file`; import picks files, whole trees come via local disk). **Next:** "Import from Google Drive…" (picked files), consent screen → In production. then Home, search filters, templates, journal calendar. WebGL rendering can only be verified by the user (jsdom has no WebGL; crawler covers the list fallback).
- **M1.1 core crates in progress.** Done: `synapse-core` (IDs, VaultPath, BLAKE3 hashes), `synapse-markdown` (frontmatter split + surgical edits, note parser, link resolver), `synapse-vault` (atomic CAS writes, history store, trash deletes, reconciliation scanner, debounced watcher), `synapse-index` (SQLite WAL, migrations, per-note transactional upserts, relink, backlinks, tasks, FTS5 BM25 search; rebuild ≡ incremental proven by test), `synapse-cli` (`parse`, `scan`, `backlinks`, `index`, `search`, `tasks`, `unresolved`). **M1.2a desktop app**: `src-tauri/` (typed commands via tauri-specta, watcher thread + periodic reconcile, recent vaults) and `ui/` (React 19 + Zustand + CodeMirror 6: welcome/open/init flow, file tree, new note, editor with live preview, `[[` autocomplete, Ctrl+click links, autosave with compare-and-swap + conflict banner, search, backlinks, status bar). **M1.2b (part 1)**: rename/move with link-update preview (`synapse-markdown::rewrite`, `synapse-index::ops`), delete to trash, history view/restore, quick switcher, command palette. Attachments done (paste/drop/import, inline previews, image viewer; `VaultSession::add_attachment`). **M1.3**: capture window + global shortcut (portal on Wayland) + `--capture` via single-instance + offline spool (`src-tauri/src/capture.rs`), Inbox processing, daily notes (`synapse-index::journal`; local time always comes from the UI as `LocalTime`). Next: user verification of M1 acceptance criteria + editor-latency re-run (palette → Diagnostics), then M1 milestone report and M2.
- M1.0 spikes: (a) editor latency ✅, (b) Wayland shortcut ✅, (d) Qdrant sidecar ✅ (tuned config adopted). (c) Drive `drive.file` cross-device check ✅ (2026-12-06). Write-ups in `docs/implementation/spikes/`.
- crates.io downloads from this network are flaky: use `CARGO_HTTP_TIMEOUT=30 CARGO_NET_RETRY=60 CARGO_HTTP_MULTIPLEXING=false` for fetches.

## Non-negotiable architecture rules
1. **Authored or confirmed → Markdown (synced). Derived → SQLite/Qdrant (device-local, rebuildable). Rejected → per-device feedback JSONL.** (ADR-002)
2. Never put SQLite, Qdrant data, embeddings, caches, credentials or device state inside the vault.
3. AI never writes to the vault without an explicit user approval; all AI writes go through the Suggestions queue.
4. Never present AI inferences as confirmed facts; keep origin/verification/provenance on context items and edges.
5. Sync never hard-deletes, never relies on timestamps, never silently overwrites; edit beats delete. (ADR-003)
6. Qdrant binds to 127.0.0.1 only, with an API key, telemetry off. (ADR-004)
7. Secrets only in the OS keyring, never in the WebView, vault or logs.
8. Domain crates must not depend on Tauri. Lower crates never import higher ones (see system-architecture §2).
9. No placeholder UI: don't render controls for unimplemented features.
10. Learn from AGPL/GPL projects (Logseq, SiYuan, Joplin, etc.), but never copy their code. Check `docs/research/licensing-review.md` before adding a dependency or embedding model.
11. Don't change an accepted ADR silently; propose a superseding ADR.

## Documentation map
- `docs/M0-summary.md`: executive summary and approval checklist
- `docs/product/`: PRD, workflows, information architecture, UX wireframes
- `docs/architecture/`: system, data model, sync, Qdrant, embeddings, AI, knowledge graph, personal context, ingestion, security
- `docs/decisions/`: ADR-001…006
- `docs/research/`: competitor analysis, feature inventory, licensing, technology evaluation, Drive sync research, semantic/AI research
- `docs/implementation/`: roadmap, testing strategy, deployment/dev environment, recovery, known limitations

## Environment notes (dev machine)
- CachyOS, KDE Plasma 6 **Wayland**, **NVIDIA GTX 1050 Ti on the legacy 580 driver**. WebKitGTK may need `__NV_DISABLE_EXPLICIT_SYNC=1` / `WEBKIT_DISABLE_DMABUF_RENDERER=1`.
- Repo lives at `~/dev/synapse` (btrfs). `/run/media/rohans/New Volume/synapse` is a symlink to it (old NTFS location). Use the NTFS volume only for watcher/cross-OS test vaults.
- Installed: git, Node 24, Docker 29, sqlite3 3.54, Python 3.14, KWallet 6 (Secret Service). Rust 1.100 installed via user-space rustup. System packages installed (webkit2gtk-4.1, pnpm, just, cargo-nextest, mold, clang) (see `docs/implementation/deployment-guide.md`).

## Commands
- Quick capture from a desktop shortcut: `target/debug/synapse-desktop --capture` (forwards to the running app).
- `just app` (or `cd ui && pnpm app`): run the desktop app in dev mode. Tauri CLI needs `TAURI_APP_PATH=../src-tauri` because `ui/` and `src-tauri/` are siblings (the script sets it).
- `just bindings`: regenerate `ui/src/bindings.ts` after changing commands/DTOs in `src-tauri` (also regenerated on every debug app start).
- `cd ui && pnpm typecheck`: TypeScript check. `cd ui && pnpm test`: Vitest (units + **no-dead-buttons crawler** against an in-memory fake backend in `ui/src/test/fakeBackend.ts`; add a fake for every new command, the type check enforces it; mark current-state controls with `aria-pressed`/`aria-current`). `just ci` runs Rust + UI checks.
Rust is installed via user-space rustup (`~/.cargo/bin`; add it to PATH). `just` recipes (see `justfile`):
- `cargo test --workspace` / `just test`: all tests (unit, proptest, insta snapshots)
- `just ci`: fmt check + clippy `-D warnings` + tests
- `cargo run -q -p synapse-cli -- scan <vault>` / `just scan <vault>`: vault health report
- `cargo run -q -p synapse-cli -- backlinks <vault> <note>`
- `cargo run -q -p synapse-cli -- parse <file.md>`: parser output as JSON
- `synapse index <vault> [--init] [--rebuild]`, `synapse search <vault> <words>`, `synapse tasks <vault> [--all] [--due D] [--in folder]`, `synapse unresolved <vault>` (index lives in `~/.local/share/synapse/vaults/<vault-id>/`)
- `--init` is required to turn a plain folder into a vault (it writes `.synapse/vault.json`, the only file Synapse adds)
- `synapse gen-vault <dir> --notes N [--seed S]` (synthetic vault), `synapse graph <vault> [--json f]` (graph timings), `just bench-graph` (1k/5k/20k graph benchmarks; vaults kept in `~/.cache/synapse-bench`)
- `synapse drive vaults` / `synapse drive link <vault-id> <dir> [--replace-state]` (copy a Drive vault into an empty folder, then `synapse sync <dir>`)
- `synapse drive login|status|logout` (refresh token in the OS keyring, account details in `~/.config/synapse/drive-account.json`), `synapse sync <vault> [--allow-mass-delete] [--every SECS] [--utc-offset MIN]`
- `synapse sync-sim --seed S --seeds N [--cas] [--devices D] [--steps K] [--calm]` / `just sync-sim 0 5000`: multi-device sync simulation; a failure prints the seed (`SYNAPSE_SIM_TRACE=100000` for the full trace)
- `cargo insta review`: review snapshot changes (needs `cargo install cargo-insta`)

## Conventions (planned)
- Rust: stable toolchain, `cargo fmt`, `clippy -D warnings`, `cargo nextest`, `insta` snapshots, `proptest` for invariants, `thiserror` in libraries / `anyhow` at edges, `tracing` for logs (no note content or secrets).
- TS: strict mode, Vitest, generated IPC bindings (no hand-written command types).
- Commits: conventional style; docs updated in the same change as the behaviour.

## Working process
Explore → Research → Design → Validate → Implement → Test → Document. Before each major implementation: explain the problem, solution, dependencies, trade-offs and acceptance criteria. Explain concepts to the user as they become relevant; they are learning these technologies.
