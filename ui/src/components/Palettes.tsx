// Quick switcher (Ctrl+O): jump to any note by fuzzy name; Enter on no match creates the note.
// Command palette (Ctrl+P): every action is reachable from the keyboard.

import { useEffect, useMemo, useState } from "react";
import { asApiError, commands, stem, type SearchResult } from "../api";
import type { ProjectInfo, TaskItem } from "../bindings";
import { EMPTY_FILTER } from "../store";
import { openToday } from "../actions";
import { captureShowSummary, measureTyping, sampleNote, summarize } from "../diagnostics";
import { DriveImportDialog } from "./DriveImport";
import { utcOffset } from "./Sync";
import { useApp } from "../store";
import { NewAreaDialog, NewProjectDialog } from "./Projects";
import { NewDecisionDialog } from "./Decisions";
import { TemplateDialog } from "./Templates";
import { Modal, fuzzyScore } from "./Modal";
import { keys } from "../platform";
import { useUpdates } from "../updates";

function useListNav(count: number) {
  const [sel, setSel] = useState(0);
  const clamp = (i: number) => (count === 0 ? 0 : (i + count) % count);
  const onKeyDown = (e: React.KeyboardEvent, onEnter: (i: number) => void) => {
    if (e.key === "ArrowDown") {
      e.preventDefault();
      setSel((s) => clamp(s + 1));
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      setSel((s) => clamp(s - 1));
    } else if (e.key === "Enter") {
      e.preventDefault();
      onEnter(sel);
    }
  };
  return { sel: Math.min(sel, Math.max(0, count - 1)), setSel, onKeyDown };
}

export function QuickSwitcher({ onClose }: { onClose: () => void }) {
  const { files, openNote, refreshFiles, flash } = useApp();
  const [q, setQ] = useState("");
  const results = useMemo(() => {
    const notes = files.filter((f) => f.kind === "markdown");
    if (!q.trim()) return notes.slice(0, 50);
    return notes
      .map((f) => ({ f, s: Math.max(fuzzyScore(q, stem(f.path)) * 1.5, fuzzyScore(q, f.path)) }))
      .filter((x) => x.s >= 0)
      .sort((a, b) => b.s - a.s)
      .slice(0, 50)
      .map((x) => x.f);
  }, [files, q]);
  const nav = useListNav(results.length);

  async function choose(i: number) {
    const hit = results[i];
    if (hit) {
      openNote(hit.path);
      onClose();
      return;
    }
    const title = q.trim().replace(/[\\:*?"<>|]/g, "-");
    if (!title) return;
    const path = title.endsWith(".md") ? title : `${title}.md`;
    try {
      await commands.createNote(path, `# ${stem(path)}\n\n`);
      await refreshFiles();
      openNote(path);
      onClose();
    } catch (e) {
      flash(asApiError(e).message);
    }
  }

  return (
    <Modal title="Quick switcher" onClose={onClose} top>
      <input
        className="palette-input"
        placeholder="Go to note… (Enter on no match creates it)"
        aria-label="Note name"
        value={q}
        onChange={(e) => {
          setQ(e.target.value);
          nav.setSel(0);
        }}
        onKeyDown={(e) => nav.onKeyDown(e, (i) => void choose(i))}
      />
      <ul className="palette-list" role="listbox">
        {results.map((f, i) => (
          <li key={f.path} role="option" aria-selected={i === nav.sel}>
            <button className={i === nav.sel ? "sel" : ""} onMouseEnter={() => nav.setSel(i)} onClick={() => void choose(i)}>
              <span>{stem(f.path)}</span>
              <span className="palette-detail">{f.path}</span>
            </button>
          </li>
        ))}
        {results.length === 0 && q.trim() && (
          <li className="palette-empty">
            No note named “{q.trim()}”. Press Enter to create <code>{q.trim().replace(/\.md$/, "")}.md</code>
          </li>
        )}
      </ul>
    </Modal>
  );
}

interface Command {
  id: string;
  label: string;
  hint?: string;
  enabled: boolean;
  run: () => void;
}

export type DialogKind = "project" | "area" | "decision" | "template" | "drive-import";

/** Every app command (shared by the command palette and search everywhere). */
export function useCommands(onQuickSwitcher: () => void, onOpenDialog: (d: DialogKind) => void): Command[] {
  const { openPath, setSidebar, closeVault, requestNoteAction, setMainView, refreshFiles, openNote, flash, showDiagnostic } = useApp();
  return [
    { id: "today", label: "Open today's daily note", hint: "Ctrl+T", enabled: true, run: () => void openToday() },
    { id: "journal", label: "Show journal (calendar)", enabled: true, run: () => setMainView("journal") },
    { id: "inbox", label: "Process inbox", hint: "Ctrl+I", enabled: true, run: () => setMainView("inbox") },
    { id: "graph", label: "Show knowledge graph", enabled: true, run: () => useApp.getState().openGraph(null) },
    { id: "local-graph", label: "Show graph around current note", enabled: !!openPath, run: () => useApp.getState().openGraph(openPath) },
    { id: "decisions", label: "Show decisions", enabled: true, run: () => setMainView("decisions") },
    { id: "new-decision", label: "New decision…", enabled: true, run: () => onOpenDialog("decision") },
    { id: "tasks", label: "Show tasks", enabled: true, run: () => setMainView("tasks") },
    { id: "projects", label: "Show projects", enabled: true, run: () => setMainView("projects") },
    { id: "resources", label: "Show resources", enabled: true, run: () => setMainView("resources") },
    { id: "archive", label: "Show archive", enabled: true, run: () => setMainView("archive") },
    { id: "areas", label: "Show areas", enabled: true, run: () => setMainView("areas") },
    { id: "new-from-template", label: "New note from template…", enabled: true, run: () => onOpenDialog("template") },
    { id: "new-project", label: "New project…", enabled: true, run: () => onOpenDialog("project") },
    { id: "new-area", label: "New area…", enabled: true, run: () => onOpenDialog("area") },
    { id: "switch", label: "Go to note…", hint: "Ctrl+O", enabled: true, run: onQuickSwitcher },
    { id: "search", label: "Search notes", hint: "Ctrl+Shift+F", enabled: true, run: () => setSidebar("search") },
    { id: "files", label: "Show files", hint: "Ctrl+Shift+E", enabled: true, run: () => setSidebar("files") },
    { id: "rename", label: "Rename or move current note…", hint: "F2", enabled: !!openPath, run: () => requestNoteAction("rename") },
    { id: "toggle-mode", label: "Toggle reading / editing", hint: "Ctrl+E", enabled: !!openPath, run: () => requestNoteAction("toggle-mode") },
    { id: "paste-image", label: "Paste image from clipboard into note", hint: "Ctrl+Shift+V", enabled: !!openPath, run: () => requestNoteAction("paste-image") },
    { id: "history", label: "Show history of current note…", enabled: !!openPath, run: () => requestNoteAction("history") },
    { id: "delete", label: "Delete current note…", enabled: !!openPath, run: () => requestNoteAction("delete") },
    { id: "sync", label: "Show sync and conflicts", enabled: true, run: () => setMainView("sync") },
    {
      id: "sync-now",
      label: "Sync now",
      enabled: !!useApp.getState().sync?.enabled,
      run: () => void commands.syncNow(utcOffset()).then(useApp.getState().setSync).catch((e) => flash(asApiError(e).message)),
    },
    { id: "drive-import", label: "Import from Google Drive…", enabled: true, run: () => onOpenDialog("drive-import") },
    { id: "vault", label: "Switch vault…", enabled: true, run: closeVault },
    {
      id: "check-updates",
      label: "Check for updates",
      enabled: true,
      run: () => void useUpdates.getState().check(true).then((m) => m && flash(m)),
    },
    {
      id: "diag-note",
      label: "Diagnostics: create 5,000-line test note",
      enabled: true,
      run: () =>
        void (async () => {
          const path = `_synapse-diagnostics-5k-${Date.now()}.md`;
          try {
            await commands.createNote(path, sampleNote());
            await refreshFiles();
            openNote(path);
            flash("Test note created. Run “Diagnostics: measure typing latency”, then delete the note when done.");
          } catch (e) {
            flash(asApiError(e).message);
          }
        })(),
    },
    {
      id: "diag-capture",
      label: "Diagnostics: capture window open time",
      enabled: true,
      run: () => showDiagnostic(captureShowSummary()),
    },
    {
      id: "diag-typing",
      label: "Diagnostics: measure typing latency (next 150 keys)",
      enabled: !!openPath,
      run: () => {
        flash("Measuring: type ~150 characters in the note…");
        void measureTyping(150).then((xs) => showDiagnostic(`Typing latency (keydown → next frame): ${summarize(xs)}`));
      },
    },
  ];
}

export function CommandPalette({
  onClose,
  onQuickSwitcher,
  onOpenDialog,
}: {
  onClose: () => void;
  onQuickSwitcher: () => void;
  onOpenDialog: (d: DialogKind) => void;
}) {
  const [q, setQ] = useState("");
  const all = useCommands(onQuickSwitcher, onOpenDialog);
  const results = all
    .filter((c) => c.enabled)
    .map((c) => ({ c, s: fuzzyScore(q, c.label) }))
    .filter((x) => x.s >= 0)
    .sort((a, b) => (q ? b.s - a.s : 0))
    .map((x) => x.c);
  const nav = useListNav(results.length);
  const run = (i: number) => {
    const c = results[i];
    if (!c) return;
    onClose();
    c.run();
  };
  return (
    <Modal title="Command palette" onClose={onClose} top>
      <input
        className="palette-input"
        placeholder="Type a command…"
        aria-label="Command"
        value={q}
        onChange={(e) => {
          setQ(e.target.value);
          nav.setSel(0);
        }}
        onKeyDown={(e) => nav.onKeyDown(e, run)}
      />
      <ul className="palette-list" role="listbox">
        {results.map((c, i) => (
          <li key={c.id} role="option" aria-selected={i === nav.sel}>
            <button className={i === nav.sel ? "sel" : ""} onMouseEnter={() => nav.setSel(i)} onClick={() => run(i)}>
              <span>{c.label}</span>
              {c.hint && <kbd>{keys(c.hint)}</kbd>}
            </button>
          </li>
        ))}
        {results.length === 0 && <li className="palette-empty">No matching command.</li>}
      </ul>
    </Modal>
  );
}

/** Dialogs launched from the palette (rendered by the workspace so they outlive the palette). */
export function PaletteDialogs({ dialog, onClose }: { dialog: DialogKind | null; onClose: () => void }) {
  if (dialog === "project") return <NewProjectDialog onClose={onClose} />;
  if (dialog === "decision") return <NewDecisionDialog onClose={onClose} />;
  if (dialog === "area") return <NewAreaDialog onClose={onClose} />;
  if (dialog === "template") return <TemplateDialog onClose={onClose} />;
  if (dialog === "drive-import") return <DriveImportDialog onClose={onClose} />;
  return null;
}

type Hit =
  | { kind: "note"; key: string; label: string; detail: string; path: string }
  | { kind: "text"; key: string; label: string; detail: string; path: string; snippet: string }
  | { kind: "task"; key: string; label: string; detail: string; path: string; line: number }
  | { kind: "project"; key: string; label: string; detail: string; path: string }
  | { kind: "command"; key: string; label: string; detail: string; run: () => void };

const SECTION: Record<Hit["kind"], string> = { note: "Notes", text: "In note text", task: "Open tasks", project: "Projects", command: "Commands" };

/** Ctrl+K: one box for notes (by name and by content), open tasks, projects and commands. */
export function SearchEverywhere({ onClose, onQuickSwitcher, onOpenDialog }: { onClose: () => void; onQuickSwitcher: () => void; onOpenDialog: (d: DialogKind) => void }) {
  const { files, openNote, openProject } = useApp();
  const commandsList = useCommands(onQuickSwitcher, onOpenDialog);
  const [q, setQ] = useState("");
  const [tasks, setTasks] = useState<TaskItem[]>([]);
  const [projects, setProjects] = useState<ProjectInfo[]>([]);
  const [text, setText] = useState<SearchResult[]>([]);
  useEffect(() => {
    commands.listTasks(false).then(setTasks, () => setTasks([]));
    commands.listProjects().then(setProjects, () => setProjects([]));
  }, []);
  useEffect(() => {
    if (!q.trim()) return setText([]);
    const t = window.setTimeout(() => {
      commands.search(q, EMPTY_FILTER).then(setText, () => setText([]));
    }, 120);
    return () => window.clearTimeout(t);
  }, [q]);

  const hits: Hit[] = useMemo(() => {
    if (!q.trim()) return [];
    const top = <T,>(xs: T[], score: (x: T) => number, n: number) =>
      xs
        .map((x) => ({ x, s: score(x) }))
        .filter((r) => r.s >= 0)
        .sort((a, b) => b.s - a.s)
        .slice(0, n)
        .map((r) => r.x);
    const notes = top(files.filter((f) => f.kind === "markdown"), (f) => Math.max(fuzzyScore(q, f.title) * 1.5, fuzzyScore(q, stem(f.path))), 6);
    const byName = new Set(notes.map((n) => n.path));
    return [
      ...notes.map((f): Hit => ({ kind: "note", key: `n:${f.path}`, label: f.title, detail: f.path, path: f.path })),
      ...text
        .filter((r) => !byName.has(r.path))
        .slice(0, 6)
        .map((r): Hit => ({ kind: "text", key: `t:${r.path}`, label: r.title, detail: r.path, path: r.path, snippet: r.snippet })),
      ...top(tasks, (t) => fuzzyScore(q, t.text), 6).map((t): Hit => ({ kind: "task", key: `k:${t.path}:${t.line}`, label: t.text, detail: t.projects.map((p) => p.title).join(", ") || stem(t.path), path: t.path, line: t.line })),
      ...top(projects, (p) => fuzzyScore(q, p.title), 4).map((p): Hit => ({ kind: "project", key: `p:${p.path}`, label: p.title, detail: p.status, path: p.path })),
      ...top(commandsList.filter((c) => c.enabled), (c) => fuzzyScore(q, c.label), 5).map((c): Hit => ({ kind: "command", key: `c:${c.id}`, label: c.label, detail: c.hint ? keys(c.hint) : "", run: c.run })),
    ];
  }, [q, files, text, tasks, projects, commandsList]);
  const nav = useListNav(hits.length);

  const choose = (i: number) => {
    const h = hits[i];
    if (!h) return;
    onClose();
    if (h.kind === "command") h.run();
    else if (h.kind === "project") openProject(h.path);
    else if (h.kind === "task") openNote(h.path, h.line);
    else openNote(h.path);
  };

  return (
    <Modal title="Search everywhere" onClose={onClose} top>
      <input
        className="palette-input"
        placeholder="Search notes, text, tasks, projects and commands…"
        aria-label="Search everywhere"
        value={q}
        onChange={(e) => {
          setQ(e.target.value);
          nav.setSel(0);
        }}
        onKeyDown={(e) => nav.onKeyDown(e, choose)}
      />
      <ul className="palette-list" role="listbox">
        {hits.map((h, i) => (
          <li key={h.key} role="option" aria-selected={i === nav.sel}>
            {(i === 0 || hits[i - 1].kind !== h.kind) && <div className="palette-section">{SECTION[h.kind]}</div>}
            <button className={i === nav.sel ? "sel" : ""} onMouseEnter={() => nav.setSel(i)} onClick={() => choose(i)}>
              <span>
                {h.kind === "task" ? "☐ " : ""}
                {h.label}
                {h.kind === "text" && <span className="palette-snippet">{h.snippet.replace(/[\u0002\u0003]/g, "")}</span>}
              </span>
              {h.kind === "command" && h.detail ? <kbd>{h.detail}</kbd> : <span className="palette-detail">{h.detail}</span>}
            </button>
          </li>
        ))}
        {!q.trim() && <li className="palette-empty">Type to search note names and text, open tasks, projects and commands.</li>}
        {q.trim() && hits.length === 0 && <li className="palette-empty">Nothing found for “{q.trim()}”.</li>}
      </ul>
    </Modal>
  );
}
