# Graph v2: a living knowledge graph (plan)

> Status: **proposed 2026-11-29**, awaiting approval · Supersedes the renderer choice in ADR-006 via [ADR-007](../decisions/ADR-007-graph-renderer.md) · Data layer (`synapse-index::graph`) is unchanged.

## 1. Why v2

User feedback on v1 (sigma.js + one-shot ForceAtlas2):
- **It feels static.** The layout is computed once and frozen. Obsidian's graph is a *live* physics simulation: nodes drift into place, spring back when dragged, and the whole graph breathes when you change filters.
- **It's visually heavy.** Node sizing, colours and labels weren't designed; fonts don't match the app.
- Opening a note on click didn't work as expected (fixed in `d3b77bc`).

Goal: **the best graph experience in any PKM tool**: as fluid as Obsidian, and more useful because it understands Synapse's structure (projects, areas, decisions, tasks, time, and later AI-suggested links).

## 2. What "better than any other product" means (concrete)

| Capability | Obsidian | Logseq / others | Synapse v2 |
|---|---|---|---|
| Live, springy physics; drag nodes | ✅ | partial | ✅ d3-force in a Web Worker, 60 fps |
| Smooth zoom/pan with inertia | ✅ | partial | ✅ |
| Animated transitions when filtering / changing depth | ❌ (jumps) | ❌ | ✅ nodes fade/grow in and out, no layout jumps |
| Readable labels at every zoom (no overlaps) | partial | ❌ | ✅ zoom-aware, collision-avoiding labels with halos |
| Meaningful colour groups | manual queries | ❌ | ✅ by type / project / area / folder / tag, with legend |
| Understands structure | links only | links only | ✅ explicit vs derived vs (M5) AI-suggested edges, styled differently |
| Forces panel (repel, link distance, gravity) | ✅ | ❌ | ✅ + presets ("Compact", "Spacious", "Clusters") |
| **Time-lapse**: watch the vault grow | ✅ basic | ❌ | ✅ scrub by date range; see a project's notes appear over time |
| **Path between two notes** | ❌ | ❌ | ✅ shortest-path highlight ("how is X related to Y?") |
| **Clusters** | ❌ | ❌ | ✅ community detection (Louvain) labels topic clusters |
| Stable layout between sessions | ❌ (re-simulates) | ❌ | ✅ positions cached per device (derived data, never synced) |
| Local graph beside the note | ✅ | ✅ | ✅ live mini-graph in the right panel |
| Accessible alternative | ❌ | ❌ | ✅ Connections list + keyboard navigation of nodes |

## 3. Architecture

```mermaid
flowchart LR
  IDX[(SQLite index)] -->|graph_global / graph_local| UI[GraphView]
  UI -->|nodes, edges, forces| W[Web Worker: d3-force simulation]
  W -->|positions Float32Array, ~60/s| R[PixiJS v8 WebGL renderer]
  R -->|pointer events| UI
  UI -->|drag: fx/fy, reheat| W
  UI <-->|cached positions| LS[(device-local cache)]
```

- **Simulation: d3-force (ISC)** in a **Web Worker**, so physics never blocks typing or rendering. It uses forces for link springs, many-body repulsion (Barnes–Hut), centring and collision. Alpha decay settles the graph, and interaction "reheats" it, which is what gives the Obsidian feel. Positions are streamed as a transferable `Float32Array`.
- **Renderer: PixiJS v8 (MIT)**, a GPU-accelerated 2D scene graph:
  - nodes as instanced circles;
  - edges as one batched line mesh;
  - labels as cached text with halos, culled by zoom level and screen-space collision.

  Target: 60 fps at 5k nodes / 10k edges on the dev GTX 1050 Ti.
- **Camera:** our own pan/zoom with inertia and smooth animated `focus(node)` transitions.
- **Fallback:** without WebGL, the existing list + Connections panel (already built).
- **sigma.js is removed** (see ADR-007).

## 4. Visual design (fonts & colours, app-wide)

- **Fonts (bundled, offline, OFL-licensed):** **Inter** (variable) for the UI and reading mode; **JetBrains Mono** (variable) for the editor and code. Today the app relies on whatever system font is installed, which renders differently per OS.
- **Colour system:** one token set for light and dark, defined once and used by both the app and the graph:
  - Neutral greys tuned for long reading (warm-neutral background, softer contrast for secondary text).
  - Accent: a single calm blue for interactive elements and focus.
  - **Graph categorical palette:** 8 hues, colour-blind-safe (Okabe–Ito-derived), checked for contrast against both backgrounds. Types are always shown in a legend, never by colour alone (the shape/label carries meaning too).
  - Edges are very low contrast by default (structure, not noise); the hovered neighbourhood lights up in the accent colour, and everything else fades to ~15%.
- **Graph aesthetics:**
  - soft node glow on hover;
  - labels fade in by zoom;
  - curved edges optional;
  - a subtle background (dot grid in light mode, radial vignette in dark mode);
  - all motion respects "reduce motion" (transitions off, physics settles instantly).

## 5. Interaction model

| Action | Result |
|---|---|
| Hover node | Neighbourhood highlighted, others fade; Connections panel shows the node |
| Click node | Open the note (Obsidian behaviour) |
| Drag node | Node follows the pointer, neighbours spring along; release lets it settle (Shift = pin in place) |
| Scroll / pinch | Smooth zoom toward the pointer |
| Drag background | Pan with inertia |
| Search box | Matches pulse and are labelled; Enter flies the camera to the best match |
| Right-click node | Menu: Open, Focus (local graph), Path from here…, Pin/unpin, Reveal in files |
| Keyboard | Tab cycles nodes in order of importance, Enter opens, arrows move between neighbours |

## 6. Phases & acceptance criteria

| Phase | Scope | Accept when |
|---|---|---|
| **G-A Engine** (≈ 1 wk) | Worker simulation + Pixi renderer + camera + drag/hover/click; replace sigma; reduced-motion | 60 fps at 2k nodes on the dev machine (built-in FPS meter); first readable layout < 1 s for 1k nodes; click opens note; drag feels springy (user sign-off) |
| **G-B Design** (≈ 3 d) | Bundled fonts app-wide, colour tokens, graph palette + legend, label collision/halo, background, transitions | No overlapping labels at any zoom in the fixture vault; WCAG AA contrast for text in both themes; user sign-off on look |
| **G-C Controls** (≈ 3 d) | Forces panel + presets, colour-by (type/project/area/folder/tag), filters with animated transitions, cached positions | Filter changes animate without layout jumps; reopening the graph restores the previous layout |
| **G-D Insight** (≈ 4 d) | Time-lapse scrubber, shortest path, Louvain clusters with labels, local mini-graph in the note's right panel | Path between two fixture notes highlighted correctly; time-lapse plays smoothly; clusters labelled |
| **G-E Quality** (≈ 2 d) | Benchmarks (1k/5k/20k synthetic vaults), worker unit tests, crawler coverage, docs | Benchmarks recorded in `docs/implementation/spikes/graph-v2.md`; all tests green |

Total ≈ 3 weeks inside M2. The rest of M2 (Home, search filters, templates, journal calendar) follows, or interleaves if preferred.

## 7. Risks

| Risk | Mitigation |
|---|---|
| WebGL quirks on WebKitGTK/NVIDIA | Pixi falls back to its Canvas renderer, then to our list view; FPS meter to diagnose |
| Large vaults (20k+ notes) | Barnes–Hut repulsion, label culling, edge LOD (hide derived edges when zoomed out), cap animated nodes |
| Physics "jitter" | Tuned alpha/velocity decay, collision force, positions cached so the graph starts settled |
| Scope creep | Phases are independent; each ships behind the previous one |
