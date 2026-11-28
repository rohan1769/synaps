# Competitor Analysis — Project Synapse

> Status: research input · Date: 2026-11-28 · Scope: PKM / "second brain" apps, open-source alternatives, and AI-memory systems.
> Facts that change often (licence, product status) were verified on 2026-11-28 via GitHub API, crates/npm registries, vendor changelogs, and web search. Items marked *(unverified)* come from a single secondary source.

Legend — **Model**: `Files` = plain files on disk are the source of truth; `DB` = proprietary/internal database is the source of truth; `Hybrid` = files + DB index. **LF** = local-first (works fully offline, data on device by default).

---

## 1. Summary matrix

| Product | Model | LF | Sync | AI (native) | Licence / openness | Status (Nov 2026) |
|---|---|---|---|---|---|---|
| Obsidian | Files (MD) + cache | Yes | Paid Obsidian Sync (E2EE) or any file sync | None in core; plugins | Proprietary, free incl. commercial use; plugin API MIT | Active; v1.14.x (Bases kanban, CLI) |
| Logseq OG | Files (MD/org) | Yes | Git/iCloud/Dropbox; paid sync (beta) | Plugins only | AGPL-3.0 | Maintained but superseded |
| Logseq DB | DB (SQLite/DataScript) | Yes | RTC (alpha) | Plugins | AGPL-3.0 | Public beta (2.0.x), warns of data loss |
| Notion | DB (cloud) | No (offline mode since Aug 2025, per-page) | Cloud | Notion AI, Agents (3.x), external agents | Proprietary SaaS | Active, enterprise-focused |
| Tana | DB (cloud graph) | Partial (desktop offline mode) | Cloud | Strong: supertag-aware AI, command nodes, meeting agent; metered credits | Proprietary | Active |
| Capacities | DB (object-based) | Partial (offline cache) | Cloud | AI assistant, object-aware | Proprietary | Active |
| Anytype | DB (local objects, CRDT) | Yes | any-sync P2P/self-host/E2EE | Minimal / local-LLM experiments | Source-available (ASAL 1.0, non-commercial); any-sync MIT | Active |
| Heptabase | DB (cards + whiteboards) | Yes (offline-first desktop) | Cloud | AI chat/research over cards | Proprietary | Active |
| Reflect | DB (cloud, E2EE) | Partial | Cloud | AI assistant, Whisper voice notes | Proprietary | Active, low velocity |
| Mem (2.0) | DB (cloud) | Partial (offline added in 2.0) | Cloud | Core: agentic chat, voice mode, auto-organise; "Mem Agent" (Aug 2026 *unverified*) | Proprietary | Relaunched Oct 2025 |
| Roam Research | DB (cloud Datomic-like graph) | No | Cloud | Minimal | Proprietary | Low velocity |
| SiYuan | Hybrid (JSON blocks + SQLite) | Yes | Paid cloud/S3/WebDAV, E2EE | AI via OpenAI-compatible API | AGPL-3.0 | Active |
| Joplin | DB (SQLite) + MD export | Yes | Joplin Cloud/Server, WebDAV, Dropbox, OneDrive, S3, E2EE | Plugins (Jarvis etc.) | AGPL-3.0-or-later (server separate licence) | Active |
| Zettlr | Files (MD) | Yes | External (file sync) | None | GPL-3.0 | Active |
| Foam | Files (MD, VS Code) | Yes | Git | None (VS Code Copilot externally) | MIT | Active |
| Dendron | Files (MD, VS Code, hierarchies) | Yes | Git | None | Apache-2.0 | Maintenance mode (last push Nov 2025) |
| AppFlowy | DB (Rust+Flutter, CRDT) | Yes | AppFlowy Cloud (self-hostable) | AI (cloud + local Ollama) | AGPL-3.0 | Active |
| Trilium (TriliumNext) | DB (SQLite) | Yes | Self-hosted sync server | LLM chat (recent releases) | AGPL-3.0 | Active; repo now TriliumNext/Trilium |
| AFFiNE | DB (Yjs CRDT, local) | Yes | AFFiNE Cloud / self-host | AFFiNE AI | MIT client; backend under separate enterprise licence | Active |
| Reor | Files (MD) + LanceDB | Yes | None | Local RAG, related notes (Ollama) | AGPL-3.0 | **Archived** (read-only) |
| Khoj | Index over your files | Self-host | n/a | Chat/search/agents over docs | AGPL-3.0 | Self-host only; Khoj Cloud ended Apr 2026 *(secondary source)* |
| mem0 | Memory layer (vector + graph + KV) | Self-host possible | n/a | LLM fact extraction/update | Apache-2.0 | Very active (~70k stars) |
| Zep / Graphiti | Temporal knowledge graph | Graphiti self-host | n/a | Bi-temporal fact graph | Graphiti Apache-2.0; Zep CE deprecated | Graphiti active; Zep = cloud |
| Letta (MemGPT) | Agent server w/ tiered memory | Self-host | n/a | Core/archival/recall memory blocks | Apache-2.0 | Active |

---

## 2. Per-product analysis

### 2.1 Obsidian
- **Model:** Folder of Markdown files ("vault") + `.obsidian/` config; in-memory/IndexedDB metadata cache. Obsidian-flavoured MD (wikilinks `[[ ]]`, embeds `![[ ]]`, block refs `^id`, callouts, YAML properties).
- **Sync:** Obsidian Sync (paid, E2EE, version history, selective sync) or any third-party (iCloud, Syncthing, Git, Remotely Save). Third-party sync on mobile is the #1 support pain (iCloud evictions, conflicts, duplicate "conflicted copy" files).
- **AI:** None in core (deliberate). Ecosystem: Smart Connections (semantic related notes; **now "Smart Plugins License", source-available with anti-competition clause**), Copilot (AGPL-3.0, chat/RAG/agents, BYO key or local), Text Generator, etc.
- **2025–26 changes:** **Bases** core plugin (DB-like views over frontmatter: table, cards, list, kanban since v1.14.4, Oct 2026) — effectively absorbing Dataview's most common use; **Obsidian CLI** (v1.12.4, Feb 2026); open single files outside vault (v1.14.4); free for commercial use (licence change Feb 2025).
- **Does well:** Files are the truth; fast; huge plugin ecosystem (~2.5k+); offline; trust & longevity narrative ("File over app"); excellent editor (CM6) with live preview; graph view; templates/daily notes.
- **Does badly:** Plugin sprawl — core PKM workflows (tasks, queries, periodic notes, templates) depend on third-party plugins of varying maintenance (Periodic Notes last commit Aug 2024; Dataview in maintenance); plugins run with full Node/FS access (security); no structured data model beyond YAML (Bases helps); mobile sync friction unless paying; no native AI or semantic search; graph view is pretty but rarely actionable.
- **Synapse should learn:** Adopt Obsidian-compatible Markdown (wikilinks, embeds, frontmatter properties, callouts, tasks syntax) so vaults open in both apps. Ship the "plugin-tier" essentials (tasks, queries/views, periodic notes, templates, semantic related notes) as **first-party, coherent features**. Treat Bases' `.base` format as an interop target to read later.

### 2.2 Logseq (OG and DB)
- **Model:** OG = outliner over MD/org files (every line a block). DB version = SQLite-backed graph (DataScript), properties/classes ("tags as types", Tana-like), MD export.
- **Status:** DB version public beta (2.0.1 tagged ~mid-2026, 2.0.2 beta later); Logseq itself warns the DB version can lose data and recommends backups; RTC sync and new mobile app alpha. OG continues but receives little feature work. Multi-year transition (announced 2023) fragmented community.
- **Sync:** OG relied on iCloud/Git/Dropbox → notorious file-overwrite and conflict data-loss reports when the app re-wrote files from stale DB state. Paid Logseq Sync beta. DB version moves to RTC.
- **AI:** None native; plugins.
- **Does well:** Journals-first capture (daily page is home), block references/embeds, queries, PDF annotation, open source.
- **Does badly:** Performance on large graphs (OG); file↔DB reparse races caused data loss; the file→DB pivot effectively admits that "outliner semantics over plain MD files" hits limits; long transition eroded trust.
- **Learn:** (1) Journal-first capture works — make Daily Note the default landing. (2) If both files and a DB exist, **files must be the single source of truth and the DB a disposable, rebuildable index**; never write files from a stale DB. (3) Don't make every line a block in the file format; use stable block IDs only where referenced.

### 2.3 Notion
- **Model:** Cloud block DB; relational databases w/ properties, views, formulas, relations, rollups.
- **Local-first:** No. Offline mode since Aug 2025 (2.53) requires per-page download (auto for recents on paid tiers); embeds/forms don't work offline.
- **AI:** Notion AI (Q&A over workspace + connected apps), Notion Agents (3.0, Sep 2025), Developer Platform (3.5, May 2026), External Agents (3.6, Jul 2026), team Agent Skills (3.7, Sep 2026).
- **Does well:** Structured databases and views; templates; collaboration; polished UX; agents that act on databases.
- **Does badly:** Lock-in (export to MD is lossy for DBs/relations); slow with large pages; offline second-class; privacy (cloud AI); scope creep toward enterprise.
- **Learn:** Typed properties + saved views over notes are what users actually want from "databases". Synapse can provide this on top of frontmatter (like Bases) without a proprietary store. Agents that *act* (create tasks, update properties) beat chat-only AI.

### 2.4 Tana
- **Model:** Cloud graph of nodes; **supertags** (types with fields) turn any node into structured data; live search nodes.
- **Local-first:** Partial — desktop offline mode with local indexes; AI/transcription require connection. Cloud is the source of truth.
- **AI:** Deepest native AI among outliners: AI fields, command nodes chaining AI steps, meeting agent/transcription, voice capture → structured nodes; metered credits.
- **Does well:** Schema-on-the-fly (tag a node `#meeting` and it gets fields); AI that fills structured fields rather than chatting; voice capture.
- **Does badly:** Steep learning curve; cloud lock-in, export lossy; pricing/credits; performance.
- **Learn:** "Supertag" pattern → in Synapse, `type:` in frontmatter + per-type templates/field schemas (Project, Area, Decision, Person, Meeting). AI should populate/suggest *typed fields with provenance*, not just prose.

### 2.5 Capacities
- **Model:** Object-based (every note is an object of a type: Book, Person, Meeting…); cloud DB with offline cache; MD export.
- **AI:** Assistant aware of object types; summaries, Q&A.
- **Does well:** Approachable typed objects; daily notes; clean UI.
- **Does badly:** Proprietary cloud, no plain-file access, limited automation/API.
- **Learn:** Object types are easier for normal users than PARA folders. Keep types lightweight and optional.

### 2.6 Anytype
- **Model:** Local object graph, encrypted, CRDT-based (any-sync); types/relations/sets.
- **Sync:** P2P/any-sync network, self-hostable nodes, E2EE. Strong local-first credentials.
- **Licence:** Clients under **Any Source Available License 1.0** (non-commercial / "allowed networks"); any-sync protocol MIT. Not OSI open source.
- **Does well:** Privacy, local-first CRDT sync, typed objects.
- **Does badly:** Data not in readable files (export needed); complexity; performance; licence ambiguity.
- **Learn:** E2EE + local-first is a selling point, but users still want to *see* their files. Synapse's "Markdown on disk + Drive sync" is a simpler, more inspectable story.

### 2.7 Heptabase
- **Model:** Cards (notes) placed on infinite whiteboards; same card on many boards; PDF/web highlights → cards.
- **Local-first:** Offline-first desktop, cloud sync.
- **AI:** Chat with whiteboards/cards, research assistant; described as more limited than Tana.
- **Does well:** Visual synthesis ("think on canvas") for research/learning; card reuse across boards.
- **Does badly:** Proprietary format; weak tasks/PM; paid only.
- **Learn:** A canvas for the *Distil/Express* phase is valued; Synapse can defer but should keep a JSON Canvas–compatible path (Obsidian's open `.canvas` spec) for "Later".

### 2.8 Reflect
- **Model:** Cloud DB, E2EE, backlinks, daily notes.
- **AI:** GPT-based assistant over notes, Whisper voice-to-note, custom prompts.
- **Does well:** Minimal, fast capture; E2EE; calendar integration for meeting notes.
- **Does badly:** Low feature velocity; cloud lock-in; limited structure.
- **Learn:** Voice memo → cleaned note is a killer capture path; calendar-linked meeting notes.

### 2.9 Mem (Mem 2.0)
- **Model:** Cloud DB; "self-organising" — originally no folders, AI auto-collections.
- **History:** Mem 1.x over-promised "AI organises everything" and users reported unreliable organisation and slow app; relaunched as Mem 2.0 (Oct 2025) as "AI thought partner" with offline support, agentic chat, voice mode, email capture (`save@mem.ai`).
- **Learn:** **Fully automatic AI organisation without user control fails trust.** AI should *propose* (inbox triage suggestions, links, tags) with one-click accept and visible reasoning; the user's explicit structure remains authoritative. Multiple capture channels (email-in, voice) matter.

### 2.10 Roam Research
- **Model:** Cloud graph DB of blocks; pioneered bi-directional links/block refs mainstream (2020).
- **Status:** Low velocity, small loyal base; no meaningful AI.
- **Does badly:** Expensive, cloud-only, performance, stagnation, JSON/EDN export only realistically usable.
- **Learn:** Bidirectional links + daily notes became table-stakes; the moat isn't the link feature. Lock-in plus stagnation is fatal to trust.

### 2.11 Open-source alternatives

| Product | Model | Sync | AI | Does well | Does badly | Learn |
|---|---|---|---|---|---|---|
| **SiYuan** (AGPL-3.0) | Block JSON files (`.sy`) + SQLite index; MD export | Paid cloud, S3/WebDAV, E2EE | OpenAI-compatible API for writing/Q&A | Block refs, SQL queries over blocks, DB views, fast | Non-MD native format; Chinese-first docs; AGPL | SQL-over-blocks is powerful; keep MD as native format instead of custom JSON |
| **Joplin** (AGPL-3.0-or-later since late 2022) | SQLite DB; notes are MD but stored in DB; sync target holds MD-with-metadata files | Many backends (Dropbox, OneDrive, WebDAV, S3, Joplin Cloud), E2EE | Plugins (e.g. Jarvis semantic search) | Mature multi-backend sync with E2EE; web clipper | Notebook model only, weak linking; sync format not human-friendly; dated UI | Study its sync conflict model (conflict notebook, never silent overwrite). Don't copy code (AGPL) |
| **Zettlr** (GPL-3.0) | MD files | External | None | Academic writing: Zotero/CSL citations, Pandoc export | Not a PKM; small team | Citations/export for "Express" phase (Later) |
| **Foam** (MIT) | MD files in VS Code | Git | None native | Zero-lock-in, wikilinks, graph in VS Code | Requires VS Code; dev-centric | Proof that MD+wikilinks+Git is enough for power users |
| **Dendron** (Apache-2.0) | MD files, dot-hierarchies (`a.b.c.md`), schemas | Git | None | Schemas, refactoring of hierarchies at scale | Maintenance mode since 2023 (company pivot) | Safe rename/refactor of links is essential; dot-hierarchy too rigid for most |
| **AppFlowy** (AGPL-3.0) | Rust + Flutter, CRDT DB | AppFlowy Cloud (self-hostable) | Cloud AI + local (Ollama) | Notion-like DBs, open source, local AI option | DB format, not files; AGPL | Rust core + local LLM pattern; per-workspace AI toggle |
| **Trilium/TriliumNext** (AGPL-3.0) | SQLite, hierarchical tree, clones, attributes, scripting | Self-hosted sync server | LLM chat added in recent versions | Deep hierarchy w/ clones, note scripting, attributes, encryption | Not MD files; dated UX | Attributes/relations as first-class metadata; "clone" = same note in many places (PARA tension) |
| **AFFiNE** (MIT client; backend under enterprise licence) | Yjs CRDT, local-first; docs + whiteboard | AFFiNE Cloud / self-host | AFFiNE AI (cloud) | Doc/whiteboard dual mode; CRDT local-first | Not files; split licence; AI is cloud | Mixed licensing pattern — check per-directory before reuse |
| **Reor** (AGPL-3.0, **archived 2025–26**) | MD files + LanceDB vectors | None | Local LLM RAG, auto-related notes | Proved "local MD + local vectors + related-notes sidebar" | Abandoned; Electron; weak core editor | Validates Synapse's thesis; failure mode = AI-first, weak fundamentals (editor, sync, tasks) |
| **Khoj** (AGPL-3.0) | Indexes your files (Obsidian/Emacs/Notion/PDF) | n/a | Chat, semantic search, agents, scheduled automations | Brings AI to existing notes; local or remote LLMs | Separate server; Khoj Cloud ended Apr 2026 *(secondary)* | AI as an index *over* user files works; integrate rather than replace |
| **Logseq** | see §2.2 | | | | | |

### 2.12 AI "memory" systems (personal context)

| System | Licence | Memory model | Write path | Read path | Relevance to Synapse |
|---|---|---|---|---|---|
| **mem0** | Apache-2.0 | Vector store + optional graph + KV history; facts with ADD/UPDATE/DELETE/NOOP ops | LLM extracts candidate facts from conversation, compares to existing similar memories, decides op | Semantic search over facts, scoped by user/agent/session | Reuse the *pattern*: extract atomic facts → dedupe/merge against existing → keep history. Synapse adds provenance (source note + span) and user review. |
| **Zep / Graphiti** | Graphiti Apache-2.0; Zep CE deprecated (repo kept, `legacy/`), Zep = cloud | **Bi-temporal** knowledge graph: entities, edges (facts) with `valid_at`/`invalid_at` and ingestion time; episodes as provenance | Episodes (messages/docs) → entity + relation extraction → edge invalidation on contradiction | Hybrid: BM25 + vector + graph traversal, reranking | Strongest model for personal context: facts change over time ("I live in X" → moved). Synapse should model memory facts with validity intervals + source episode; Graphiti needs Neo4j/FalkorDB — learn schema, implement in SQLite. |
| **Letta (MemGPT)** | Apache-2.0 | Tiered: core memory blocks (always in context, editable by agent), recall (conversation history), archival (vector) | Agent self-edits memory via tools | Paging between tiers | "Core memory block" = a small, user-visible *profile* document always given to the LLM. Synapse: a `Me.md` / personal-context page the user can edit, plus archival retrieval. |

**Synthesis for Synapse memory:** facts are (subject, predicate, object/text) + `source_note_id`, `source_span`, `extracted_at`, `valid_from`, `valid_to`, `confidence`, `status ∈ {proposed, accepted, rejected, superseded}`. Store in SQLite, embed in Qdrant, expose as human-readable Markdown ("Personal context" page) so the memory itself is file-over-app and editable.

---

## 3. Synapse differentiation

| Axis | Market state (Nov 2026) | Synapse position |
|---|---|---|
| Data ownership | Files-first apps (Obsidian, Zettlr, Foam) lack native AI; AI-native apps (Tana, Mem, Notion, Reflect) are cloud DBs | **Markdown files are the source of truth; AI index (SQLite + Qdrant) is derived and rebuildable** |
| AI locality | Most AI is cloud-only and stops offline (Tana, Notion, Reflect, Mem) | Local embeddings (fastembed/ONNX) + local search always on; LLM pluggable (local or BYO-key cloud), per-note/folder exclusion |
| Personal memory | Memory layers (mem0/Graphiti/Letta) are dev infrastructure, not user-facing; Mem/Notion memory is opaque | **User-visible, editable personal-context memory with provenance and temporal validity**, stored as Markdown + index |
| Methodology | Obsidian requires assembling PARA/GTD from plugins; Tana/Capacities impose their object model | First-party PARA + inbox + daily notes + reviews + decision journal, **opinionated defaults, all optional** |
| Coherence | Obsidian's best workflows span 5–10 plugins with inconsistent UX and maintenance | One integrated set: tasks, queries/views, periodic notes, templates, semantic related notes, reviews |
| Sync | Paid proprietary sync or fragile third-party sync | Google Drive sync of MD/attachments with explicit conflict files and never-silent-overwrite; index not synced (rebuilt locally) |
| Interop | Lossy exports from DB apps | Obsidian-vault compatible; open a vault in either app |
| Decision journal & reviews | Rare as first-class features | Native decision records (with later outcome review), periodic review flows driven by data (stale projects, open loops) |

**Positioning line:** *"Obsidian's file ownership + Tana's structured AI + a personal memory you can read and correct — offline by default."*

---

## 4. Lessons / anti-patterns

1. **Plugin sprawl** (Obsidian): core workflows depending on unmaintained third-party plugins (Periodic Notes untouched since Aug 2024; Dataview → superseded by Bases) → Synapse ships core PKM workflows first-party; extension API later and sandboxed.
2. **Plugin licence drift**: Smart Connections moved from GPL-3.0 to a source-available licence with a non-compete clause; Remotely Save puts "Pro" under PolyForm Strict → never depend on, vendor, or port ecosystem plugins.
3. **DB lock-in** (Notion, Roam, Tana, Capacities, Mem, Anytype): exports lossy for relations/properties → Synapse's structured data lives in frontmatter + MD; the DB is a cache.
4. **Dual source of truth → data loss** (Logseq OG): app re-wrote files from stale in-memory DB, overwriting externally synced edits → files authoritative; writes are atomic (temp+rename), hash-checked against last-read version; on mismatch, write a conflict copy, never overwrite.
5. **Sync data-loss stories**: iCloud/Dropbox/Drive conflicts on mobile, Logseq/Obsidian third-party sync clobbering, Joplin conflict notebooks → Drive sync must be explicit, versioned (Drive revisions + local history), conflict-surfaced, with tombstones for deletes and a "dry-run" diff UI.
6. **AI chatbot bolted on** (many 2023–24 PKM apps): a side-panel chat that doesn't change the workflow → AI must be embedded in workflows: inbox triage, related notes, review prep, decision recall, field filling — always with citations to notes.
7. **Over-automated AI organisation** (Mem 1.x): users lose trust when the AI silently files/renames → AI proposes; user accepts; all AI writes are reversible and logged.
8. **Never-ending rewrites** (Logseq DB transition multi-year; Dendron sunset; Reor archived) → scope a small, robust core; avoid format migrations; keep file format stable from M1.
9. **Opaque memory**: hidden "AI memory" erodes trust and raises privacy concerns → memory must be inspectable, editable, deletable, with provenance and "forget" that also removes vectors.
10. **Graph view as feature theatre**: global graphs are rarely actionable → prioritise local graph / related notes / "unlinked mentions" over a giant global graph.
11. **Cloud-only AI breaks offline** (Tana, Notion) → local embeddings & retrieval are mandatory; generative features degrade gracefully.
12. **Methodology dogma** (forcing PARA/Zettelkasten) → defaults, not rules (see feature-inventory.md).
13. **Copyleft contamination**: many best references (Logseq, SiYuan, Joplin, AppFlowy, Trilium, Khoj, Reor, Templater, Copilot, Excalidraw plugin, Omnisearch, Zettlr) are AGPL/GPL → learn from behaviour and docs only; never copy code.

---

## Sources
- Obsidian changelog: https://obsidian.md/changelog/2026-10-05-desktop-v1.14.4/ · https://obsidian.md/changelog/2026-09-29-desktop-v1.14.3/ · https://obsidian.md/changelog/2026-05-28-desktop-v1.13.0/ · https://obsidian.md/changelog/2026-02-27-desktop-v1.12.4/
- Logseq DB status: https://github.com/logseq/logseq · https://discuss.logseq.com/t/logseq-db-changelog/30013 · https://discuss.logseq.com/t/whats-new-with-logseq-db-may-16th-2026/35020
- Notion offline/agents: https://www.notion.com/releases/2025-08-19 · https://techcrunch.com/2025/08/20/finally-notion-now-works-without-an-internet-connection/
- Tana offline: https://tana.inc/articles/tana-desktop-now-works-offline-your-knowledge-graph-anywhere · https://outliner.tana.inc/articles/whats-new-in-tana-2025-product-updates
- Mem 2.0: https://get.mem.ai/blog/mem-2-0 · https://alternativeto.net/news/2025/10/mem-2-0-relaunches-with-smarter-note-taking-tools-offline-support-and-a-new-agentic-chat
- Anytype licence: https://blog.anytype.io/our-open-philosophy/ · https://github.com/anyproto/anytype-ts (LICENSE.md)
- Joplin AGPL: https://joplinapp.org/news/20221221-agpl/
- TriliumNext: https://github.com/TriliumNext/Trilium
- AFFiNE: https://github.com/toeverything/AFFiNE (LICENSE)
- Reor archived: https://github.com/reorproject/reor
- Khoj: https://github.com/khoj-ai/khoj · https://www.promptquorum.com/power-local-llm/khoj-ai-second-brain-review
- Smart Connections licence: https://github.com/brianpetro/obsidian-smart-connections (LICENSE) · https://www.promptquorum.com/power-local-llm/smart-connections-review
- Remotely Save licence: https://github.com/remotely-save/remotely-save (LICENSE)
- Zep CE deprecation / Graphiti: https://help.getzep.com/ce-deprecation-notice · https://blog.getzep.com/announcing-a-new-direction-for-zeps-open-source-strategy/ · https://github.com/getzep/graphiti
- mem0: https://github.com/mem0ai/mem0 · Letta: https://github.com/letta-ai/letta
- GitHub API repo metadata (licence/archived/last push) queried 2026-11-28 for all OSS projects listed.
