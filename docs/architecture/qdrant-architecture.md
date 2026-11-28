# Qdrant Architecture

> Status: **M0 draft for approval** · Research and sources: [semantic-ai-research §1–2](../research/semantic-ai-research.md) · Decision: [ADR-004](../decisions/ADR-004-qdrant-vector-database.md)

## 1. Concept primer

An **embedding** turns a piece of text into a vector, a list of a few hundred numbers. Texts with similar meaning end up with nearby vectors. A **vector database** stores those vectors and finds the nearest ones to a query vector quickly, using an approximate index (HNSW, a navigable graph of vectors). Qdrant also stores a **payload** (metadata) per vector and filters on it during search, e.g. "nearest chunks *within project Synapse, type decision*". That is what makes scoped RAG possible.

Qdrant is an **index** here, never a store of record. Everything in it can be regenerated from the vault.

## 2. Deployment: private sidecar per device

| Aspect | Decision |
|---|---|
| Version | Pin **Qdrant v1.20.x (≥ 1.20.1)** server and the matching `qdrant-client` 1.20 crate (minor versions move together) |
| Packaging | Official release binary per target triple via Tauri `externalBin` (Linux x86_64 gnu, Linux aarch64 musl, Windows x86_64, macOS arm64/x86_64). No Windows ARM64 build exists. |
| Process | Spawned and supervised by `synapse-semantic::supervisor` (not the shell plugin): PID lockfile, stale-instance reaper, Linux `PR_SET_PDEATHSIG`, Windows Job Object `KILL_ON_JOB_CLOSE` + `CREATE_NO_WINDOW` |
| Network | `service.host: 127.0.0.1`; HTTP and gRPC on **random free ports** chosen at launch; `enable_cors: false`; no cluster/p2p |
| Auth | Per-install 32-byte API key (keyring), passed by **env var** (`QDRANT__SERVICE__API_KEY`), never argv. A separate read-only key is reserved for future read-only surfaces. |
| Telemetry | `telemetry_disabled: true` (the default is ON) |
| Threads | `service.max_workers: 2`, `storage.performance.max_search_threads: 2`, `storage.optimizers.max_optimization_threads: 1` (measured: −29% idle, −62% peak memory; query p95 still ≤ 7 ms at 200k) |
| Start policy | **Lazy**: only started once semantic features are enabled |
| Storage | `<app-data>/qdrant/{storage,snapshots,tmp}`; **never** inside the vault |
| Health | Poll `/readyz` with backoff before enabling semantic features; periodic `/livez` |
| Shutdown | Unix: SIGTERM → 5 s → SIGKILL. Windows: Job Object hard kill (WAL-safe, replays on start) |
| Failure | Auto-restart with backoff (max 3 in 5 min). Then: degraded mode (FTS5-only search + "Semantic search unavailable" with Restart / Rebuild actions). `storage.low_memory_mode` for crash-loop recovery. |
| Firewall | Loopback binding is the primary control. Docs recommend no inbound rule. An integration test asserts the ports are unreachable on non-loopback interfaces. |
| Dev | Docker with `-p 127.0.0.1:…` (see deployment-guide) or the same supervised binary |

Qdrant's shipped defaults (`0.0.0.0`, CORS on, telemetry on) are all unsafe for a desktop app. Synapse **always** writes its own config and refuses to start Qdrant if the effective host isn't loopback.

## 3. Collections

- **One collection per embedding profile**: `chunks__<model-slug>__<dims>` (e.g. `chunks__e5small__384`), with dimension and distance fixed. An **alias** `synapse_chunks_active` points at the live one.
- **Model switch = background re-index into a new collection, then an atomic alias swap**, then drop the old one. Search keeps working during the migration, and a failed re-index never touches the live index. Vectors of different dimensions are never mixed.
- All vaults on a device share the collection; `vault_id` is a **tenant-indexed** keyword field and every query filters on it.
- A second small collection `context__<profile>` holds personal-context statements (M6) for duplicate and conflict detection.

### Payload (per chunk)
`vault_id`, `doc_id`, `chunk_key`, `path`, `title`, `heading_path[]`, `line_start`, `line_end`, `note_type`, `folder_ancestors[]`, `project_ids[]`, `area_ids[]`, `tags[]`, `created_at`, `modified_at`, `doc_date`, `source_kind` (note | pdf | docx | xlsx | pptx | web | ocr | transcript), `page` (if any), `content_hash`.
Chunk **text is not stored in Qdrant**. It is hydrated from SQLite after search, which avoids duplicating content.

Payload indexes: `vault_id` (tenant), `doc_id`, `note_type`, `folder_ancestors`, `project_ids`, `area_ids`, `tags`, `source_kind` (keyword); `created_at`, `modified_at`, `doc_date` (datetime).

### Point IDs
`UUIDv5(SYNAPSE_NS, "{vault_id}/{doc_id}/{chunk_key}")`, where `chunk_key` = heading-anchor path + `#` + ordinal within that section. An edit in one section doesn't shift other sections' IDs. The model is implied by the collection. Upserts are idempotent; deleting a note = delete by filter `doc_id`.

## 4. Memory profile (measured — see [spike](../implementation/spikes/qdrant-sidecar.md))

**Use Qdrant's default collection settings with capped server threads.** Measured at 200k × 384-d chunks: ≈ 236–253 MB owned (anonymous) memory in steady state (≈ 143 MB idle baseline), peak ≈ 310 MB during a first full index with paced upload, query p95 ≤ 7 ms, recall@10 = 1.0 on clustered data, startup 194 ms with the full index.

- Vectors are already memory-mapped by default; the extra page cache is reclaimable by the OS and is not counted as owned memory.
- The proposed "low-memory" profile (on-disk vectors + int8 quantization in RAM + on-disk HNSW) was **measured to be worse** (+~95 MB owned, no latency or recall gain) and is rejected.
- **Upserts go in batches of ≤ 64, paced by embedding throughput (≤ 1000 points/s).** Unpaced bulk upload of 500-point batches peaked at ~800 MB owned; paced upload peaked at ~310 MB.
- **Lazy start:** Qdrant is only started once semantic features are enabled, so the ~143 MB baseline is not paid by users who don't use them.
- Quantization is reconsidered only for much larger dimensions (e.g. 1024–3072-d remote models), which are also truncated via Matryoshka where possible.

## 5. What Qdrant is *not* used for (MVP)
- **Lexical search:** SQLite FTS5 is the keyword engine (needed for UI search, snippets, phrase queries and degraded mode). Qdrant's local BM25 (available since 1.15.2) and 1.20 text-index BM25 are revisited only if the eval shows server-side fusion beats FTS5 + RRF.
- **Graph traversal:** SQLite (ADR-006).
- **Storage of record:** never.

## 6. Future
**Qdrant Edge** (in-process, beta) could replace the sidecar on desktop and enable mobile. Reassess at GA. The `VectorStore` trait keeps that swap local to one crate.
