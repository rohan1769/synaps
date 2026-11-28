// Rename/move (with link-update preview), delete (to trash) and history (view + restore).

import { useEffect, useState } from "react";
import { asApiError, commands, stem } from "../api";
import type { HistoryItem, RenamePreview } from "../bindings";
import { useApp } from "../store";
import { Modal } from "./Modal";

export function RenameDialog({
  path,
  beforeChange,
  onClose,
}: {
  path: string;
  /** Flush unsaved edits before anything is moved. */
  beforeChange: () => Promise<boolean>;
  onClose: () => void;
}) {
  const { refreshFiles, openNote, flash } = useApp();
  const [target, setTarget] = useState(path.replace(/\.md$/, ""));
  const [preview, setPreview] = useState<RenamePreview | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const to = target.trim().replace(/^\/+/, "") + (path.endsWith(".md") ? ".md" : "");

  async function doPreview() {
    setError(null);
    setPreview(null);
    if (!(await beforeChange())) return setError("Save or resolve the open note's changes first.");
    try {
      setPreview(await commands.planRename(path, to));
    } catch (e) {
      setError(asApiError(e).message);
    }
  }

  async function apply() {
    if (!preview) return;
    setBusy(true);
    try {
      const res = await commands.applyRename(preview.from, preview.to);
      await refreshFiles();
      openNote(preview.to);
      flash(
        res.failed.length
          ? `Renamed. ${res.failed.length} note(s) changed meanwhile and were NOT updated: ${res.failed.map((f) => f.path).join(", ")}`
          : `Renamed to ${preview.to}${preview.total_links ? `, updated ${preview.total_links} link(s)` : ""}`,
      );
      onClose();
    } catch (e) {
      setError(asApiError(e).message);
    } finally {
      setBusy(false);
    }
  }

  return (
    <Modal title="Rename or move note" onClose={onClose}>
      <h2>Rename or move</h2>
      <form
        onSubmit={(e) => {
          e.preventDefault();
          void (preview && preview.to === to ? apply() : doPreview());
        }}
      >
        <label className="field">
          <span>New path (folders with “/”)</span>
          <input
            value={target}
            onChange={(e) => {
              setTarget(e.target.value);
              setPreview(null);
            }}
          />
        </label>
        {error && <p className="error" role="alert">{error}</p>}
        {preview && (
          <div className="preview">
            {preview.total_links === 0 ? (
              <p>No other notes link here. Only the file moves.</p>
            ) : (
              <>
                <p>
                  <strong>{preview.total_links}</strong> link(s) in <strong>{preview.edits.length}</strong> note(s) will be updated:
                </p>
                <ul className="plain">
                  {preview.edits.map((e) => (
                    <li key={e.path}>
                      {e.path} <span className="muted">({e.links})</span>
                    </li>
                  ))}
                </ul>
              </>
            )}
            <p className="muted">Previous versions of changed notes are kept in history.</p>
          </div>
        )}
        <div className="row">
          {preview && preview.to === to ? (
            <button className="primary" type="submit" disabled={busy}>
              {busy ? "Renaming…" : "Rename"}
            </button>
          ) : (
            <button className="primary" type="submit" disabled={!target.trim() || to === path}>
              Preview changes
            </button>
          )}
          <button type="button" onClick={onClose}>
            Cancel
          </button>
        </div>
      </form>
    </Modal>
  );
}

export function DeleteDialog({ path, hash, onClose }: { path: string; hash: string | null; onClose: () => void }) {
  const { refreshFiles, flash } = useApp();
  const [links, setLinks] = useState<number | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    void commands.backlinks(path).then((b) => setLinks(b.length)).catch(() => setLinks(0));
  }, [path]);

  async function del() {
    try {
      await commands.deleteFile(path, hash);
      useApp.setState({ openPath: null });
      await refreshFiles();
      flash(`Moved ${path} to the trash (a copy is also in Synapse's history)`);
      onClose();
    } catch (e) {
      const err = asApiError(e);
      setError(err.kind === "conflict" ? "The note changed since it was opened. Reopen it and try again." : err.message);
    }
  }

  return (
    <Modal title="Delete note" onClose={onClose}>
      <h2>Delete “{stem(path)}”?</h2>
      <p>It will be moved to the system trash, and a copy is kept in Synapse's local history.</p>
      {links !== null && links > 0 && (
        <p className="warn">
          {links} link(s) from other notes point here and will become unresolved.
        </p>
      )}
      {error && <p className="error" role="alert">{error}</p>}
      <div className="row">
        <button className="danger" onClick={() => void del()}>
          Move to trash
        </button>
        <button onClick={onClose}>Cancel</button>
      </div>
    </Modal>
  );
}

const REASON: Record<string, string> = {
  overwrite: "before an edit",
  delete: "before deletion",
  sync: "before sync",
  conflict: "conflict copy",
};

export function HistoryDialog({
  path,
  beforeChange,
  onRestored,
  onClose,
}: {
  path: string;
  beforeChange: () => Promise<boolean>;
  onRestored: () => void;
  onClose: () => void;
}) {
  const [items, setItems] = useState<HistoryItem[] | null>(null);
  const [sel, setSel] = useState<HistoryItem | null>(null);
  const [text, setText] = useState<string>("");
  const [error, setError] = useState<string | null>(null);
  const flash = useApp((s) => s.flash);

  useEffect(() => {
    void commands
      .fileHistory(path)
      .then((h) => {
        setItems(h);
        if (h[0]) setSel(h[0]);
      })
      .catch((e) => setError(asApiError(e).message));
  }, [path]);

  useEffect(() => {
    if (!sel) return;
    void commands.historyVersion(sel.hash).then(setText).catch((e) => setText(`(cannot show: ${asApiError(e).message})`));
  }, [sel]);

  async function restore() {
    if (!sel) return;
    if (!(await beforeChange())) return setError("Save or resolve the open note's changes first.");
    try {
      await commands.restoreVersion(path, sel.hash);
      flash(`Restored the version from ${new Date(sel.at ?? 0).toLocaleString()} (the replaced version is in history too)`);
      onRestored();
      onClose();
    } catch (e) {
      setError(asApiError(e).message);
    }
  }

  return (
    <Modal title="Note history" onClose={onClose} wide>
      <h2>History: {stem(path)}</h2>
      {error && <p className="error" role="alert">{error}</p>}
      {items && items.length === 0 && <p className="muted">No earlier versions yet. Synapse keeps a copy before every overwrite.</p>}
      {items && items.length > 0 && (
        <div className="history">
          <ul className="history-list">
            {items.map((h) => (
              <li key={`${h.hash}${h.at}`}>
                <button className={sel === h ? "sel" : ""} onClick={() => setSel(h)}>
                  <span>{new Date(h.at ?? 0).toLocaleString()}</span>
                  <span className="muted">
                    {REASON[h.reason] ?? h.reason} · {Math.max(1, Math.round((h.size ?? 0) / 1024))} KB
                  </span>
                </button>
              </li>
            ))}
          </ul>
          <pre className="history-preview" aria-label="Version content">{text}</pre>
        </div>
      )}
      <div className="row">
        <button className="primary" disabled={!sel} onClick={() => void restore()}>
          Restore this version
        </button>
        <button onClick={onClose}>Close</button>
      </div>
    </Modal>
  );
}
