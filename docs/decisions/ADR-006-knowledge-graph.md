# ADR-006: Knowledge graph — derived property graph in SQLite, origin-tagged edges

- **Status:** Accepted (2026-11-28, M0 approval)
- **Date:** 2026-11-28
- **Details:** [knowledge-graph](../architecture/knowledge-graph.md)

## Context
Synapse needs typed relationships (note→project, decision→affects→project, task→from→note, doc→mentions→entity) for navigation, discovery and AI context. The graph must stay separate from Qdrant, distinguish explicit, derived and AI-suggested edges, keep provenance, and be rebuildable.

## Decision
- Store the graph as a **property graph in SQLite** (`edges` with `origin`, `confidence`, `evidence_doc/anchor`, `valid_from/to`; nodes = `documents` + `entities`). Traverse it with recursive CTEs.
- **Explicit** edges come from Markdown (links, relationship properties, inline fields). **Derived** edges come from deterministic rules. **Suggested** edges live in the T3 `suggestions` table and become explicit only by writing Markdown after approval.
- Small, documented relation vocabulary, extensible via `.synapse/types/relations.json`.
- Rendering: sigma.js + graphology (WebGL), local graph by default.
- Semantic Web (RDF/OWL/SPARQL) is **not** an MVP dependency; a JSON-LD/Turtle export is a later option.

## Alternatives considered
| Option | Why not |
|---|---|
| Embedded graph DB (Kùzu, Cozo, SurrealDB) | Another engine and format to maintain for 10³–10⁵ nodes that SQLite handles easily. Kùzu's upstream was archived in 2025, a reminder of the dependency risk. |
| Neo4j / server graph DB | A heavyweight JVM service on a desktop; violates "one sidecar" |
| RDF triple store (Oxigraph) | No current consumer for SPARQL; ontology overhead |
| Graph only in Qdrant payloads | Qdrant is not a graph database; no traversal |

## Consequences
- **+** Zero extra services; rebuildable; provenance on every edge; easy export.
- **−** Complex graph analytics (community detection, centrality) are done in application code or the frontend (graphology) rather than a query language. That's acceptable at personal scale.
