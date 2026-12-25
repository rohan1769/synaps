// Inbox processing (workflow W2): one item at a time, one key per action.
//   ↑/↓ or j/k select · o/Enter open · m move to folder · t task in today's note
//   g merge into note · a archive · x delete (trash + history)

import { useCallback, useEffect, useMemo, useState } from "react";
import { asApiError, commands, events, stem } from "../api";
import type { InboxEntry } from "../bindings";
import { useApp } from "../store";
import { loadImage } from "../editor/attachments";
import { localNow } from "../time";
import { Modal, fuzzyScore } from "./Modal";
import { CAPTURE_KEY } from "../platform";

function PickerModal({
  title,
  placeholder,
  options,
  allowNew,
  onPick,
  onClose,
}: {
  title: string;
  placeholder: string;
  options: string[];
  allowNew: boolean;
  onPick: (value: string) => void;
  onClose: () => void;
}) {
  const [q, setQ] = useState("");
  const [sel, setSel] = useState(0);
  const results = useMemo(
    () =>
      (q.trim()
        ? options.map((o) => ({ o, s: fuzzyScore(q, o) })).filter((x) => x.s >= 0).sort((a, b) => b.s - a.s).map((x) => x.o)
        : options
      ).slice(0, 40),
    [q, options],
  );
  const choose = (i: number) => {
    const v = results[i] ?? (allowNew ? q.trim() : "");
    if (v) onPick(v);
  };
  return (
    <Modal title={title} onClose={onClose} top>
      <input
        className="palette-input"
        placeholder={placeholder}
        aria-label={title}
        value={q}
        onChange={(e) => {
          setQ(e.target.value);
          setSel(0);
        }}
        onKeyDown={(e) => {
          if (e.key === "ArrowDown") {
            e.preventDefault();
            setSel((s) => Math.min(s + 1, results.length - 1));
          } else if (e.key === "ArrowUp") {
            e.preventDefault();
            setSel((s) => Math.max(s - 1, 0));
          } else if (e.key === "Enter") {
            e.preventDefault();
            choose(sel);
          }
        }}
      />
      <ul className="palette-list" role="listbox">
        {results.map((o, i) => (
          <li key={o} role="option" aria-selected={i === sel}>
            <button className={i === sel ? "sel" : ""} onMouseEnter={() => setSel(i)} onClick={() => choose(i)}>
              <span>{o || "(vault root)"}</span>
            </button>
          </li>
        ))}
        {results.length === 0 && allowNew && q.trim() && (
          <li className="palette-empty">
            Enter to use new folder <code>{q.trim()}</code>
          </li>
        )}
      </ul>
    </Modal>
  );
}

const IMG_EMBED = /!\[\[([^\[\]|#]+\.(?:png|jpe?g|gif|webp|avif|bmp|svg))(?:\|[^\]]*)?\]\]/gi;

/** Images embedded in an inbox item, so captured screenshots are visible while processing. */
function InboxImages({ path, text }: { path: string; text: string }) {
  const targets = [...text.matchAll(IMG_EMBED)].map((m) => m[1]);
  const [srcs, setSrcs] = useState<Record<string, string>>({});
  useEffect(() => {
    let alive = true;
    for (const t of targets) {
      loadImage(path, t)
        .then((src) => alive && setSrcs((s) => ({ ...s, [t]: src })))
        .catch(() => alive && setSrcs((s) => ({ ...s, [t]: "" })));
    }
    return () => {
      alive = false;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [path, text]);
  if (!targets.length) return null;
  return (
    <div className="inbox-images">
      {targets.map((t) =>
        srcs[t] === "" ? (
          <p key={t} className="warn">⚠ image not found: {t}</p>
        ) : srcs[t] ? (
          <img key={t} src={srcs[t]} alt={t} />
        ) : null,
      )}
    </div>
  );
}

export function InboxView() {
  const { files, openNote, refreshFiles, flash, setInboxCount } = useApp();
  const [items, setItems] = useState<InboxEntry[]>([]);
  const [sel, setSel] = useState(0);
  const [picker, setPicker] = useState<"move" | "merge" | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(async () => {
    try {
      const list = await commands.inboxItems();
      setItems(list);
      setInboxCount(list.length);
      setSel((s) => Math.min(s, Math.max(0, list.length - 1)));
      setError(null);
    } catch (e) {
      setError(asApiError(e).message);
    }
  }, [setInboxCount]);

  useEffect(() => {
    void load();
    const un = events.vaultChanged.listen(() => void load());
    return () => void un.then((f) => f());
  }, [load]);

  const current = items[sel];
  const folders = useMemo(() => {
    const set = new Set<string>([""]);
    for (const f of files) {
      const parts = f.path.split("/");
      for (let i = 1; i < parts.length; i++) set.add(parts.slice(0, i).join("/"));
    }
    return [...set].filter((f) => !f.startsWith("Archive") && !f.startsWith("Inbox") && !f.startsWith(".")).sort();
  }, [files]);
  const notes = useMemo(
    () => files.filter((f) => f.kind === "markdown" && f.path !== current?.path && !f.path.startsWith("Inbox/")).map((f) => f.path),
    [files, current],
  );

  async function act(label: string, fn: () => Promise<unknown>) {
    if (!current || busy) return;
    setBusy(true);
    try {
      await fn();
      flash(label);
      await refreshFiles();
      await load();
    } catch (e) {
      flash(`Failed: ${asApiError(e).message}`);
    } finally {
      setBusy(false);
    }
  }

  const actions = {
    open: () => current && openNote(current.path),
    task: () =>
      act("Added as a task to today's note ✓", () => commands.inboxToTask(current!.path, localNow())),
    archive: () => act("Archived ✓", () => commands.inboxArchive(current!.path, localNow())),
    remove: () => act("Moved to trash (copy kept in history) ✓", () => commands.deleteFile(current!.path, null)),
    move: (folder: string) => act(`Filed in ${folder || "vault root"} ✓`, () => commands.inboxMove(current!.path, folder)),
    merge: (target: string) => act(`Merged into ${stem(target)} ✓`, () => commands.inboxMerge(current!.path, target, localNow())),
  };

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (picker || e.ctrlKey || e.metaKey || e.altKey) return;
      if ((e.target as HTMLElement).closest("input, textarea, .cm-editor")) return;
      const k = e.key;
      const map: Record<string, () => void> = {
        ArrowDown: () => setSel((s) => Math.min(s + 1, items.length - 1)),
        j: () => setSel((s) => Math.min(s + 1, items.length - 1)),
        ArrowUp: () => setSel((s) => Math.max(s - 1, 0)),
        k: () => setSel((s) => Math.max(s - 1, 0)),
        Enter: actions.open,
        o: actions.open,
        t: () => void actions.task(),
        a: () => void actions.archive(),
        x: () => void actions.remove(),
        m: () => setPicker("move"),
        g: () => setPicker("merge"),
      };
      if (map[k] && items.length) {
        e.preventDefault();
        map[k]();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  });

  return (
    <div className="inbox">
      <div className="inbox-list">
        <div className="panel-head">
          <span>Inbox</span>
          <span className="count">{items.length}</span>
        </div>
        {error && <p className="error">{error}</p>}
        {items.length === 0 && !error && (
          <p className="empty">
            Inbox zero 🎉 Capture anything with <kbd>{CAPTURE_KEY}</kbd> from any app; it lands here to process later.
          </p>
        )}
        <ul className="results">
          {items.map((it, i) => (
            <li key={it.path}>
              <button className={`result${i === sel ? " sel" : ""}`} aria-current={i === sel ? "true" : undefined} onClick={() => setSel(i)}>
                <span className="result-title">{it.preview.split("\n")[0].replace(/^- \[ \] /, "☐ ").slice(0, 80) || stem(it.path)}</span>
                <span className="result-path">
                  {it.kind ?? "note"} · {it.captured ? new Date(it.captured).toLocaleString() : it.path}
                </span>
              </button>
            </li>
          ))}
        </ul>
      </div>
      <div className="inbox-detail">
        {current ? (
          <>
            <div className="note-header">
              <span className="note-path">{current.path}</span>
            </div>
            <pre className="inbox-preview">{current.preview || "(empty)"}</pre>
            <InboxImages path={current.path} text={current.preview} />
            {current.source && (
              <p className="muted inbox-source">
                Source: <span className="mono">{current.source}</span>
              </p>
            )}
            <div className="inbox-actions" aria-label="Process this item">
              <button disabled={busy} onClick={actions.open}><kbd>o</kbd> Open</button>
              <button disabled={busy} onClick={() => setPicker("move")}><kbd>m</kbd> Move to folder…</button>
              <button disabled={busy} onClick={() => void actions.task()}><kbd>t</kbd> Task in today's note</button>
              <button disabled={busy} onClick={() => setPicker("merge")}><kbd>g</kbd> Merge into note…</button>
              <button disabled={busy} onClick={() => void actions.archive()}><kbd>a</kbd> Archive</button>
              <button disabled={busy} className="danger-outline" onClick={() => void actions.remove()}><kbd>x</kbd> Delete</button>
            </div>
          </>
        ) : (
          <div className="empty-main"><p>Nothing selected.</p></div>
        )}
      </div>
      {picker === "move" && (
        <PickerModal
          title="Move to folder"
          placeholder="Folder (e.g. Projects/Synapse) — new folders are created"
          options={folders}
          allowNew
          onPick={(f) => {
            setPicker(null);
            void actions.move(f);
          }}
          onClose={() => setPicker(null)}
        />
      )}
      {picker === "merge" && (
        <PickerModal
          title="Merge into note"
          placeholder="Note to append this item to"
          options={notes}
          allowNew={false}
          onPick={(n) => {
            setPicker(null);
            void actions.merge(n);
          }}
          onClose={() => setPicker(null)}
        />
      )}
    </div>
  );
}
