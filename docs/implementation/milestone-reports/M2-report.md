# M2 Milestone Report: Knowledge Organisation & Second Brain Structure

> Period: 2026-11-29 · Status: **accepted 2026-11-29** (G2/G3 diagnostics numbers still to record; carried into M3) · Commits `ebb0db8`…`47c4b7e` (23 commits)

## 1. Summary

M2's goal: *"Synapse organises my knowledge: projects, areas, tasks, decisions, and how it all connects."* Every M2 feature was built in small steps. After each step the user tried it in the app ("works", "looks good", "smooth on all three") before the next one started. M1's open gaps were closed in the first week: an automated dead-button crawler, daily-note auto-creation, and a crash-safety test.

On top of the planned scope, M2 got a **second-generation knowledge graph**. The user asked for "smooth and flowing like Obsidian, better than any other product", and the result was recorded as ADR-007. Benchmarks on synthetic 1k/5k/20k-note vaults found and fixed several performance problems in the indexer and search that would have hurt large vaults.

**Recommendation: accept M2.** Every acceptance criterion is met (§3). Two measurements carried over from M1 still need the user (§5, G2/G3). They take about two minutes in the app and are the only item outside the code.

## 2. What was built

| Area | Delivered |
|---|---|
| **Carry-overs (week 1)** | Vitest test suite, an in-memory fake backend checked against the real command types, and the **dead-button crawler** (G1). Daily note auto-created on the first open of the day (G4). A **150× SIGKILL-during-save crash test** with leftover temp-file cleanup (G3, kill-test part). Diagnostics for capture-window show time and typing latency (G2/G3, measurement tools). |
| **Typed notes & properties** | Properties (frontmatter) panel in the note view; edits change only that key and can be undone. Note types drive views, colours and filters. |
| **PARA** | **Projects:** list grouped by status; project page with objective, area, dates, open tasks, decisions, members and an **activity timeline**; status changes logged with dates. **Areas.** **Resources:** grouped by topic. **Archive:** finished projects with reactivate, inactive areas, `Archive/` notes. **A note can belong to several projects** (`projects:` links, a `project:` link, or the project folder). |
| **Tasks** | Vault-wide Tasks view: overdue / today / next 7 days / later / no date / done, filterable by project. Ticking a task edits exactly that line of its note (text-guarded, compare-and-swap). Clickable checkboxes in the editor and reading view. Recurrence (`🔁 every …`, `when done`) and ✅ completion dates, compatible with the Obsidian Tasks plugin. |
| **Decision Journal** | Structured template; statuses proposed / accepted / superseded / reversed / expired; review dates with a "due for review" list; supersede-with-new-decision chains (cycle-safe). |
| **Reading mode** | Rendered view (`Ctrl+E`) produced by the same Rust parser: callouts, tables, embeds, wikilinks, clickable tasks. Raw HTML is escaped. |
| **Templates** | `.synapse/templates/*.md` plus the Obsidian templates folder. Placeholders `{{title}}`, `{{date}}`, `{{date:FORMAT}}`, `{{time}}`, `{{weekday}}`, `{{prompt:Question\|default}}`. Values placed in properties are made YAML-safe and checked. Starter templates; templates are edited in the editor but never indexed as notes. |
| **Search** | BM25 full-text search with **filters** (type, folder, project, tag incl. nested tags, modified date) from the panel or typed into the box (`#tag`, `type:`, `in:`). Filters alone list matching notes. **Search everywhere** (`Ctrl+K`) covers note names, note text, open tasks, projects and commands. |
| **Knowledge graph v2** (ADR-007) | Physics (d3-force) runs in a Web Worker; WebGL rendering with PixiJS.<br>**Interaction:** springy drag (Shift pins), pan inertia, zoom toward the pointer, hover neighbourhood, click opens.<br>**Display:** labels that never overlap; colour by type / project / area / folder / tag / **topic cluster** (Louvain); forces panel with presets; smooth animated filtering; per-device layout cache.<br>**Insight:** **time-lapse**, **path finder**, and a **local mini-graph** beside each note.<br>Bundled Inter and JetBrains Mono fonts; colour-blind-safe palette. |
| **Home** | Default screen: today's note, inbox count, overdue / today / upcoming tasks (tick to complete), decisions due, active projects, recently edited notes. |
| **Journal** | Calendar (Monday-first, ISO weeks) with daily-note dots and an activity heatmap. Day / week / month views that gather daily notes with what was created, edited and completed. "On this day". |
| **Tooling** | `synapse gen-vault` (deterministic synthetic vaults), `synapse graph` (timings), `just bench-graph`, `pnpm bench:graph`. Public repository with a user README (github.com/rohan1769/synaps). |

Size: ≈ 11,000 lines of Rust (was ≈ 6,000 at M1) and ≈ 8,900 lines of TypeScript/TSX (was ≈ 2,600), excluding generated bindings.

## 3. Acceptance criteria (milestone-roadmap.md)

| Criterion | Status | Evidence |
|---|---|---|
| You organise real projects and areas | ✅ | The user created and used projects, areas, decisions and tasks on a copy of their vault; each step was verified in the app. |
| A note can belong to several projects | ✅ | `Index::projects_of` covers `projects:` links, a `project:` link and the project folder. Its tasks appear under every project (Tasks filter, Home); the note appears on each project page. Test: `a_note_can_belong_to_several_projects`. |
| Tasks link back to source lines; toggling updates the file | ✅ | Tasks view, Home, editor and reading view all edit the exact line, guarded by the task text and the file hash. Recurrence inserts the next occurrence. Tests in `synapse-markdown::tasks` and `para`; user-verified. |
| Decisions are navigable through supersession chains | ✅ | Chain view (cycle-safe, reverse links inferred). Tests in `decisions`; user-verified. |
| Keyword search < 100 ms at 10k notes | ✅ **3–73 ms at 20k notes** | `synapse search` on the synthetic 20k-note vault: plain words 36–55 ms, filters 3–21 ms; worst case (a word in nearly every note, plus filters) 73 ms. |
| The graph is navigable and filterable | ✅ | Graph v2. Filters by type, orphans and archive, plus colour-by and search. The user reported it **smooth on 1k, 5k and 20k-note vaults**. |
| **M1 gaps G1–G4 closed** | ✅ G1, G4 · ⚠️ G2/G3 numbers pending | See §5. The tools are built; two numbers need the user to read them in the app. |

## 4. Quality evidence

- **Tests:**
  - **133 Rust tests**: unit, integration, `proptest` invariants, an `insta` snapshot, and the 150-kill crash-safety test.
  - **58 UI tests**: pure logic (camera, picking, labels, forces, insight, dates, display, worker protocol), plus the **dead-button crawler** over **28 screens and states**, including the WebGL-only controls via a canvas stand-in.
  - clippy `-D warnings` and `cargo fmt` clean; TypeScript strict mode; production build passes.
- **New invariants under test:**
  - The fast physics forces match d3's exactly at θ=0 and within 5% under Barnes–Hut.
  - Search filters combine correctly; nested tags, project membership and folder boundaries are respected.
  - A template never produces a note with broken properties.
  - Saving a note re-resolves only its own links unless note names changed, with results identical to a full relink.
- **Performance at 20k notes** (`docs/implementation/spikes/graph-v2.md`):

  | Measure | Before | After |
  |---|---|---|
  | Full index | 47 s | 12 s (now linear) |
  | Refresh after editing one file | 549 ms | 252 ms |
  | Graph query | 2.3 s | 0.28 s |
  | Physics step | 208 ms | 47 ms |
  | First readable layout | 14.6 s | 3.3 s (1k notes: 0.38 s) |

  The idle graph does no GPU work.

### Bugs found during M2 (all fixed)
1. **Indexing grew with the square of the vault size, and every save paid for it.** `notes_fts.path` is an unindexed FTS5 column, so deleting a note's search row scanned the whole table. Fixed by schema V3, which deletes by key.
2. Every save and file-watcher refresh **re-resolved every link in the vault**.
3. Graph queries grew with the square of the vault size (derived project edges; project lookups per node).
4. **Flaky tests:** vault initialisation used a scratch directory shared by every test in the same process. Present since M1; found by running the suite in loops.
5. Graph v1 (sigma) drew nodes far too large, and a click didn't open the note. Both led to the v2 rewrite.
6. Recurrence edge cases (date anchor order, the `every weekday` rule).
7. Dead controls were caught before shipping: the size slider in the no-WebGL fallback, and clicking the selected day in the journal's week view (found by the crawler).
8. The bench recipe crashed on a closed pipe.

## 5. Gaps and carry-overs

| # | Gap | Status / plan |
|---|---|---|
| G1 | Automated UI tests and dead-button crawler | ✅ **Closed.** A Playwright / tauri-driver layer against the real app is still planned for M3, where sync needs two app instances. |
| G2 | Typing latency **on the real editor** (ADR-001 regression check) | ⚠️ **User action, about 1 min:** command palette → "Diagnostics: create 5,000-line test note" → "Diagnostics: measure typing latency" → type about 150 characters → read the result. |
| G3 | Capture window show time (< 300 ms) | ⚠️ **User action, about 30 s:** press Ctrl+Alt+Space a few times → command palette → "Diagnostics: capture window open time". The kill-during-save part is ✅ closed (150-kill test). |
| G4 | Daily note auto-created on first open of the day | ✅ **Closed.** |
| G5 | No CI | Repository now on GitHub. **Proposal:** a GitHub Actions workflow running `just ci` on Linux (and Windows, as a first cross-platform signal), early in M3. |
| G6 | Drive `drive.file` spike | Still pending. Needs the user's Google Cloud OAuth client (about 10 min). **Blocks M3's design confirmation, so it is now urgent.** |
| G7 | Verified on Linux / KDE Wayland only | CI on Windows (G5) plus a manual check on a second machine during M3. |
| G8 | Durable job queue | Unchanged: build in M5. |
| N1 | Journal "edited" uses each file's last-modified time: a note edited on Monday and again on Wednesday shows only on Wednesday | Accepted for M2. A device-local activity log could record every edit (M7 reviews would use it). |
| N2 | Home sections can't be hidden or reordered; no suggestions count | Recorded in known-limitations. Suggestions arrive with M5. |
| N3 | Topic clusters take ~0.4 s at 20k notes on the UI thread; the mini-graph takes ~0.25 s at 20k | Recorded. Move clustering into the worker if it shows up in practice. |

## 6. Deviations from the approved plan

- **Graph renderer:** sigma.js + ForceAtlas2 (in the M0 plan) was replaced by d3-force in a worker plus PixiJS (**ADR-007**, accepted). Reason: the user asked for a fluid, Obsidian-like graph, which sigma's offline layout couldn't give.
- **Design system:** bundled fonts and refreshed colour tokens were added (with ADR-007). M0 hadn't planned for this.
- **Index schema V3** (FTS row id) was added to fix the slowdown found by the benchmarks. It is derived data and refills itself; no user action is needed.
- **Reading mode** was promoted into M2. It was an overdue M1 requirement (FR-3) raised by the user.
- **Repository published** to GitHub at the user's request. History was rewritten before the first push: the Claude co-author trailer was removed, and the commit email was changed to the user's private GitHub address.

## 7. Proposal for M3: Google Drive Synchronisation (≈ 6 weeks)

**Before starting:** close G2/G3 (user, 2 min) and run the **G6 Drive spike** (user creates an OAuth client; I guide).

**Plan (from the roadmap):**
- **Week 1–2, simulation test harness first:** a fake Drive, scripted multi-device scenarios, and kill-at-random-points recovery.
- **The engine:** OAuth (PKCE loopback, keyring), Drive client, `RemoteProvider` trait, and the sync engine (scan → fetch → reconcile → plan → execute) with an intent journal.
- **Conflicts:** diff3 / union merge, conflict center, versions panel.
- **Safety:** guards for mass deletes and a missing root folder; import via the Picker; truthful sync status.
- **Also:** CI (G5).

**M3 acceptance (roadmap):**
- two installations stay consistent across offline edits;
- concurrent edits never silently lose data (property tests + scripted scenarios);
- an interrupted sync (kill -9) recovers;
- the guards fire;
- sync status is always truthful.

## 8. Decision requested

1. Run the two diagnostics (G2, G3) and share the numbers. I'll record them here.
2. Accept M2 with the carry-overs listed in §5.
3. Approve starting M3, beginning with the Drive spike and the sync simulation harness.
