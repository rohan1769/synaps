# Project Synapse: M0 Summary & Approval Checklist

> 2026-11-28 · Milestone M0 (Research, Product Definition & Architecture) · **Approved 2026-11-28**. ADR-003 remains conditional on the `drive.file` spike.

## 1. Executive summary

Synapse is designed as **personal knowledge infrastructure**: a plain folder of Markdown files you own, plus a set of disposable, device-local "intelligence" layers built on top of it.

The design follows one rule:

> **What you author or confirm becomes Markdown (synced through Google Drive).
> What the machine derives lives in SQLite and Qdrant on each device and can be rebuilt at any time.
> What you reject goes into a tiny per-device log, so it isn't suggested again.**

Everything else follows from it:
- **Capture never blocks.** One file per inbox capture; organisation happens later in reviews.
- **PARA is supported without being enforced.** Type and membership come from frontmatter, and folders are only defaults.
- **Projects, areas, decisions, reviews, personal context items and tasks are typed Markdown notes.** The vault opens in Obsidian.
- **AI suggests and never acts on its own.** Every change is a reviewable diff with evidence. Personal context items carry provenance, validity dates and an origin/verification state, so inferences are never shown as facts.
- **Search is hybrid.** SQLite FTS5 handles keywords, local Qdrant handles meaning, and Rust fuses the two (RRF). Embeddings are local by default, so semantic search works offline and nothing leaves the machine.
- **Sync is a three-way, hash-based engine with a crash-safe journal.** Edits beat deletes, sync never hard-deletes, and conflicts are preserved. It uses the non-sensitive `drive.file` scope, so no Google security audit is needed.

The research confirmed the preset directions (Tauri 2, SQLite, Qdrant, Drive, PARA) and surfaced the risks worth knowing now:

| # | Finding | Impact on plan |
|---|---|---|
| 1 | **Global shortcuts don't work on Wayland** through Tauri's plugin (it is X11-only on Linux) | Quick capture uses the XDG GlobalShortcuts portal (KDE supports it) plus a `synapse --capture` command |
| 2 | **WebKitGTK + NVIDIA + Wayland** has known blank-window and lag issues. Your GTX 1050 Ti is on NVIDIA's legacy 580 driver. | Conditional workarounds; an editor-latency spike with an Electron fallback criterion (ADR-001) |
| 3 | **Google Drive v3 has no conditional writes** and keeps file revisions for only about 30 days | The engine emulates compare-and-swap; version history is stored locally |
| 4 | **`drive.file` can't see files added to the folder outside Synapse**, and cross-device visibility is not explicitly documented by Google | "Import from Drive" via the Picker; a **blocker spike** runs early in M1 |
| 5 | **Qdrant's defaults are unsafe for a desktop app** (binds 0.0.0.0, telemetry on, CORS on). Tauri doesn't kill sidecar processes on exit. | Own config and own process supervisor |
| 6 | **Licence traps:** jina models are non-commercial, the `html2md` crate is GPL, MuPDF is AGPL, ocrs weights are CC-BY-SA, EmbeddingGemma uses custom Gemma terms, and many PKM apps are AGPL | Model allow-list, `cargo deny`, learn-only rule for AGPL code |
| 7 | **The repo sits on an NTFS partition** | Move to btrfs `~/dev/synapse` before writing code |

## 2. Deliverables index

| Requested deliverable | Document |
|---|---|
| Executive summary | this file |
| Product requirements document | [product/product-requirements.md](product/product-requirements.md) |
| Second Brain workflow design | [product/second-brain-workflows.md](product/second-brain-workflows.md) |
| Information architecture | [product/information-architecture.md](product/information-architecture.md) |
| UX wireframes | [product/ux-design.md](product/ux-design.md) |
| Product ecosystem / competitor analysis | [research/competitor-analysis.md](research/competitor-analysis.md) |
| Obsidian feature inventory, methodology assessment | [research/feature-inventory.md](research/feature-inventory.md) |
| Licensing review | [research/licensing-review.md](research/licensing-review.md) |
| Recommended technology stack | [research/technology-evaluation.md](research/technology-evaluation.md) |
| System architecture | [architecture/system-architecture.md](architecture/system-architecture.md) |
| Data model | [architecture/data-model.md](architecture/data-model.md) |
| Synchronisation architecture | [architecture/sync-architecture.md](architecture/sync-architecture.md) (+ [research](research/google-drive-sync-research.md)) |
| Qdrant & embedding architecture | [architecture/qdrant-architecture.md](architecture/qdrant-architecture.md), [architecture/embedding-pipeline.md](architecture/embedding-pipeline.md) (+ [research](research/semantic-ai-research.md)) |
| Knowledge graph design | [architecture/knowledge-graph.md](architecture/knowledge-graph.md) |
| Personal context model | [architecture/personal-context.md](architecture/personal-context.md) |
| AI/RAG architecture | [architecture/ai-architecture.md](architecture/ai-architecture.md) |
| Document ingestion design | [architecture/ingestion-pipeline.md](architecture/ingestion-pipeline.md) |
| Security architecture | [architecture/security-architecture.md](architecture/security-architecture.md) |
| Architecture decision records | [decisions/](decisions/): ADR-001 … ADR-006 |
| Risks and mitigations | [implementation/milestone-roadmap.md § Risk register](implementation/milestone-roadmap.md#risk-register) |
| Milestone roadmap + acceptance criteria | [implementation/milestone-roadmap.md](implementation/milestone-roadmap.md) |
| Testing strategy / quality gates | [implementation/testing-strategy.md](implementation/testing-strategy.md) |
| Dev environment & deployment | [implementation/deployment-guide.md](implementation/deployment-guide.md) |
| Recovery guide | [implementation/recovery-guide.md](implementation/recovery-guide.md) |
| Known limitations & open questions | [implementation/known-limitations.md](implementation/known-limitations.md) |

## 3. Recommended stack (one line each)

Tauri 2.12 · Rust workspace of Tauri-independent crates · React 19 + TS + Vite + pnpm · Zustand + TanStack Query/Virtual · Radix/shadcn · CodeMirror 6 with custom live preview · comrak (Rust, the only semantic Markdown parser) · rusqlite (bundled, WAL, FTS5) + rusqlite_migration · notify plus a reconciliation scan · keyring (Argon2id-encrypted file fallback) · sigma.js + graphology · Qdrant 1.20 sidecar + qdrant-client · fastembed (local ONNX embeddings) · own LLM traits over reqwest/SSE · oauth2 + a thin Drive client + diffy (3-way merge) + backon · pdfium-render, calamine, quick-xml, dom_smoothie + htmd · nextest, insta, proptest, Vitest, Playwright, tauri-driver.

## 4. Decisions for you to approve

1. **ADR-001** Tauri 2 (with an Electron fallback criterion after the M1 editor spike)
2. **ADR-002** Storage model: four tiers, one file per inbox capture and per context item, ULID `id` in frontmatter, Obsidian Tasks syntax
3. **ADR-003** Built-in Drive sync with the `drive.file` scope, three-way reconcile, diff3 auto-merge, plus external-sync mode
4. **ADR-004** Qdrant sidecar details; FTS5 as the lexical engine
5. **ADR-005** Own provider traits; local embeddings by default
6. **ADR-006** Graph stored in SQLite; no RDF in the MVP
7. **Roadmap:** brief's milestone order kept; estimates refined to about 10–11 months; risk spikes moved to M1.0; external-folder sync usable from M1
8. **Repo move** to `~/dev/synapse` (btrfs) before M1 code

## 5. What happens after approval (M1.0, about 1 week)
Install the toolchain → scaffold the Cargo + pnpm workspace → four spikes: (a) editor latency on WebKitGTK, (b) Wayland capture shortcut, (c) `drive.file` cross-device visibility, (d) Qdrant sidecar measurements → report the results → begin M1.1 core crates.
