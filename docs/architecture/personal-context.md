# Personal Context & Long-Term Memory

> Status: **M0 draft for approval** · Related: [data-model](data-model.md), [knowledge-graph](knowledge-graph.md), [ai-architecture](ai-architecture.md)

## 1. What problem this solves

RAG over notes finds *passages*. It does not know that "I moved from Python to Rust for backend work in 2025", that "Project Atlas was abandoned", or that "I prefer local-first tools". Those are **facts about me, with a lifetime**. Embeddings cannot hold that reliably: they have no notion of truth, recency, confirmation or contradiction.

Personal Context is a small, structured, **inspectable** store of statements, each with provenance and a validity period. AI can *propose* entries; only the user can *confirm* them.

## 2. Context item model

One Markdown file per item, under `Context/<category>/` (synced, portable, readable without Synapse):

```markdown
---
id: 01JDR2…
type: context
category: technical-preference     # goal|project-state|interest|preference|working-method|commitment|responsibility|skill|learning|belief|fact
statement: Prefers Rust for backend and systems work.
status: active                     # active|superseded|retracted
origin: ai-inferred                # explicit|ai-inferred
verification: user-confirmed       # user-confirmed|unverified
confidence: 0.8                    # model confidence at extraction; informational only
valid_from: 2025-03
valid_to:                          # empty = still valid
observed: 2025-03-04               # when the evidence was written
extracted: 2026-11-28              # when the AI proposed it (if ai-inferred)
sources:
  - "[[2025-03-04#^b7x2]]"
  - "[[Synapse#Technology]]"
supersedes: "[[prefers-python-for-backends]]"
---
Optional user commentary.
```

### State model

```mermaid
stateDiagram-v2
  [*] --> Suggested: AI extracts (T3, local)
  Suggested --> Rejected: user rejects → feedback.jsonl
  Suggested --> Active_unverified: user "keep as inference"
  Suggested --> Active_confirmed: user confirms (may edit)
  [*] --> Active_confirmed: user writes it (origin: explicit)
  Active_unverified --> Active_confirmed: confirm
  Active_confirmed --> Superseded: newer item supersedes (valid_to set)
  Active_confirmed --> Retracted: user marks wrong
  Superseded --> [*]
```

The four distinctions the brief requires map directly onto fields:

| User-facing label | Fields |
|---|---|
| Explicitly recorded | `origin: explicit` |
| User-confirmed | `verification: user-confirmed` |
| AI-inferred (unconfirmed) | `origin: ai-inferred, verification: unverified` — always labelled "inferred" in UI and prompts |
| Outdated | `status: superseded` or `valid_to` in the past |
| Conflicting | Derived: two `active` items in the same category with contradicting statements, detected by an LLM check on write and flagged for review |

## 3. Extraction pipeline (M6)

Inspired by the mem0 extract→update pattern and Graphiti's bi-temporal edges, simplified for a single user:

1. **Trigger**: new or changed notes of types `daily`, `decision`, `review`, `project`, or explicit "Extract context from this note". Never the whole vault silently.
2. **Extract**: an LLM with a JSON schema returns candidate statements, each with its source block reference.
3. **Compare** against active items in the category (semantic similarity via Qdrant over a `context` collection, plus the LLM judge): `ADD` / `UPDATE (supersede)` / `DUPLICATE` / `CONFLICT`.
4. **Queue** results as suggestions with evidence. Nothing is written yet.
5. **Review UI**: a Memory inbox shows the diff, sources, confidence and proposed supersession. The user can accept, edit then accept, keep as inference, or reject.
6. **Write** the accepted items as Markdown. Supersession sets `valid_to` and `status` on the older file (that is an edit to an existing file, shown in the same approval).

Cost control: extraction runs on changed content only, batched, with a monthly budget cap and an option to use a local model.

## 4. Using context in AI answers

- Active + confirmed items in relevant categories are injected into the system context as **"User-confirmed facts"**.
- Active + unverified items, if included at all, go in a separate **"Unconfirmed inferences — do not state as fact"** block.
- Superseded items are included only for temporal questions ("how has my thinking changed…").
- Every context item used is cited like a note.
- A per-conversation toggle turns personal context off. A global setting restricts which categories may ever be sent to external providers.

## 5. Memory management UI

`Context` view: filter by category, status, origin and verification; sort by last updated. Each item shows its statement, validity period, sources (click to jump to the block) and history chain (supersedes ←→ superseded_by). Actions: edit, confirm, retract, supersede with new statement, delete (hard delete removes the file; the sources are untouched). There is also an "Ask: why do you think this?", which opens the evidence.

## 6. Temporal questions this enables

| Question | Mechanism |
|---|---|
| "What have I worked on in the last 3 months?" | Journal + project activity (derived from edits, log lines and task completions) bucketed by week; LLM summary with citations |
| "Ideas explored but never implemented" | `inbox`/`note` items tagged or classified as ideas without an outgoing `belongs_to_project` edge to an active/completed project |
| "Technical decisions across projects" | Graph query over `type: decision`, grouped by project |
| "How has my thinking on X evolved?" | Context items in a supersession chain + dated notes mentioning X, ordered by `observed` |
| "Inactive projects" | `status: active` projects with no edits, log lines or task completions for N days |
| "Have I solved a similar problem before?" | Hybrid retrieval restricted to decision/note types, with graph expansion |

All of these come from the general model (types, dates, edges, context items and retrieval). None is a special-case demo.
