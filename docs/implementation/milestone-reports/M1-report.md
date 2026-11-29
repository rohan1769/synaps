# M1 Milestone Report: Core Workspace & Capture

> Period: 2026-11-28 · Status: **accepted 2026-11-29** (gaps G1–G8 carried into M2) · Commits `856cbe9`…`614fa55` (21 commits)

## 1. Summary

M1's goal was: *"I can use Synapse as a reliable daily note-taking and capture tool."* The user has exercised every M1 workflow on a copy of a real Obsidian vault: open a vault, browse, edit with autosave, links and backlinks, rename/move with link updates, delete, history and restore, attachments, global quick capture (including images), Inbox processing, daily notes and search. All reported problems were fixed and re-verified.

**Recommendation: accept M1, with the gaps in §5 carried into M2 as explicit work items.** The main gaps are no automated UI tests yet and two unmeasured performance numbers. None of them blocks daily use; all of them must close before M2 is accepted.

## 2. What was built

| Area | Delivered |
|---|---|
| **M1.0 Setup & risk spikes** | Repo moved to btrfs; Rust (user-space rustup) + Tauri prerequisites; Cargo + pnpm workspaces; `justfile`. Spikes: editor latency ✅, Wayland global shortcut ✅, Qdrant sidecar ✅ (tuned config adopted), Drive `drive.file` ⏳ (needs the user's Google Cloud client) |
| **M1.1 Core crates** | `synapse-core` (ULID/UUIDv5 IDs, confined NFC `VaultPath`, BLAKE3), `synapse-markdown` (lossless frontmatter + surgical edits, Obsidian-compatible parser, link resolver, link rewriter), `synapse-vault` (atomic compare-and-swap writes, history store, trash deletes, reconciliation scanner, watcher), `synapse-index` (SQLite WAL + FTS5, backlinks, tasks, search, `VaultSession`, rename/delete/attachment ops, capture/inbox/daily), `synapse-cli` |
| **M1.2 App shell & editor** | Tauri 2 shell with typed IPC (tauri-specta); React 19 + Zustand UI; vault open/init flow; file tree; CodeMirror 6 editor with live preview, `[[` autocomplete, Ctrl+click links; autosave with conflict banner; outside-edit reload; search; backlinks; rename/move with link-update preview; delete; history/restore; quick switcher (Ctrl+O); command palette (Ctrl+P); attachments (paste, drag & drop, inline previews, image viewer) |
| **M1.3 Capture & daily** | Capture window via Ctrl+Alt+Space (XDG portal on Wayland, plugin elsewhere, `--capture` via single-instance); text, task, link and image captures; offline spool; Inbox view with one-key processing (open / move / task / merge / archive / delete); daily notes from a built-in or user template, with prev/next/today; Today (Ctrl+T) and Inbox (Ctrl+I) |

Size: ≈ 6,000 lines of Rust and ≈ 2,600 lines of TypeScript/TSX (excluding generated bindings).

## 3. Acceptance criteria (from milestone-roadmap.md)

| Criterion | Status | Evidence |
|---|---|---|
| Capture via shortcut, window visible < 300 ms | ✅ works · ⚠️ timing **not measured** | User-verified on KDE Wayland; portal binding 5/5 in spike. Window is pre-created hidden, so showing it is cheap, but no number recorded. |
| No capture is ever lost (kill-test during save) | ✅ by design · ⚠️ **kill-test not run** | Atomic temp+fsync+rename and never-overwrite tests; offline spool; history before every overwrite. A deliberate kill-during-save test is still to do. |
| Inbox items keep timestamp + source; every processing action works | ✅ | `journal` tests (capture metadata, task/merge/move/archive); user-verified, including images |
| Today's note auto-creates from a template | ⚠️ **partial** | Created from a template on Ctrl+T/Today and when a task is added. **Not** created automatically on first app open of the day (FR-16) → M2 item |
| Links, backlinks, attachments; renames update links after confirmation | ✅ | `ops` tests (all link forms, code untouched, ambiguity rule, concurrent-edit safety); user-verified |
| Outside edits appear < 2 s without clobbering unsaved edits | ✅ | Watcher (400 ms debounce) + compare-and-swap + conflict banner; user-verified with Kate/Obsidian |
| Obsidian compatibility fixture opens correctly | ✅ | `fixtures/obsidian-compat` + snapshot test; user's real Obsidian vault copy |
| No dead buttons (E2E crawler) | ❌ **not implemented** | Controls were reviewed manually and unfinished features are not rendered (e.g. non-image attachments aren't clickable), but there is no automated crawler yet → M2 item |

## 4. Quality evidence

- **89 Rust tests** (unit, integration, property-based via `proptest`, and an `insta` snapshot), clippy `-D warnings` clean, `cargo fmt` clean.
- Key invariants tested:
  - rebuilding the index from scratch is identical to incremental indexing;
  - indexing is idempotent;
  - frontmatter edits never change other keys or the body;
  - paths can't escape the vault (symlinks included);
  - renames never overwrite notes edited in between;
  - attachments never overwrite existing files.
- TypeScript strict-mode type check and Vite production build pass.
- **Measured performance (spikes):**
  - Editor: every keystroke shown within one frame at 60 Hz on a 5k-line note (p95 16 ms, max 17 ms), 0 dropped scroll frames.
  - Qdrant (tuned): about 245 MB owned memory at 200k chunks; query p95 ≤ 7 ms.
  - Index: incremental re-index with no changes takes about 5 ms on the fixture vault.

### Bugs found during M1 (all fixed, most with regression tests)
1. Whitespace-only path segments were accepted (found by a property test).
2. The watcher reported events for ignored folders such as `.obsidian` (folder-level events).
3. Scan results came out in filesystem order instead of a deterministic order.
4. **Relative `../` Markdown links never resolved** (they were missing from backlinks and the index).
5. Renames wrote ambiguous short `[[Name]]` links when the name existed elsewhere.
6. Pasted screenshots were dropped in the capture window. Root causes: no image handling in the capture window; WebKitGTK exposes no clipboard image data; no drag & drop there; the file picker opened behind the always-on-top window.
7. **Inbox refresh was delayed**: files Synapse indexed itself produced no change event.

## 5. Gaps and carry-overs (proposed as M2 work items)

| # | Gap | Why it matters | Plan |
|---|---|---|---|
| G1 | **No automated UI tests** (no Vitest, no E2E, no dead-button crawler) | Every UI bug in M1 was found manually by the user | M2 week 1: Vitest for stores and editor extensions; Playwright with mocked IPC; dead-button crawler |
| G2 | Editor latency **not re-measured on the real editor** (live preview + autocomplete + image widgets) | ADR-001 regression check | Run Diagnostics → typing latency (built in) and record it |
| G3 | Capture window show-time and kill-during-save test not measured | M1 acceptance evidence | Scripted measurement + fault-injection test |
| G4 | Daily note not auto-created on first open of the day | FR-16 | Small change at app start (opt-out setting) |
| G5 | No CI | Regressions caught late | `just ci` exists locally; add GitHub Actions once a remote exists |
| G6 | Drive `drive.file` spike pending | Blocks M3 design confirmation | Needs the user's Google Cloud OAuth client (≈ 10 min); not urgent until M3 |
| G7 | Only verified on Linux/KDE Wayland | Windows/macOS/X11 shortcut and rendering untested | Before M3 (sync needs two devices anyway) |
| G8 | Durable job queue (`synapse-jobs`) not built | Not needed yet: indexing is synchronous and fast | Build in M5 when embeddings need retries |

## 6. Deviations from the approved plan

- **ADR-001 exit criterion restated** to "keystroke presented within one frame interval" (the original p95 < 16 ms was mis-specified for a vsync-quantised metric). Recorded in the ADR.
- **Qdrant**: the proposed "low-memory" profile measured worse and was rejected. Adopted instead: default collections + 2 HTTP workers + 2 search threads + paced upserts + lazy start. ADR-004 consequences and the PRD memory NFR were updated.
- **`VaultSession` lives in `synapse-index`**: the CLI and app share one open/refresh path, so no extra crate was created.
- **Screenshot capture by Synapse itself** (via the XDG Screenshot portal) was proposed and **deferred by the user**. Attaching, pasting and dropping images works.
- `tauri-specta` is still a release candidate and is pinned exactly; it is a known dependency risk.

## 7. Proposal for M2: Knowledge Organisation & Second Brain Structure (≈ 6 weeks)

**Week 1, carry-overs first:** G1 (UI test harness + dead-button crawler), G2–G4.

**Then the planned M2 scope:**
- typed notes and a properties editor;
- Projects / Areas / Resources / Archive views and the project page;
- templates with variables;
- task parsing → task views with write-back (toggle in a view edits the source line) and recurrence;
- Decision Journal (template, views, supersession chain);
- search filters and search-everywhere;
- knowledge graph (local + global, sigma.js) with type/origin filters;
- Home view; journal calendar and weekly/monthly views; activity timeline.

**M2 acceptance (from the roadmap):** real projects and areas are organised in Synapse; notes can belong to several projects; tasks link back to their source lines and toggling updates the file; decisions are navigable through supersession chains; keyword search < 100 ms at 10k notes; the graph is navigable and filterable; **plus** G1–G4 closed.

## 8. Decision requested

1. Accept M1 with gaps G1–G8 carried forward as listed.
2. Approve starting M2 with the carry-over week first.
