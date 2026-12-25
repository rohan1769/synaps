// The note editor. Responsibilities:
//  * load a note and remember the on-disk hash of exactly what was loaded;
//  * autosave ~0.8 s after typing stops (and on Ctrl+S / switching notes) with compare-and-swap:
//    the save names the hash it expects to replace, so it can never overwrite an outside edit;
//  * when the file changes on disk: reload silently if there are no unsaved edits, otherwise show
//    a conflict banner and let the user choose. Nothing is ever lost without a decision.

import { useEffect, useRef, useState } from "react";
import { History, Network, PencilLine, SlidersHorizontal, Trash2 } from "lucide-react";
import { defaultKeymap, history, historyKeymap, indentWithTab } from "@codemirror/commands";
import { markdown } from "@codemirror/lang-markdown";
import { bracketMatching } from "@codemirror/language";
import { markdownHighlighting } from "../editor/theme";
import { highlightSelectionMatches, searchKeymap } from "@codemirror/search";
import { Annotation, EditorState } from "@codemirror/state";
import { drawSelection, EditorView, highlightActiveLine, keymap } from "@codemirror/view";
import { asApiError, commands, events, stem } from "../api";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { attachmentFolder, clearImageCache, imagePreviews, insertEmbeds, pasteAttachments, pasteImageFromClipboard } from "../editor/attachments";
import { livePreview } from "../editor/livePreview";
import { followLinkOnClick, wikilinkCompletion } from "../editor/wikilinks";
import { useApp } from "../store";
import { DAILY_RE, localDay, localNow } from "../time";
import { DeleteDialog, HistoryDialog, RenameDialog } from "./NoteDialogs";
import { PropertiesPanel } from "./PropertiesPanel";
import { ReadingView } from "./ReadingView";
import { keys } from "../platform";

const AUTOSAVE_MS = 800;
/** Marks transactions that load content from disk, so they don't count as user edits. */
const fromDisk = Annotation.define<boolean>();

type Conflict = { diskHash: string | null };

export function NoteEditor({ path }: { path: string }) {
  const host = useRef<HTMLDivElement>(null);
  const view = useRef<EditorView | null>(null);
  const hash = useRef<string | null>(null); // on-disk hash of the last loaded/saved text
  const savedText = useRef<string>("");
  const timer = useRef<number | undefined>(undefined);
  const saving = useRef<Promise<void> | null>(null);
  const [conflict, setConflict] = useState<Conflict | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const conflictRef = useRef<Conflict | null>(null);
  conflictRef.current = conflict;
  const [dialog, setDialog] = useState<"rename" | "delete" | "history" | null>(null);
  const [propsOpen, setPropsOpen] = useState(() => localStorage.getItem("synapse.propsOpen") === "1");
  const [mode, setMode] = useState<"edit" | "read">(() => (localStorage.getItem("synapse.mode") === "read" ? "read" : "edit"));

  /** Switch between editing and reading; unsaved edits are saved first so reading shows them. */
  async function switchMode(next?: "edit" | "read") {
    const target = next ?? (mode === "edit" ? "read" : "edit");
    if (target === "read") await flush();
    localStorage.setItem("synapse.mode", target);
    setMode(target);
    if (target === "edit") window.setTimeout(() => view.current?.focus(), 0);
  }
  const [docText, setDocText] = useState("");
  const propsTimer = useRef<number | undefined>(undefined);

  /** Replace the document with `newText` as one minimal change (keeps cursor and undo history). */
  function applyText(newText: string) {
    const v = view.current;
    if (!v) return;
    const old = v.state.doc.toString();
    if (old === newText) return;
    let start = 0;
    while (start < old.length && start < newText.length && old[start] === newText[start]) start++;
    let endOld = old.length;
    let endNew = newText.length;
    while (endOld > start && endNew > start && old[endOld - 1] === newText[endNew - 1]) {
      endOld--;
      endNew--;
    }
    v.dispatch({ changes: { from: start, to: endOld, insert: newText.slice(start, endNew) } });
  }
  const noteAction = useApp((s) => s.noteAction);

  // actions requested from the command palette / shortcuts
  useEffect(() => {
    if (!noteAction) return;
    useApp.getState().requestNoteAction(null);
    if (noteAction === "toggle-mode") {
      void switchMode();
      return;
    }
    if (noteAction === "paste-image") {
      void pasteImageFromClipboard((m) => flash(m)).then((link) => {
        if (link && view.current) insertEmbeds(view.current, [link]);
      });
      return;
    }
    setDialog(noteAction);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [noteAction]);

  /** Save pending edits now. Returns false if the note is in conflict (nothing should move). */
  async function flush(): Promise<boolean> {
    window.clearTimeout(timer.current);
    await save();
    const v = view.current;
    return !conflictRef.current && !!v && v.state.doc.toString() === savedText.current;
  }

  const { setSaveState, openNote, flash, refreshFiles } = useApp.getState();

  // ---- save -------------------------------------------------------------------------------
  async function save(): Promise<void> {
    if (saving.current) await saving.current; // serialise saves
    const v = view.current;
    if (!v || hash.current === null || conflictRef.current) return;
    const text = v.state.doc.toString();
    if (text === savedText.current) {
      setSaveState("saved");
      return;
    }
    setSaveState("saving");
    saving.current = (async () => {
      try {
        hash.current = await commands.saveNote(path, text, hash.current!);
        savedText.current = text;
        setSaveState(v.state.doc.toString() === text ? "saved" : "dirty");
      } catch (e) {
        const err = asApiError(e);
        if (err.kind === "conflict") {
          setConflict({ diskHash: err.current_hash });
          setSaveState("conflict");
        } else {
          setSaveState("error");
          flash(`Could not save ${path}: ${err.message}`);
        }
      } finally {
        saving.current = null;
      }
    })();
    await saving.current;
  }

  function scheduleSave() {
    window.clearTimeout(timer.current);
    timer.current = window.setTimeout(() => void save(), AUTOSAVE_MS);
  }

  function replaceFromDisk(text: string, diskHash: string) {
    const v = view.current;
    if (!v) return;
    const anchor = Math.min(v.state.selection.main.anchor, text.length);
    v.dispatch({
      changes: { from: 0, to: v.state.doc.length, insert: text },
      selection: { anchor },
      annotations: fromDisk.of(true),
    });
    hash.current = diskHash;
    savedText.current = text;
    setSaveState("saved");
  }

  async function followLink(target: string) {
    await save();
    try {
      const resolved = await commands.resolveLink(path, target);
      if (resolved) {
        openNote(resolved);
        return;
      }
      const newPath = `${target}.md`;
      await commands.createNote(newPath, `# ${target}\n\n`);
      await refreshFiles();
      openNote(newPath);
      flash(`Created ${newPath}`);
    } catch (e) {
      flash(asApiError(e).message);
    }
  }

  // ---- create the editor once per note ---------------------------------------------------
  useEffect(() => {
    let cancelled = false;
    setConflict(null);
    setLoadError(null);
    hash.current = null;
    (async () => {
      try {
        const note = await commands.readNote(path);
        if (cancelled || !host.current) return;
        hash.current = note.hash;
        savedText.current = note.text;
        setDocText(note.text);
        setSaveState("saved");
        view.current = new EditorView({
          parent: host.current,
          state: EditorState.create({
            doc: note.text,
            extensions: [
              history(),
              drawSelection(),
              highlightActiveLine(),
              bracketMatching(),
              highlightSelectionMatches(),
              markdown(),
              markdownHighlighting,
              EditorView.lineWrapping,
              livePreview,
              imagePreviews(path),
              pasteAttachments((m) => flash(m)),
              wikilinkCompletion(() =>
                useApp
                  .getState()
                  .files.filter((f) => f.kind === "markdown")
                  .map((f) => ({ name: stem(f.path), path: f.path })),
              ),
              followLinkOnClick((t) => void followLink(t)),
              keymap.of([
                { key: "Mod-s", preventDefault: true, run: () => (void save(), true) },
                indentWithTab,
                ...defaultKeymap,
                ...historyKeymap,
                ...searchKeymap,
              ]),
              EditorView.updateListener.of((u) => {
                if (u.docChanged) {
                  window.clearTimeout(propsTimer.current);
                  propsTimer.current = window.setTimeout(() => setDocText(u.state.doc.toString()), 250);
                }
                if (!u.docChanged || u.transactions.some((t) => t.annotation(fromDisk))) return;
                if (conflictRef.current) return;
                setSaveState("dirty");
                scheduleSave();
              }),
              EditorView.contentAttributes.of({ "aria-label": `Editor: ${path}` }),
            ],
          }),
        });
        const line = useApp.getState().openLine;
        if (line && line <= view.current.state.doc.lines) {
          const at = view.current.state.doc.line(line).from;
          view.current.dispatch({ selection: { anchor: at }, effects: EditorView.scrollIntoView(at, { y: "center" }) });
          useApp.setState({ openLine: null });
        }
        view.current.focus();
      } catch (e) {
        if (!cancelled) setLoadError(asApiError(e).message);
      }
    })();
    return () => {
      cancelled = true;
      window.clearTimeout(timer.current);
      const v = view.current;
      // flush pending edits for this note before tearing down
      if (v && hash.current && !conflictRef.current && v.state.doc.toString() !== savedText.current) {
        const text = v.state.doc.toString();
        void commands.saveNote(path, text, hash.current).catch((e) => {
          const err = asApiError(e);
          flash(`Unsaved changes to ${path} were NOT written: ${err.message}. They are still in local history if the file changed.`);
        });
      }
      v?.destroy();
      view.current = null;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [path]);

  // ---- drag & drop files from the file manager ---------------------------------------------
  useEffect(() => {
    const un = getCurrentWebview().onDragDropEvent(async (e) => {
      if (e.payload.type !== "drop" || !view.current) return;
      const v = view.current;
      const scale = window.devicePixelRatio || 1;
      const { x, y } = e.payload.position;
      const pos = v.posAtCoords({ x: x / scale, y: y / scale }) ?? v.state.selection.main.head;
      const links: string[] = [];
      for (const src of e.payload.paths) {
        try {
          links.push((await commands.importAttachment(attachmentFolder(), src)).link);
        } catch (err) {
          flash(`Could not attach ${src}: ${asApiError(err).message}`);
        }
      }
      insertEmbeds(v, links, pos);
      void refreshFiles();
    });
    return () => {
      void un.then((f) => f());
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [path]);

  // ---- outside changes --------------------------------------------------------------------
  useEffect(() => {
    const un = events.vaultChanged.listen(async (e) => {
      if (e.payload.paths.some((p) => /\.(png|jpe?g|gif|webp|avif|bmp|svg)$/i.test(p))) clearImageCache();
      if (!e.payload.paths.includes(path) || !view.current) return;
      try {
        const disk = await commands.readNote(path);
        if (disk.hash === hash.current) return; // our own save
        const dirty = view.current.state.doc.toString() !== savedText.current;
        if (!dirty) {
          replaceFromDisk(disk.text, disk.hash);
          flash(`${stem(path)} was updated on disk`);
        } else {
          setConflict({ diskHash: disk.hash });
          setSaveState("conflict");
        }
      } catch (err) {
        const ae = asApiError(err);
        if (ae.kind === "not_found") {
          setConflict({ diskHash: null });
          setSaveState("conflict");
        }
      }
    });
    return () => {
      void un.then((f) => f());
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [path]);

  // ---- conflict resolution ----------------------------------------------------------------
  async function reloadFromDisk() {
    try {
      const disk = await commands.readNote(path);
      setConflict(null);
      replaceFromDisk(disk.text, disk.hash);
    } catch (e) {
      flash(asApiError(e).message);
    }
  }

  async function keepMine() {
    const v = view.current;
    if (!v || !conflict) return;
    const text = v.state.doc.toString();
    try {
      // Explicit user decision: replace the on-disk version (it is kept in local history).
      hash.current =
        conflict.diskHash === null
          ? (await commands.createNote(path, text)).hash
          : await commands.saveNote(path, text, conflict.diskHash);
      savedText.current = text;
      setConflict(null);
      setSaveState("saved");
    } catch (e) {
      const err = asApiError(e);
      if (err.kind === "conflict") setConflict({ diskHash: err.current_hash });
      else flash(err.message);
    }
  }

  return (
    <div className="note">
      <div className="note-header">
        <Breadcrumb path={path} />
        {DAILY_RE.test(path) && <DailyNav path={path} />}
        <span className="note-actions">
          <span className="mode-switch" role="group" aria-label="View mode">
            <button className={mode === "edit" ? "on" : ""} aria-pressed={mode === "edit"} onClick={() => void switchMode("edit")} title={`Edit (${keys("Ctrl+E")} toggles)`}>
              Edit
            </button>
            <button className={mode === "read" ? "on" : ""} aria-pressed={mode === "read"} onClick={() => void switchMode("read")} title={`Read (${keys("Ctrl+E")} toggles)`}>
              Read
            </button>
          </span>
          <button
            className="icon-btn"
            aria-label="Properties"
            aria-pressed={propsOpen}
            onClick={() => {
              setPropsOpen((o) => {
                localStorage.setItem("synapse.propsOpen", o ? "0" : "1");
                return !o;
              });
            }}
            title="Properties (frontmatter)"
          >
            <SlidersHorizontal size={16} aria-hidden />
          </button>
          <button className="icon-btn" aria-label="Local graph" onClick={() => useApp.getState().openGraph(path)} title="Graph around this note">
            <Network size={16} aria-hidden />
          </button>
          <button className="icon-btn" aria-label="Rename or move" onClick={() => setDialog("rename")} title="Rename or move (F2)">
            <PencilLine size={16} aria-hidden />
          </button>
          <button className="icon-btn" aria-label="History" onClick={() => setDialog("history")} title="Earlier versions (history)">
            <History size={16} aria-hidden />
          </button>
          <button className="icon-btn danger-hover" aria-label="Delete" onClick={() => setDialog("delete")} title="Move to trash">
            <Trash2 size={16} aria-hidden />
          </button>
        </span>
      </div>
      {dialog === "rename" && <RenameDialog path={path} beforeChange={flush} onClose={() => setDialog(null)} />}
      {dialog === "delete" && <DeleteDialog path={path} hash={hash.current} onClose={() => setDialog(null)} />}
      {dialog === "history" && (
        <HistoryDialog path={path} beforeChange={flush} onRestored={() => void reloadFromDisk()} onClose={() => setDialog(null)} />
      )}
      {conflict && (
        <div className="banner conflict" role="alert">
          <strong>
            {conflict.diskHash === null
              ? "This note was deleted or moved outside Synapse."
              : "This note was changed outside Synapse while you had unsaved edits."}
          </strong>
          <span> Nothing has been overwritten.</span>
          <div className="banner-actions">
            {conflict.diskHash !== null && <button onClick={() => void reloadFromDisk()}>Reload from disk (discard my edits)</button>}
            <button onClick={() => void keepMine()}>
              {conflict.diskHash === null ? "Recreate with my version" : "Keep my version (previous kept in history)"}
            </button>
          </div>
        </div>
      )}
      {loadError && <div className="banner error" role="alert">{loadError}</div>}
      {propsOpen && !loadError && mode === "edit" && <PropertiesPanel text={docText} apply={applyText} />}
      <div className="editor-host" ref={host} hidden={mode === "read"} />
      {mode === "read" && <ReadingView path={path} />}
    </div>
  );
}

/** Previous/next existing daily note, and jump to today. */
function DailyNav({ path }: { path: string }) {
  const { files, openNote, refreshFiles, flash } = useApp();
  const dates = files
    .map((f) => DAILY_RE.exec(f.path)?.[1])
    .filter((d): d is string => !!d)
    .sort();
  const current = DAILY_RE.exec(path)![1];
  const prev = [...dates].reverse().find((d) => d < current);
  const next = dates.find((d) => d > current);
  const go = async (date: string) => {
    try {
      const p = await commands.openDaily(localDay(date));
      await refreshFiles();
      openNote(p);
    } catch (e) {
      flash(asApiError(e).message);
    }
  };
  const todayLocal = localNow().date;
  return (
    <span className="daily-nav">
      <button className="link" disabled={!prev} onClick={() => prev && void go(prev)} title={prev ? `Previous: ${prev}` : "No earlier daily note"}>
        ◀
      </button>
      <button className="link" disabled={current === todayLocal} onClick={() => void go(todayLocal)}>
        Today
      </button>
      <button className="link" disabled={!next} onClick={() => next && void go(next)} title={next ? `Next: ${next}` : "No later daily note"}>
        ▶
      </button>
    </span>
  );
}

/** Folder › folder › Title */
function Breadcrumb({ path }: { path: string }) {
  const parts = path.split("/");
  const name = parts.pop()!.replace(/\.md$/i, "");
  return (
    <span className="breadcrumb" title={path}>
      {parts.map((p, i) => (
        <span key={i} className="crumb">
          {p}
          <span className="crumb-sep" aria-hidden>
            ›
          </span>
        </span>
      ))}
      <span className="crumb-title">{name}</span>
    </span>
  );
}
