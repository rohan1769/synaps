# ADR-004: Qdrant as a private, supervised local sidecar; FTS5 as the lexical engine

- **Status:** Accepted (2026-11-28, M0 approval)
- **Date:** 2026-11-28
- **Details:** [qdrant-architecture](../architecture/qdrant-architecture.md), [embedding-pipeline](../architecture/embedding-pipeline.md)

## Decision
1. Bundle the official Qdrant **v1.20.x** binary per platform and run it as a **supervised child process** (own supervisor, not Tauri's shell plugin), on **127.0.0.1** with random ports, a per-install API key via env var, CORS off and telemetry off. Storage lives in app-data, never in the vault.
2. **One collection per embedding profile** plus an **alias** for atomic, zero-downtime model switches; `vault_id` tenant index; deterministic UUIDv5 point IDs from `vault/doc/chunk_key`; chunk text hydrated from SQLite rather than stored in the payload.
3. **SQLite FTS5 is the lexical engine**; Qdrant holds dense vectors only (MVP). Results are fused in Rust with RRF. Qdrant BM25 / sparse vectors are revisited only if the retrieval eval shows a gain.
4. All vector access goes through a **`VectorStore` trait**, keeping Qdrant Edge (in-process) and mobile options open.
5. Degraded mode: if Qdrant is unavailable, everything except semantic retrieval keeps working.

## Consequences
- **+** Private, rebuildable, safe model migrations, keyword search independent of Qdrant.
- **−** One more process to package, sign (macOS) and supervise; ~100 MB binary on disk; no Windows ARM64 build.
- Measured in the M1.0 spike (200k × 384-d, tuned config: 2 HTTP workers, 2 search threads, paced upload): startup 194 ms with index, owned memory ≈ 236–253 MB steady state (≈ 143 MB idle), peak ≈ 310 MB during a first full index, query p95 ≤ 7 ms, loopback-only and API-key enforcement verified. Default collection settings; Qdrant is started lazily only when semantic features are enabled.
