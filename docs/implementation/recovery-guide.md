# Recovery Guide

> Status: **M0 draft** · Every derived store is disposable. This guide lists what to do when something breaks, from least to most drastic.

| Symptom | Cause (likely) | Recovery | Data at risk |
|---|---|---|---|
| Search misses recent notes | Index lag / failed job | Status bar → Indexing queue → retry; or `synapse-cli index --path <file>` | None |
| Search results wrong after an upgrade | Parser version change | Settings → Index → **Rebuild keyword index** | None |
| Semantic search unavailable | Qdrant down / corrupt storage | Status bar → Qdrant → Restart; if it fails, **Rebuild semantic index** (deletes Qdrant storage, re-embeds; cached embeddings make it fast and free) | None |
| App won't open the vault | Corrupt `synapse.db` | Quit, rename `<app-data>/vaults/<id>/synapse.db`, reopen → full rebuild. You lose pending suggestions, unsaved conversations and local history (Drive revisions remain). | Operational only |
| A note was overwritten or deleted | User/AI/sync | File menu → **History** (local snapshots), or Sync → Versions (Drive revisions); system trash for deletes | None if within history retention |
| Sync conflict copies appear | Concurrent edits | Conflicts view → resolve; copies are never deleted automatically | None |
| Sync stuck or looping | Page token / state corruption | Sync → **Reset sync state**: discards local base snapshots, then performs a full hash-based reconcile. Nothing is overwritten without a conflict check. | None |
| Lost device | — | Install on a new device → connect Drive → choose the vault → indexes rebuild locally. Re-enter API keys (never synced). | None |
| Want to leave Synapse | — | The vault is plain Markdown + attachments; delete `.synapse/` if desired | None |

## Backup recommendations
1. Drive sync is replication, not a backup: a deletion replicates too. Keep an independent backup (e.g. restic/borg/Timeshift snapshot of the vault folder, or Synapse's export zip) at least weekly.
2. Optional: put the vault under git for line-level history. Synapse ignores `.git/` and works fine alongside it.

## Locations
See [system-architecture §7](../architecture/system-architecture.md#7-directories).
