# Graph v2 benchmarks (G-E)

> Plan: `docs/architecture/graph-v2-plan.md` §6 · ADR-007 · Machine: Intel i5-10400 (6C/12T), 32 GB, CachyOS, NVIDIA GTX 1050 Ti (legacy 580 driver) · Rust 1.100 release build · UI numbers in Node 24 (V8) · 2026-11-29

## How to run

```sh
just bench-graph                      # 1k / 5k / 20k notes (vaults cached in ~/.cache/synapse-bench)
just bench-graph ~/.cache/synapse-bench "2000"
```

1. `synapse gen-vault <dir> --notes N` writes a deterministic synthetic vault (`crates/synapse-cli/src/synth.rs`). It is shaped like a real one:
   - topic clusters;
   - links that mostly stay inside a topic and prefer already-popular notes, which gives hubs (power-law degrees);
   - projects with folder members and `project:` links, areas, decisions, one daily note per day, tags, tasks;
   - creation dates over two years;
   - no unresolved links.
2. `synapse index` builds the index, then `synapse graph <vault> --json` times the graph queries and writes the exact payload the app receives.
3. `pnpm bench:graph` (`ui/bench/graph.bench.ts`) loads those payloads and times the UI's CPU work. It covers parsing, preparation, physics, picking, labels, clusters, path, legend and time-lapse range.

GPU rendering can only be measured in the app: open a generated vault and read the graph's FPS readout.

## Results

### Backend (Rust, release)

| | 1k | 5k | 20k |
|---|---:|---:|---:|
| Graph size (nodes / edges) | 1,000 / 3,150 | 5,000 / 16,093 | 20,000 / 64,692 |
| `global_graph` before → **after** | 44 → **9.5 ms** | 280 → **59 ms** | 2,345 → **282 ms** |
| `local_graph` depth 2 around the biggest hub | 27 → **8.5 ms** | 190 → **51 ms** | 1,784 → **245 ms** |
| JSON payload / serialise | 0.66 MB / 0.8 ms | 3.4 MB / 4.9 ms | 13.6 MB / 19 ms |
| Full index from scratch, before → **after** | 0.65 → **0.55 s** | 5.3 → **3.0 s** | 47 → **12 s** |
| Refresh after editing 1 file, before → **after** | 32 → **19 ms** | 133 → **73 ms** | 549 → **252 ms** |

### UI (CPU side)

| | 1k | 5k | 20k |
|---|---:|---:|---:|
| `JSON.parse` + `prepareGraph` | 5 ms | 22 ms | 82 ms |
| Physics step, before → **after** | 5.6 → **2.0 ms** | 35 → **9.3 ms** | 208 → **47 ms** |
| First readable layout, before → **after** | 1.1 → **0.38 s** | 2.5 → **1.1 s** | 14.6 → **3.3 s** |
| Fully settled (simulation stops), before → **after** | 4.8 → **4.1 s** | 10.6 → **4.8 s** | 62 → **14 s** |
| Frame JS without Pixi (project nodes + 3 edge passes) | 0.2 ms | 0.3 ms | 1.1 ms |
| Pick node under the pointer | 0.1 ms | 0.1 ms | 0.4 ms |
| Label placement, every on-screen node a candidate | 0.7 ms | 1.7 ms | 4.6 ms |
| Topic clusters (Louvain) | 30 ms (6) | 91 ms (33) | 370 ms (129) |
| Shortest path | 1 ms | 3 ms | 14 ms |

How the metrics are defined:
- **Readable:** d3's alpha < 0.2, meaning the large-scale structure has formed.
- **Settled:** alpha < alphaMin, after which the worker stops and uses no CPU.
- The worker steps at most every 16 ms, and back to back when a step takes longer. During warm-up it runs up to three steps per frame within an 8 ms budget.

### In the app (to be filled in by the user: graph FPS readout)

| Vault | Idle | Panning / zooming | Dragging a node |
|---|---|---|---|
| Own vault | smooth (G-A sign-off) | | |
| 1k (`~/.cache/synapse-bench/v1000`) | | | |
| 5k | | | |
| 20k | | | |

## What the benchmarks found, and the fixes

1. **Graph queries grew with the square of the vault size.**
   - *Cause:* two parts.
     - Derived project-folder edges ran one unindexed `LIKE` scan per project and checked "is there an explicit link?" by walking every edge seen so far.
     - `annotate_groups` ran `project_of` (up to six queries) for every node.
   - *Fix:* one pass over the paths with hash lookups, and project membership from three bulk queries with the same precedence rules. **8× faster at 20k.**
2. **Indexing grew with the square of the vault size, and every save paid for it.**
   - *Cause:* `notes_fts.path` is an UNINDEXED FTS5 column, so `DELETE FROM notes_fts WHERE path = ?` scanned the whole search table for every indexed note.
   - *Fix:* schema V3 stores each note's FTS rowid (`documents.fts_rowid`) and deletes by key. The migration recreates the search table and marks notes stale, so it refills itself on the next refresh. **4× faster full index at 20k; linear now.**
3. **Every save and every watcher refresh re-resolved every link in the vault** (65k UPDATEs at 20k notes).
   - *Fix:* when the set of note names is unchanged (no file added or removed, aliases unchanged), only the edited notes' own links are re-resolved.
   - Indexed state is also read in one query instead of one per file.
   - Both rules are covered by tests.
4. **Physics was dominated by d3's object-based quadtree:** about 140 ms repulsion and 50 ms collision per step at 20k.
   - *Fix:* `ui/src/graph/forces.ts` keeps d3's exact force formulas, so the feel and tuning are unchanged, but runs on flat typed arrays.
     - Repulsion: Barnes–Hut over an index-partitioned quadtree.
     - Collision: a uniform grid with a 3×3 neighbourhood check.
   - Tests prove repulsion matches d3 exactly at θ=0 and within 5% under Barnes–Hut, and collision resolves overlaps as well as d3's.
   - **4.4× faster at 20k.**
5. **Rendering work when nothing changes.**
   - The renderer now skips a frame entirely when nothing it depends on changed: camera, positions, focus, colours, filters, theme and fades.
   - The camera snaps to its target when close, so a still graph does no GPU work.
   - Edges with both ends beyond the same side of the view are culled.
6. **Flaky tests (unrelated, found while running the suite in loops).** Vault initialisation used a scratch directory named only by the process id, so tests initialising vaults in parallel deleted each other's directory. It now has a per-call sequence number.

## Acceptance (plan §6)

| Criterion | Status |
|---|---|
| First readable layout < 1 s for 1k nodes | **0.38 s** ✅ |
| 60 fps at 2k nodes on the dev machine | Smooth per the user's G-A sign-off; FPS table above for the user to fill in |
| Benchmarks recorded; all tests green | ✅ (Rust workspace, 43 UI tests including worker protocol, fast-force parity and WebGL-control crawler scenarios) |

## Known limits / next steps
- **Topic clusters at 20k take about 0.4 s on the UI thread**, once, when "Topic cluster" colouring is chosen. Move it into the worker if it shows up in practice.
- **`local_graph` builds the full edge list** (about 0.25 s at 20k). It is fine for the mini-graph, which loads asynchronously; a frontier-based query would make it O(neighbourhood).
- **The physics numbers come from V8.** The app runs JavaScriptCore (WebKitGTK), whose numbers may differ; the in-app FPS readout is the reference.
- **At 20k the full layout takes about 14 s to settle** after about 3 s of warm-up. After the first time, the per-device layout cache starts the graph nearly settled.
