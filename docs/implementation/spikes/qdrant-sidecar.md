# Spike M1.0(d): Qdrant as a supervised local sidecar

> Script: `spikes/qdrant-sidecar/run.sh` · Machine: CachyOS, 12 cores, 31 GiB RAM, NVMe · Qdrant v1.20.2 (official Linux x86_64 binary)

## Question
Can Qdrant run as a private, per-device sidecar within the desktop budgets in the PRD (startup, memory, query latency, local-only security)?

## Run 1: default collection settings, 50k × 384-d points (2026-11-28)

| Metric | Result | Target | Verdict |
|---|---|---|---|
| Startup → `/readyz` | 80 ms | < 2 s | ✅ |
| Binding | HTTP + gRPC on `127.0.0.1` only (random ports) | loopback only | ✅ |
| Request without API key | HTTP 401 | 401/403 | ✅ |
| Upsert (REST, batches of 500, `wait=true`) | 23.7 s ≈ 2.1k points/s | n/a | ✅ faster than local embedding |
| HNSW build after load | 1.0 s | n/a | ✅ |
| Query p50/p95, vault filter | 2.4 / 2.9 ms | < 50 ms | ✅ |
| Query p50/p95, vault + project | 1.1 / 1.3 ms | < 50 ms | ✅ |
| Query p50/p95, vault + type + folder | 0.9 / 1.1 ms | < 50 ms | ✅ |
| Graceful shutdown (SIGTERM) | 346 ms | < 5 s | ✅ |
| RSS idle | 226 MB | — | ⚠️ higher than the 40–100 MB estimate |
| RSS after load / after queries | 786 / 740 MB | app + Qdrant < 1 GB @ 100k chunks | ⚠️ **fails the budget if linear** |
| Disk | 258 MB | — | ⚠️ ~3.3× raw vectors (77 MB) |

### Interpretation
- The security model (loopback, API key) and latency are confirmed with large headroom.
- Memory with **default** settings is too high for the desktop budget. RSS includes mmap'd file pages that the OS can reclaim, so run 2 separates anonymous memory (owned) from file-backed pages, and tests the low-memory profile proposed in [qdrant-architecture §4](../../architecture/qdrant-architecture.md#4-memory-profile).

## Run 2: memory breakdown + `lowmem` profile (2026-11-28)

| | default 50k | lowmem 50k | lowmem 200k |
|---|---|---|---|
| Idle (empty) anon / file | 204 / 20 MB | 207 / 20 MB | 203 / 20 MB |
| After bulk load: anon / file | 503 / 290 MB | 644 / 439 MB | 1382 / 407 MB |
| Query p95 (vault / project / type+folder) | 2.9 / 1.3 / 1.2 ms | 4.7 / 2.9 / 1.3 ms | 10.2 / 2.9 / 2.7 ms |
| recall@10 vs exact | 0.64 | 0.29 | 0.07 |
| Disk | 257 MB | 613 MB | 483 MB |

### Lessons (method errors, not conclusions about Qdrant)
1. **Uniform random vectors are the wrong test data.** In 384-d they are nearly equidistant, so approximate search and quantization appear to fail ("recall" 0.07–0.64). Real embeddings are clustered by topic. → Run 3 uses clustered synthetic vectors (300 topics, intra-topic cosine ≈ 0.75).
2. **Measuring right after a bulk upload overstates memory**: allocator retention and in-flight segment optimisation. The desktop steady state is "Qdrant restarted on an existing index + incremental updates". → Run 3 measures after a 20 s settle **and** after a restart.
3. **~205 MB anonymous baseline at idle** is fixed cost regardless of profile.

## Run 3: clustered data, settle + restart (2026-11-28) — decisive

200k × 384-d clustered points (300 topics), Qdrant v1.20.2.

| | default | lowmem |
|---|---|---|
| Startup → ready, empty / with 200k points | 87 / 253 ms | 86 / 326 ms |
| Peak during bulk upload: anon / file | 807 / 2458 MB | 976 / 1641 MB |
| After load + 20 s: anon / file | 309 / 356 MB | 387 / 52 MB |
| **Steady state after restart: anon** | **291–295 MB** | 387–388 MB |
| Steady state: file-backed (reclaimable page cache) | 425–722 MB | 99–700 MB |
| Query p95 vault / project / type+folder | 3.3 / 2.4 / 1.8 ms | 2.5 / 1.8 / 1.8 ms |
| recall@10 vs exact (default ef / ef=128) | 1.000 / 1.000 | 1.000 / 1.000 |
| Disk | 434 MB | 509 MB |
| Shutdown | 323–350 ms | 323–364 ms |

### Conclusions
1. **Use Qdrant's defaults.** Qdrant already stores vectors in memory-mapped files, so `on_disk` saves nothing; int8 quantization adds a second copy (+~95 MB anon). The `lowmem` profile is rejected.
2. **Owned memory at 200k chunks ≈ 295 MB**, of which ≈ 200 MB is a fixed baseline. File-backed pages are page cache the OS reclaims under pressure; they are not counted against the budget.
3. **Transient peak (~800 MB anon) occurs during bulk upload only.** The real pipeline is rate-limited by embedding (~100–250 chunks/s, ≈10× slower than this benchmark's upload), which should flatten it; re-measure in M5 with the real pipeline and cap batch size/concurrency if needed.
4. **Recall is not a concern at the Qdrant layer** (synthetic clusters are easier than real data; real recall is measured in the M5 retrieval eval).
5. **Lazy start:** because of the ~200 MB baseline, Synapse starts Qdrant only when semantic features are enabled (AI/semantic is off by default), so users who don't use it pay nothing.

## Run 4: `tuned` profile (2026-11-28) — adopted

Default collection settings; server capped at `service.max_workers: 2` and `storage.performance.max_search_threads: 2` (optimizer already at 1 thread); upload paced like the real pipeline (batches of 64, ≤ 1000 points/s); owned-memory peak sampled every 100 ms.

| 200k × 384-d | default (run 3) | **tuned** |
|---|---|---|
| Idle owned memory | 202 MB | **143 MB** |
| Peak owned memory during first full index | 807 MB | **310 MB** |
| Steady state after restart (owned) | 291–295 MB | **236–253 MB** |
| Startup empty / with index | 87 / 253 ms | 38 / 194 ms |
| Query p95 vault / project / type+folder | 3.3 / 2.4 / 1.8 ms | 6.4 / 6.6 / 3.6 ms |
| recall@10 | 1.000 | 1.000 |
| Disk | 434 MB | 430 MB |

Trade-off: ~2–3× query latency (still ≈ 7× under the 50 ms budget) for −29% idle, −62% peak and −15–20% steady-state memory. The peak reduction combines pacing/batching and thread caps; both ship, so they were not separated.

## Decision
- ADR-004 **confirmed**. Qdrant v1.20.x sidecar, default collection settings, loopback + API key + telemetry off, **lazy start**.
- **Shipped server config:** `service.max_workers: 2`, `storage.performance.max_search_threads: 2`, `storage.optimizers.max_optimization_threads: 1` (configurable in advanced settings).
- **Indexing pipeline:** upserts in batches of ≤ 64, paced by embedding throughput (≤ 1000 points/s cap).
- PRD memory NFR (≤ 400 MB owned at 200k chunks) is met with margin: ≈ 250 MB steady, ≈ 310 MB peak.
- Follow-ups for M5: confirm with the real embedding pipeline; measure on a low-end laptop and on Windows.
