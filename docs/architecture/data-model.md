# Data Model

> Status: **M0 draft for approval** · Owner: architecture · Related: [ADR-002](../decisions/ADR-002-storage-model.md), [knowledge-graph](knowledge-graph.md), [personal-context](personal-context.md), [sync-architecture](sync-architecture.md)

## 1. The one rule that shapes everything

> **What the user authored or confirmed lives in Markdown (synced, canonical).
> What the machine derived lives in SQLite / Qdrant (device-local, rebuildable).
> What the user *rejected* lives in a small per-device feedback log (synced, append-only).**

Every object in Synapse is classified into exactly one of four storage tiers:

| Tier | Where | Synced? | Authoritative? | If lost… |
|---|---|---|---|---|
| **T1 Canonical** | Vault folder: `*.md`, attachments, `.synapse/` shared config | Yes (Drive) | **Yes** | Knowledge loss — protect with sync + history + backup |
| **T2 Feedback** | Vault: `.synapse/devices/<device-id>/*.jsonl` | Yes | Yes (for "don't suggest this again") | AI re-suggests things you dismissed — annoying, not harmful |
| **T3 Operational** | App-data dir: `synapse.db` (operational tables) | No | Local only | Pending AI suggestions, unsaved chats, sync base snapshots, job history. Sync falls back to a safe full hash reconcile. **No knowledge loss.** |
| **T4 Derived** | App-data dir: `synapse.db` (index tables), Qdrant storage, caches | No | No | Nothing — rebuilt from T1 + T2 |

Consequences:
- Nothing is authoritative in two places. Frontmatter is the source; SQLite rows are a projection of it.
- A user can delete `~/.local/share/synapse/` and lose no knowledge.
- A user can open the vault in Obsidian, VS Code or `vim` and everything still makes sense.
- AI acceptance = **writing Markdown** (after approval). That is what makes it durable, syncable and portable.

T2 uses **one directory per device, append-only JSONL**. Two devices never write the same file, so the feedback log can never produce a sync conflict. Readers merge all device logs.

## 2. Vault layout (default, not enforced)

```text
<Vault>/
├── Inbox/                          # one file per capture (conflict-free)
│   └── 2026-11-28 1432 idea-graph-ui.md
├── Projects/
│   └── Synapse/
│       ├── Synapse.md              # project note (type: project)
│       ├── Decisions/ADR-qdrant.md # type: decision
│       └── research-notes.md
├── Areas/
│   └── Health.md                   # type: area
├── Resources/
│   └── Vector databases.md         # type: resource | concept
├── Archive/
├── Journal/
│   ├── Daily/2026/2026-11-28.md    # type: daily
│   └── Reviews/2026/2026-W48.md    # type: review, period: weekly
├── Context/                        # confirmed personal-context items
│   └── preferences/prefers-rust-for-backends.md
├── People/                         # optional, type: person
├── Attachments/2026/11/            # default attachment folder
└── .synapse/                       # synced, small, shared config
    ├── vault.json                  # vault id, format version
    ├── templates/                  # user-editable templates (*.md)
    ├── types/                      # optional per-type property schemas
    ├── settings.shared.json        # settings that should follow the vault
    └── devices/<device-id>/        # T2 per-device feedback logs
        └── feedback.jsonl
```

PARA folders are **defaults and conveniences**, not schema. Type and membership come from frontmatter first (see §4). The folder names are configurable, and existing vaults (e.g. an Obsidian vault) can be opened without restructuring.

`.synapse/` contains **no** secrets, databases, embeddings or device UI state.

## 3. Identity

| Object | Stable ID | Notes |
|---|---|---|
| Vault | `vault.json: id` (ULID) | Created once; identifies the vault across devices |
| Device | ULID in app-data `device.json` | Never synced as config; appears only as a folder name under `.synapse/devices/` |
| Note | Frontmatter `id:` (ULID, e.g. `01JDQ7…`) | Written on creation by Synapse. For imported notes without an `id`, a provisional ID is derived from path and the user is asked once whether to stamp IDs. |
| Attachment | BLAKE3 hash of content + path | No frontmatter possible; rename detection by hash |
| Heading / block | `^block-id` (Obsidian-compatible) when one is needed; otherwise heading path | Added only when something must reference a specific block (a task, a citation pin) |
| Task | `^t-xxxxxx` block ID when promoted (edited in UI, linked, scheduled); otherwise `note_id + normalised-text hash` | Avoids littering every checkbox with IDs |
| Chunk | `UUIDv5(ns, "{vault_id}/{doc_id}/{chunk_key}")`, chunk_key = heading-anchor path + `#` + ordinal in section | Deterministic, so re-indexing is idempotent; the embedding model is implied by the Qdrant collection ([qdrant-architecture](qdrant-architecture.md)) |
| Context item | Frontmatter `id:` | One file per item |
| Entity (derived) | `UUIDv5(ns, normalised_name ‖ kind)` | Promoted to a note (`type: person`/`concept`) when the user confirms it |

Why ULID: sortable by creation time, URL/filename safe, no coordination needed between offline devices.

Links stay **name-based** (`[[Vector databases]]`), as in Obsidian, so files stay portable. IDs are used internally to survive renames, to key the derived index and to let sync detect moves.

## 4. Markdown conventions (the canonical schema)

### 4.1 Common frontmatter

```yaml
---
id: 01JDQ7ZK3M8Y6T2VQX9F4N5B1C
type: note            # note|inbox|daily|project|area|resource|concept|decision|review|context|person|task
created: 2026-11-28T14:32:00+05:30
updated: 2026-11-28T15:10:00+05:30   # maintained by Synapse; mtime is the fallback
tags: [rag, qdrant]
project: "[[Synapse]]"               # 0..n, a link or a list of links
area: "[[Engineering]]"
source: https://qdrant.tech/...      # optional provenance for captured material
aliases: [Vector DB]
---
```

Rules:
- Unknown keys are preserved verbatim. Synapse never rewrites YAML it does not own; edits are surgical (key-level), not re-serialisation.
- Relationship-valued properties are wikilinks, so they render as links in Obsidian too.
- `type` defaults to `note`. Folder location gives an **implicit** membership (`Projects/Synapse/**` → project Synapse) unless frontmatter says otherwise. Explicit beats implicit.

### 4.2 Type-specific properties

| type | Key properties | Body conventions |
|---|---|---|
| `inbox` | `captured`, `source`, `capture_kind` (thought/url/snippet/file/task) | Raw capture |
| `daily` | `date` | Template sections: Log, Notes, Tasks; links to the day's activity |
| `project` | `status` (idea/planned/active/paused/completed/abandoned), `objective`, `start`, `target`, `completed`, `area` | `## Log` section that Synapse appends status changes to (temporal history in plain text) |
| `area` | `status` (active/inactive), `review_cadence` | Standards / responsibilities |
| `resource` / `concept` | `aliases`, `source` | Free |
| `decision` | `status` (proposed/accepted/superseded/reversed/expired), `decided`, `review_on`, `project`, `area`, `supersedes`, `superseded_by`, `confidence` | Sections: Context, Problem, Options, Decision, Reasoning, Assumptions, Consequences, Outcome & Retrospective |
| `review` | `period` (daily/weekly/monthly/quarterly), `period_start`, `period_end` | Generated scaffold + user reflections |
| `context` | `category`, `status` (active/superseded/retracted), `origin` (explicit/ai-inferred), `verification` (user-confirmed/unverified), `valid_from`, `valid_to`, `sources` (links + block refs), `supersedes` | One statement per file — see [personal-context](personal-context.md) |
| `person` | `aliases`, `org` | Free |
| `task` (standalone) | `status`, `due`, `scheduled`, `priority`, `recurrence`, `project` | Optional; most tasks are inline |

### 4.3 Inline tasks

Compatible with the Obsidian Tasks plugin format, so existing vaults work and files stay portable:

```markdown
- [ ] Benchmark fastembed vs OpenAI embeddings 📅 2026-12-05 ⏫ #synapse ^t-k3m8y6
- [x] Spike Qdrant sidecar ✅ 2026-11-27
```

Synapse also parses Dataview-style inline fields (`[due:: 2026-12-05]`). Tasks belong to their note's project/area unless they carry an explicit `#project` tag or link. Statuses: `[ ]` todo, `[/]` in progress, `[x]` done, `[-]` cancelled, `[>]` deferred.

### 4.4 Links and typed relationships

- `[[Note]]`, `[[Note#Heading]]`, `[[Note#^block]]`, `![[embed]]` and standard `[text](path.md)` links.
- Typed relationships use frontmatter (`project`, `area`, `supersedes`, `related`) or inline fields (`depends_on:: [[X]]`). Anything else is an untyped `links_to` edge.
- An **accepted** AI link suggestion is written as a normal link in a `## Related` section, or into `related:` frontmatter (user preference). Once written it is explicit; its AI origin is kept in T2 for transparency.

## 5. Logical entity catalogue (all 22 requested objects)

| Object | Representation | Tier |
|---|---|---|
| Workspace (vault) | Folder + `.synapse/vault.json` | T1 |
| Note | `.md` file | T1 |
| Folder | Filesystem directory | T1 |
| Attachment | Original file, never altered | T1 |
| Inbox item | `.md` in `Inbox/`, `type: inbox` | T1 |
| Project / Area / Resource | `.md` with `type:` | T1 |
| Task | Inline checkbox or `type: task` note | T1 (+ T4 index) |
| Decision | `.md`, `type: decision` | T1 |
| Daily journal entry | `.md`, `type: daily` | T1 |
| Review | `.md`, `type: review` | T1 |
| Concept | `.md` `type: concept` (explicit) **or** extracted entity (derived) | T1 / T4 |
| Entity | Derived from text (T4); promoted to a note when confirmed (T1) | T4 → T1 |
| Relationship | Explicit: links/properties (T1). Derived: computed (T4). Suggested: pending (T3). Rejected: feedback (T2) | mixed, origin-tagged |
| Source document | Attachment / clipped page (T1) + `documents` row (T4) | T1 + T4 |
| Extracted content | Text, structure, OCR output — cached and reproducible | T4 |
| Personal context item | Confirmed: `Context/**.md` (T1). Inferred and unconfirmed: suggestion (T3) | T1 / T3 |
| AI conversation | Local by default (T3); "Save as note" exports to Markdown (T1) | T3 / T1 |
| AI suggestion | Pending queue (T3); accept → Markdown edit; reject → feedback (T2) | T3 |
| Indexing job | Persistent job queue | T3 |
| Sync state | Per-file base snapshots, change cursor, intent journal, conflicts ([sync-architecture](sync-architecture.md)) | T3 |
| Template | `.synapse/templates/*.md` | T1 |
| File history snapshot | Content-addressed local history (recovery) | T3 |

## 6. SQLite schema (device-local, `synapse.db`)

One database per vault, at `<app-data>/vaults/<vault-id>/synapse.db`, in WAL mode. Tables are grouped by tier, so **"rebuild index" = drop and repopulate the T4 tables only**.

```sql
-- ===== T4 DERIVED (droppable) =====
CREATE TABLE documents (            -- every indexed file (note or attachment)
  doc_id        TEXT PRIMARY KEY,   -- note ULID or attachment hash-based id
  path          TEXT NOT NULL UNIQUE,
  kind          TEXT NOT NULL,      -- markdown|pdf|docx|xlsx|pptx|image|audio|html|other
  type          TEXT,               -- frontmatter type for markdown
  title         TEXT,
  content_hash  TEXT NOT NULL,      -- BLAKE3 of bytes (fast; remote side uses provider md5)
  size          INTEGER, mtime INTEGER,
  created_at    TEXT, updated_at TEXT,
  frontmatter   TEXT,               -- JSON
  parser_version INTEGER NOT NULL,
  indexed_at    TEXT
);
CREATE TABLE headings  (doc_id, ord, level, text, path TEXT, line_start, line_end);
CREATE TABLE blocks    (doc_id, block_id, line_start, line_end);
CREATE TABLE links     (src_doc, target_raw, target_doc NULL, target_anchor, kind, line, origin);
                         -- kind: wikilink|md|embed|property:<key>|inline:<key>
CREATE TABLE tags      (doc_id, tag);
CREATE TABLE properties(doc_id, key, value_json, value_text);
CREATE TABLE tasks     (task_key PRIMARY KEY, doc_id, block_id, line, text, status, due, scheduled,
                        priority, recurrence, done_at, project_doc, area_doc);
CREATE TABLE chunks    (rowid INTEGER PRIMARY KEY, chunk_id TEXT UNIQUE, doc_id, chunk_key, heading_path,
                        line_start, line_end, page NULL, text TEXT, text_hash, token_count,
                        embed_profile, embedded_at);
CREATE TABLE extracted (doc_id, extractor, extractor_version, page, text, structure_json);
CREATE TABLE entities  (entity_id PRIMARY KEY, name, kind, canonical_doc NULL);
CREATE TABLE mentions  (entity_id, doc_id, chunk_id, span_start, span_end, confidence, extractor_version);
CREATE TABLE edges     (src_kind, src_id, rel, dst_kind, dst_id, origin, confidence,
                        evidence_doc, evidence_anchor, valid_from, valid_to);
                         -- origin: explicit|derived   (suggestions live in T3)
CREATE VIRTUAL TABLE fts_chunks USING fts5(title, heading_path, text, tags,   -- chunk-level lexical leg of hybrid search
                        content='chunk_fts_src', content_rowid='rowid', tokenize='unicode61 remove_diacritics 2');
-- chunk_fts_src: a VIEW joining chunks with documents (title) and tags; FTS rows maintained by the indexer in the same txn
CREATE VIRTUAL TABLE fts_trigram USING fts5(text, content='chunks', content_rowid='rowid',
                        tokenize='trigram');                                    -- substring / CJK search

-- ===== T3 OPERATIONAL (keep; not knowledge) =====
CREATE TABLE schema_meta     (key PRIMARY KEY, value);
CREATE TABLE jobs            (id, kind, payload_json, status, attempts, run_after, last_error, created_at);
CREATE TABLE embed_cache     (text_hash, model_id, dims, vector BLOB, PRIMARY KEY(text_hash, model_id));
CREATE TABLE suggestions     (id, kind, payload_json, evidence_json, status, created_at, decided_at);
                         -- kind: link|task|tag|context|decision|entity-merge|move
CREATE TABLE conversations   (id, title, scope_json, provider, model, created_at);
CREATE TABLE messages        (id, conversation_id, role, content, citations_json, tokens_in, tokens_out, created_at);
CREATE TABLE egress_log      (id, at, provider, model, purpose, doc_ids_json, bytes, tokens);   -- what left the device
-- Sync tables (account, vault_link, local_node, remote_node, base, journal, conflict)
-- and the content-addressed version store (version, history) are specified in
-- sync-architecture.md §5.1 / research §5.3. The version store also backs local file history.
```

Notes:
- `embed_cache` is technically derived, but it is kept across rebuilds because re-embedding costs money and time. It is safe to delete.
- Each derived table records the parser/extractor version, so a parser upgrade marks affected rows stale and re-indexes incrementally.
- Migrations are forward-only, numbered and tested against fixture databases. A failed migration on T4 falls back to drop-and-rebuild.

## 7. Qdrant payload (derived)

One point per chunk. The payload carries what is needed to filter and to locate a citation. Chunk text itself is hydrated from SQLite (`chunks` + FTS content), not duplicated in Qdrant:

```json
{ "vault_id": "…", "doc_id": "01JD…", "chunk_key": "architecture/storage#2",
  "path": "Projects/Synapse/research-notes.md", "title": "research-notes", "note_type": "note",
  "project_ids": ["01JD…"], "area_ids": ["…"], "tags": ["rag"],
  "folder_ancestors": ["Projects", "Projects/Synapse"],
  "heading_path": ["Architecture", "Storage"], "line_start": 40, "line_end": 61,
  "doc_date": "2026-11-28", "content_hash": "…", "source_kind": "note" }
```

Collection naming and model versioning are covered in [qdrant-architecture](qdrant-architecture.md).

## 8. Temporal model

| What changes | How history is preserved |
|---|---|
| Project/decision status | Frontmatter holds the current value. Synapse appends a dated line to the note's `## Log`, which is human-readable history inside the canonical file. |
| Decisions | `supersedes` / `superseded_by` links form a chain. Old decisions are never edited away. |
| Personal context | `valid_from` / `valid_to` plus `status: superseded`, linked via `supersedes`. A bi-temporal model in the spirit of Graphiti, kept simple. |
| Any file | Local content-addressed history (T3) + Google Drive revisions → file recovery UI |
| Derived edges | `valid_from` / `valid_to` computed from the evidence dates |

"When did I believe X" is answered from context items. "When did I write about X" is answered from the journal and document dates.

## 9. Invariants (tested)

1. Deleting the app-data directory, then reopening the vault, reproduces identical T4 tables (excluding timestamps).
2. Indexing the same vault twice creates no duplicate rows or Qdrant points.
3. Synapse never removes or reorders frontmatter keys it does not own.
4. Every edge and context item has an origin, and every non-explicit one has evidence (doc + anchor).
5. No T3/T4 path is ever inside the vault folder.
