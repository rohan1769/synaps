# Changelog

## [Unreleased]
### Added
- M2: Projects & Areas — project list grouped by status, project page (objective, area, dates, last activity, open tasks, decisions, member notes via `project:` links or project folder), status changes with dated `## Log` lines (+ `completed:` date), new project/area dialogs, Areas view with projects and linked notes; properties (frontmatter) editor in the note view (surgical edits applied through the editor, undoable); index schema v2 (file mtimes).
- M1.3: quick capture window (Ctrl+Alt+Space via XDG portal on Wayland, global-shortcut plugin elsewhere, `synapse-desktop --capture` forwarded by single-instance), offline capture spool imported on vault open, Inbox view with one-key processing (move/task/merge/archive/delete/open), daily notes from built-in or `.synapse/templates/daily.md` template with prev/next/today navigation, Today (Ctrl+T) and Inbox (Ctrl+I) in the rail. Diagnostics commands: 5k-line test note + typing-latency probe.
- M1.2b: attachments — paste images/files (screenshots get timestamped names), drag & drop from the file manager, unique never-overwriting names in `Attachments/YYYY/MM`, inline image previews in the editor, image viewer from the file tree.
- M1.2b: rename/move with link updates (preview → confirm → compare-and-swap writes; wikilinks, embeds, frontmatter links, relative Markdown links; code untouched; unique-name rule), delete to trash with backlink warning, file history with preview + restore, quick switcher (Ctrl+O, Enter creates), command palette (Ctrl+P), F2 rename.
### Fixed
- Relative Markdown links with `../` never resolved (index, backlinks); now resolved against the linking note's folder and clamped to the vault.
- M1.1: `synapse-index`: derived SQLite index (documents, aliases, headings, links with resolution, tags, tasks, block IDs, inline fields, FTS5 notes), idempotent `reindex`, rebuild-equivalence test, safe FTS query builder, BM25 search with weighted title/headings; CLI `index`/`search`/`tasks`/`unresolved`.
- M1.1: `synapse-vault`: atomic compare-and-swap writes (temp + fsync + rename), content-addressed local history with restore, trash-based deletes, case-collision-safe renames, symlink-escape protection, reconciliation scanner (racy-mtime aware), debounced watcher.
- M1.1: `synapse-core` (ULID/UUIDv5 IDs, confined `VaultPath`, BLAKE3 `ContentHash`), `synapse-markdown` (lossless frontmatter with surgical key edits, Obsidian-compatible note parser: wikilinks/embeds/property links, tags, Tasks-plugin tasks, headings, block IDs, inline fields; link resolver), `synapse-cli` (`parse`, `scan`, `backlinks`), Obsidian-compat fixture vault.
- M1.0: Qdrant sidecar and Drive `drive.file` spike scripts.
- M0: research, product requirements, architecture, data model, ADR-001…006, roadmap (2026-11-28).
