# Embedding & Retrieval Pipeline

> Status: **M0 draft for approval** · Research: [semantic-ai-research §3–5](../research/semantic-ai-research.md)

## 1. Concept primer: hybrid search and RAG

- **Keyword search** (BM25 in SQLite FTS5) is precise for names, IDs, code and exact phrases, but misses synonyms.
- **Semantic search** (dense vectors in Qdrant) finds meaning ("fixing flaky sync" ≈ "resolving intermittent replication bugs"), but can miss exact identifiers.
- **Hybrid** search runs both and fuses the ranked lists with **Reciprocal Rank Fusion**: `score = Σ 1/(60 + rank)`. Fusing ranks instead of raw scores means the two scoring systems never need calibrating against each other.
- **RAG** (retrieval-augmented generation) retrieves the best passages and hands them to the LLM with citation IDs, so answers are grounded in your notes instead of the model's memory.

## 2. Indexing pipeline

```mermaid
flowchart LR
  W[watcher / reconcile / save] --> J[(jobs)]
  J --> D{content_hash changed?}
  D -- no --> X[skip]
  D -- yes --> P[parse: comrak AST → headings, links, tasks, frontmatter]
  P --> S[(SQLite derived tables + FTS5)]
  P --> C[chunk: heading-aware]
  C --> H{chunk text_hash in embed_cache?}
  H -- yes --> U
  H -- no --> E[EmbeddingProvider batch] --> EC[(embed_cache)] --> U[Qdrant upsert]
  C --> R[delete removed chunk_keys from Qdrant + SQLite]
```

Steps (mapping to brief §9.3):
1. **Discover**: watcher events (hints) + periodic reconcile scan (mtime+size → BLAKE3).
2. **Parse**: comrak (single semantic parser); extractors for non-Markdown ([ingestion-pipeline](ingestion-pipeline.md)).
3. **Structure**: heading tree with line ranges, block IDs.
4. **Chunk** (below).
5. **Embed** only new `text_hash`es (cache keyed by `text_hash + model_id`; batch 32–128; throttled background priority; open/recent notes first).
6. **Write** to Qdrant (idempotent upserts by deterministic IDs).
7. **Remove** obsolete chunks (chunk_keys no longer present; deleted docs by filter).
8. **Track** `embedding_profile`, `parser_version`, `chunker_version` per chunk; a version bump marks rows stale for incremental re-processing.
9. **Retry**: durable jobs with exponential backoff; poison jobs are parked with an error shown in the indexing panel.
10. **Incremental** by default. Keyword-searchable within 1 s of save.
11. **Full rebuild**: drop T4 tables + new Qdrant collection → re-index from files (cache makes re-embedding free if the model is unchanged).

## 3. Chunking (Markdown)
- Split by heading hierarchy; paragraphs, lists, code blocks and tables are atomic (never split inside code fences or tables).
- Target **256–512 tokens**, hard max ~800. Merge tiny sibling sections (< 64 tokens). Notes under ~400 tokens = one chunk.
- **No overlap** across headings; ~10–15% only when splitting an oversized section.
- **Contextual header** prepended to the *embedded* text: `Title › H1 › H2` (+ type/project). The display text is stored raw.
- Frontmatter → payload filters, not chunk text. Wikilinks resolved to target titles in embedded text.
- `text_hash = hash(contextual_header + chunk_text)`, so renaming a heading re-embeds its chunks.
- Implementation: own chunker over the comrak AST (exact line ranges), using `text-splitter` for the oversized-block fallback.
- Anthropic-style **contextual retrieval** (LLM-written chunk context) is **opt-in per source type** (long PDFs, transcripts), because it sends whole documents to a provider.

## 4. Embedding providers

`EmbeddingProvider` trait: `id()`, `dims()`, `max_tokens()`, `embed_documents(&[String])`, `embed_query(&str)` (models with query/passage prefixes or task prompts handle them internally), `profile()` → slug used in the collection name.

| Provider | Role | Notes |
|---|---|---|
| **Local ONNX via `fastembed` 7.x** | **Default.** Offline, private, free | Model downloaded on first use with consent (or pre-download), into app-data. Only models on Synapse's **licence allow-list**, with pinned revisions. |
| Ollama | Optional local | Never a hard dependency |
| OpenAI `text-embedding-3-small/large` | Remote | Explicit opt-in + cost estimate before a full-vault run |
| Gemini `gemini-embedding-001` | Remote | Truncate via Matryoshka (e.g. 768) to control RAM |
| Voyage | Remote (later) | |

**Default model choice is settled empirically in M5** on a labelled subset of your own vault. Candidates:

| Model | Dims | Licence | Why consider |
|---|---|---|---|
| `multilingual-e5-small` | 384 | MIT | **Proposed starting default:** permissive, multilingual, fast on CPU |
| `bge-small-en-v1.5` | 384 | MIT | Fastest; English-only |
| `nomic-embed-text-v1.5` | 768 (MRL) | Apache-2.0 | Long context (8k): whole short notes |
| `EmbeddingGemma-300M` | 768 (MRL) | Gemma Terms of Use | Best quality in class; **opt-in** because of the custom licence (fine for personal use; complicates redistribution) |

Excluded: jina v3/v4 and jina rerankers (CC-BY-NC). Rerankers (local bge-reranker via fastembed, or Cohere/Voyage APIs) are **optional and off by default**, enabled only if the eval shows a gain worth the latency.

## 5. Query pipeline

```text
query → scope resolution (note | folder | project | area | tag | type | date | vault)  [+ exclusions]
      → parallel: FTS5 bm25 top-50 (SQL scope predicates)  ‖  Qdrant dense top-50 (payload filter)
      → RRF fusion (k=60), dedupe, ≤ 3 chunks per note, merge adjacent chunks
      → optional graph expansion (1-hop neighbours of top notes, e.g. a decision's project)
      → optional rerank (top 30 → 10)
      → results (search UI)  or  context assembly with citation IDs (RAG)
```
Latency budget at 200k chunks: FTS5 < 50 ms, query embedding (local small model) < 30 ms, Qdrant < 50 ms, fusion < 5 ms.

## 6. Evaluation (M5 deliverable)
`synapse-cli eval` runs the **production retrieval code** over JSONL gold sets and reports **Precision@K, Recall@K, MRR, nDCG@10, latency p50/p95, indexing time, storage, memory and embedding cost**, per configuration (model, fusion, reranker, chunk size). Gold sets:
1. a public synthetic fixture vault (CI regression);
2. a private set built from your vault: LLM-generated questions per sampled chunk (sensitive folders excluded), title/alias paraphrases, plus 30–50 hand-written hard queries (multi-hop, temporal, exact-identifier). Stored on-device only.

Each type is covered: notes, projects, daily journals, decisions and ingested documents.
