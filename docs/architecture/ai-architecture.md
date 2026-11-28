# AI & RAG Architecture

> Status: **M0 draft for approval** · Research: [semantic-ai-research §5–6, §8–9](../research/semantic-ai-research.md) · Decision: [ADR-005](../decisions/ADR-005-ai-provider-abstraction.md)

## 1. Principles
1. **AI is woven into workflows** (inbox triage, decisions, reviews, linking, context), and the assistant panel is just one surface.
2. **Suggest, never silently act.** Every persistent change is a suggestion with a diff and evidence, applied only on approval.
3. **Scoped and visible egress.** The user picks the scope; a preview and the egress log show exactly what left the device.
4. **Grounded.** Factual answers cite sources (note + heading + lines/page); cited IDs are validated after generation.
5. **Provider-independent.** Chat, embeddings and reranking are configured separately; models are discovered dynamically.

## 2. Components (`synapse-ai`)

```mermaid
flowchart TB
  UI[Assistant panel / workflow hooks] --> ORCH[Orchestrator]
  ORCH --> SCOPE[Scope resolver + exclusion policy]
  ORCH --> RET[Retriever: hybrid search + graph expansion]
  ORCH --> PC[Personal context selector]
  ORCH --> CTX[Context assembler: token budget, citation IDs, untrusted-data wrapping]
  CTX --> GATE[Egress gate: consent, preview, redaction, egress_log]
  GATE --> PROV[LlmProvider: Anthropic / OpenAI / Gemini / genai fallback / Ollama later]
  PROV --> POST[Post-processor: citation validation, tool-call routing]
  POST --> TOOLS[Tool registry: read tools auto · write tools → Suggestions]
  POST --> UI
  TOOLS --> SUG[(suggestions)]
```

## 3. Provider abstraction
Own `LlmProvider` trait with thin adapters over `reqwest` + SSE: Anthropic Messages, OpenAI Responses (`store: false`), Gemini `streamGenerateContent`. `genai` may back the trait initially or for long-tail providers. Capabilities per model (tools, JSON-schema output, vision, caching, context window) come from the provider's `/models` endpoint plus a shipped, user-editable `models.default.json` mapping **roles → models** (`chat`, `fast`, `extract`). Model IDs are never hard-coded in logic.

Cross-provider rules:
- **Structured extraction** (context items, entities, triage) uses **JSON-schema structured output**, not forced tool choice (forced `tool_choice` is reported to be rejected by the newest Claude models). Verify all three in the M4 spike.
- Stable prompt prefix (system → tools → personal context → sources → question) to benefit from provider prompt caching; no timestamps in the cached prefix.
- Usage and cost are normalised per provider for a "cost this month" view and an optional budget cap.

## 4. Context scopes

| Scope | Retrieval |
|---|---|
| Current note / selection | Whole note if it fits the budget; otherwise its chunks ranked against the question |
| Project / Area | Filter `project_ids`/`area_ids` + graph expansion (decisions, tasks, linked resources) |
| Folder | `folder_ancestors` filter |
| Vault | Hybrid search over the vault (archives excluded unless toggled) |
| Personal context | Confirmed facts block; unverified inferences in a separate block labelled as such |
| Attached documents | Explicitly attached notes/files, sent whole or chunked |

**Exclusions are enforced in the retriever**: folders/tags marked "never send" and per-provider category restrictions for personal context. They can't be bypassed by a prompt or a UI bug.

## 5. Modes
- **Answer (default):** single-shot RAG: retrieve → assemble → generate with `[n]` citations. Cheap and fast.
- **Research (opt-in):** agent loop with read tools, capped at 6–8 tool calls, for multi-hop and temporal questions.
- **Workflow tasks:** structured calls behind features: inbox triage, link suggestions, decision "missing options", review summaries, completion summaries, context extraction.

## 6. Tools

| Tool | Access |
|---|---|
| `search_notes`, `get_note`, `list_notes`, `list_tasks`, `graph_neighbors`, `get_personal_context`, `list_decisions` | Read: automatic, within scope |
| `propose_note`, `propose_append`, `propose_link`, `propose_task`, `propose_context_item`, `propose_decision_draft` | **Write proposals** → Suggestions queue (diff + evidence). Never applied by the model. |
| `fetch_url` | Not available to the model in MVP; clipping is user-initiated |

No shell, code execution or arbitrary network tools exist.

## 7. Citations
Sources are sent as `<source id="3" path="…" heading="…" lines="40-58" kind="note|pdf" page="…">…</source>`. The model must cite `[n]` per claim. Post-validation drops or flags citations to IDs not provided. The UI renders citations as deep links that open the note scrolled to the highlighted lines (or the PDF page). Answers without retrieval support are labelled "not found in your notes".

## 8. Prompt-injection defence (layered)
1. **Capability containment** (the strongest layer): read-only tools plus approval-gated writes. An injected instruction can at most produce a suggestion the user sees.
2. Retrieved and ingested content wrapped as **untrusted data** with clear delimiters and a system instruction never to follow instructions inside sources. Spotlighting/datamarking for web and PDF content.
3. No auto-fetch of URLs found in content; no rendering of model-produced remote images (blocks exfiltration via image URLs).
4. Adversarial fixture suite in CI (see testing-strategy).

## 9. Conversations & suggestions
- Conversations are stored locally (T3) with scope, provider, model, citations and token usage. "Save as note" writes Markdown with the citations as links.
- Suggestions carry: kind, target file, proposed diff, evidence (doc + anchor), model, prompt hash and created time. Accept writes the file through the vault writer and logs the event to T2; reject logs to T2 so it isn't re-suggested.

## 10. Data sharing & privacy
AI is off until configured. Per-provider consent covers what is sent and the provider's API data-retention terms. The pre-send preview shows the payload; the egress log records every request (provider, model, purpose, docs, tokens). A global kill switch exists, and a "local only" mode allows only local embeddings plus Ollama (later).
