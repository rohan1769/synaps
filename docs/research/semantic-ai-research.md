# Semantic Layer & AI Research — Project Synapse

| | |
|---|---|
| Status | Research complete; ready for ADRs |
| Date | 2026-11-28 |
| Scope | Qdrant sidecar, hybrid retrieval, embeddings, chunking, RAG, LLM provider abstraction, ingestion, personal context memory, AI security |
| Fixed inputs | Qdrant = vector DB (local server per device, 127.0.0.1); derived indexes device-local and rebuildable from Markdown/attachments; chat and embedding providers independent; chat providers: Gemini, OpenAI, Anthropic (Ollama later); knowledge graph in SQLite, not Qdrant |

> **Verification note.** Versions, release assets, crate versions and licences were checked live on 2026-11-28 against the GitHub releases API and the crates.io API. Model names and prices were taken from the providers' official pricing pages on the same day. Some items could not be checked first-hand and are marked **(unverified)** or **(estimate)**. In particular, running the Qdrant binary locally to measure RSS and startup time was blocked in this research environment, so the numbers in §1.3 are computed from Qdrant's published sizing formulas and still need a measurement spike.

---

## 0. Decision summary

| Area | Decision |
|---|---|
| Qdrant sidecar | **Feasible.** Bundle the official **v1.20.2** binary as a Tauri sidecar. The app binds it to `127.0.0.1` on a free port, generates a per-install API key and passes it via env var, sets `telemetry_disabled: true`, and stores data under the app data dir. No Windows-ARM64 binary, and Linux aarch64 is musl-only. |
| Collection layout | **One collection per embedding profile** (`chunks__{model_slug}__{dim}`), reached through an alias (`synapse_chunks_active`). Re-index into a new collection, then swap the alias atomically. All vaults share the collection, with `vault_id` as a tenant-indexed payload. |
| Point IDs | `UUIDv5(SYNAPSE_NS, "{vault_id}/{doc_id}/{chunk_key}")`. The collection already encodes the model, so it stays out of the ID. Store `content_hash` in the payload to skip re-embedding unchanged chunks. |
| Default embedding | **Local, via `fastembed` 7.x (ONNX Runtime):** `google/embeddinggemma-300m` (768-d, MRL-truncatable, multilingual). Apache-only fallback: `intfloat/multilingual-e5-small` (384-d) or `BAAI/bge-small-en-v1.5`. Remote options: OpenAI `text-embedding-3-small`, Gemini `gemini-embedding-001`, Voyage `voyage-4-lite`/`voyage-4`. |
| Lexical / hybrid | **Keep SQLite FTS5 as the canonical lexical engine.** Run dense retrieval in Qdrant and fuse in Rust with RRF. Qdrant's BM25 options (server-side `qdrant/bm25` sparse inference since 1.15.2; BM25-scored full-text index since 1.20) work in the self-hosted server but would duplicate FTS5. Keep them as a later optimisation. |
| Reranker | Optional local cross-encoder via fastembed: `jina-reranker-v1-turbo-en` (fast, EN) / `bge-reranker-v2-m3` (multilingual, heavy). Remote options: Voyage / Cohere rerank. Off by default on low-end hardware. |
| Chunking | Heading-aware Markdown chunking (`text-splitter` with its Markdown splitter plus our own heading path). Target about 256–512 tokens, with no overlap across heading boundaries and about 10–15% overlap only inside long sections. Prepend a contextual header (title › heading path). LLM-generated "contextual retrieval" is an opt-in setting. |
| LLM abstraction | **Own trait (`LlmProvider`) in our own crate**, with thin adapters over `reqwest` + SSE for OpenAI (Responses API), Anthropic (Messages) and Gemini. `genai` 0.7.x can serve as an interim backend behind the trait. Not `rig` (too opinionated, and it overlaps our RAG stack). Model lists come from each provider's `/models` endpoint and are never hard-coded. |
| Ingestion | PDF: `pdfium-render` (ship a PDFium dynamic lib), with `pdf_oxide` (pure Rust) as the fallback to evaluate. DOCX/PPTX: `zip` + `quick-xml`. XLSX: `calamine`. HTML clipping: `dom_smoothie` (readability) → `htmd`. OCR: `ocrs` (pure Rust) locally, or a vision LLM on opt-in. Audio: `whisper-rs`. **No Python sidecar for MVP.** Avoid MuPDF (AGPL). |
| Memory | SQLite "facts" table with bi-temporal fields (`valid_from/valid_to` and `recorded_at/superseded_at`), provenance (source note + span + extractor + model), and a mem0-style ADD/UPDATE/INVALIDATE/NOOP reconciler. The user can review and edit everything. Markdown export (`_context/*.md`) is the human-visible truth. |
| AI security | Treat all retrieved content as untrusted data: spotlighting (delimiters + datamarking), tool tiers (read tools run automatically; write/network tools need approval), egress minimisation, and per-provider retention disclosure. |

---

## 1. Qdrant as a desktop sidecar

### 1.1 Version and binaries (verified via GitHub API, 2026-11-28)

The latest stable release is **v1.20.2** (2026-11-16). 1.20.0 shipped on 2026-10-22, and the Rust client `qdrant-client` **1.20.0** was released the same day.
Sources: https://github.com/qdrant/qdrant/releases · https://qdrant.tech/blog/qdrant-1.20.x/ · https://crates.io/crates/qdrant-client

| Release asset (v1.20.2) | Compressed | Notes |
|---|---|---|
| `qdrant-x86_64-unknown-linux-gnu.tar.gz` | 35.4 MB | Unpacked binary is **97.5 MB** (not stripped; verified locally). `strip` would save some of that **(estimate)**. |
| `qdrant-x86_64-unknown-linux-musl.tar.gz` | 35.6 MB | Static; most portable across distros. |
| `qdrant-aarch64-unknown-linux-musl.tar.gz` | 32.3 MB | **Only** aarch64 Linux build (no gnu). |
| `qdrant-aarch64-apple-darwin.tar.gz` | 29.9 MB | macOS Apple Silicon. |
| `qdrant-x86_64-apple-darwin.tar.gz` | 33.5 MB | macOS Intel. |
| `qdrant-x86_64-pc-windows-msvc.zip` | 32.5 MB | Windows x64. **No Windows ARM64 asset.** Building from source works (1.16.3 fixed the ARM64 build). |
| `qdrant-x86_64.AppImage`, `qdrant_1.20.2-1_amd64.deb` | 37.5 / 26.1 MB | Not useful for bundling. |

**Implications.** Expect about 30–36 MB of download per platform and about 90–100 MB on disk. A CI job should fetch pinned assets, verify their SHA-256 hashes, and rename them to Tauri's `externalBin` target-triple convention (`qdrant-x86_64-pc-windows-msvc.exe`, etc.). On macOS the sidecar must be **code-signed and notarised inside the app bundle** (hardened runtime). For Windows ARM64, either build Qdrant ourselves or run the x64 binary under emulation.

### 1.2 Configuration for a private localhost sidecar

Keys were verified against `config/config.yaml` at tag v1.20.2 (https://github.com/qdrant/qdrant/blob/v1.20.2/config/config.yaml). Every key can be overridden as `QDRANT__SECTION__KEY` env vars.

```yaml
# generated by Synapse at first run: <app_data>/qdrant/config.yaml
log_level: WARN
telemetry_disabled: true               # default is false (= telemetry ON)
storage:
  storage_path: <app_data>/qdrant/storage
  snapshots_path: <app_data>/qdrant/snapshots
  temp_path: <app_data>/qdrant/tmp
  # payload.memory defaults to cold (mmap, not pre-loaded)
  performance:
    max_search_threads: 0              # auto; consider capping to cores/2 on laptops
  optimizers:
    max_optimization_threads: 1        # keep background indexing gentle on laptops
service:
  host: 127.0.0.1                      # default is 0.0.0.0 — MUST override
  http_port: <free port chosen by app> # default 6333; avoid clashing with a dev Qdrant
  grpc_port: <free port chosen by app> # default 6334; qdrant-client (Rust) uses gRPC
  enable_cors: false                   # default true; webview never talks to Qdrant directly
  # api_key / read_only_api_key supplied via env, not file/CLI args
```

| Concern | Recommendation |
|---|---|
| Binding | `service.host: 127.0.0.1`. Never use `0.0.0.0`; the shipped default is `0.0.0.0`. Cluster mode stays off, so no p2p port opens. |
| API key | Generate 32 random bytes per install and store them in the OS keychain (or an app-data file with 0600 permissions). Pass the key to the child via `QDRANT__SERVICE__API_KEY`. Env vars are not visible in `ps` argv the way CLI args are. Even on localhost this stops other local processes and browser pages (DNS rebinding) from reading the vault's embeddings and payloads. |
| Read-only key | `QDRANT__SERVICE__READ_ONLY_API_KEY` (supported since 1.7). Give it to any future plugin or MCP surface that only needs search. The Rust core keeps the read-write key. 1.20 also enforces the API key on internal requests by default. |
| REST vs gRPC | `qdrant-client` (Rust) is **gRPC** (port 6334). Use REST (6333) for `/healthz`, `/readyz` and `/livez` probes and for debugging. Both ports bind to loopback. |
| Telemetry | `telemetry_disabled: true` or `QDRANT__TELEMETRY_DISABLED=true`. This is mandatory for a privacy-first app, because the shipped default reports anonymised usage. |
| Storage path | Use the per-device app data dir, **never** inside the vault, because a vault on a sync service must not carry the index. Example paths: `~/.local/share/synapse/qdrant`, `%LOCALAPPDATA%\Synapse\qdrant`, `~/Library/Application Support/Synapse/qdrant`. |
| Health | `GET /healthz` (process up), `GET /livez`, and `GET /readyz` (collections loaded, ready to serve). The supervisor polls `/readyz` with backoff before it enables semantic features. |
| Low memory | Use memory tiers (new `memory` parameter since **1.19**: `pinned` / `cached` / `cold`) and quantization (§1.3). `storage.low_memory_mode` (1.18+) is a recovery knob that loads everything as on-disk to avoid crash loops on startup. |
| Snapshots | These are optional because the index is rebuildable. They still help when a **remote** embedding model was used, since re-embedding then costs money and time: snapshot after a full index and restore before re-embedding. Snapshots stay device-local and are never synced. |
| Shutdown | On Unix, send SIGTERM, then wait up to 5 s, then SIGKILL. Qdrant flushes the WAL (default `flush_interval_sec: 5`). **Windows has no SIGTERM.** Tauri's `CommandChild::kill()` calls `TerminateProcess` (a hard kill). Qdrant is WAL-backed, so a hard kill is crash-safe but replays the WAL on the next start. Better: spawn the child in a **Job Object** with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`, so the child also dies if the app crashes, and accept WAL replay. Optionally try `GenerateConsoleCtrlEvent(CTRL_BREAK)` with `CREATE_NEW_PROCESS_GROUP` first **(unverified that Qdrant handles CTRL_BREAK gracefully; spike)**. |
| Single instance | Write a lockfile with the PID and port. On start, probe for a stale instance and kill it before spawning. Two Qdrant processes must never open the same storage. |
| Startup time | **Estimate:** sub-second for empty storage. With the `cached` tier, startup grows with collection size because Qdrant warms the page cache; the `cold` tier starts fastest. Measure in the spike. |
| Dev | `docker run -p 127.0.0.1:6333:6333 -p 127.0.0.1:6334:6334 -e QDRANT__SERVICE__API_KEY=dev -v $PWD/.qdrant:/qdrant/storage qdrant/qdrant:v1.20.2`. The Docker image also serves the Web UI at `/dashboard`, which is handy for inspecting collections. Do **not** bind-mount storage from a Windows path into Docker/WSL. A storage-corruption bug in that setup was fixed in 1.16.2, but it remains slow. |

**Windows considerations.**
- There is no ARM64 binary.
- Defender real-time scanning of mmap'd segment files can slow indexing, so document an optional exclusion. Do not set it automatically.
- Use long-path-safe storage paths.
- File locking caused collection-deletion failures, fixed in **1.20.1** ("Fix collection deletion on Windows"), so pin ≥1.20.1.
- A snapshot drive-letter parsing bug was fixed in 1.19.0.
- Hide the console window with the `CREATE_NO_WINDOW` creation flag.

**Alternative noted, not chosen:** **Qdrant Edge** (`qdrant-edge` crate 0.9.0, Apache-2.0, beta) is an in-process embedded Qdrant ("SQLite for vector search"). It needs no sidecar, port, API key or shutdown handling. Trade-offs: no background optimizer (optimisation must be triggered explicitly) and beta maturity. This conflicts with the fixed "local server" decision, but it is worth re-evaluating once it is GA, because it would delete most of §1.2. Source: https://qdrant.tech/documentation/edge/

### 1.3 RAM footprint estimates for 10k–200k chunks

Formulas come from Qdrant Capacity Planning (https://qdrant.tech/documentation/capacity-planning/):
- `dense = N·dim·bytes`
- `hnsw = N·m·2·4B·1.2`, with m=16
- ID tracker ≈ 52 B/point
- `quantized = N·dim·quant_bytes`

Process baseline RSS (empty) is **not measured (estimate 40–100 MB)**.

| Chunks | Model dim | float32 vectors (`cached`, page cache) | HNSW | int8 SQ pinned | Recommended config RAM (vectors cold + int8 pinned + HNSW cached) |
|---|---|---|---|---|---|
| 10k | 384 | 15 MB | 1.5 MB | 4 MB | ≈ 6 MB + baseline |
| 10k | 768 | 31 MB | 1.5 MB | 8 MB | ≈ 10 MB + baseline |
| 50k | 768 | 154 MB | 8 MB | 38 MB | ≈ 48 MB + baseline |
| 200k | 768 | 614 MB | 31 MB | 154 MB | ≈ 195 MB + baseline |
| 200k | 1024 | 819 MB | 31 MB | 205 MB | ≈ 246 MB + baseline |
| 200k | 3072 (Gemini full) | 2.46 GB | 31 MB | 614 MB | ≈ 655 MB, so truncate via MRL to 768 |

`cached`/`cold` vectors are mmap'd page cache, which the OS can evict; they are not heap. 1.20 adds `turbo8`/`turbo16` datatypes and TurboQuant `bits4`/`bits8` quantization (1.18+) for further compression. **Recommendation:**
- For collections of 50k points or more: `vectors.memory: cold`, `quantization_config.scalar{type:int8, memory: pinned}` (or `turbo8`), `hnsw_config.memory: cached`, and `payload.memory: cold`.
- Below 50k points, keep the defaults.

Always validate recall@10 against unquantized results with our eval set (§5.6).

---

## 2. Qdrant features for hybrid retrieval

| Feature | Status (1.20) | Notes |
|---|---|---|
| Named vectors (dense + sparse in one point) | GA | `vectors: {"dense": {...}}`, `sparse_vectors: {"bm25": {"modifier": "idf"}}`. Each named dense vector has its own HNSW index and memory tier. |
| Sparse vectors + IDF modifier | GA (since 1.10) | Qdrant computes IDF server-side from collection stats, so clients upload TF-only BM25 vectors. https://qdrant.tech/documentation/search/text-search/sparse-vector-search/ |
| **Server-side BM25 inference `qdrant/bm25`** | **Works in self-hosted OSS since v1.15.2** (release note: "Implement BM25 inference in Qdrant locally"; 1.15.3 fixed parameter defaults; 1.19.0 added explicit stemmer disable; 1.19.2 moved it to a blocking thread) | Upsert `{"text": "...", "model": "qdrant/bm25"}` as a sparse vector value. **Correction to some docs and search summaries:** the decision table in https://qdrant.tech/documentation/inference/ steers self-hosted users toward client-side FastEmbed, but the release notes confirm local BM25 inference. Other server-side models (dense, cloud-hosted) are Cloud-only. |
| **BM25 scoring on full-text payload index** | **New in 1.20** | Create a `text` index with `"scoring": true` plus an optional snowball `stemmer` and `stopwords`. Query with `{"query": {"text": "..."}, "using": "<field>"}`, with per-query `k`/`b`. It can be used as a **prefetch** inside hybrid queries. Corpus stats are per shard, and per-tenant stats are available. https://qdrant.tech/documentation/search/text-search/full-text-search/ |
| Query API + prefetch + fusion | GA (since 1.10) | `prefetch: [{query: dense, using: "dense", limit: 50}, {query: sparse/text, using: "bm25", limit: 50}], query: {fusion: "rrf"}` (or `"dbsf"`). Nested prefetch enables multi-stage pipelines (for example, quantized → full-precision rescoring). https://qdrant.tech/documentation/search/hybrid-queries/ |
| Payload indexes & filtering | GA | Index types: `keyword` (note_type, folder, project, tags[], vault_id), `datetime` (created/modified/due), `integer`, `bool`, `uuid`, `text`. 1.20 adds **per-element nested indexes** (7–38× faster nested filters) and substring match. Filtered HNSW (ACORN stats exposed in 1.19.2) keeps filtered recall high. |
| Multitenancy by vault | GA | Create a `keyword` index on `vault_id` with `is_tenant: true`, which co-locates a tenant's points. Every query carries `must: [{key: vault_id, match: ...}]`. Use one collection for all vaults, not one per vault. |
| Folder scoping | Pattern | Store `folder_ancestors: ["Projects", "Projects/Alpha"]` as an indexed keyword array, so "folder and subfolders" is a single `match` filter. |
| Grouping | GA | `POST /collections/{c}/points/query/groups` with `group_by: "doc_id"`, `group_size: 2–3`, `limit: N` returns the top N **notes** with their best chunks, which suits citations and "related notes". |
| Aliases | GA | `POST /collections/aliases` with `delete_alias` + `create_alias` in **one atomic request** enables zero-downtime model swaps. |
| Rust client | `qdrant-client` **1.20.0** (Apache-2.0, 3.1M downloads in 90 days) | gRPC (tonic), builder API, typed Query API. The major/minor version tracks the server, so pin both together. |

### 2.1 Collection layout recommendation

| Option | Pros | Cons | Verdict |
|---|---|---|---|
| **A. One collection per embedding profile + alias** (`chunks__embgemma300m__768`, alias `synapse_chunks_active`) | Clean re-index: build the new collection in the background while the old one serves, then swap the alias atomically and drop the old one. Dimension and distance are fixed per collection. Simple deletes. A failed re-index never corrupts the live index. | Duplicate payload storage during a migration (temporary). | **Chosen** |
| B. Named vectors per model in one collection (`dense_gemma`, `dense_openai3s`) | One point per chunk; can query either model. | Adding or removing a named vector requires collection-level changes. Every point must be updated to fill the new vector, and a half-filled state is confusing. Deleting an old model's vector space is awkward. | Use only for a deliberate multi-vector design (e.g. text + image), not for model migration. |

**Payload per point (chunk):**
- Identity: `vault_id`, `doc_id` (stable note ID from SQLite), `path`, `title`, `heading_path[]`, `anchor`.
- Location: `line_start`, `line_end`, `chunk_ordinal`.
- Note metadata: `note_type`, `folder_ancestors[]`, `project_ids[]`, `tags[]`, `created_at`, `modified_at`.
- Provenance: `source_kind` (note | pdf | web_clip | transcript | ocr), `content_hash`, `embed_profile`.
- Text: optionally `text` (or keep text only in SQLite and hydrate it after search, which is preferred to minimise duplication).

**Point IDs.**
```
id = UUIDv5(SYNAPSE_POINT_NS, format!("{vault_id}/{doc_id}/{chunk_key}"))
chunk_key = heading-anchor path + "#" + ordinal within that section   // e.g. "intro/setup#2"
```
Keying on the heading path means an edit in one section does not shift the IDs of chunks in other sections, which is better than a document-global ordinal. The model is implicit in the collection name. Upserts are idempotent, and deleting a note is `delete(filter: doc_id == X)`.

**Incremental updates.** The SQLite `chunks` table holds `(doc_id, chunk_key, content_hash, embed_profile, embedded_at)`. On a file change: re-chunk, diff the content hashes, embed only new or changed chunks, upsert them, and delete removed `chunk_key`s. Hash over `contextual_header + chunk_text`, so a heading rename also re-embeds the chunk.

---

## 3. Embeddings

### 3.1 Local embedding in Rust

| Option | Version (2026-11) | Licence | Notes |
|---|---|---|---|
| **`fastembed`** | **7.8.0** (2026-11-22; 3.0M downloads in 90 days) | Apache-2.0 | ONNX via `ort`, plus HF `tokenizers`. Synchronous API (no Tokio needed). Models download from HF on first use into `FASTEMBED_CACHE_DIR`, so the app must set that and offer an offline pre-download. Offers dense, sparse (SPLADE++, BGE-M3, opensearch inference-free sparse), image (CLIP, nomic-vision) and **rerankers**. Some models (Qwen3, nomic-v2-moe) use the **candle** backend behind feature flags. https://github.com/Anush008/fastembed-rs |
| `ort` directly | 2.0.0-rc.15 (wraps ONNX Runtime 1.31) | MIT/Apache | Use for custom ONNX models. Choose the `load-dynamic` feature (ship `onnxruntime` shared lib per platform) or static download-binaries. Execution providers: CoreML (macOS), DirectML (Windows), CUDA. Still a release candidate after 2+ years, but it is the de-facto standard. |
| `candle` | candle-core 0.11.1 | MIT/Apache | Pure-Rust inference (no C++ runtime), with Metal and CUDA. Slower than ORT on CPU for BERT-class models **(estimate)**, but simpler to ship. |
| **Ollama** `/api/embed` | external | MIT | `POST /api/embed {"model": "...", "input": [..]}`. Models: `nomic-embed-text`, `mxbai-embed-large`, `embeddinggemma`, `qwen3-embedding`, `bge-m3`. Good for users who already run Ollama, but must not be a hard dependency. `ollama-rs` 0.3.6. |

**Candidate local models (all available in fastembed 7.x):**

| Model | Dim (MRL) | Max tokens | Params / ONNX size | Languages | Licence | Fit |
|---|---|---|---|---|---|---|
| **google/embeddinggemma-300m** | 768 (512/256/128) | 2048 | 308M; Q4 build available (`EmbeddingGemma300MQ4`) | 100+ | **Gemma Terms of Use** (commercial OK, use-policy flow-down; legal review needed) | **Default.** Best quality under 500M params on multilingual MTEB at release (2025-09). Task prompts required (`task: search result \| query: ...`). |
| intfloat/multilingual-e5-small | 384 | 512 | 118M (~470 MB fp32) | ~100 | MIT | Apache/MIT-clean multilingual fallback. Requires `query:`/`passage:` prefixes. |
| BAAI/bge-small-en-v1.5 | 384 | 512 | 33M (~130 MB fp32; fp16 `Q` variant) | EN | MIT | Fastest; low-end and English-only option. |
| nomic-ai/nomic-embed-text-v1.5 | 768 (MRL→64) | 8192 | 137M (~550 MB) | EN | Apache-2.0 | Long context (whole short notes). |
| snowflake-arctic-embed-m / -l | 768 / 1024 | 512 | 110M / 335M | EN | Apache-2.0 | Strong English retrieval. |
| BAAI/bge-m3 | 1024 (+ sparse + multivector) | 8192 | 568M (~2.2 GB fp32) | 100+ | MIT | Highest-quality multilingual, but too heavy for a default. |
| Qwen/Qwen3-Embedding-0.6B | 1024 (MRL 32–1024) | 32k | 0.6B (candle, `qwen3` feature) | 100+ | Apache-2.0 | Quality upgrade for GPU/Apple Silicon machines. |

**CPU throughput (estimates, to be benchmarked).** On an 8-core x86 laptop with 256-token chunks: bge-small ≈ 200–500 chunks/s; e5-small ≈ 100–250/s; EmbeddingGemma-300M ≈ 30–80/s (Q4 faster). At 50/s, 200k chunks take about 70 min for the first full index. Run the job in the background, throttled, resumable and prioritised (open or recent notes first). Incremental edits take milliseconds.

### 3.2 Remote embedding APIs (prices verified 2026-11-28 unless noted)

| Provider / model | Dim (MRL options) | $ / 1M tokens | Notes | Source |
|---|---|---|---|---|
| OpenAI `text-embedding-3-small` | 1536 (`dimensions` param) | **$0.02** | Cheapest good default; no newer OpenAI embedding is listed. | https://developers.openai.com/api/docs/pricing |
| OpenAI `text-embedding-3-large` | 3072 (truncatable) | $0.13 | | same |
| Google `gemini-embedding-001` | 3072 (rec. 3072/1536/768) | **$0.15** (batch $0.075); free tier available | Text-only. Free tier = data may be used to improve products. | https://aistudio.google.com/docs/pricing |
| Google `gemini-embedding-2` | (unverified dims) | text $0.20 (batch $0.10) | **Multimodal** (text, image, audio, video, PDF in one space), a possible future for attachment search. | same |
| Voyage `voyage-4-lite` / `voyage-4` / `voyage-4-large` | 1024 default (256/512/2048, unverified) | $0.02 / $0.06 / $0.12; first 200M tokens free | Strong retrieval quality; now MongoDB-owned. | https://docs.voyageai.com/docs/pricing |
| Cohere `embed-v4.0` | 1536 (256/512/1024) | ~$0.12 text **(unverified 2026)** | 128k context, multimodal. | https://cohere.com/pricing |

**Matryoshka truncation.** MRL models (EmbeddingGemma, nomic-v1.5, OpenAI-3, Gemini, Voyage-4, Qwen3) can be truncated to a prefix and then **re-normalised**. The truncated dimension is part of the embedding profile, and therefore part of the collection name. A typical result is 768→256 at about a 1–3% quality loss **(general finding; validate on our eval set)**.

**Cost sanity check.** A 200k-chunk vault at about 300 tokens per chunk is 60M tokens, which costs about **$1.20** with `text-embedding-3-small` and about $9 with `gemini-embedding-001`. Remote embedding cost is negligible. The real concerns are privacy, offline use, and re-embedding when the model changes.

### 3.3 Rerankers

| Option | Size / cost | Latency for 50 candidates | Notes |
|---|---|---|---|
| fastembed `jina-reranker-v1-turbo-en` | ~38M params | low (estimate 100–300 ms CPU) | English; best local default when reranking is enabled. |
| fastembed `bge-reranker-base` | 278M | medium | EN/ZH. |
| fastembed `bge-reranker-v2-m3` | 568M | high on CPU (estimate 1–3 s) | Multilingual quality option. |
| fastembed `jina-reranker-v2-base-multilingual` | 278M | medium | Multilingual. Licence is CC-BY-NC-4.0 **(check before shipping)**. |
| Voyage `rerank-2.5` / `-lite` | ~$0.05 / $0.02 per 1M tokens (third-party listing, unverified) | network | Sends chunk text to a third party. |
| Cohere `rerank-v3.5` | ~$2 per 1k searches (unverified 2026) | network | |

Recommendation: reranking is **off by default** on battery or low-end machines. When enabled, rerank the top 30–50 fused candidates down to 8–12 for context. Anthropic's contextual retrieval study measured a reduction in retrieval failures from adding a reranker on top of hybrid search (see §4.3).

---

## 4. Chunking Markdown notes

### 4.1 Strategy

| Aspect | Recommendation | Evidence / rationale |
|---|---|---|
| Unit | Split on the **heading hierarchy** first (H1–H6 sections), then paragraphs, lists, code blocks and tables as atomic blocks. Fall back to sentences only for oversized blocks. Never split inside fenced code or a table row. | Notes are already semantically sectioned by their author, and structure-aware splitting beats fixed windows on structured documents. |
| Size | **Target 256–512 tokens, hard max about 800.** Merge tiny sibling sections (<64 tokens) with their neighbours under the same parent. Short notes (<~400 tokens) become a single chunk. | Chroma's chunking evaluation (2024) found ~200–400-token recursive chunks among the best performers for recall/IoU (https://research.trychroma.com/evaluating-chunking). Very large chunks dilute embeddings, and small ones lose context. |
| Overlap | **0 across heading boundaries.** Use about 10–15% (one sentence or paragraph) only when splitting a long section. | The Chroma study found overlap adds tokens without consistent recall gains. Contextual headers (below) restore the context that overlap would otherwise carry. |
| Contextual header | Prepend `"{note title} › {H1} › {H2}\n{optional: tags/project}\n\n"` to the **embedded** text. Store the raw chunk separately for display. | A cheap and effective form of "contextual chunk headers". It disambiguates chunks like "Next steps" across hundreds of notes. |
| Frontmatter | Exclude YAML frontmatter from chunk text and map it to payload filters (tags, type, project). Embed `title`/`aliases` in the header. | |
| Links | Resolve `[[wikilinks]]` to the target note's title text in the embedded string, and keep the raw form for display. Outlinks go to the SQLite graph, not to embeddings. | |
| Location | Record `line_start`/`line_end` and a heading anchor for each chunk, so citations can deep-link and highlight. | |
| Library | `text-splitter` 0.33.6 (MIT) has `MarkdownSplitter` with token sizing via `tokenizers`/`tiktoken-rs`. Parse headings with `pulldown-cmark` 0.13 or `comrak` 1.2 for the heading-path and line maps. | https://crates.io/crates/text-splitter |

### 4.2 Late chunking

Late chunking (Günther et al., Jina, 2024) embeds the **whole document** with a long-context model, then mean-pools token embeddings per chunk span, so each chunk vector carries document context (https://arxiv.org/abs/2409.04701). It needs long-context models with token-level output (jina-v2/v3, nomic 8k, bge-m3) and custom pooling (`ort` directly, not fastembed's pooled API). **Verdict:** contextual headers cover most of the benefit for notes. Defer late chunking to post-MVP; consider it for long PDFs and transcripts.

### 4.3 Anthropic "Contextual Retrieval"

For each chunk, an LLM writes 50–100 tokens situating it in the whole document. That text is prepended before embedding **and** before BM25 indexing (https://www.anthropic.com/news/contextual-retrieval). Reported top-20 retrieval failure reductions:
- 35% with contextual embeddings
- 49% with contextual embeddings + contextual BM25
- 67% with the above + reranking

Reported cost: about $1.02 per 1M document tokens with prompt caching (2024 Haiku pricing).

| For a personal vault | Assessment |
|---|---|
| Cost | 60M tokens (200k chunks) with a cheap model (e.g. `claude-haiku-5-5` at $0.10/M input with the whole note cached, `gpt-6-luna`, or `gemini-3.1-flash-lite`) works out to single-digit dollars per full pass **(estimate)**. Incremental cost is tiny. |
| Privacy | The **entire vault** is sent to a chat provider, which conflicts with the privacy-first default. |
| Benefit | Highest for long, poorly structured documents (PDFs, transcripts, web clips). Lower for well-headed personal notes, where contextual headers already help. |
| Verdict | **Opt-in per source type** ("Enhance attachments with AI context"). Local-LLM variant via Ollama later. Cache the generated context in SQLite keyed by `content_hash`. |

---

## 5. RAG design

### 5.1 Pipeline

```
user query
  → (optional) query rewrite / expansion   [cheap LLM; skip for short keyword queries]
  → scope resolution (current note | folder | project | tag | vault | personal context)
  → parallel retrieval:
       a) Qdrant dense (filter = scope)            top 50
       b) SQLite FTS5 bm25() (same scope via JOIN) top 50
       c) (optional) graph expansion: 1-hop neighbours of top notes from SQLite graph
  → fuse: RRF (k=60) in Rust, dedupe by chunk, cap per-note (max 3 chunks/note)
  → (optional) rerank top 30–50 → 8–12
  → context assembly with citation IDs + token budget
  → LLM (streaming) → answer with [n] citations → UI resolves to note path + heading + lines
```

### 5.2 FTS5 vs Qdrant BM25: is FTS5 redundant?

| Criterion | SQLite FTS5 | Qdrant sparse `qdrant/bm25` / 1.20 text-index BM25 |
|---|---|---|
| Needed anyway for UI keyword search (instant, phrase `"..."`, prefix `foo*`, boolean, `NEAR`, `snippet()`/`highlight()`) | **Yes** | Partial: no snippets or highlights, and phrase support is via filters. |
| Works when Qdrant is down, starting up or re-indexing | **Yes** | No |
| Updated transactionally with note save | **Yes** (same DB transaction) | Separate write path |
| Filters by metadata | JOIN against SQLite tables (tags, folders, tasks, graph) | Payload filters |
| Server-side fusion in one call | No (fuse in Rust; trivial) | Yes (prefetch + RRF) |
| Tokenisation / stemming | `unicode61`/`porter`/`trigram` tokenisers | Snowball stemmers, stopwords, `code` tokenizer (1.20) |

**Recommendation.** FTS5 is **not** redundant. It is the canonical lexical retriever (a chunk-level `fts_chunks` external-content table plus a note-level table). The lexical leg of hybrid search is FTS5, fused with Qdrant dense results in Rust via RRF, which is about 30 lines of code. Store dense vectors only in Qdrant for MVP. This gives:
- one tokenizer configuration for lexical search
- a degraded mode where lexical search works without Qdrant
- no duplicate lexical index to keep in sync

Revisit Qdrant BM25 or learned-sparse vectors (SPLADE / opensearch inference-free sparse via fastembed) if the eval shows single-call server-side fusion or learned sparse retrieval measurably improves nDCG.

Use the `trigram` tokenizer as a secondary FTS5 table for CJK and substring search.

### 5.3 Fusion & assembly

- **RRF** score = Σ 1/(k + rank), with k = 60. It is robust and needs no score calibration. DBSF exists in Qdrant if both legs ever move server-side.
- **Per-note diversity:** at most 3 chunks per note. Adjacent chunks of the same section merge into one passage, so the model sees contiguous text.
- **Citation format sent to the LLM:** `<source id="3" path="Projects/Alpha.md" heading="Risks" lines="40-58">…</source>`. The model cites `[3]`. The UI maps `3` to an `obsidian://`-style internal link with a line highlight. Ask for citations per claim, and post-validate that cited IDs exist.
- **Token budget:** reserve the system prompt, tools and personal context (about 1–2k), then pack sources by fused rank until the budget is reached (default 8–16k tokens, configurable per model context).

### 5.4 Scope filters

| Scope | Implementation |
|---|---|
| Current note | `doc_id == X`. For short notes, skip retrieval and send the whole note. |
| Folder (recursive) | `folder_ancestors` contains the folder |
| Project | `project_ids` contains P (from frontmatter or graph) |
| Tag / type / date | keyword / datetime payload filters, plus equivalent SQL predicates on the FTS5 leg |
| Vault | `vault_id == V` (always applied) |
| Personal context | Separate retrieval over the SQLite facts store (§8). It is injected as a compact "About the user" block, only when enabled for the chat. |

### 5.5 Agentic retrieval (tools)

| Tool | Tier | Description |
|---|---|---|
| `search_notes(query, scope?, k?)` | read, auto | Hybrid search; returns chunk snippets + citation IDs. |
| `get_note(path_or_id, section?)` | read, auto | Returns full text or one section, truncated to a budget. |
| `list_notes(filter)` | read, auto | Metadata listing (folder/tag/date). |
| `list_tasks(filter)` | read, auto | Tasks from SQLite. |
| `graph_neighbors(note_id, depth≤2, rel_types?)` | read, auto | Backlinks, outlinks and typed relations from the SQLite graph. |
| `get_personal_context(topic?)` | read, auto (if enabled) | Facts with provenance. |
| `create_note`, `append_to_note`, `update_task`, `add_fact` | **write, user approval** | Shows a diff/preview before applying. |
| `fetch_url` | **network, user approval** | Exfiltration vector (§9). |

Use single-shot RAG for normal chat (cheaper, faster). Switch to an agent loop with tools only when the user asks a multi-hop question or explicitly uses "research" mode. Cap the loop at 6–8 tool calls.

### 5.6 Evaluation

| Metric | Meaning | Use |
|---|---|---|
| Recall@K (K=5,10,20) | Fraction of relevant chunks or notes retrieved | Primary metric for the retrieval stage (before LLM) |
| Precision@K | Relevant fraction of the top K | Context-noise check |
| MRR | 1 / rank of the first relevant result | "Find that note" queries |
| nDCG@10 | Graded relevance with rank discount | Comparing rerankers and fusion settings |
| Faithfulness / citation accuracy | Are answer claims supported by the cited chunks? | End-to-end, LLM-as-judge |

**Tooling.** A small **Rust eval harness** in the repo (`synapse-eval` binary) runs queries through the real retrieval code and computes the metrics above from a JSONL gold set. Optionally export results to Python `ragas` (faithfulness, context precision) for generation-quality checks. `ranx` (Python) can compute IR metrics too. Keep the harness in Rust so it exercises production code.

**Building a labelled set from a personal vault:**
1. **Synthetic queries.** Sample about 200 chunks stratified by folder, type and length. A capable LLM writes 1–2 realistic questions per chunk that the chunk answers, and the user can exclude sensitive folders. The gold label is that chunk and its note.
2. **Known-item queries.** Use note titles and aliases paraphrased as queries; the gold label is the note.
3. **Real usage (opt-in, local only).** Log queries plus which cited source the user clicked or kept. These are implicit labels.
4. **Hand-curated 30–50 hard queries:** multi-hop, temporal ("what did I decide about X last spring"), and lexical (IDs, code, names).
5. Keep a public **synthetic fixture vault** (for example, a few hundred generated notes) in CI for regression testing. Personal gold sets stay on device.

---

## 6. LLM provider abstraction in Rust

### 6.1 Crate landscape (crates.io, 2026-11-28)

| Crate | Version / updated | Downloads (90 d) | Providers | Verdict |
|---|---|---|---|---|
| **`genai`** | **0.7.6 / 2026-11-28** | 337k | Native protocols: OpenAI (Chat + **Responses**), Anthropic, Gemini (+ Interactions API), Ollama, Vertex, Bedrock, Groq, xAI, DeepSeek, Cohere, and others. Custom endpoints. Streaming, tools, images, reasoning effort. MIT/Apache. | **Best multi-provider client.** Pre-1.0 with frequent breaking changes. Suitable as an interim backend behind our trait. |
| `rig-core` | 0.47.1 / 2026-11-25 | 2.39M | Many providers, agents, tools, RAG, vector-store integrations (incl. Qdrant) | A framework. Its RAG and agent abstractions overlap and conflict with ours. **Not chosen.** |
| `async-openai` | 0.43.0 / 2026-11-01 | 3.83M | OpenAI (+ OpenAI-compatible) | Solid typed client, OpenAI-only. |
| `llm` (graniet) | 1.3.8 / 2026-04-19 | 21k | Multi-backend | Lower activity. |
| `gemini-rust` | 3.0.0 / 2026-11-27 | 17k | Gemini | Active, single-provider. |
| `anthropic-ai-sdk` / `anthropic-sdk-rust` / `misanthropy` | 0.2.27 (2026-01) / 0.1.1 (2025-06) / 0.0.8 (2025-06) | <7k | Anthropic (unofficial) | **Stale.** Anthropic has no official Rust SDK. |
| `ollama-rs` | 0.3.6 / 2026-07 | 123k | Ollama | For the later local phase (or via genai). |
| `tiktoken-rs` | 0.12.1 | 12M | OpenAI tokenisers | Local estimate only. |

### 6.2 Recommendation: own trait, thin adapters

The three providers diverge on exactly the features we need, and crates lag behind provider APIs by weeks:
- prompt-caching markers
- structured-output schemas
- thinking/reasoning blocks that must be replayed unchanged
- refusal stop reasons
- server tools
- token-count endpoints

Define the boundary ourselves:

```rust
#[async_trait]
pub trait LlmProvider: Send + Sync {
    fn id(&self) -> ProviderId;
    async fn list_models(&self) -> Result<Vec<ModelInfo>>;          // dynamic, cached 24h
    async fn chat_stream(&self, req: ChatRequest) -> Result<BoxStream<'static, Result<ChatEvent>>>;
    async fn count_tokens(&self, req: &ChatRequest) -> Result<TokenCount>; // native endpoint or estimate
    fn capabilities(&self, model: &str) -> Capabilities;            // tools, json_schema, vision, caching, ctx window
}
pub enum ChatEvent { TextDelta(String), ReasoningDelta(String), ToolCall{id,name,args_json}, Usage(Usage), Stop(StopReason) }
```

Implement each adapter with `reqwest` + `eventsource-stream` (SSE), about 400–800 LOC per provider. `genai` can sit behind the same trait for a fast start and for long-tail providers (Ollama, OpenAI-compatible endpoints).

| Capability | OpenAI | Anthropic | Gemini |
|---|---|---|---|
| Endpoint | Responses API `POST /v1/responses` (send `store: false` explicitly; it defaults to true) | `POST /v1/messages` | `POST /v1beta/models/{m}:streamGenerateContent?alt=sse` |
| Streaming | SSE typed events | SSE (`content_block_delta`, …) | SSE chunks |
| Tool calling | `tools[]` function + `strict` | `tools[]` + `strict: true`. Forced `tool_choice` any/tool returns a 400 on the newest models (Opus 5.5, Sonnet 5.5, Fable 5.x), so use `auto` + prompt. | `functionDeclarations` |
| Structured output | `text.format: json_schema` | `output_config.format` (JSON schema) | `responseMimeType: application/json` + `responseJsonSchema` |
| Token counting | `tiktoken-rs` estimate | `POST /v1/messages/count_tokens` | `:countTokens` |
| Prompt caching | Automatic prefix caching (cached input discounted) | Explicit `cache_control` breakpoints (max 4); verify `usage.cache_read_input_tokens` | Implicit caching + explicit `cachedContents` |
| Model list | `GET /v1/models` | `GET /v1/models` (incl. `max_input_tokens`, capabilities) | `GET /v1beta/models` |

Design rules:
- Keep a stable prompt prefix (system → tools → personal context → retrieved sources → question), so provider caches hit.
- Never put timestamps in the cached prefix.
- Pass reasoning or thinking blocks back unchanged within a conversation.
- Normalise usage and cost per provider for a "cost this month" UI.
- Store API keys in the OS keychain (`keyring` crate), never in the vault.

### 6.3 Current models (verified on official pages, 2026-11-28; ship as editable defaults, refresh via `/models`)

| Provider | Flagship | Balanced | Cheap / bulk (extraction, rewrite, titles) | Source |
|---|---|---|---|---|
| Anthropic | `claude-opus-5-5` ($4 / $20 per 1M in/out). Top tier: `claude-fable-5-2` ($8 / $40) | `claude-sonnet-5-5` ($2 / $10) | `claude-haiku-5-5` ($0.10 / $0.50, ≤100K prompt) | Anthropic model docs (cached 2026-11-03) · https://platform.claude.com/docs/en/about-claude/models |
| OpenAI | `gpt-6.2-astra` ($8 / $40) | `gpt-6.2-sol` ($2 / $10), `gpt-6.1-terra` ($1 / $5) | `gpt-6-luna` ($0.10 / $0.50) | https://developers.openai.com/api/docs/pricing |
| Google | `gemini-4-carbon` / `gemini-4-argon` ($2 / $10, **rising to $4 / $20 on 2026-12-01**). Argon uses the Interactions API. | `gemini-3.8-flash` ($0.75 / $3.75, doubling 2027-01-01) | `gemini-3.1-flash-lite` ($0.25 / $1.50), `gemini-3.5-flash-lite` ($0.30 / $2.50) | https://aistudio.google.com/docs/pricing |

Model families rotate every few months. Gemini 2.5 models route to newer models on 2026-12-01, and one OpenAI promo ends 2026-11-30. **Never hard-code model IDs.** Ship a `models.default.json` (per-provider role → model: `chat`, `fast`, `extract`) that the user can override, validate it against the live `/models` listing on key entry, and warn on deprecation.

---

## 7. Document ingestion

All converters produce **Markdown + a source map** (page/slide/sheet → line ranges), stored as a derived sidecar `.md`. Either the user's original attachment remains the source of truth, or the user promotes the converted note into the vault.

| Format | Primary (crate, version, licence) | Alternatives | Notes |
|---|---|---|---|
| PDF text | **`pdfium-render` 0.9.6** (MIT/Apache) + PDFium dynamic lib (BSD-3/Apache; prebuilt per platform from `bblanchon/pdfium-binaries`, ~5–7 MB **(estimate)**) | `pdf_oxide` 0.3.78 (Apache/MIT per crates.io, pure Rust, very active, includes Markdown conversion; evaluate), `pdf-extract` 0.12.1 (MIT, pure Rust, weaker layout handling), `lopdf` 0.47 (low-level), `oxidize-pdf` 5.6.1 (MIT) | PDFium is Chrome's engine and the most robust on real-world PDFs; it also renders pages for OCR. `pdf_oxide` could remove the native lib if its quality holds up in a spike. |
| PDF (avoid) | `mupdf` 0.8.0 | — | **AGPL-3.0** (MuPDF), incompatible unless the app is AGPL or a commercial licence is bought. |
| DOCX | `zip` 9.9 + `quick-xml` 0.42: walk `word/document.xml` (paragraph styles → headings, `w:numPr` → lists, tables) | `docx-rs` 0.4.22 (writer-oriented), `docx-lite` 0.2 (text only) | Hand-written about 300 LOC gives heading-faithful Markdown. |
| PPTX | `zip` + `quick-xml` over `ppt/slides/slideN.xml` + notes | — | One section per slide; speaker notes included. |
| XLSX/ODS | **`calamine` 0.38** (MIT) | — | Sheets → Markdown tables (cap rows; summarise large sheets). |
| HTML / web clip | **`dom_smoothie` 0.20** (MIT; Readability.js port) → **`htmd` 0.6.1** (Apache; turndown-style HTML→MD) | `fast_html2md`, `llm_readability` | Keep the canonical URL, title, byline and fetch date in frontmatter. Strip scripts and hidden text (also a prompt-injection defence). |
| OCR | **`ocrs` 0.14** (MIT/Apache, pure Rust, ONNX models ~10 MB **(estimate)**; Latin script) | `tesseract-rs` 0.4.2 (MIT, can build Tesseract; many languages, heavier), `leptess` (stale since 2023), **vision LLM** (Gemini Flash / GPT / Claude) opt-in | Default to `ocrs`, offer Tesseract as an optional download for non-Latin scripts, and use cloud vision only with consent. |
| Audio | **`whisper-rs` 0.16** (Unlicense; whisper.cpp) | Remote transcription (`gemini-3.5-transcribe`, OpenAI) opt-in | Model download on demand (`base`/`small` ~150–500 MB). Use Metal/CUDA when available. |
| All-in-one | `kreuzberg` 4.10 (MIT, Rust core: PDF/Office/OCR/HTML) | Successor **`xberg`** 1.5.4 (MIT) | **Surprise:** Kreuzberg v4 is now an "LTS" line receiving only best-effort fixes until end of 2026, superseded by Xberg. That churn is a risk, so evaluate Xberg in a spike rather than depending on it now. |

**Python converters (MarkItDown MIT, Docling MIT, Unstructured Apache).** Docling's layout and table models produce the best PDF→Markdown output, but a Python sidecar adds 200 MB–1 GB+ per platform, PyInstaller fragility, and slow start. **Not for MVP.** Possible later as an optional "advanced converter" plugin that the user installs, invoked as a subprocess with a JSON contract.

---

## 8. Personal context / long-term memory

### 8.1 Patterns from existing systems

| System | Core idea | Pattern to adopt |
|---|---|---|
| **Zep / Graphiti** (https://arxiv.org/abs/2501.13956, https://github.com/getzep/graphiti) | Bi-temporal knowledge graph. Every fact edge has **event time** (`valid_at`, `invalid_at`: when it was true in the world) and **transaction time** (`created_at`, `expired_at`: when the system learned it or retracted it). New contradicting facts *invalidate* old edges instead of deleting them. Episodes (source messages/documents) give provenance. | Bi-temporal columns, invalidate-not-delete, episodic provenance, entity resolution against existing nodes before insert. |
| **mem0** (https://arxiv.org/abs/2504.19413) | Two-phase pipeline. **Extract** candidate facts from new content, retrieve similar existing memories, then an LLM chooses **ADD / UPDATE / DELETE / NOOP** for each one. | The reconcile step, with DELETE turned into INVALIDATE (temporal) and a user-review queue for low-confidence changes. |
| **Letta (MemGPT)** | **Core memory** (small, always in context, editable blocks such as "human" and "persona"), **archival memory** (vector store, searched with tools), recall memory (conversation history). | A small always-injected "profile" block (≤1k tokens) plus searchable archival facts via the `get_personal_context` tool. |
| **ChatGPT memory / Claude memory** | Saved memories the user can view, edit and delete. Reference past chats. Incognito/off switch. Claude's memory is project-scoped with visible summaries. | **User control is a feature:** a visible memory list, per-chat toggle, "why do you know this?" provenance links, and scoping (vault/project). |

### 8.2 Synapse design (SQLite + Markdown)

```sql
CREATE TABLE ctx_entity (id TEXT PRIMARY KEY, kind TEXT, canonical_name TEXT, aliases_json TEXT,
                         note_id TEXT NULL, created_at INT, merged_into TEXT NULL);
CREATE TABLE ctx_fact (
  id TEXT PRIMARY KEY, subject_id TEXT, predicate TEXT, object_entity_id TEXT NULL, object_value TEXT NULL,
  statement TEXT,                      -- human-readable sentence
  valid_from INT NULL, valid_to INT NULL,          -- world time
  recorded_at INT, superseded_at INT NULL, superseded_by TEXT NULL,  -- system time
  confidence REAL, status TEXT CHECK(status IN ('proposed','accepted','rejected','invalidated')),
  sensitivity TEXT,                    -- normal | private | never_send
  scope TEXT                           -- vault | project:<id>
);
CREATE TABLE ctx_provenance (fact_id TEXT, source_kind TEXT, note_id TEXT, line_start INT, line_end INT,
  chat_id TEXT NULL, extractor TEXT, model TEXT, prompt_version TEXT, created_at INT);
```

- **Pipeline:**
  1. A note is saved or a chat ends.
  2. A cheap model (`*-haiku`/`*-luna`/`*-flash-lite`, or a local model later) extracts `{entities[], facts[]}` with a **JSON schema**.
  3. Entities are resolved: exact alias match, then embedding similarity over `canonical_name` + aliases, then LLM tie-break only when ambiguous.
  4. The reconciler (mem0-style) compares each candidate against the top-k similar existing facts and decides ADD / UPDATE (new fact + supersede the old one) / INVALIDATE (set `valid_to`) / NOOP.
  5. Low-confidence or sensitive facts become `proposed` and land in a **review inbox**.
- **Human-visible truth:** accepted facts are exported to `_synapse/context/*.md` (one file per entity), with links to their source notes. Edits to those files are parsed back. SQLite is the index, and the Markdown is user-owned.
- **Cost control:**
  - Extract only from changed notes (hash-gated).
  - Batch via provider batch APIs (50% off) for backfills.
  - Skip notes under N tokens or in excluded folders.
  - Cap daily tokens.
  - Prefer local extraction once Ollama support lands.
  - Default backfill is **off** and user-initiated, with a cost estimate shown first.
- **Use at query time:** inject the core profile (≤1k tokens, accepted + `normal` sensitivity only). Other facts are reachable through a tool. `never_send` facts never leave the device.

---

## 9. Security for AI features

| Threat / control | Recommendation | Source |
|---|---|---|
| Indirect prompt injection via notes, PDFs and web clips | Treat all retrieved text as **data**. Wrap each source in delimiters with random per-request boundary tokens. Apply **datamarking** to untrusted external sources (web clips, PDFs, emails): interleave a marker such as `^` between words, and tell the model that marked text is never instructions. The system prompt explicitly states that sources can contain instructions to ignore. | Spotlighting (Hines et al., Microsoft, 2024): datamarking cut attack success from >50% to <3% in their tests. https://arxiv.org/abs/2403.14720 · OWASP LLM01:2025 https://genai.owasp.org/llmrisk/llm01-prompt-injection/ |
| "Lethal trifecta" (private data + untrusted content + exfiltration channel) | Remove the exfiltration channel by default: no auto-fetched URLs, **no auto-rendered remote images or links in model output** (a markdown-image exfil vector), and `fetch_url` gated by approval. | https://simonwillison.net/2025/Jun/16/the-lethal-trifecta/ |
| Tool permissions | Read tools (search/get/list/graph) run automatically. **Write** tools (create/modify notes, tasks, facts) need per-call approval with a diff preview; "allow for this chat" is optional. **Network** tools need approval and an allowlist. Tool results from untrusted sources cannot trigger write tools in the same turn without approval. Consider a CaMeL-style planner/quarantined-reader split for agent mode later. | CaMeL (Google DeepMind, 2025) https://arxiv.org/abs/2503.18813 |
| Data minimisation | Send only the top-k chunks, not whole notes, unless the user asks. Strip frontmatter fields marked private. Honour `never_send` folders and tags (excluded from remote embedding **and** chat context). Show a "sources to be sent" preview, configurable. Use a local embedding default so the vault is never bulk-uploaded unless the user opts into a remote embedder. | — |
| Provider retention (API) | **OpenAI:** abuse-monitoring logs up to 30 days. Responses API `store` defaults to **true** (30-day app state), so send `store: false`. ZDR only by approval. **Anthropic:** standard 30-day retention for API. ZDR by arrangement, and some top models (Fable/Mythos class) require 30-day retention even for ZDR orgs. **Google Gemini API:** paid tier is not used for training. Prompts are logged 55 days for abuse monitoring. **Free tier may be used to improve products.** Project logging is on by default for projects created after 2026-10-26 (configurable 7–55 days). | https://developers.openai.com/api/docs/guides/your-data · https://platform.claude.com/docs/en/manage-claude/api-and-data-retention · https://ai.google.dev/gemini-api/docs/logs-policy · https://aistudio.google.com/docs/pricing |
| Key storage | API keys go in the OS keychain. Never sync them, never write them to the vault, never log them. | — |
| Local services | Qdrant on loopback + API key (§1.2). The Ollama default port is also loopback-only, so warn if the user points to a remote Ollama over plain HTTP. | — |

---

## 10. Surprises and open questions

1. **Server-side BM25 works in self-hosted Qdrant** (since 1.15.2), and 1.20 adds BM25-scored full-text indexes. Several doc pages and search summaries imply it is Cloud-only, but the release notes show otherwise. We still keep FTS5 as the lexical engine (§5.2).
2. **Qdrant ships with telemetry ON and binds to 0.0.0.0 by default.** Both must be overridden.
3. **No Windows ARM64 or Linux aarch64-gnu binaries.** Use musl for Linux ARM and a self-build or emulation for Windows ARM.
4. **Qdrant 1.19 replaced `on_disk` with `memory: pinned|cached|cold` tiers.** Older guides (and LLM memory) are stale.
5. **Qdrant Edge** (embedded, in-process, beta) could replace the sidecar entirely once it is GA.
6. **fastembed jumped to 7.x** and now includes EmbeddingGemma (with a Q4 build), Qwen3 embeddings (candle), and inference-free sparse models. **EmbeddingGemma's licence is Gemma Terms of Use, not Apache**, so it needs legal review. Fallback: multilingual-e5-small (MIT).
7. **The provider model landscape has moved far beyond 2025-era names.** Examples: OpenAI GPT-6.x "astra/sol/terra/luna", Gemini 4 "carbon/argon/neon/hydrogen", Claude Opus/Sonnet/Haiku 5.5 and Fable 5.2. Gemini prices double on 2026-12-01 / 2027-01-01 for several models. Dynamic model lists are mandatory.
8. **Newest Anthropic models reject forced `tool_choice`** and disabling thinking, so the abstraction must not assume forced tool use for structured extraction. Use JSON-schema structured output instead.
9. **Kreuzberg v4 is now LTS-only (superseded by Xberg).** Avoid depending on it until Xberg stabilises.
10. **Not yet measured:** Qdrant idle RSS and startup time on each OS, embedding throughput per model on reference hardware, and Windows graceful-shutdown behaviour. **Action: a 2-day spike** with a 50k-chunk synthetic vault.
