# ADR-007: Graph rendering — d3-force simulation in a Web Worker + PixiJS, replacing sigma.js

- **Status:** Proposed (2026-11-29), awaiting approval
- **Supersedes:** the rendering choice in [ADR-006](ADR-006-knowledge-graph.md) ("sigma.js + graphology"). ADR-006's data model (SQLite property graph, origin-tagged edges) is unchanged.
- **Details:** [graph-v2-plan](../architecture/graph-v2-plan.md)

## Context
The v1 graph used sigma.js 4 with a one-shot ForceAtlas2 layout. The user's feedback: it feels static and heavy compared with Obsidian's live, springy graph. Sigma is excellent for static network visualisation, but continuous physics with spring-back dragging, animated filtering and custom label behaviour cut against its design. Sigma 4 also changed defaults (size units, events) we already tripped over.

## Decision
- **Simulation:** d3-force (ISC) running continuously in a **Web Worker**, with forces for links, many-body (Barnes–Hut), centring and collision. Positions are streamed to the UI thread as transferable typed arrays.
- **Rendering:** PixiJS v8 (MIT), with nodes and edges batched on the GPU, cached text labels with screen-space collision, and a custom camera with inertia.
- **Remove sigma.js and ForceAtlas2.** graphology stays only for algorithms (Louvain communities, shortest path; MIT).
- **Fonts:** bundle Inter and JetBrains Mono (OFL-1.1) via `@fontsource-variable/*`, so text looks identical on every OS and works offline.

## Alternatives considered
| Option | Why not |
|---|---|
| Keep sigma + run ForceAtlas2 continuously in its worker | FA2 is tuned for static layouts; dragging and spring-back feel stiff; label control is limited |
| react-force-graph / force-graph (Canvas/three.js) | Good defaults, but less control over batching, labels and transitions; 3D variant is gimmicky |
| Canvas 2D only | Simpler, but drops below 60 fps beyond ~2–3k nodes with labels |
| Cytoscape.js | Rich features, but slower for large graphs and not built for continuous physics |

## Consequences
- **+** An Obsidian-class live graph, smooth on large vaults, with full control over look and interaction. Physics never blocks the editor.
- **−** More code is ours (camera, picking, label collision), so it gets its own benchmarks and tests.
- **−** Bundle size: Pixi v8 is about 200 KB gzipped, lazy-loaded only when the graph opens, like sigma today.
