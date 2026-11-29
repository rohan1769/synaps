// Quick switcher (Ctrl+O): jump to any note by fuzzy name; Enter on no match creates the note.
// Command palette (Ctrl+P): every action is reachable from the keyboard.

import { useMemo, useState } from "react";
import { asApiError, commands, stem } from "../api";
import { openToday } from "../actions";
import { captureShowSummary, measureTyping, sampleNote, summarize } from "../diagnostics";
import { useApp } from "../store";
import { NewAreaDialog, NewProjectDialog } from "./Projects";
import { NewDecisionDialog } from "./Decisions";
import { TemplateDialog } from "./Templates";
import { Modal, fuzzyScore } from "./Modal";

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

export function CommandPalette({
  onClose,
  onQuickSwitcher,
  onOpenDialog,
}: {
  onClose: () => void;
  onQuickSwitcher: () => void;
  onOpenDialog: (d: "project" | "area" | "decision" | "template") => void;
}) {
  const { openPath, setSidebar, closeVault, requestNoteAction, setMainView, refreshFiles, openNote, flash, showDiagnostic } = useApp();
  const [q, setQ] = useState("");
  const all: Command[] = [
    { id: "today", label: "Open today's daily note", hint: "Ctrl+T", enabled: true, run: () => void openToday() },
    { id: "journal", label: "Show journal (calendar)", enabled: true, run: () => setMainView("journal") },
    { id: "inbox", label: "Process inbox", hint: "Ctrl+I", enabled: true, run: () => setMainView("inbox") },
    { id: "graph", label: "Show knowledge graph", enabled: true, run: () => useApp.getState().openGraph(null) },
    { id: "local-graph", label: "Show graph around current note", enabled: !!openPath, run: () => useApp.getState().openGraph(openPath) },
    { id: "decisions", label: "Show decisions", enabled: true, run: () => setMainView("decisions") },
    { id: "new-decision", label: "New decision…", enabled: true, run: () => onOpenDialog("decision") },
    { id: "tasks", label: "Show tasks", enabled: true, run: () => setMainView("tasks") },
    { id: "projects", label: "Show projects", enabled: true, run: () => setMainView("projects") },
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
    { id: "vault", label: "Switch vault…", enabled: true, run: closeVault },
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
              {c.hint && <kbd>{c.hint}</kbd>}
            </button>
          </li>
        ))}
        {results.length === 0 && <li className="palette-empty">No matching command.</li>}
      </ul>
    </Modal>
  );
}

/** Dialogs launched from the palette (rendered by the workspace so they outlive the palette). */
export function PaletteDialogs({ dialog, onClose }: { dialog: "project" | "area" | "decision" | "template" | null; onClose: () => void }) {
  if (dialog === "project") return <NewProjectDialog onClose={onClose} />;
  if (dialog === "decision") return <NewDecisionDialog onClose={onClose} />;
  if (dialog === "area") return <NewAreaDialog onClose={onClose} />;
  if (dialog === "template") return <TemplateDialog onClose={onClose} />;
  return null;
}
