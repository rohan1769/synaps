# Knowledge Graph

> Status: **M0 draft for approval** · Related: [data-model](data-model.md), [personal-context](personal-context.md), [ADR-006](../decisions/ADR-006-knowledge-graph.md)

## 1. Concept primer

A **knowledge graph** is a set of *nodes* (things) and *typed edges* (relationships between things), for example `Decision —affects→ Project`. A vector index answers "what text is *similar* to this?". A graph answers "what is *connected* to this, and how?". Synapse needs both, and they are kept separate:

| Question | Answered by |
|---|---|
| "Notes about embedding costs" (fuzzy meaning) | Qdrant (semantic) + FTS5 (keywords) |
| "All decisions affecting Synapse, newest first" | Graph (SQLite) |
| "What links to this note?" (backlinks) | Graph |
| "Research related to my new project" | Both: graph neighbours of related concepts, plus semantic neighbours |

## 2. Storage decision

The graph lives in **SQLite** (`edges` table + `documents` / `entities` as nodes) and is traversed with recursive CTEs. There is **no separate graph database**.

Why: a personal vault holds 10³–10⁵ nodes. SQLite handles multi-hop traversal at that scale in milliseconds, adds no second process, and is rebuilt from Markdown like every other derived index. A dedicated graph DB (Neo4j, Kùzu, etc.) would add operational weight for no demonstrated need. The `edges` schema is RDF-like (subject–predicate–object + provenance), so exporting to RDF/JSON-LD later is a mechanical mapping. See [ADR-006](../decisions/ADR-006-knowledge-graph.md).

## 3. Node types

`note`, `inbox`, `daily`, `project`, `area`, `resource`, `concept`, `decision`, `review`, `context`, `person`, `org`, `task`, `tag`, `entity` (extracted, not yet promoted), `attachment`, `folder`.

## 4. Edge vocabulary (initial ontology)

Kept deliberately small and extensible via `.synapse/types/relations.json`.

| Relation | From → To | Typical origin |
|---|---|---|
| `links_to` | any → any | explicit (wikilink) |
| `embeds` | note → note/attachment | explicit |
| `belongs_to_project` | any → project | explicit (frontmatter) / derived (folder) |
| `belongs_to_area` | project/any → area | explicit / derived |
| `tagged` | any → tag | explicit |
| `contains_task` | note → task | derived (parse) |
| `task_from` | task → note | derived |
| `affects` | decision → project/area | explicit |
| `supersedes` | decision/context → same type | explicit |
| `mentions` | doc → entity/person/concept | derived (NER / LLM extraction) |
| `about` | doc → concept | AI-suggested → explicit on accept |
| `related` | any → any | explicit or AI-suggested |
| `depends_on`, `blocks` | project/task → project/task | explicit (inline field) |
| `journaled_on` | daily → any linked that day | derived |
| `source_of` | attachment/url → note | explicit (`source:`) |
| `evidence_for` | doc/block → context item | explicit (context `sources`) |

## 5. Three origins (never mixed up)

| Origin | Meaning | Stored | Displayed |
|---|---|---|---|
| **explicit** | The user wrote it (link, property, inline field) | Markdown → `edges.origin='explicit'` | Solid line |
| **derived** | Deterministic system rule (folder membership, task parsing, same-day journal) | `edges.origin='derived'` | Thin line |
| **suggested** | AI proposed it; not yet accepted | `suggestions` table (T3) | Dashed line, "review" badge; hidden from the graph by default |

Accepting a suggestion **writes Markdown** (a link or property), which makes it explicit on the next index pass. Rejecting it appends to the T2 feedback log so no device suggests it again.

## 6. Derivation pipeline

```mermaid
flowchart LR
  MD[Markdown file] --> P[Parser: frontmatter, links, tasks, headings]
  P --> EX[explicit edges]
  P --> R[Rules engine: folder→project, task→note, daily→links]
  R --> DE[derived edges]
  MD --> C[Chunks] --> NER[Entity extraction - optional AI, local first]
  NER --> M[mentions]
  C --> Q[Qdrant similarity] --> S[link/concept suggestions]
  M --> S
  S -->|user accepts| MD
  S -->|user rejects| FB[feedback.jsonl]
```

Entity extraction tiers (cheapest first):
1. **Structural** (free, always on): links, tags, people/concept notes by title and aliases (exact and alias matching against existing node titles, i.e. "unlinked mentions").
2. **Local NLP** (optional): pattern and gazetteer matching.
3. **LLM extraction** (opt-in, M6): structured-output extraction over changed chunks only, with cost shown up front. Results become `mentions` and suggestions. Entity resolution (is "Qdrant" the same as "qdrant db"?) is proposed by the AI and confirmed by the user, then persisted as `aliases:` on the concept note.

## 7. Uses

- **Backlinks and unlinked mentions** panel (M1/M2).
- **Local graph** (1–2 hops around the current note) and a **global graph** with filters by type, project, area, tag, origin and date range (M2). Rendering library: see [technology-evaluation](../research/technology-evaluation.md).
- **Context retrieval for AI**: graph expansion of retrieved chunks, e.g. retrieve a decision and also pull its project's objective (M5).
- **Discovery**: orphan notes, concepts shared across projects, stale projects with no inbound activity (M7).

## 8. Semantic Web (future, not MVP)

RDF/OWL/SPARQL would let the graph interoperate with linked-data tooling. Today there is no consumer for that, and it would add a triple store, an ontology-governance burden and conceptual load. Plan: keep edge semantics clean and documented, and offer a **JSON-LD / Turtle export** later if a real use appears. Revisit at M7.
