# Feature Inventory — Obsidian parity & Second-Brain methodologies

> Status: research input · Date: 2026-11-28
> Priority key: **M1** = MVP milestone 1 (core vault + editor + capture), **M2** = organisation & tasks, **M3** = AI/semantic layer & memory, **M4** = reviews/sync polish, **Later** = post-v1, **Won't** = deliberately out of scope.
> Milestone numbering is a proposal for the roadmap; adjust in `docs/product/` once the roadmap is fixed.

## 1. Obsidian (core + top plugins) feature inventory

### 1.1 Core

| Feature | Description | Synapse priority | Notes |
|---|---|---|---|
| Vault = folder of `.md` | Any folder becomes a workspace; files are truth | **M1** | Non-negotiable. Ignore `.obsidian/`, `.trash/`; respect a `.synapseignore`. |
| Markdown editor w/ live preview | CM6, hides syntax except at cursor | **M1** | CodeMirror 6 + lang-markdown; source mode toggle. |
| Reading view | Rendered HTML | **M1** | unified/remark/rehype; sanitize HTML. |
| Wikilinks `[[note]]`, `[[note\|alias]]`, `[[note#heading]]`, `[[note#^block]]` | Internal links | **M1** | Parse exactly as Obsidian to keep vault compatibility. Also support standard MD links. |
| Embeds/transclusion `![[note]]`, `![[img.png]]` | Inline other notes/attachments | **M1** (images) / **M2** (note/section embeds) | |
| Block IDs `^abc123` | Reference single blocks | **M2** | Only add ID when referenced; never rewrite all blocks. |
| Backlinks + unlinked mentions | Incoming links panel | **M1** backlinks / **M2** unlinked mentions | Unlinked mentions → one-click link. |
| Outgoing links / outline | Panels | **M1** | |
| Rename with link updates | Rewrites links vault-wide | **M1** | Must be atomic + undoable; dry-run preview for >N files. |
| Properties (YAML frontmatter) | Typed props: text, list, number, checkbox, date, datetime | **M1** | Basis for types, PARA, tasks metadata. Preserve unknown keys and formatting. |
| Tags `#tag`, nested `#a/b` | Inline + frontmatter tags | **M1** | |
| Quick switcher | Fuzzy open | **M1** | |
| Command palette | All actions | **M1** | |
| Full-text search w/ operators | `path:`, `tag:`, `line:`, regex | **M1** basic / **M2** operators | Tantivy or SQLite FTS5. |
| Daily notes | Note per day from template | **M1** | Default landing page. |
| Templates (core) | Insert template w/ `{{date}}` | **M1** | Superseded by Synapse templating (see Templater). |
| Unique note creator (Zettelkasten prefix) | Timestamp IDs | **Later** | Optional naming scheme. |
| File explorer, drag-drop, bookmarks | Navigation | **M1** explorer / **M2** bookmarks (pinned) | |
| Graph view (global) | Force-directed whole-vault graph | **M3** | Low value at scale; build with sigma.js+graphology (WebGL). |
| Local graph | Neighbourhood of current note | **M2** | Higher value than global. |
| Canvas (JSON Canvas open spec) | Infinite whiteboard of notes/cards | **Later** | Read/write `.canvas` for interop. |
| Bases (DB views over properties: table/cards/list/kanban) | Query + views without plugins | **M2** | Synapse "Views": saved filters over frontmatter. Read `.base` files **Later**. |
| Slash commands, hotkeys | | **M1** | |
| Workspaces / tabs / splits / stacked tabs | Layout | **M1** tabs+split / **Later** saved workspaces | |
| Audio recorder | Record to attachment | **M3** | Pair with whisper transcription. |
| Page preview (hover) | Hover link preview | **M2** | |
| Note composer (merge/extract) | Refactor notes | **M2** | Key for distillation. |
| Outline, word count, file recovery (snapshots) | | **M1** word count / **M1** local snapshots | Local version history is a sync-safety requirement. |
| Publish (paid) | Static site | **Won't** (v1) | Export to static HTML Later. |
| Sync (paid, E2EE, version history) | | **M4** via Google Drive | See architecture; index not synced. |
| Web Clipper (browser extension) | Save pages as MD | **Later** (M2: paste-URL → readability import) | |
| Obsidian URI / CLI | Automation | **M2** deep links (`synapse://`) / **Later** CLI | Tauri deep-link plugin. |
| Mobile apps | | **Later** | Drive sync keeps door open. |
| Plugin API / community plugins | | **Later** (sandboxed, permissioned) | Avoid plugin sprawl; ship essentials first-party. |
| Themes / CSS snippets | | **Later** (light/dark M1) | |
| Callouts `> [!note]` | Admonitions | **M1** | |
| Math (MathJax), Mermaid | | **M2** | KaTeX for math. |
| Footnotes, tables, highlights `==x==`, comments `%%x%%` | | **M1** | `%%` comments must be excluded from AI indexing option. |

### 1.2 Top community plugins

| Plugin (licence) | What it does | Synapse priority | Synapse approach / notes |
|---|---|---|---|
| **Dataview** (MIT; maintenance) | DQL/JS queries over frontmatter & inline fields `key:: value` | **M2** (views) / **Later** (query language) | First-party "Views" (Bases-like) M2; read-only support for inline `key:: value` fields; no arbitrary JS queries (security). |
| **Tasks** (MIT) | `- [ ] task 📅 2026-12-01 🔁 every week ⏫`, queries, recurrence | **M2** | Parse Tasks emoji/`[due:: ]` syntax for compatibility; tasks indexed in SQLite; task views (Today, Upcoming, by project). |
| **Templater** (AGPL-3.0) | Scriptable templates (`<% tp.date.now() %>`) | **M1** basic vars / **M2** prompts & conditionals | Own safe template language (no arbitrary JS). Don't copy code (AGPL). |
| **Periodic Notes** (MIT; stale since 2024) | Weekly/monthly/quarterly/yearly notes | **M2** | First-party; feeds periodic reviews. |
| **Calendar** (MIT) | Calendar sidebar for daily notes | **M2** | |
| **Smart Connections** (now source-available "Smart Plugins License", non-compete) | Embeddings → related notes, chat | **M3** | Core differentiator built natively: local embeddings, related-notes panel. Do not reuse its code. |
| **Copilot** (AGPL-3.0) | Chat/RAG/agents over vault, BYO model | **M3** | Native "Ask" with citations; agent actions gated by confirmation. |
| **Excalidraw** (plugin AGPL-3.0; Excalidraw lib MIT) | Drawings embedded in vault | **Later** | If needed, use MIT `@excalidraw/excalidraw` directly. |
| **Remotely Save** (Apache-2.0 core, Pro under PolyForm Strict) | Sync to S3/Dropbox/WebDAV/OneDrive… | **M4** (Drive only) | Learn its conflict strategies; don't reuse Pro code. |
| **Omnisearch** (GPL-3.0) | Fuzzy BM25 search incl. PDFs/OCR | **M1** (FTS) / **M3** (hybrid BM25+vector, PDF/OCR text) | Tantivy/FTS5 + Qdrant hybrid. |
| **Kanban** (GPL-3.0) | MD-backed boards | **M2** via Views kanban on `status` property | Don't adopt its file format as primary. |
| **QuickAdd** (MIT) | Capture macros into specific notes | **M1** | Global-shortcut quick-capture window → Inbox. |
| **Linter** (MIT) | Normalise formatting/frontmatter | **Later** | Risky: mass rewrites. |
| **Natural Language Dates** (MIT) | "next friday" → date | **M2** | Task due dates & capture parsing. |
| **Spaced Repetition** | Flashcards | **Later** | |
| **Advanced Tables** | Table editing | **M2** | |
| **Git** (MIT) | Version control vault | **Later** | Local snapshot history covers M1 needs. |
| **Readwise / Kindle highlights** | Import highlights | **Later** | Importer framework. |
| **Iconize, Style Settings, Minimal theme** | Cosmetic | **Won't** (v1) | |

### 1.3 Synapse-specific (not in Obsidian core)

| Feature | Priority | Notes |
|---|---|---|
| Inbox + quick capture (global hotkey, single-instance, tray) | **M1** | `Inbox/` folder; triage flow. |
| PARA scaffolding (Projects/Areas/Resources/Archive) + `type`/`status` props | **M1** | Optional; see §2. |
| Projects with outcome, deadline, status; Areas with standards | **M2** | Typed notes + views. |
| Decision journal (context, options, decision, expected outcome, review date) | **M2** | Review reminder when `review_on` passes. |
| Periodic reviews (weekly/monthly) with generated checklists | **M2** (manual) / **M3** (AI-prepared) | Data-driven: stale projects, overdue tasks, untriaged inbox. |
| Semantic search + related notes (local embeddings) | **M3** | fastembed + Qdrant. |
| Ask-your-notes with citations | **M3** | Answers must cite note + span. |
| AI inbox triage suggestions (destination, tags, links) | **M3** | Propose-only. |
| Personal-context memory with provenance & validity | **M3** | Editable `Personal context` Markdown + SQLite facts. |
| Attachment ingestion (PDF/DOCX/XLSX text, OCR, audio transcription) | **M3** | Indexed text sidecars, never modify originals. |
| Google Drive sync of MD + attachments | **M4** | Conflict copies, revision history. |
| AI exclusion controls (folder/tag/`ai: false`) | **M3** (with first AI feature) | Privacy requirement. |

---

## 2. Second-Brain methodology support

Principle: **support, don't force.** Every methodology feature = default template/view + optional automation; none is required to use the app, and none changes file formats in a way that breaks other tools.

| Methodology / concept | What it is | How Synapse supports it (without forcing) | Priority |
|---|---|---|---|
| **PARA** (Forte) | Organise by actionability: Projects (goal+deadline), Areas (ongoing standards), Resources (topics), Archive (inactive) | Optional vault scaffold on first run; `para:` property (or folder inference) so notes can be PARA-classified *without moving files*; "Archive project" action moves/flags and stamps `archived_on`; views per PARA bucket | M1 scaffold, M2 views/actions |
| **CODE — Capture** | Keep what resonates | Global quick-capture, inbox, clipboard/URL import (readability), email/voice Later; capture never asks to classify | M1 |
| **CODE — Organise** | File by actionability (PARA) | Inbox triage queue with AI suggestions (M3); bulk move; "just-in-time" organisation (search works on unfiled notes) | M1 manual / M3 AI |
| **CODE — Distil** | Extract essence | Highlight (`==x==`) and bold layers rendered; "summary" callout convention; AI draft summary as *suggestion* inserted in a callout with provenance | M2 / M3 |
| **CODE — Express** | Produce outputs | Note composer (extract/merge), outlines, export (MD/HTML/PDF Later), "intermediate packet" tagging | M2 / Later |
| **Progressive summarisation** | Layered bold → highlight → executive summary over successive visits | Rendering of layers; optional "layer" indicator per note; never auto-bold user text | M2 |
| **Zettelkasten / evergreen notes** (Luhmann; Matuschak) | Atomic, concept-oriented, densely linked notes in own words | Unique-ID option, "extract to new note", unlinked mentions, related-notes (semantic) to suggest links, `evergreen` note type | M2 / M3 |
| **GTD weekly review** (Allen) | Get clear, get current, get creative; next actions, waiting-for, someday | Weekly review note template generated with live data: inbox count, projects without next action, overdue/waiting tasks, stale areas; tasks support `#waiting`, `#someday` contexts | M2 template / M3 AI-prepared |
| **Intermediate packets** (Forte) | Reusable, small deliverables (notes, outlines, snippets) | `packet` tag/type + view; "reuse" via embeds; AI "find packets related to this project" | M2 / M3 |
| **Daily notes / interstitial journaling** | Timestamped log in daily note | Default landing; "log" hotkey appends `HH:mm — text` | M1 |
| **Decision journal** (Kahneman/Duke-style) | Record decisions w/ expected outcomes, review later | Decision template + review reminders + outcome calibration view | M2 |
| **MOCs** (maps of content, Milo) | Hub notes linking topics | Auto-suggest MOC candidates from clusters (M3); otherwise ordinary notes | M3 |

### 2.1 Critical assessment

| Methodology | Useful | Dogma / risks | Synapse stance |
|---|---|---|---|
| **PARA** | Actionability-based filing beats topic taxonomies; Projects vs Areas distinction clarifies commitments; archive keeps workspace clean | 4 top-level folders can't express multi-membership; "Resources" becomes a junk drawer; moving files on project completion breaks external references/sync history | Use PARA as a *property + view* layer; folders optional; links (not location) are primary |
| **CODE** | Simple mental model of the knowledge pipeline; emphasises output ("Express") over hoarding | Marketing framework; "capture what resonates" encourages hoarding; Distil step often skipped in practice | Optimise Capture friction and Express outputs; let AI help Distil but keep human-authored summaries distinguished |
| **Progressive summarisation** | Cheap incremental value; respects future-self attention | Bolding/highlighting is low-effort pseudo-work; studies on highlighting as a learning technique show low utility (Dunlosky et al., 2013) | Render it, don't promote it; prefer "summary in your own words" prompts |
| **Zettelkasten / evergreen** | Atomic, linked, own-words notes compound; links create serendipity | Heavy ritual (IDs, strict atomicity, slip-box vs literature-note taxonomy); productivity theatre; Luhmann's output owed more to him than to the box | Offer extract/link helpers and semantic link suggestions; no mandatory IDs or note-type hierarchy |
| **GTD weekly review** | The single highest-leverage habit: closes open loops, keeps lists trusted | Full GTD (contexts, 43 folders, tickler) is heavy; contexts less relevant in always-connected work | Make the weekly review effortless: pre-filled data, ~15 min, skippable sections |
| **Intermediate packets** | Encourages reusable chunks and shipping small | Mostly a rebranding of "notes/snippets"; adds taxonomy overhead | A tag + view, nothing more |

**Overall:** the shared useful core is (1) frictionless capture, (2) actionability-based organisation, (3) regular review, (4) reuse/linking toward outputs. Synapse should automate the bookkeeping (triage suggestions, review prep, link suggestions) and keep everything optional and file-transparent.

## Sources
- Obsidian Help (core plugins, properties, Bases, JSON Canvas): https://help.obsidian.md/ · https://jsoncanvas.org/
- Obsidian changelog (Bases kanban, CLI): https://obsidian.md/changelog/2026-10-05-desktop-v1.14.4/ · https://obsidian.md/changelog/2026-02-27-desktop-v1.12.4/
- Plugin repos/licences (GitHub API 2026-11-28): https://github.com/blacksmithgu/obsidian-dataview · https://github.com/obsidian-tasks-group/obsidian-tasks · https://github.com/SilentVoid13/Templater · https://github.com/liamcain/obsidian-periodic-notes · https://github.com/brianpetro/obsidian-smart-connections · https://github.com/logancyang/obsidian-copilot · https://github.com/zsviczian/obsidian-excalidraw-plugin · https://github.com/remotely-save/remotely-save · https://github.com/scambier/obsidian-omnisearch
- Forte, *Building a Second Brain* (2022) / PARA: https://fortelabs.com/blog/para/ · Progressive summarisation: https://fortelabs.com/blog/progressive-summarization-a-practical-technique-for-designing-discoverable-notes/
- Allen, *Getting Things Done* — weekly review: https://gettingthingsdone.com/
- Matuschak, Evergreen notes: https://notes.andymatuschak.org/Evergreen_notes
- Dunlosky et al. (2013), "Improving Students' Learning With Effective Learning Techniques", *Psychological Science in the Public Interest* 14(1): https://doi.org/10.1177/1529100612453266
