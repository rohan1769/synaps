# System Architecture

> Status: **M0 draft for approval** · Related: all docs in this folder; stack rationale in [technology-evaluation](../research/technology-evaluation.md)

## 1. Shape: a modular monolith plus one sidecar

One desktop process (Tauri: Rust core + system WebView UI) and **one** managed child process (Qdrant, bound to `127.0.0.1`). There are no other services and no microservices. All domain logic lives in plain Rust library crates that **do not depend on Tauri**, so they can be unit-tested headlessly, driven by a CLI and reused by a future mobile shell.

```mermaid
flowchart TB
  subgraph UI["WebView UI (React + TS)"]
    ED[CodeMirror 6 editor]
    VIEWS[Views: Home, Inbox, Projects, Tasks, Decisions, Graph, Journal, Context, Suggestions]
    ASSIST[Assistant panel]
  end
  subgraph CORE["Rust core (Tauri process)"]
    CMD[Tauri commands + events<br/>typed IPC boundary]
    VAULT[vault<br/>fs, atomic writes, watcher, history]
    MDP[markdown<br/>parse, surgical edits, chunking]
    IDX[index<br/>SQLite: derived tables, FTS5, graph]
    JOBS[jobs<br/>persistent queue, retries]
    SYNC[sync<br/>engine + Drive adapter]
    SEM[semantic<br/>embeddings, Qdrant client, hybrid search]
    AI[ai<br/>providers, RAG, tools, suggestions]
    ING[ingest<br/>PDF/DOCX/XLSX/PPTX/HTML/OCR]
    SEC[secrets<br/>OS keyring]
    SUP[supervisor<br/>Qdrant lifecycle]
  end
  QD[(Qdrant server<br/>127.0.0.1, API key)]
  DB[(synapse.db<br/>SQLite WAL)]
  FS[(Vault folder<br/>Markdown + attachments)]
  GD[(Google Drive)]
  LLM[(AI providers<br/>Gemini / OpenAI / Claude / Ollama)]

  UI <--> CMD
  CMD --> VAULT & IDX & SYNC & SEM & AI
  VAULT <--> FS
  VAULT -- change events --> JOBS
  JOBS --> MDP --> IDX
  JOBS --> ING --> IDX
  JOBS --> SEM
  IDX <--> DB
  SEM <--> QD
  SUP --> QD
  SYNC <--> FS
  SYNC <--> GD
  AI --> SEM & IDX
  AI --> LLM
  SEM -. remote embeddings .-> LLM
  SYNC & AI --> SEC
```

## 2. Cargo workspace (planned)

```text
synapse/
├── Cargo.toml                     # workspace
├── crates/
│   ├── synapse-core/              # domain types, IDs (ULID/UUIDv5), errors, config
│   ├── synapse-vault/             # vault open/create, atomic write, watcher+reconciler, local history, ignore rules
│   ├── synapse-markdown/          # frontmatter (lossless), links, tasks, headings, block ids, chunker, surgical edits
│   ├── synapse-index/             # SQLite schema+migrations, indexer, FTS5, graph queries, task queries
│   ├── synapse-jobs/              # SQLite-backed durable job queue with backoff
│   ├── synapse-sync/              # provider-independent engine; providers/gdrive
│   ├── synapse-semantic/          # EmbeddingProvider trait, local (ONNX) + remote, Qdrant mgmt+client, hybrid search
│   ├── synapse-ai/                # ChatProvider trait, Gemini/OpenAI/Anthropic, RAG, tool registry, suggestions
│   ├── synapse-ingest/            # Extractor trait + format extractors
│   ├── synapse-secrets/           # keyring wrapper + fallback
│   └── synapse-cli/               # headless: index, rebuild, search, eval, sync --dry-run, doctor
├── src-tauri/                     # thin shell: commands, events, windows, tray, global shortcut, sidecar
├── ui/                            # React + TypeScript (Vite)
├── fixtures/                      # test vaults (incl. Obsidian-compat vault), eval sets
└── docs/
```

Dependency rule: `core` ← `markdown` ← `vault` ← `index` ← (`semantic`, `sync`, `ingest`) ← `ai` ← `src-tauri`/`cli`. Lower crates never import higher ones. Tauri types never appear outside `src-tauri`.

## 3. Key runtime flows

### 3.1 Edit → index
```mermaid
sequenceDiagram
  participant E as Editor (UI)
  participant V as vault
  participant J as jobs
  participant I as index
  participant S as semantic
  E->>V: save(path, text, expected_hash)
  V->>V: compare expected_hash vs disk (detect external change)
  V->>V: atomic write (tmp + fsync + rename), history snapshot
  V-->>E: ok(new_hash)
  V->>J: enqueue Reindex(path)  (debounced)
  J->>I: parse + upsert derived rows (1 txn)  → keyword-searchable
  J->>S: chunks changed? embed only new text_hashes → upsert/delete points
```

### 3.2 External change (another editor, sync)
The watcher (debounced) plus a periodic **reconciliation scan** (mtime+size, then hash) feed the same `Reindex` job. If the file is open with unsaved edits, the UI receives `file-changed-externally` and either applies a 3-way merge (base = last loaded content) or prompts.

### 3.3 Ask the assistant
Scope → retrieval (FTS5 + Qdrant hybrid, filtered by scope) → graph expansion → personal-context injection → context budget → provider call (streamed) → citations mapped back to `doc_id + line range` → actions become suggestions. Details: [ai-architecture](ai-architecture.md).

## 4. IPC boundary

- Commands are typed with generated TypeScript bindings (e.g. `tauri-specta`), so UI and Rust cannot drift.
- Large or streaming data (AI tokens, indexing progress, sync events) flows through Tauri **channels/events**, not polling.
- The UI never sees API keys or OAuth tokens. All network calls to AI providers and Drive go through Rust.
- Content Security Policy: no remote scripts. Rendered Markdown HTML is sanitised. Links to the outside open in the system browser.

## 5. Concurrency & durability

- One **writer** actor per vault serialises file writes, so there are no interleaved writes from UI, sync and AI-accept.
- SQLite: WAL, one write connection + a read pool. Indexing writes in per-document transactions.
- Durable jobs (index, embed, extract, sync) live in SQLite and resume after a crash. Idempotent by construction (deterministic IDs + content hashes).
- Every file write is atomic (`write tmp → fsync → rename`) and recorded in local history first.

## 6. Process & lifecycle

| Event | Behaviour |
|---|---|
| App start | Open vault → open DB (migrate) → start Qdrant (random free port, fresh API key per session) → health check → resume jobs → reconcile scan in background |
| Qdrant fails | Keyword search, editing, sync and AI (FTS-only retrieval) keep working. Status bar shows degraded; auto-restart with backoff; "Rebuild semantic index" offered if storage is corrupt. |
| App exit | Stop accepting jobs → flush → graceful Qdrant shutdown (SIGTERM / CTRL_BREAK) → kill after timeout. Qdrant is bundled via Tauri `externalBin` but **spawned by our own supervisor**, not the shell plugin, because Tauri v2 does not kill sidecars on exit. Orphan protection: `PR_SET_PDEATHSIG` on Linux, a Job Object (kill-on-close) on Windows, and a PID-file reaper at startup on all platforms. |
| Second launch | single-instance plugin focuses the existing window / forwards deep links |

## 7. Directories

| Purpose | Linux | Windows | macOS |
|---|---|---|---|
| Vault | user-chosen | user-chosen | user-chosen |
| App data (DB, Qdrant, history, caches) | `~/.local/share/synapse/` | `%LOCALAPPDATA%\Synapse\` | `~/Library/Application Support/Synapse/` |
| Config (device settings) | `~/.config/synapse/` | `%APPDATA%\Synapse\` | same as app data |
| Logs (no secrets, no note content by default) | `~/.local/state/synapse/logs/` | app data `\logs` | `~/Library/Logs/Synapse/` |

## 8. Extensibility seams (designed now, opened later)

- `Extractor` trait (ingestion formats), `EmbeddingProvider`, `ChatProvider`, `Reranker`, `RemoteProvider` (sync) and `Tool` (AI tools). Each new implementation is a new module, with no core change.
- Relations and type schemas are configurable in `.synapse/types/`.
- Extension API (M7 groundwork): a sandboxed scripting/WASM host is a candidate. Deliberately not designed in detail until the core stabilises, to avoid Obsidian-style plugin sprawl dictating the core.
- Mobile: Rust crates are UI-agnostic. Tauri 2 mobile or a native shell can reuse them. A Qdrant sidecar **cannot run on iOS** and is impractical on Android, so `synapse-semantic` talks to vectors through a `VectorStore` trait. Qdrant is the desktop implementation; Qdrant Edge or sqlite-vec are mobile candidates later.

## 9. Platform notes (from technology evaluation)

- **Quick capture on Wayland:** Tauri's global-shortcut plugin is X11-only on Linux. On Wayland, use the XDG GlobalShortcuts portal (`ashpd`, which KDE supports) and also ship a `synapse --capture` CLI entry point the user can bind as a desktop shortcut. On Windows/macOS, use the plugin.
- **WebKitGTK on NVIDIA + Wayland** (dev machine: GTX 1050 Ti, legacy 580 driver): blank or flickering windows are known. Apply `__NV_DISABLE_EXPLICIT_SYNC=1`, then `WEBKIT_DISABLE_DMABUF_RENDERER=1`, and as a last resort `WEBKIT_DISABLE_COMPOSITING_MODE=1`, **only** when NVIDIA+Wayland is detected at startup.
- **E2E testing:** tauri-driver (WebDriver) supports Linux and Windows, not macOS. macOS is covered by manual smoke tests plus Rust/Vitest coverage.
