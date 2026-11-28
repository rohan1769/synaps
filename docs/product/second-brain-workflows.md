# Second Brain Workflows

> Status: **M0 draft for approval** · Methodology assessment lives in [feature-inventory](../research/feature-inventory.md)

## 1. Methodology stance

Synapse supports **PARA** (where things live, organised by *actionability*) and **CODE** (Capture → Organise → Distil → Express; how knowledge moves). It borrows **links and evergreen notes** from Zettelkasten and the **weekly review** from GTD. It *enforces none of them*. The system makes the good path cheap and never blocks the fast path.

Three design rules:
1. **Capture is never gated** on organisation, typing or tagging.
2. **Organisation is just-in-time**: done during processing or reviews, with suggestions, not at capture time.
3. **Every piece of structure is plain Markdown**, so it outlives the methodology and the app.

## 2. Core loop

```mermaid
flowchart LR
  C[Capture<br/>quick capture, clip, daily note] --> I[(Inbox)]
  I --> R{Review<br/>daily / weekly}
  R -->|organise| P[Project / Area / Resource]
  R -->|act| T[Task / Decision]
  R -->|connect| L[Link / concept]
  R -->|archive| A[Archive]
  R -->|discard| X[Trash]
  P --> D[Distil<br/>highlights, summaries, evergreen notes]
  D --> E[Express<br/>writing, decisions, deliverables]
  E -->|new captures| C
  P -.periodic review.-> R
```

## 3. Workflow specifications

### W1. Quick capture (≤ 5 seconds end-to-end)
1. Global shortcut → small always-on-top window, focus in the text field.
2. Type or paste. Prefixes: `t ` → task, a URL → link capture, `/` → choose kind. Default kind is thought.
3. `Enter` saves (`Shift+Enter` for a newline) → file `Inbox/<yyyy-mm-dd HHmm> <slug>.md` with `type: inbox`, `captured`, `capture_kind`, `source` (active window title/URL when available and permitted).
4. Optional: `Tab` to add a project/tag hint (autocomplete). Never required.
5. Window closes; toast "Captured".
- Alternative: "append to today's daily note" mode (configurable default).
- Failure: if the vault is unreachable, write to the spool and show a persistent "1 capture pending import" badge.

### W2. Inbox processing
Inbox view shows items oldest-first with preview. Keyboard-driven actions per item:

| Key | Action | Result in files |
|---|---|---|
| `m` | Move to project/area/resource | File moved; `type` changed to `note` (or chosen type); `project:`/`area:` set |
| `g` | Merge into existing note | Content appended under a dated heading, with a source line; inbox file deleted (to history) |
| `t` | Convert to task | Task line added to target note (default: today's daily or project note); inbox file archived |
| `d` | Make decision draft | New `type: decision` note pre-filled |
| `l` | Link | Add links, keep in place |
| `a` | Archive | Moved to `Archive/Inbox/YYYY/` |
| `x` | Delete | System trash + local history |
| `s` | Snooze | `snooze_until:` property, hidden until then |

From M4, an optional **AI triage** pre-computes a suggested destination, tags and links for each item, shown as one-key "accept suggestion". Approval is still per item.

### W3. Daily note
- Auto-created on first open each day from `.synapse/templates/daily.md`. Sections: *Focus*, *Log*, *Notes*, *Tasks due* (live query block), *Captured today* (live query).
- Live query blocks are rendered views (like Dataview), not text written into the file. The file stays clean.
- Typing `[[` links projects. Time-stamped log lines (`- 14:32 …`) through a shortcut.

### W4. Project lifecycle
`idea → planned → active ⇄ paused → completed | abandoned → archived`
- Creating a project: from a template (objective, success criteria, area, target date), with an optional folder.
- Each status change appends to the project's `## Log` (temporal history).
- Completing a project prompts a **completion summary** (AI draft from the project's notes, decisions and log, user-edited) and offers archiving.

### W5. Decision journal
1. "New decision" (from anywhere; inherits the current project).
2. Template guides: Context → Problem → Options (pros/cons each) → Decision → Reasoning → Assumptions → Consequences → Review date.
3. AI assist (M4+): "What options am I missing?", "Find prior related decisions", "Stress-test assumptions". Output goes in as suggestions, never auto-filled.
4. At `review_on`, the decision appears in reviews: record the Outcome & Retrospective, then set status (kept / superseded / reversed).

### W6. Distillation
- Highlight (`==text==`) and a "progressive summary" callout at the top of a note.
- "Extract evergreen note" from a selection: creates a concept note with a back-reference (block ref).
- AI (M4+): summary drafts, key-claim extraction, "what's new vs. what I already know" (comparison against related notes).

### W7. Periodic reviews
| Review | Guided steps (each step is a panel with data + a text box) | Output |
|---|---|---|
| Daily (5 min) | Inbox count → today's tasks → yesterday's unfinished → one-line reflection | Section in the daily note |
| Weekly (30 min) | Process inbox to zero → each active project: status, next action, blockers → overdue tasks → decisions due → notes created this week → priorities for next week | `Journal/Reviews/YYYY-Www.md` |
| Monthly | Areas health → projects with no activity in 30 days → decisions made → emerging topics (new concepts/tags) → lessons | `YYYY-MM.md` |
| Quarterly | Goals (context items) vs. activity → completed/abandoned projects → learning summary → reprioritise | `YYYY-Qn.md` |

AI drafts per step (M7) are suggestions with citations; the user writes or edits the final text. Neglect detection is rule-based first (dates, activity counts), with AI only to summarise.

### W8. Ask my brain
Assistant panel → choose scope (defaults to the current context: note/project) → ask → streamed answer with citations → follow-ups → actions ("make this a task", "save as note") go to Suggestions → approve.

### W9. Ingest a document (M6)
Drop a PDF into a project → original stored in `Attachments/` → a source note is created (`type: resource`, `source: [[file.pdf]]`) with extracted outline and summary as a *suggestion* → indexed for search with page-level citations.
