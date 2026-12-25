# Synapse

**A local-first, Markdown-first personal second brain for the desktop.**

Synapse keeps your knowledge in plain Markdown files in a folder you own. It gives you fast capture, PARA organisation (Projects, Areas, Resources, Archive), tasks, a decision journal and a live knowledge graph on top. Everything works offline. Your notes stay readable by any other editor (Obsidian-compatible syntax), and Synapse never locks them into a database.

> **Status: early development (v0.1, milestone M3 of 7).** Synapse is usable day to day for notes, capture, tasks, projects, decisions, the graph and Google Drive sync. It is not packaged yet, so you build it from source. Semantic search and the AI assistant are planned (see [Roadmap](#roadmap)).
>
> Website: <https://synapse-second-brain.web.app>

---

## Features

### Writing and reading
- **Editor with live preview** (CodeMirror 6): Markdown renders as you type, and the syntax shows only on the line you're editing. Typing latency stays within one screen frame even in 5,000-line notes.
- **Reading mode** (`Ctrl+E`): a clean rendered view with clickable task checkboxes, callouts, tables, code and embedded images.
- **Wikilinks**:
  - `[[` autocomplete;
  - `Ctrl+click` to follow a link;
  - links to missing notes create them;
  - backlinks panel.
- **Properties panel** for YAML frontmatter (edits are surgical and undoable).
- **Attachments**: paste screenshots, drag and drop files, inline image previews.
- **Safe saving**:
  - autosave with conflict detection, so Synapse never silently overwrites changes made by another app;
  - local version history with restore;
  - deletes go to a trash folder.

### Capture and daily notes
- **Quick capture from anywhere** (`Ctrl+Alt+Space`, works on Wayland through the desktop portal).
  - Thoughts, links and tasks (`t buy milk`) go to the **Inbox**.
  - Captures made while the app is closed are kept and imported later.
- **Inbox processing**: one key moves an item into a note, task, merge, archive or delete.
- **Daily notes** (`Ctrl+T`) from a built-in or custom template, with previous/next navigation.
- **Journal**:
  - a calendar with an activity heatmap;
  - day, week and month views that gather your daily notes alongside what you created, edited and completed;
  - "On this day" from earlier years.
- **Templates with variables**:
  - `{{title}}`, `{{date}}`, `{{date:D MMMM YYYY}}`;
  - `{{prompt:Question}}` asks you before the note is created;
  - compatible with Obsidian's Templates plugin;
  - starter templates for meetings, resources, people and weekly reviews.

### Organising
- **Home**: what needs attention today, on one screen.
  - today's note and the inbox count;
  - overdue, today's and upcoming tasks;
  - decisions due for review;
  - active projects;
  - recently edited notes.
- **Projects and Areas (PARA)**:
  - project pages with objective, status log, open tasks, decisions and member notes;
  - areas with their projects.
- **Tasks across the vault**, compatible with the Obsidian Tasks plugin format:
  - due/scheduled dates, priorities;
  - recurring tasks (`🔁 every week`);
  - ticking a task edits exactly that line in its note.
- **Decision journal**: a structured decision template, review dates, a status history, and "supersede with a new decision" chains.
- **Resources and Archive**:
  - reference material grouped by topic;
  - finished projects (one-click reactivate), inactive areas and archived notes;
  - archived items stay searchable.
- **Project activity timeline**: status changes, decisions, notes and completed tasks, by day. A note can belong to several projects.
- **Rename and move with link updates**: shows every link it will change before writing anything.
- **Search** (BM25 ranked, prefix and accent insensitive) with **filters**: type, folder, project, tag and date.
  - Filter from the panel, or type `#tag`, `type:decision` or `in:Folder` into the search box.
  - Filters alone list matching notes, newest first.
- **Quick switcher** (`Ctrl+O`) and **command palette** (`Ctrl+P`).

### Sync through Google Drive
- **Automatic sync** between your computers through a folder in your own Google Drive. Sign in on the **Sync** page and switch sync on per vault.
- **Never loses an edit:** concurrent edits are merged line by line; real conflicts go to a **conflict center**.
- **Never hard-deletes** (deletes go to the Drive trash) and pauses before a suspicious mass delete.
- **Link a vault on another computer** from the welcome screen (or `synapse drive link`).
- **Minimal access:** Synapse asks only for `drive.file`, so it sees only the files it created and the ones you pick for it.
- **Import from Google Drive:** choose files in Google's picker and Synapse copies them into the vault. Google Docs become Markdown notes. Files you add to the Drive folder by other means stay invisible until you import them.

### Knowledge graph
- **Live, fluid graph**: physics runs off the main thread and rendering uses WebGL. It stays smooth with 20,000 notes.
- **Interaction**:
  - drag nodes (`Shift` pins them);
  - zoom toward the pointer;
  - hover a note to highlight its neighbourhood;
  - click to open.
- **Colour** by type, project, area, folder, tag or **automatically detected topic cluster**.
- **Forces panel** with presets.
- **Filters** (types, orphans, archive).
- **Time-lapse**: watch your vault grow over time.
- **Path finder**: shows how two notes are connected, step by step.
- **Local graph** around any note, plus a mini-graph beside each note.

---

## Your data

| What | Where |
|---|---|
| Your notes and attachments | Plain files in your vault folder. Synapse adds only `.synapse/vault.json` (vault ID) |
| Search index, graph data, history, layout cache | `~/.local/share/synapse/vaults/<vault-id>/` (rebuildable; delete it any time) |
| Credentials (Google sign-in, future AI keys) | Your OS keyring only |
| Synced copy (optional) | A folder in your own Google Drive. Synapse can access only the files it created there and files you pick to import (`drive.file`) |

There is no telemetry, no account and no cloud dependency. A vault is an ordinary folder, so you can open the same folder in Obsidian or any text editor.

---

## Install

### Download

Get the latest release from the [Releases page](https://github.com/rohan1769/synaps/releases/latest):

| System | File | How to install |
|---|---|---|
| **Windows** 10 / 11 | `Synapse_*_x64-setup.exe` | Run it. Installs for your user (no admin) and adds Synapse to the Start menu. Not code-signed yet: if Windows says "Windows protected your PC", click **More info → Run anyway**. |
| **macOS** 11+ (Apple Silicon and Intel) | `Synapse_*_universal.dmg` | Open it and drag Synapse into Applications. Not notarized yet: the first time, macOS refuses to open it. Click **Done**, then **System Settings → Privacy & Security → Open Anyway**. Once only. |
| **Linux**, any distribution | `Synapse_*_amd64.AppImage` | `chmod +x Synapse_*.AppImage` and run it; Synapse offers to add itself to your app menu. Arch / CachyOS need `fuse2`. |
| **Debian / Ubuntu / Mint** | `Synapse_*_amd64.deb` | `sudo apt install ./Synapse_*_amd64.deb` |
| **Fedora / openSUSE** | `Synapse-*.x86_64.rpm` | `sudo dnf install ./Synapse-*.x86_64.rpm` |

Quick capture from any app: **Ctrl+Alt+Space** (Windows, Linux), **⌘⇧Space** (macOS).

## Build from source

Build on Linux if you want the latest development version.

### 1. Prerequisites

Arch / CachyOS:

```bash
sudo pacman -S --needed webkit2gtk-4.1 base-devel curl wget file openssl \
  appmenu-gtk-module libayatana-appindicator librsvg rustup nodejs pnpm just
rustup default stable
```

On Debian/Ubuntu or Fedora, install the [Tauri 2 Linux prerequisites](https://v2.tauri.app/start/prerequisites/), plus Rust (via rustup), Node.js 22 or newer, pnpm and `just`.

### 2. Get the code and run

```bash
git clone https://github.com/rohan1769/synaps.git
cd synaps
cd ui && pnpm install && cd ..
just app          # builds and starts Synapse
```

The first build compiles the Rust core and takes a few minutes; later starts are fast.

### 3. First steps
1. **Open a folder** on the welcome screen.
   - An existing Obsidian vault works.
   - An empty folder becomes a new vault (Synapse asks before writing `.synapse/vault.json`).
2. You land on **Home**. Press `Ctrl+T` for today's note, or use **+ New note** in the file panel.
3. Optional: create a desktop shortcut for capture that runs `synapse-desktop --capture` (from `target/debug/` after building). It forwards to the running app.

> **NVIDIA on Wayland:**
> - If the window is blank, start with `__NV_DISABLE_EXPLICIT_SYNC=1 just app`.
> - If it is still blank, add `WEBKIT_DISABLE_DMABUF_RENDERER=1`.

---

## Keyboard shortcuts

| Shortcut | Action |
|---|---|
| `Ctrl+Alt+Space` | Quick capture (from anywhere) |
| `Ctrl+T` | Today's daily note |
| `Ctrl+I` | Inbox |
| `Ctrl+K` | Search everywhere: notes, text, tasks, projects, commands |
| `Ctrl+O` | Quick switcher (go to or create a note) |
| `Ctrl+P` | Command palette |
| `Ctrl+E` | Toggle edit / reading mode |
| `Ctrl+Shift+F` / `Ctrl+Shift+E` | Search / file tree |
| `Ctrl+Shift+V` | Paste an image or file as an attachment |
| `F2` | Rename the current note (updates links) |
| `Ctrl+click` | Follow a link in the editor |

---

## Command-line tool

The `synapse` CLI works on any vault without the app:

```bash
cargo run -q -p synapse-cli -- scan <vault>          # health report: links, tasks, tags, problems
cargo run -q -p synapse-cli -- index <vault> --init  # build the index
cargo run -q -p synapse-cli -- search <vault> words  # keyword search (also #tag type:x in:Folder)
cargo run -q -p synapse-cli -- tasks <vault>         # open tasks
cargo run -q -p synapse-cli -- unresolved <vault>    # broken links
```

---

## Roadmap

| Milestone | Scope | Status |
|---|---|---|
| M0 | Research, requirements, architecture, decisions (ADRs) | ✅ |
| M1 | Core vault, editor, search, capture, inbox, daily notes | ✅ |
| M2 | Knowledge organisation: PARA, tasks, decisions, graph, Home, search filters, templates, journal calendar | ✅ |
| M3 | Google Drive sync (conflict-safe, never hard-deletes) | 🚧 working end to end, including import from Drive |
| M4 | AI assistant: your choice of provider, cited answers, suggestions behind your approval | planned |
| M5 | Semantic search (local Qdrant) and related notes | planned |
| M6 | Documents (PDF, Office, web clips) and personal context | planned |
| M7 | Reviews, packaging, updates, polish | planned |

Design principles:
- **Your files are the source of truth.**
- **AI never writes without your approval.**
- **Inferences are never shown as facts.**
- **Sync never silently overwrites or hard-deletes.**

---

## For developers

- Stack: Tauri 2 · Rust · React 19 + TypeScript · CodeMirror 6 · SQLite (FTS5) · d3-force + PixiJS.
- Architecture and decisions: [`docs/`](docs/) (start with [`docs/M0-summary.md`](docs/M0-summary.md)). Contribution rules: [`CONTRIBUTING.md`](CONTRIBUTING.md). Changes: [`CHANGELOG.md`](CHANGELOG.md).
- Checks: `just ci` (Rust format, clippy and tests, plus TypeScript check and UI tests, including a crawler that fails if any button does nothing).
- Benchmarks: `just bench-graph` (graph and index on synthetic 1k/5k/20k-note vaults; results in [`docs/implementation/spikes/graph-v2.md`](docs/implementation/spikes/graph-v2.md)).

## Licence

[MIT](LICENSE). Copyright © 2026 rohan1769.
