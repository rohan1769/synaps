# UX Design & Wireframes

> Status: **M0 draft for approval** · Low-fidelity wireframes. Visual design is done in M1 with a small design-token system (light/dark).

## 1. UX principles

1. **Keyboard first, mouse friendly.** Every action is reachable from the command palette.
2. **Fast path never blocked.** Capture and search are always one shortcut away.
3. **Calm by default.** No notification spam. AI suggestions wait in a queue and badges are quiet.
4. **Show provenance.** Anything AI-produced is labelled, sourced and reversible.
5. **No dead ends.** Every view has a real empty state with a primary action. No placeholder controls.
6. **Respect files.** The file a user sees in the editor is exactly the Markdown on disk.

## 2. App shell

```text
┌──────────────────────────────────────────────────────────────────────────────┐
│ ◧  Synapse ▸ Projects ▸ Synapse                      ⌕ Search (Ctrl+K)   ⚙   │
├────────────┬───────────────────────────────────────────────┬─────────────────┤
│ ⌂ Home     │  # Synapse                         [Live|Src|Read] │ Outline │ ⇆ │ ✦ │
│ ⇣ Inbox  7 │  status: active · area: Engineering · target Mar   ├─────────────────┤
│ ☀ Today    │  ─────────────────────────────────────────────     │ BACKLINKS (12)  │
│ ▣ Projects │  ## Objective                                      │ 2026-11-28      │
│ ◎ Areas    │  Build a local-first second brain…                 │ Qdrant research │
│ ▤ Resources│                                                    │ ADR-004         │
│ ☑ Tasks    │  ## Tasks                                          │                 │
│ ⚖ Decisions│  - [ ] Benchmark embeddings 📅 Dec 5               │ UNLINKED (3)    │
│ ✎ Journal  │  - [x] Spike Qdrant sidecar                        │ "vector db" in… │
│ ⌘ Graph    │                                                    │                 │
│ ◉ Context  │  ## Decisions                                      │ LOCAL GRAPH     │
│ ✦ Suggest 3│  ▸ Qdrant as vector DB (accepted)                  │   ○─●─○         │
│ 🗀 Files    │                                                    │                 │
├────────────┴───────────────────────────────────────────────┴─────────────────┤
│ ● Synced 2m ago · Index: 12 pending · Qdrant ● · AI: Claude (scoped: note)   │
└──────────────────────────────────────────────────────────────────────────────┘
```

Status bar items are clickable: sync log, indexing queue, Qdrant health, AI settings.

## 3. Quick capture (global window)

```text
┌─ Capture ─────────────────────────────────── ✕ ┐
│ Thought ▾                                       │
│ ┌─────────────────────────────────────────────┐ │
│ │ graph view should dim archived projects_    │ │
│ └─────────────────────────────────────────────┘ │
│ ⇥ add project/tag   ⏎ save   ⇧⏎ newline   esc  │
│ → Inbox   (or: append to Today)                 │
└─────────────────────────────────────────────────┘
```

## 4. Inbox processing

```text
┌ Inbox (7) ───────────────── [Process mode ⏵] ┬ Preview ──────────────────────┐
│ ▸ 11-28 14:32  graph view should dim…  thought│ graph view should dim        │
│   11-28 09:10  https://qdrant.tech/…   url    │ archived projects            │
│   11-27 18:44  t call bank             task   │                              │
│   11-26 22:01  snippet: rust retry…    snippet│ ✦ Suggested: → Projects/     │
│                                               │   Synapse · #ux · link       │
│                                               │   [[Graph view]]   [⏎ accept]│
├───────────────────────────────────────────────┴──────────────────────────────┤
│ m move · g merge · t task · d decision · l link · a archive · x delete · s snooze │
└──────────────────────────────────────────────────────────────────────────────┘
```

## 5. Project page

```text
# Synapse                    status [active ▾]  area [[Engineering]]  ▢ Complete…
Objective · Start Nov 2026 · Target Mar 2027 · Last activity 2h ago
┌ Overview ┬ Notes (24) ┬ Tasks (9) ┬ Decisions (6) ┬ Resources ┬ Activity ┬ Ask AI ┐
│ Next actions            │ Recent decisions           │ Activity (sparkline)    │
│ - [ ] Benchmark…        │ ADR-004 Qdrant  accepted   │ ▁▃▅▂▇▆▃                │
│ Open questions (from notes, AI M7)                    │ Log                     │
│ ? How to handle Wayland global shortcut               │ 11-26 planned → active  │
└──────────────────────────────────────────────────────────────────────────────┘
```

## 6. Decision record editor

The decision note is a normal Markdown note with a **structured header form** for its properties (status, decided, review_on, project, supersedes) and the template sections in the body. Side panel: "Related decisions" (graph + semantic) and "AI: missing options / stress-test" (suggestions).

## 7. Assistant panel

```text
┌ Assistant ─────────────────────────────── Scope: [Project: Synapse ▾] ┐
│ Context: 24 notes · personal context: on · provider: Claude · ~6k tok │
│ ───────────────────────────────────────────────────────────────────── │
│ You: Why did I pick Qdrant over pgvector?                             │
│ AI:  You chose Qdrant because it runs as a standalone local server    │
│      with hybrid sparse+dense search [1], and you wanted no Postgres  │
│      dependency on desktops [2]. You noted RAM as a risk [1].         │
│      [1] Decisions/ADR-qdrant.md › Reasoning (L12–30)                 │
│      [2] 2026-11-20 › Log 14:10                                       │
│      ✦ Suggest: add review date to ADR-qdrant   [Review]              │
│ ───────────────────────────────────────────────────────────────────── │
│ [ Ask…                                          ] [Preview send ⓘ] ⏎ │
└───────────────────────────────────────────────────────────────────────┘
```

"Preview send" shows the exact payload (system prompt, included chunks, context items) before the first message to a remote provider. It can be turned off per provider after the first time.

## 8. Suggestions queue

A list grouped by kind (links, tasks, context, entity merges, inbox routing). Each item shows the proposed **diff to the Markdown file**, its evidence (source passages) and why it was suggested. Actions: Accept · Edit & accept · Reject · Reject all similar. Accepting writes the file and records the event.

## 9. Conflict resolution (M3)

```text
┌ Sync conflict: Projects/Synapse/Synapse.md ─────────────────────────────────┐
│ This device (edited 10:02)        │ Desktop-Win (edited 10:05)              │
│ ## Tasks                          │ ## Tasks                                │
│ - [x] Spike Qdrant sidecar        │ - [ ] Spike Qdrant sidecar              │
│                                   │ - [ ] Write ADR-004                     │
│ [Keep mine] [Keep theirs] [Keep both as files] [Merge editor…]              │
│ Non-conflicting changes (3) were merged automatically. View                 │
└─────────────────────────────────────────────────────────────────────────────┘
```

## 10. Onboarding (first run)

1. Create a new vault or open an existing folder (Obsidian vaults detected → compatibility notes).
2. Optional PARA scaffold + templates.
3. Set the quick-capture shortcut (test it live).
4. Sync: connect Google Drive now or later.
5. AI: none / local only / choose providers, with a clear data-sharing explanation.
6. Show the three core gestures: capture, search, today.

## 11. Accessibility & theming

Design tokens (colour, spacing, type scale) with light/dark themes plus "follow system". Focus rings are always visible. All icons have labels/tooltips. Reduced-motion support. Graph view has a list-based alternative (neighbours table) for screen readers.
