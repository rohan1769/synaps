# Licensing Review — Candidate Components for Synapse

> Status: research input · Date: 2026-11-28 · **Not legal advice.**
> Method: licences verified on 2026-11-28 from crates.io API (Rust crates, latest published version), npm registry (`/latest`), GitHub repository licence API / LICENSE files, and Hugging Face model API (`license:` tag + card metadata). Re-verify at each dependency bump (`cargo deny check licenses`, `license-checker` for npm).
> **Rule: never copy code from AGPL/GPL/source-available projects (Logseq, SiYuan, Joplin, AppFlowy, Trilium, Khoj, Reor, Zettlr, Templater, Obsidian Copilot, Excalidraw-plugin, Omnisearch, Smart Connections). Learn from behaviour/docs only.**

Copyleft risk key: **None** = permissive · **Low** = weak/file-level copyleft or attribution-only quirks · **Med** = share-alike on data/weights or unclear terms · **High** = strong copyleft / non-commercial / field-of-use restriction.

## 1. App framework & UI

| Component | Version checked | Licence | Copyleft risk | Notes |
|---|---|---|---|---|
| Tauri 2 (`tauri`, `@tauri-apps/api` 2.13) | 2.x stable; **3.0.0-alpha.6 published on crates.io** | Apache-2.0 OR MIT | None | Tauri 3 is in alpha (Nov 2026): pin `tauri = "2"` and plugins `"2"`; plan a migration spike later. WebView (WebKitGTK/WebView2/WKWebView) are system libraries (LGPL WebKitGTK dynamically linked — fine). |
| tauri-plugin-global-shortcut | 2.x (3.0 alpha exists) | Apache-2.0 OR MIT | None | Quick-capture hotkey. Wayland global shortcuts limited — test on Linux. |
| tauri-plugin-single-instance | 2.x | Apache-2.0 OR MIT | None | |
| tauri-plugin-shell (sidecar) | 2.x | Apache-2.0 OR MIT | None | Used to run Qdrant sidecar; restrict scope in capabilities. |
| tauri-plugin-updater | 2.x | Apache-2.0 OR MIT | None | Requires signing keys. |
| tauri-plugin-store | 2.x | Apache-2.0 OR MIT | None | Settings only; no secrets (use keyring). |
| tauri-plugin-fs | 2.x | Apache-2.0 OR MIT | None | Prefer Rust-side FS commands for vault I/O. |
| tauri-plugin-dialog | 2.x | Apache-2.0 OR MIT | None | |
| tauri-plugin-notification | 2.x | Apache-2.0 OR MIT | None | |
| tauri-plugin-deep-link | 2.x | Apache-2.0 OR MIT | None | `synapse://` URIs; also OAuth redirect option. |
| tauri-plugin-autostart | 2.x | Apache-2.0 OR MIT | None | |
| React | 19.3.1 | MIT | None | |
| CodeMirror 6 (`@codemirror/*`) | view 6.44.2 | MIT | None | |
| @codemirror/lang-markdown | 6.5.2 | MIT | None | |
| Lezer (`@lezer/common`, `@lezer/markdown`) | 1.5.7 / 1.8.2 | MIT | None | Custom extensions for wikilinks, `^block`, `%%comment%%`, callouts. |
| unified / remark / rehype | 11.0.5 / 15.0.1 / 13.0.2 | MIT | None | Use `rehype-sanitize` for rendered HTML. |
| micromark | 4.0.3 | MIT | None | |
| Cytoscape.js | 3.35.0 | MIT | None | Canvas renderer; fine for local graph (<5k nodes). |
| sigma.js | 4.0.6 | MIT | None | WebGL; preferred for global graph. |
| graphology | 0.26.0 | MIT | None | Graph model (topic clusters). |
| graphology-communities-louvain | 2.x | MIT | None | Louvain topic clusters in the graph view (G-D). |
| d3-force | 3.x | ISC | None | Graph physics in a Web Worker (ADR-007). |
| pixi.js | 8.x | MIT | None | WebGL graph renderer (ADR-007). |
| React Flow / xyflow (`@xyflow/react`) | 13.0.3 | MIT | None | For canvas/whiteboard (Later). "Pro" examples are paid but library is MIT. |

## 2. Storage, search, vectors, AI runtime

| Component | Version | Licence | Copyleft risk | Notes |
|---|---|---|---|---|
| Qdrant server | repo Apache-2.0 | Apache-2.0 | None | Shipping as sidecar binary: include LICENSE + NOTICE. Adds ~50–100 MB process; evaluate vs embedded alternatives in architecture docs. |
| qdrant-client (Rust) | 1.20.0 | Apache-2.0 | None | gRPC (tonic). |
| fastembed-rs (`fastembed`) | 7.8.0 | Apache-2.0 | None | Downloads models from HF at runtime — **each model has its own licence (see §5)**; bundle/download only allow-listed models. |
| ort (ONNX Runtime bindings) | 2.0.0-rc.15 | MIT OR Apache-2.0 | None | Still RC; default feature downloads prebuilt ONNX Runtime binaries — pin and vendor for reproducible builds. |
| ONNX Runtime (Microsoft) | — | MIT | None | Ships third-party notices (ThirdPartyNotices.txt) — include in app. |
| rusqlite | 0.43.0 | MIT | None | `bundled` feature compiles SQLite. |
| similar | 2.7.0 | Apache-2.0 | None | Line diffs for the sync engine's conservative diff3 merge (already in the tree via `insta`). Chosen over `diffy` to avoid a new dependency and to own the "no overlapping hunks" rule. |
| sqlx | 0.9.1 | MIT OR Apache-2.0 | None | Choose one of rusqlite/sqlx; don't ship both. |
| SQLite | — | Public domain | None | FTS5 included in bundled build. |
| tantivy | 0.27.0 | MIT | None | Alternative to FTS5 for BM25; better ranking/fuzzy. |
| tokio | 1.54.1 | MIT | None | |
| reqwest | 0.13.5 | MIT OR Apache-2.0 | None | Use `rustls` feature to avoid OpenSSL (Apache-2.0 since 3.0 anyway). **Adopted** in `synapse-gdrive` (blocking client; features `blocking, json, rustls, query, form`). |
| rustls + aws-lc-rs / aws-lc-sys | via reqwest 0.13 | Apache-2.0 OR ISC OR MIT (rustls); ISC AND (Apache-2.0 OR ISC) AND OpenSSL-derived notices (aws-lc) | None | TLS for Drive. aws-lc carries OpenSSL/BoringSSL-derived notices: include its LICENSE in the app's third-party notices. Needs cmake/clang at build time (already installed). |
| sha2, base64, getrandom, url | 0.10 / 0.23 / 0.3 / 2.5 | MIT OR Apache-2.0 | None | PKCE (S256 challenge, random verifier), OAuth URL building. Hand-written OAuth (~300 lines) instead of the `oauth2` crate: loopback server and token refresh are small, and it avoids an async stack. |
| oauth2 | 5.0.0 | MIT OR Apache-2.0 | None | Evaluated for Google Drive OAuth; **not used** (own PKCE + loopback in `synapse-gdrive::oauth`). |
| keyring | 4.2.0 | MIT OR Apache-2.0 | None | Repo moved to `open-source-cooperative/keyring-rs`; v4 API changes vs v3 — check backends (Secret Service on Linux). **Adopted** in `synapse-secrets` with default features (`v1`); verified against KWallet 6 (Secret Service). |
| notify | 9.0.0 | CC0-1.0 (crates.io metadata) | Low | Historic metadata "CC0-1.0 OR Artistic-2.0" and a Fedora-legal thread noting some code CC0-only; both permissive. |

## 3. Markdown parsing (Rust side)

| Component | Version | Licence | Copyleft risk | Notes |
|---|---|---|---|---|
| comrak | 1.2.0 | BSD-2-Clause | None | GFM-complete; has wikilink extension; AST mutable → good for indexer. |
| pulldown-cmark | 0.13.6 | MIT | None | Fast event parser; has wikilinks option in 0.13. |
| markdown-rs (`markdown`) | 1.0.0 (Apr 2025) | MIT | None | micromark port; mdast output compatible with remark — good for parity between Rust indexer and TS renderer. |

## 4. Document ingestion, OCR, audio, web

| Component | Version | Licence | Copyleft risk | Notes |
|---|---|---|---|---|
| lopdf | 0.47.0 | MIT | None | Low-level PDF. |
| pdf-extract | 0.12.1 | MIT | None | Text extraction; weak on complex layouts. |
| pdfium-render | 0.9.6 | MIT OR Apache-2.0 | None | Needs PDFium shared lib. |
| PDFium (Google) | — | BSD-3-Clause (some files Apache-2.0); bundles third-party (FreeType under FTL/GPL-2 dual — choose FTL; libjpeg-turbo, OpenJPEG, lcms, zlib: permissive) | Low | Use prebuilt binaries (e.g. bblanchon/pdfium-binaries) and ship their combined LICENSE. Best extraction quality. |
| oxidize-pdf | 5.6.1 | MIT (since v2.0.0) | **Low now / High for old versions** | **1.x releases were AGPL-3.0**; MIT consolidated in 2.0.0. Pin `>=2`; `cargo deny` to block 1.x. |
| docx-rs | 0.4.22 | MIT | None | Primarily a writer; for reading, consider parsing `document.xml` with `quick-xml`. |
| calamine | 0.38.0 | MIT | None | XLSX/ODS reader. |
| Tesseract OCR | repo Apache-2.0 | Apache-2.0 | None | Native lib + Leptonica (BSD-2). `tessdata` models Apache-2.0. Rust bindings `tesseract` 0.15.2 / `leptess` 0.14.0 are MIT. Heavy system dependency. |
| ocrs | 0.14.0 | MIT OR Apache-2.0 (code) | **Med (weights)** | **Model weights (`robertknight/ocrs` on HF) are CC-BY-SA-4.0** (trained on HierText CC-BY-SA). Redistribution needs attribution + share-alike on the weights; doesn't infect app code, but document it. Pure Rust, no system deps. |
| whisper.cpp | repo MIT | MIT | None | OpenAI Whisper weights MIT. |
| whisper-rs | 0.16.0 | Unlicense | None | Repo moved to Codeberg. |
| symphonia (audio decode for whisper) | 0.6.1 | MPL-2.0 | Low | File-level copyleft: fine unmodified. Avoid FFmpeg (LGPL/GPL builds). |
| rubato / hound | 5.1.0 / 3.5.1 | MIT OR Apache-2.0 / Apache-2.0 | None | Resample to 16 kHz / WAV I/O. |
| readability (crate) | 0.3.0 (Dec 2023) | MIT | None | Stale; prefer dom_smoothie. |
| dom_smoothie | 0.20.0 | MIT | None | Active Rust port of Mozilla Readability. |
| @mozilla/readability | 0.6.0 | Apache-2.0 | None | JS option if extraction runs in webview. |
| turndown | 7.2.5 | MIT | None | HTML→MD (JS). Rust alternatives: `htmd` (Apache-2.0), `fast_html2md` (MIT). **Avoid `html2md` crate — GPL-3.0+.** |

## 5. Embedding & reranker models (weights)

| Model | HF licence tag | Copyleft / use risk | Notes |
|---|---|---|---|
| BAAI/bge-small-en-v1.5 | MIT | None | fastembed default; 384-d, small — good M3 default. |
| BAAI/bge-base-en-v1.5 | MIT | None | 768-d. |
| BAAI/bge-m3 | MIT | None | Multilingual, dense+sparse; heavier (568M). |
| nomic-ai/nomic-embed-text-v1.5 | Apache-2.0 | None | Matryoshka dims; needs `search_query:`/`search_document:` prefixes. |
| nomic-ai/nomic-embed-text-v2-moe | Apache-2.0 | None | Multilingual MoE. |
| intfloat/multilingual-e5-small/base/large-instruct | MIT | None | Needs `query:`/`passage:` prefixes. |
| jinaai/jina-embeddings-v2-base-en / small-en | Apache-2.0 | None | 8k context. |
| **jinaai/jina-embeddings-v3** | **CC-BY-NC-4.0** | **High (non-commercial)** | Do not ship/default. Personal use OK, but blocks any commercial distribution. |
| **jinaai/jina-embeddings-v4** | no tag on HF API (Qwen2.5-VL base; Jina lists NC terms) | **High (treat as NC)** | Exclude. |
| Snowflake/snowflake-arctic-embed-s / m-v1.5 / l-v2.0 | Apache-2.0 | None | Strong retrieval quality per size. |
| mixedbread-ai/mxbai-embed-large-v1 / xsmall-v1 | Apache-2.0 | None | |
| sentence-transformers/all-MiniLM-L6-v2 | Apache-2.0 | None | Baseline. |
| Qwen/Qwen3-Embedding-0.6B | Apache-2.0 | None | Strong multilingual; larger. |
| google/embeddinggemma-300m | Gemma Terms of Use | **Med (custom terms + prohibited-use policy, pass-through obligations)** | Not OSI; acceptable only if terms are passed through. Avoid as default. |
| BAAI/bge-reranker-base / large | MIT | None | |
| BAAI/bge-reranker-v2-m3 | Apache-2.0 | None | Multilingual reranker. |
| mixedbread-ai/mxbai-rerank-base-v1 | Apache-2.0 | None | |
| **jinaai/jina-reranker-v2-base-multilingual** | **CC-BY-NC-4.0** | **High** | Exclude. |

Implementation rule: maintain an **allow-list of model IDs + pinned revisions + licence** in code; fastembed's catalogue includes models with differing licences (e.g. Jina), so never expose arbitrary catalogue entries without the licence shown.

## 6. Obsidian (compatibility only)

| Item | Licence | Risk | Notes |
|---|---|---|---|
| Obsidian app | Proprietary; free for personal and (since Feb 2025) commercial use | None for interop | Reading/writing the same Markdown files and documented syntax (wikilinks, embeds, callouts, properties) is interoperability, not copying. Don't redistribute or decompile the app. |
| `obsidian-api` typings | MIT | None | Only relevant if building an Obsidian plugin bridge. |
| JSON Canvas spec | MIT (open spec, jsoncanvas.org) | None | Safe to implement. |
| "Obsidian" name/logo | Trademark | — | Use only descriptively ("compatible with Obsidian vaults"). |
| Community plugins | Mixed: MIT (Dataview, Tasks, Periodic Notes, QuickAdd), **AGPL-3.0 (Templater, Copilot, Excalidraw plugin)**, **GPL-3.0 (Omnisearch, Kanban)**, **Smart Plugins Licence (Smart Connections: source-available, non-compete clause for Obsidian-like products)**, Apache-2.0 + **PolyForm Strict** "pro" folder (Remotely Save) | High for code reuse | Implement compatible *syntax* (e.g. Tasks emoji format) from public docs only. Syntax/file formats aren't copyrightable code, but don't copy parsers. |

## 7. Red flags summary

| # | Flag | Action |
|---|---|---|
| 1 | jina-embeddings-v3/v4 and jina-reranker-v2 are **CC-BY-NC** | Exclude from allow-list. |
| 2 | ocrs model weights **CC-BY-SA-4.0** | Prefer Tesseract (Apache-2.0) or ship ocrs weights with attribution/SA notice; keep separate from app licence. |
| 3 | oxidize-pdf **1.x was AGPL-3.0** | Pin `>=2.0`; enforce with `cargo deny`. |
| 4 | `html2md` crate **GPL-3.0+** | Use `htmd`/`fast_html2md`/turndown. |
| 5 | EmbeddingGemma: custom Gemma terms | Don't default; pass-through terms if offered. |
| 6 | FFmpeg (if ever added) LGPL/GPL | Use symphonia (MPL-2.0). |
| 7 | AGPL/GPL references (Logseq, SiYuan, Joplin, AppFlowy, Trilium, Khoj, Reor, Zettlr, Templater, Copilot, Omnisearch) and source-available (Anytype ASAL, Smart Connections, AFFiNE backend) | Clean-room: read docs/UX only; no code copying or porting. |
| 8 | Apache-2.0 NOTICE obligations (Qdrant, ONNX Runtime third-party notices, Tesseract, fastembed) | Generate `THIRD_PARTY_LICENSES` with `cargo-about` + npm `license-checker`; show in About dialog. |
| 9 | Tauri 3 alpha | Not a licence issue; plugin majors must match Tauri major. |

No strong-copyleft dependency is required by the proposed stack: everything recommended is MIT / Apache-2.0 / BSD / MPL-2.0 / CC0 / Unlicense / public domain.

## 8. Recommended licence for Synapse

**Recommendation: keep the repo private/all-rights-reserved while it is a personal project, retain sole copyright (no outside contributions without a DCO + CLA or contributor relicensing grant), and when open-sourcing release under `MIT OR Apache-2.0` (dual).**

Reasoning:
- **Compatibility:** every recommended dependency is permissive; dual MIT/Apache-2.0 matches Tauri, the Rust ecosystem, and imposes no obligations that clash with MPL-2.0 (symphonia) or model licences.
- **Patent grant:** Apache-2.0 option gives an explicit patent licence; MIT option keeps GPL-2.0 compatibility for downstream users.
- **Adoption & trust:** a local-first "your data, your files" product benefits from maximally reusable code; users' data is Markdown regardless of the app licence.
- **Keep options open:** sole copyright lets you later choose a different licence (e.g. relicense to AGPL or add a commercial edition) for future versions; once permissive code is published, those versions stay permissive forever.
- **Alternative if the goal is to prevent proprietary forks / SaaS clones:** `AGPL-3.0-or-later` (as Logseq, SiYuan, Joplin, AppFlowy chose) — compatible with the dependency set (Apache-2.0 → GPLv3 is compatible), but reduces reuse and deters contributors from companies. `MPL-2.0` is a middle ground (file-level copyleft).
- **Avoid** source-available/non-commercial licences (ASAL, PolyForm, custom "non-compete" like Smart Plugins) — the Smart Connections switch from GPL drew community backlash; such licences undermine trust for a privacy-positioned product.

## Sources
- crates.io API (`https://crates.io/api/v1/crates/<name>`) queried 2026-11-28 for all Rust crates listed.
- npm registry (`https://registry.npmjs.org/<pkg>/latest`) queried 2026-11-28 for all JS packages listed.
- GitHub repository licence API queried 2026-11-28: https://github.com/qdrant/qdrant · https://github.com/ggml-org/whisper.cpp · https://github.com/tesseract-ocr/tesseract · https://github.com/microsoft/onnxruntime · https://github.com/robertknight/ocrs-models (README: HierText CC-BY-SA 4.0)
- Hugging Face model API (`https://huggingface.co/api/models/<id>`) queried 2026-11-28 for all models listed; https://huggingface.co/jinaai/jina-embeddings-v3 · https://huggingface.co/robertknight/ocrs
- oxidize-pdf licence history: https://docs.rs/crate/oxidize-pdf/1.6.7 (AGPL-3.0) · https://docs.rs/crate/oxidize-pdf/2.3.0/source/README.md (MIT)
- notify licence discussion: https://lists.fedorahosted.org/archives/list/legal@lists.fedoraproject.org/message/CYDPF2JNJCZWM7LHMF33PWAHLA6Q4AQW/
- PDFium licence: https://pdfium.googlesource.com/pdfium/+/refs/heads/main/LICENSE · binaries: https://github.com/bblanchon/pdfium-binaries
- Smart Connections LICENSE: https://github.com/brianpetro/obsidian-smart-connections/blob/main/LICENSE · Remotely Save LICENSE: https://github.com/remotely-save/remotely-save/blob/master/LICENSE
- Anytype ASAL: https://github.com/anyproto/anytype-ts/blob/main/LICENSE.md · Joplin: https://joplinapp.org/news/20221221-agpl/ · AFFiNE: https://github.com/toeverything/AFFiNE/blob/canary/LICENSE
- Obsidian licence/terms: https://obsidian.md/license · JSON Canvas: https://jsoncanvas.org/
- Gemma terms: https://ai.google.dev/gemma/terms
- Tooling: https://github.com/EmbarkStudios/cargo-deny · https://github.com/EmbarkStudios/cargo-about
