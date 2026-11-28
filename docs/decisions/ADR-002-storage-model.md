# ADR-002: Storage model — Markdown canonical, SQLite + Qdrant derived, per-device feedback logs

- **Status:** Accepted (2026-11-28, M0 approval)
- **Date:** 2026-11-28
- **Details:** [data-model](../architecture/data-model.md)

## Context
The brief requires Markdown as the source of truth, rebuildable intelligence, Google Drive sync of source files only, human-controlled AI, and personal context that persists. Some state (confirmed memories, accepted links, rejected suggestions) is *neither* note content *nor* rebuildable from notes. It needs a durable, synced home that does not violate "don't sync databases".

## Decision
Four storage tiers:
1. **Canonical (Markdown/attachments/`.synapse/` config, synced).** Everything the user authored **or confirmed**: notes, typed notes (project, decision, review…), tasks, confirmed personal-context items (one file each in `Context/`), accepted AI links (written as normal links).
2. **Feedback (synced, per-device append-only JSONL under `.synapse/devices/<id>/`).** Rejections and AI-origin records. Per-device files mean it can never produce a sync conflict.
3. **Operational (local SQLite).** Pending suggestions, conversations, job queue, sync base snapshots, egress log, file history. Losing it costs convenience, not knowledge.
4. **Derived (local SQLite index tables + Qdrant).** Fully rebuildable.

Supporting decisions: ULID `id` in frontmatter for notes; name-based links for portability; Obsidian Tasks-compatible task syntax; lossless, key-level frontmatter edits; BLAKE3 content hashes; deterministic chunk IDs.

## Alternatives considered
| Option | Why not |
|---|---|
| SQLite as the authority for structured objects (projects, tasks, decisions) | Violates Markdown-first and portability; needs DB sync → conflicts and corruption risk on Drive |
| Sync the SQLite file | Explicitly prohibited; binary DB files cannot be merged; corrupt on concurrent writes |
| A single `memory.md` / `feedback.json` shared file | Constant cross-device conflicts |
| Store everything AI-produced as Markdown immediately | Floods the vault with unreviewed machine output, against the human-control principle |

## Consequences
- **+** Delete app-data → no knowledge lost. Vault opens in Obsidian. Sync is limited to files.
- **+** A clear rule for every new feature ("authored/confirmed → Markdown").
- **−** Structured views need the indexer to be fast and correct; the index can lag the file briefly. Mitigation: the save path triggers an immediate per-file reindex.
- **−** Synapse writes into user files (IDs, accepted links, log lines). Mitigation: surgical edits, preserving unknown keys, history snapshots, a setting to disable ID stamping for imported vaults.
