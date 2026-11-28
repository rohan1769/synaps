# Milestone Roadmap

> Status: **M0 draft for approval** · Durations assume one developer learning Rust/Tauri along the way, part of the time pairing with Claude Code. They are estimates to revisit at each milestone review, not commitments.

## Overview

```mermaid
gantt
  dateFormat YYYY-MM-DD
  axisFormat %b
  section Foundation
  M0 Research & architecture        :done, m0, 2026-11-28, 3w
  M1 Core workspace & capture       :m1, after m0, 7w
  M2 Organisation & structure       :m2, after m1, 6w
  section Platform
  M3 Google Drive sync              :m3, after m2, 6w
  M4 AI providers & assistant       :m4, after m3, 5w
  M5 Qdrant & semantic intelligence :m5, after m4, 5w
  section Intelligence
  M6 Ingestion & personal context   :m6, after m5, 6w
  M7 Reviews, maturity, packaging   :m7, after m6, 6w
```

Roughly **10–11 months** to M7. The order follows the brief. Two adjustments:
1. **External-folder sync works from M1** (Syncthing / rclone), so multi-device dogfooding starts long before M3.
2. **Risk spikes are front-loaded into M1** (editor latency on WebKitGTK, Wayland global shortcut, `drive.file` cross-device visibility, Qdrant sidecar), so no later milestone is blocked by a surprise.

Every milestone ends with: quality-gate run → milestone report → docs/CLAUDE.md updated → your approval before the next milestone starts.

---

## M1 — Core Workspace & Capture (≈ 7 weeks)

| Phase | Scope |
|---|---|
| **M1.0 Setup & spikes** (1 w) | Move repo to btrfs; toolchain; Cargo + pnpm workspace; CI skeleton; `just` recipes. **Spikes:** (a) CM6 typing latency on WebKitGTK/NVIDIA with a 5k-line note; (b) Wayland GlobalShortcuts portal via `ashpd` on KDE; (c) `drive.file` cross-device visibility script; (d) Qdrant binary as a supervised child |
| **M1.1 Core crates** (2 w) | `synapse-core`, `synapse-markdown` (lossless frontmatter, links, tasks, headings, block IDs), `synapse-vault` (atomic writes, watcher + reconciler, history store, path confinement), `synapse-index` (SQLite schema, migrations, links/backlinks/tags), `synapse-jobs`, `synapse-cli` (index, query, doctor) |
| **M1.2 App shell & editor** (2 w) | Tauri shell, typed IPC, routing, theme tokens, file tree, CM6 editor (live preview / source / reading), wikilink autocomplete, quick switcher, command palette, external-change handling |
| **M1.3 Capture & daily** (2 w) | Quick-capture window + global shortcut (portal on Wayland), Inbox view with processing actions, daily notes + templates, backlinks + unlinked mentions, attachments (paste/drag), file history UI, onboarding |

**Acceptance:** you can use Synapse as your daily note-taking and capture tool. Specifically:
- Capture via shortcut in < 300 ms visible; no capture is ever lost (kill-test during save).
- Inbox items keep timestamp + source and can be processed with every action listed in W2.
- Today's note auto-creates from a template.
- Links, backlinks and attachments work; renames update links after confirmation.
- External edits (vim, Obsidian) appear in < 2 s without clobbering unsaved edits.
- Obsidian compatibility fixture opens correctly. No dead buttons (E2E crawler).

## M2 — Knowledge Organisation & Second Brain Structure (≈ 6 weeks)

Scope: typed notes and the property editor; Projects / Areas / Resources / Archive views; project page; templates with variables; task parsing + task views with write-back; recurrence; Decision Journal (template, views, supersession chain); FTS5 search with filters + search-everywhere; knowledge graph (local + global, sigma.js) with origin/type filters; Home view; journal calendar and weekly/monthly aggregation; activity timeline.

**Acceptance:** you organise real projects and areas. A note can belong to several projects. Tasks link back to source lines and toggling updates the file. Decisions are navigable through supersession chains. Keyword search returns in < 100 ms at 10k notes. The graph is navigable and filterable.

## M3 — Google Drive Synchronisation (≈ 6 weeks)

Scope: OAuth (PKCE loopback, keyring), Drive client, `RemoteProvider` trait, the engine (scan/fetch/reconcile/plan/execute), intent journal, diff3 + union merge, conflict center, versions panel, guards, import via Picker, external-sync detection. **Simulation test harness built first (week 1–2).**

**Acceptance:** two installations (Linux + Windows, or two Linux users) stay consistent across offline edits; concurrent edits never silently lose data (property tests + scripted manual scenarios); interrupted sync (kill -9 at random points) recovers; mass-delete and missing-root guards fire; sync status is always truthful.

## M4 — AI Providers & Knowledge Assistant (≈ 5 weeks)

Scope: `ChatProvider` abstraction (Gemini, OpenAI, Anthropic) with streaming, tool calling and structured output; credentials in keyring; model configuration (models fetched dynamically); assistant panel with scopes; FTS5- and graph-based retrieval (semantic arrives in M5); citations; pre-send preview + egress log; Suggestions queue with diff-based approval; conversations + save-as-note; AI-assisted inbox triage and decision helpers.

**Acceptance:** you ask questions about a selected note or project and get answers with clickable, correct citations. Every outbound request appears in the egress log. No vault write happens without approval (tested, incl. injection fixtures). AI disabled ⇒ zero network calls.

## M5 — Semantic Intelligence & Qdrant (≈ 5 weeks)

Scope: Qdrant sidecar supervisor (loopback, API key, health, restart, orphan protection); `EmbeddingProvider` (local ONNX default + remote); heading-aware chunking; incremental embedding with cache; collection-per-model with alias cut-over; hybrid search (dense + sparse + FTS5, RRF fusion); optional reranker; semantic "Related" panel; RAG upgrade; AI link/concept suggestions; retrieval eval harness + labelled set.

**Acceptance:** retrieve by meaning without the exact words (eval: Recall@10 ≥ 0.85, MRR ≥ 0.6 on the labelled set); rebuild from empty matches incremental results; deleted notes vanish from results; re-indexing creates no duplicates; Qdrant unreachable from LAN; app stays usable if Qdrant dies.

## M6 — Document Ingestion & Personal Context (≈ 6 weeks)

Scope: `Extractor` trait; PDF, DOCX, XLSX, PPTX, HTML/web clipping, TXT; page/slide/sheet-level citations; OCR groundwork; source notes; personal-context store, extraction pipeline, Memory inbox and Context view; entity extraction + resolution suggestions; temporal queries.

**Acceptance:** questions are answered across document types with page-level citations. Context items always show sources and origin/verification state. Inferences are never presented as facts (prompt + UI tests). Every memory change is inspectable and reversible.

## M7 — Reviews, Intelligence & Product Maturity (≈ 6 weeks)

Scope: guided daily/weekly/monthly/quarterly reviews; project retrospectives and completion summaries; forgotten-idea, inactive-project and decision-due discovery; recommendations; performance work at 50k notes; security test pass; packaging (AppImage/deb/AUR, MSI/NSIS, signed dmg) + updater; cross-platform validation; backup/export; extension architecture groundwork; full documentation.

**Acceptance:** weekly reviews surface relevant, cited material and neglected items. Release builds install and run on all three OSes. Security checklist passes. Recovery guide procedures verified.

---

## Deferred by user decision
- **Screenshot capture from the capture window** (XDG Screenshot portal on Wayland via `ashpd`; Windows/macOS later). Requested 2026-11-28, deferred: "we will do screenshot later". Attaching/pasting/dropping images works today.

## Post-M7 candidates
Mobile capture app (Tauri mobile / native; vector store via `VectorStore` trait), browser clipper extension, Ollama/local chat, audio transcription (whisper), E2EE sync option, additional sync providers, extension API, RDF/JSON-LD export.

## Risk register

| # | Risk | Likelihood | Impact | Mitigation |
|---|---|---|---|---|
| R1 | Sync bug loses user data | Med | **Critical** | Simulation + property tests first; guards; version store; never hard-delete; beta label; two-device dogfooding before trust |
| R2 | WebKitGTK performance/rendering on NVIDIA+Wayland | Med | High | M1.0 spike with exit criterion (ADR-001); env workarounds; Electron fallback keeps Rust core |
| R3 | `drive.file` not visible cross-device | Low-Med | High | M1.0 spike; fallbacks: BYO OAuth client with `drive` scope, or external-sync mode |
| R4 | Wayland global shortcut unavailable | Med | Med | Portal via `ashpd`; `synapse --capture` CLI bindable in KDE; tray icon |
| R5 | Scope creep (it's a huge vision) | High | High | Milestone gates; non-goals list; "no control ships before it works" |
| R6 | AI cost / privacy surprises | Med | Med | Local embeddings default; cost estimates before bulk ops; egress log; budgets |
| R7 | Prompt injection via ingested content | Med | Med | Read-only tools; approval-gated writes; delimiting; adversarial fixtures |
| R8 | Wrong AI inferences pollute personal context | Med | High | Suggest-only; provenance; verification states; easy retraction |
| R9 | Rust/Tauri learning curve slows delivery | High | Med | Small crates; CLI-first development; explain-as-we-go; realistic estimates |
| R10 | Qdrant resource use on laptops / sidecar packaging (signing on macOS) | Med | Med | on-disk vectors + quantisation; small default model; signing pipeline in M7 |
| R11 | Model/API churn (provider models, Qdrant API) | High | Low-Med | Dynamic model lists; pinned versions; provider abstraction; contract tests |
| R12 | Licence contamination from AGPL references | Low | High | Learn-only rule; `cargo deny` licence policy; embedding-model allow-list |
| R13 | Obsidian compatibility drift (e.g. Bases, new syntax) | Med | Low | Compatibility fixture vault; parse-and-preserve unknown syntax |
