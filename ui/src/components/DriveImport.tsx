// "Import from Google Drive…": the user picks files in Google's own picker (in the browser), and
// Synapse copies them into this vault. Needed because Synapse can't see Drive files it didn't create.

import { useEffect, useMemo, useRef, useState } from "react";
import { FileDown } from "lucide-react";
import { asApiError, commands, events } from "../api";
import type { DriveAccount, DriveImportItem } from "../bindings";
import { attachmentFolder } from "../editor/attachments";
import { useApp } from "../store";
import { Modal } from "./Modal";

const ROOT = "";
const DEFAULT_FOLDER = "Inbox";

/** Folders notes can go into: every visible folder of the vault, plus the Inbox and the top level. */
export function importFolders(paths: string[]): string[] {
  const set = new Set<string>([DEFAULT_FOLDER]);
  for (const p of paths) {
    const parts = p.split("/");
    for (let i = 1; i < parts.length; i++) set.add(parts.slice(0, i).join("/"));
  }
  const visible = [...set].filter((f) => !f.split("/").some((s) => s.startsWith(".")) && f !== "Attachments" && !f.startsWith("Attachments/"));
  return [ROOT, ...visible.sort((a, b) => a.localeCompare(b))];
}

const files = (n: number) => `${n} file${n === 1 ? "" : "s"}`;

export function DriveImportDialog({ onClose }: { onClose: () => void }) {
  const { files: vaultFiles, sync, openNote, refreshFiles, refreshInboxCount } = useApp();
  const [account, setAccount] = useState<DriveAccount | null>(null);
  const [folder, setFolder] = useState(DEFAULT_FOLDER);
  const [running, setRunning] = useState(false);
  const [progress, setProgress] = useState<{ done: number; total: number } | null>(null);
  const [items, setItems] = useState<DriveImportItem[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const folders = useMemo(() => importFolders(vaultFiles.map((f) => f.path)), [vaultFiles]);
  const active = useRef(false);

  useEffect(() => {
    void commands.driveAccount().then(setAccount).catch((e) => setError(asApiError(e).message));
    // closing the dialog (or the vault) stops an import that is still running
    return () => {
      if (active.current) void commands.driveImportCancel().catch(() => undefined);
    };
  }, []);

  async function start() {
    setError(null);
    setItems(null);
    setProgress(null);
    setRunning(true);
    active.current = true;
    const un = events.driveImportProgress.listen((e) => setProgress(e.payload));
    try {
      const result = await commands.driveImport(folder, attachmentFolder());
      setItems(result);
      if (result.some((i) => i.status === "imported")) {
        await refreshFiles();
        await refreshInboxCount();
      }
    } catch (e) {
      setError(asApiError(e).message);
    } finally {
      active.current = false;
      setRunning(false);
      void un.then((f) => f());
    }
  }

  const by = (status: string) => (items ?? []).filter((i) => i.status === status);
  const saved = (items ?? []).filter((i) => i.path);
  const inVault = by("in_vault");
  const failed = by("failed");

  return (
    <Modal title="Import from Google Drive" onClose={onClose}>
      <h2>Import from Google Drive</h2>
      {account && !account.configured ? (
        <p>Google Drive isn't set up on this device. The Sync page explains how.</p>
      ) : running ? (
        <p role="status">
          {progress ? `Importing file ${progress.done + 1} of ${progress.total}…` : "Choose files in your browser. Synapse copies them here when you're done."}
        </p>
      ) : items ? (
        <div className="import-result" role="status">
          {items.length === 0 && <p>No files were imported.</p>}
          {saved.length > 0 && (
            <ul className="plain">
              {saved.map((i) => (
                <li key={i.path}>
                  {/\.(md|markdown)$/i.test(i.path!) ? (
                    <button
                      className="link"
                      onClick={() => {
                        openNote(i.path!);
                        onClose();
                      }}
                    >
                      {i.path}
                    </button>
                  ) : (
                    <span>{i.path}</span>
                  )}
                  {i.status === "already_here" && <span className="muted"> (already here, not copied again)</span>}
                </li>
              ))}
            </ul>
          )}
          {inVault.length > 0 && (
            <p>
              {files(inVault.length)} {inVault.length === 1 ? "is" : "are"} already in this vault's Drive folder.{" "}
              {sync?.enabled ? "The next sync brings" : "Turn on sync for this vault to bring"} {inVault.length === 1 ? "it" : "them"} in.
            </p>
          )}
          {failed.length > 0 && (
            <>
              <p className="warn">{files(failed.length)} couldn't be imported:</p>
              <ul className="plain">
                {failed.map((i, n) => (
                  <li key={n}>
                    {i.name}: <span className="muted">{i.message}</span>
                  </li>
                ))}
              </ul>
            </>
          )}
        </div>
      ) : (
        <>
          <p>
            Your browser opens Google's file picker. Synapse can read only the files you choose, and copies them into this vault. The originals in Drive don't change.
          </p>
          <label className="field">
            <span>Put notes in</span>
            <select value={folder} onChange={(e) => setFolder(e.target.value)}>
              {folders.map((f) => (
                <option key={f} value={f}>
                  {f || "Top level of the vault"}
                </option>
              ))}
            </select>
          </label>
          <p className="hint">
            Google Docs become Markdown notes, Sheets become Excel files and Slides become PDFs. Images and other files go to Attachments. Folders can't be imported.
          </p>
        </>
      )}
      {error && (
        <p className="error" role="alert">
          {error}
        </p>
      )}
      <div className="row">
        {!running && account?.configured && (
          <button className={items ? "" : "primary"} onClick={() => void start()}>
            {items ? "Import more…" : "Choose files…"}
          </button>
        )}
        <button className={items ? "primary" : ""} onClick={onClose}>
          {items ? "Done" : "Cancel"}
        </button>
      </div>
    </Modal>
  );
}

/** Sync page card. Works without sync: importing only copies files into the vault. */
export function DriveImportCard() {
  const [open, setOpen] = useState(false);
  return (
    <section className="card sync-card">
      <h2 className="sync-card-title">
        <FileDown size={15} aria-hidden /> Import from Google Drive
      </h2>
      <p className="hint">Synapse can't see files you put in Drive yourself. Choose the ones you want and it copies them into this vault.</p>
      <div className="row">
        <button onClick={() => setOpen(true)}>Import from Google Drive…</button>
      </div>
      {open && <DriveImportDialog onClose={() => setOpen(false)} />}
    </section>
  );
}
