# Information Architecture

> Status: **M0 draft for approval** · Related: [data-model](../architecture/data-model.md), [ux-design](ux-design.md)

## 1. Two axes of organisation

Synapse separates **where a file lives** (folders, a filesystem concern) from **what it is and what it belongs to** (type + relationships, a knowledge concern).

| Axis | Mechanism | Example |
|---|---|---|
| Type | `type:` frontmatter | decision, project, daily |
| Actionability (PARA) | `project:` / `area:` links, or folder default | belongs to Synapse, Engineering |
| Topic | tags, concept links | #rag, [[Vector databases]] |
| Time | `created`, journal date, `valid_from` | 2026-W48 |
| Connection | links, typed relations | supersedes, depends_on |

A note can be in one folder but belong to several projects and areas, have many topics and appear in many time views. Views are queries over these axes, not folders.

## 2. PARA mapping

| PARA | Synapse object | Default folder | Membership rule |
|---|---|---|---|
| Projects | `type: project` note (+ optional folder) | `Projects/<name>/` | Files under the project folder, or with `project: [[name]]` |
| Areas | `type: area` note | `Areas/` | `area:` property; projects inherit the area |
| Resources | `type: resource` / `concept` notes | `Resources/` | Anything not tied to a project/area, organised by topic |
| Archives | Status (`completed`/`abandoned`/`inactive`) + optional move | `Archive/` | Archived items are excluded from default views and AI scope but remain searchable via a toggle |

Archiving is a **status first, location second**. Moving files is optional (a setting), because moving breaks external tools' relative links less often than people expect but still causes churn in sync.

## 3. Navigation map

```text
Sidebar (primary)                 Secondary (contextual right panel)
├─ Home                           ├─ Outline
├─ Inbox (count)                  ├─ Backlinks / unlinked mentions
├─ Today (daily note)             ├─ Properties
├─ Projects                       ├─ Related (semantic, M5)
├─ Areas                          ├─ Local graph
├─ Resources                      ├─ Tasks in note
├─ Tasks                          └─ AI Assistant (scoped to current note/project)
├─ Decisions
├─ Journal (calendar, reviews)
├─ Graph
├─ Context (memory, M6)
├─ Suggestions (count, M4)
├─ Files (tree)
└─ Settings
Global: Search everywhere (Ctrl+K), Command palette (Ctrl+P), Quick capture (global shortcut), Sync status (status bar)
```

Every route is a full view with its own empty state. No route ships before it works (quality gate).

## 4. Views as queries

| View | Query |
|---|---|
| Projects | `type=project` grouped by status, sorted by last activity |
| Project page | project note + `edges(belongs_to_project)` grouped by type (notes, decisions, tasks, resources, attachments) + activity timeline |
| Area page | area note + projects in area + notes + health (last activity) |
| Tasks | `tasks` table with filters; edits write back to source lines |
| Decisions | `type=decision`, facets: status, project, review due |
| Journal | daily notes on a calendar + reviews + activity heatmap |
| Home | today, inbox count, due tasks, active projects (by recency), decisions due, recent notes, suggestions count. Each widget is optional and reorderable. |

## 5. Naming & file conventions

- Filenames = titles (human readable, Obsidian-compatible). Characters illegal on any target OS (`\ / : * ? " < > |`, trailing dots/spaces) are replaced on creation; case-only collisions are prevented (see sync-architecture).
- Daily: `YYYY-MM-DD`. Weekly review: `YYYY-Www`. Monthly: `YYYY-MM`. Quarterly: `YYYY-Qn`.
- Inbox: `YYYY-MM-DD HHmm <slug>`. Attachments: original name, de-duplicated with a suffix.
