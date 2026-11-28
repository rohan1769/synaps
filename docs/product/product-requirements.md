# Product Requirements Document — Project Synapse

> Status: **M0 draft for approval** · Version 0.1 · 2026-11-28

## 1. Vision

Synapse is a **local-first, Markdown-first, AI-native personal Second Brain**. It captures information from anywhere, organises it with minimal friction (PARA), connects it (links + knowledge graph), retrieves it by keyword and by meaning, keeps a provenance-tracked model of personal context, and turns knowledge into action (tasks, decisions, reviews). It is designed to become more valuable over **years**.

## 2. User

Primary user: a single technical knowledge worker (software engineer / builder) who runs many projects, researches heavily, makes architectural and personal decisions, and works across several desktops (CachyOS primary, Windows/macOS secondary). Wants privacy, ownership of data and AI leverage without lock-in. Not a team product; multi-user collaboration is a non-goal.

## 3. Jobs to be done

| # | Job | Primary capability |
|---|---|---|
| J1 | "Let me dump this thought/link/snippet *now* without deciding where it goes." | Quick Capture + Inbox |
| J2 | "Help me remember what I did and thought on a given day/week." | Daily notes, journal, reviews |
| J3 | "Keep each project's research, decisions, tasks and notes together." | Projects/Areas, links, graph |
| J4 | "Why did I decide X? What else did I consider?" | Decision Journal |
| J5 | "Find that thing I read about … I don't remember the words." | Hybrid search, RAG |
| J6 | "Answer questions over my own knowledge, with sources." | AI assistant |
| J7 | "Show me what I've neglected, forgotten or left unresolved." | Reviews, discovery |
| J8 | "Know my context (goals, preferences, history) and let me correct it." | Personal Context |
| J9 | "My notes are mine, on all my machines, readable without this app." | Markdown + Drive sync |

## 4. Principles → testable requirements

| Principle | Requirement |
|---|---|
| Local-first | All of capture, edit, link, search (keyword + local semantic), tasks, graph and reviews work with networking disabled. |
| Markdown-first | Every user-authored or user-confirmed object is a `.md` file or original attachment (see [data-model](../architecture/data-model.md)). |
| Rebuildable intelligence | "Rebuild index" from an empty app-data dir yields the same search results (test: retrieval eval delta = 0). |
| Human-controlled | No AI action writes to the vault without an explicit approval event, which is logged. |
| Provider-independent | Chat and embedding providers are configured separately. A local embedding model works out of the box. |
| Privacy-first | Every outbound AI request is visible (egress log) and scoped. AI can be fully disabled. Credentials only in the OS keyring. |
| Portable | The vault opens in Obsidian with links, tasks and properties intact (compatibility test vault). |

## 5. Functional requirements

Priority: **P0** = required for that milestone's acceptance, **P1** = should, **P2** = could / later.

### 5.1 Workspace & editing (M1)
- FR-1 Open/create a vault (folder). Multiple vaults, one open per window. P0
- FR-2 File tree with create/rename/move/delete (to system trash), drag and drop. Renames update links after confirmation. P0
- FR-3 CodeMirror 6 Markdown editor: live preview (hide syntax off-cursor), source mode, reading mode. P0
- FR-4 Wikilinks with autocomplete, `[[Note#Heading]]`, `[[Note#^block]]`, embeds. P0
- FR-5 Backlinks + unlinked mentions panel. P0
- FR-6 Attachments: paste/drag into a note → stored in the attachment folder → embedded link. P0
- FR-7 External edits (other editors, sync) are detected and reloaded without losing unsaved in-app edits (merge or prompt). P0
- FR-8 Command palette, quick switcher, configurable shortcuts. P0
- FR-9 Local file history and recovery (last N versions per file). P1

### 5.2 Capture (M1)
- FR-10 Global shortcut opens a Quick Capture window from any app; capture commits in < 300 ms and the window closes. P0 (Wayland caveat: see technology-evaluation)
- FR-11 Capture kinds: thought, task, URL (title fetched when online), snippet, file. Timestamp always; source metadata optional. P0
- FR-12 Inbox view: list, preview and process each item: *move to project/area/resource*, *merge into note*, *convert to task*, *link*, *archive*, *delete*. Batch processing. P0
- FR-13 Capture never fails silently. If the vault is unavailable, it writes to a local spool and imports later. P0
- FR-14 Browser clipper (extension → local app via deep link/localhost with token). P2 (M6+)
- FR-15 Mobile capture. P2 (post-M7)

### 5.3 Daily notes & journal (M1)
- FR-16 Today's note auto-created from a template on first open of the day. P0
- FR-17 Calendar navigation; weekly/monthly views aggregating daily notes. P1 (M2)
- FR-18 "On this day" and activity timeline (notes edited, tasks completed, captures). P1 (M2)

### 5.4 Organisation (M2)
- FR-20 Projects, Areas, Resources, Archive as first-class views backed by typed notes. P0
- FR-21 Notes may belong to multiple projects/areas. P0
- FR-22 Project page: objective, status, dates, related notes, tasks, decisions, activity log, completion summary. P0
- FR-23 Tags, properties editor (typed: text, date, link, list, number, checkbox). P0
- FR-24 Templates with variables (`{{date}}`, `{{title}}`, prompts) stored in `.synapse/templates`. P0
- FR-25 Archive a project: status change + optional move + completion-summary prompt. P1

### 5.5 Tasks (M2)
- FR-30 Parse inline tasks (Obsidian Tasks-compatible) and standalone task notes. P0
- FR-31 Views: Today, Upcoming, Overdue, By project, By area, No date. Toggling a task in a view edits the source file. P0
- FR-32 Recurrence (`🔁 every week`). P1
- FR-33 Local notifications for due reminders. P1
- FR-34 Calendar / external task integrations. P2

### 5.6 Decision Journal (M2)
- FR-40 Decision template with all fields from the brief; statuses proposed/accepted/superseded/reversed/expired. P0
- FR-41 Decision views: by project, by status, due for review. P0
- FR-42 Supersession chain navigation. P0
- FR-43 Review-date reminders feed the review workflow. P1

### 5.7 Search (M2 keyword, M5 semantic)
- FR-50 Full-text search (FTS5) with filters (type, folder, project, tag, date) and snippet highlighting. P0 (M2)
- FR-51 Semantic and hybrid search with the same filters. P0 (M5)
- FR-52 "Search everywhere" palette spanning notes, commands, tasks, decisions and projects. P0 (M2)
- FR-53 Related-notes panel (semantic neighbours). P1 (M5)

### 5.8 Graph (M2)
- FR-60 Local and global graph with filters by type/origin/date; click to navigate. P0
- FR-61 Suggested edges displayed distinctly and reviewable. P1 (M5)

### 5.9 Sync (M3)
- FR-70 Google Drive OAuth connect/disconnect; tokens in the OS keyring. P0
- FR-71 Initial upload or download; incremental two-way sync; background interval + on-change. P0
- FR-72 Conflicts never lose data: auto-merge non-overlapping text; otherwise a conflict copy + resolution UI (side-by-side, choose/merge). P0
- FR-73 Sync status indicator, activity log, pause/resume, per-file errors. P0
- FR-74 Version history from Drive revisions + local history; restore. P1
- FR-75 Exclusion rules (ignore patterns). P0

### 5.10 AI assistant (M4)
- FR-80 Provider settings: chat provider/model, embedding provider/model, reranker, keys (keyring). Gemini, OpenAI, Anthropic. P0
- FR-81 Assistant panel with explicit scope: current note / selection / project / folder / area / vault / personal context / attached docs. P0
- FR-82 Every factual answer has clickable citations (note + heading/line). P0
- FR-83 Pre-send preview: what will be sent, token estimate, provider. Egress log. P0
- FR-84 AI actions (create link, task, note, decision draft, context item) go to the Suggestions queue for approval. P0
- FR-85 Conversations saved locally; "Save as note". P0
- FR-86 Global AI kill switch; per-folder "never send" exclusion. P0
- FR-87 Local models via Ollama. P2

### 5.11 Semantic layer (M5)
- FR-90 Managed local Qdrant (127.0.0.1, API key), health, restart, status UI. P0
- FR-91 Incremental indexing, rebuild, model switch with background re-embed and an atomic cut-over. P0
- FR-92 Retrieval evaluation harness and report. P0

### 5.12 Ingestion & personal context (M6)
- FR-100 Ingest PDF, DOCX, XLSX, PPTX, HTML/web, TXT; original preserved; citations to page/slide/sheet. P0
- FR-101 OCR groundwork for images/scanned PDFs. P1
- FR-102 Personal context store, extraction suggestions, management UI (see [personal-context](../architecture/personal-context.md)). P0
- FR-103 Entity extraction and resolution suggestions. P1

### 5.13 Reviews & intelligence (M7)
- FR-110 Guided daily/weekly/monthly/quarterly reviews producing a `type: review` note. P0
- FR-111 AI-drafted review summaries with citations; user edits before saving. P0
- FR-112 Neglected project / forgotten idea / decision-due discovery. P0
- FR-113 Backup/export (zip of vault + optional encrypted app-data). P0

## 6. Non-functional requirements

| Area | Target (reference machine: 12-core, 32 GB, NVMe; also validate on a modest laptop) |
|---|---|
| Startup to usable editor | < 2 s warm with a 10k-note vault (indexing continues in the background) |
| Quick capture | Window visible < 300 ms after shortcut; save < 100 ms |
| Keystroke latency | < 16 ms p95 in 5k-line notes |
| Keyword search | < 100 ms p95 at 50k notes |
| Hybrid search | < 400 ms p95 at 200k chunks (local embedding of the query included) |
| Incremental index | Note saved → keyword-searchable < 1 s, semantic < 5 s (local model) |
| Full rebuild | 10k notes < 15 min with a local embedding model on CPU |
| Memory | Qdrant ≤ 400 MB owned (anonymous) memory at 200k chunks, steady state (measured ≈ 250 MB steady, ≈ 310 MB peak during first index); app process ≤ 300 MB owned; Qdrant not started unless semantic features are enabled. Reclaimable page cache is excluded. |
| Durability | Zero data loss across crash/kill at any point (atomic writes, journaling); verified by fault-injection tests |
| Security | No secrets in vault/logs; Qdrant not reachable from LAN (tested) |
| Accessibility | Keyboard-complete; WCAG AA contrast in both themes; screen-reader labels on controls |

## 7. Non-goals (for now)

Real-time multi-user collaboration · publishing/websites · a full project-management suite (Gantt, resourcing) · a plugin marketplace (extension groundwork only, M7) · RDF/SPARQL infrastructure · mobile apps (architecture allows; build post-M7) · end-to-end-encrypted sync (Drive is trusted storage. Revisit as a risk item.)

## 8. Success measures (personal product)

- Synapse is used daily as the only capture tool for ≥ 4 consecutive weeks after M1.
- Inbox reaches zero at least weekly after M2.
- Retrieval eval: Recall@10 ≥ 0.85 and MRR ≥ 0.6 on the personal labelled set after M5.
- No sync-caused data loss across ≥ 3 months of two-device use (M3+).
- ≥ 1 answer per week where the assistant surfaced something forgotten (self-reported in weekly reviews).
