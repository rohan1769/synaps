# ADR-005: AI provider abstraction — own traits, thin adapters, independent chat/embedding/rerank

- **Status:** Accepted (2026-11-28, M0 approval)
- **Date:** 2026-11-28
- **Details:** [ai-architecture](../architecture/ai-architecture.md), [embedding-pipeline](../architecture/embedding-pipeline.md)

## Context
Synapse must support Gemini, OpenAI and Anthropic for chat (Ollama later) and, independently, local and remote embedding providers and an optional reranker. The features we rely on (structured output, tool calling, prompt caching, reasoning blocks, token counting, streaming) differ per provider and change often. There is no official Anthropic Rust SDK; community crates lag the APIs.

## Decision
- Define **`LlmProvider`**, **`EmbeddingProvider`** and **`Reranker`** traits in our own crates. Implement thin adapters over `reqwest` + SSE for Anthropic Messages, OpenAI Responses and Gemini. `genai` may sit behind `LlmProvider` as an interim or long-tail backend; frameworks (`rig`) are not adopted.
- **Default embeddings are local** (fastembed/ONNX) from a licence allow-list; remote embeddings are opt-in with a cost estimate.
- Models are discovered via provider `/models` endpoints; a user-editable roles→models file supplies defaults. No model IDs in logic.
- Structured extraction uses JSON-schema output (portable across providers).
- API keys live in the OS keyring and are used only in Rust.

## Alternatives considered
| Option | Why not |
|---|---|
| Use one multi-provider crate directly everywhere | Pre-1.0 API churn would leak into the whole codebase; provider-specific features (cache breakpoints, reasoning replay) are hard to reach |
| An agent framework (rig, LangChain-style) | Its RAG, memory and agent abstractions conflict with Synapse's own retrieval, provenance and approval model |
| Call providers from the frontend (JS SDKs) | Keys would be exposed to the WebView; violates the security architecture |

## Consequences
- **+** Stable internal API, full access to provider features, easy to add Ollama/others, testable with a mock provider and recorded fixtures.
- **−** ~400–800 LOC per adapter to maintain; mitigated by contract tests and the `genai` fallback.
