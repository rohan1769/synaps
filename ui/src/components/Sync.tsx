// Google Drive sync: status-bar indicator, and the Sync page (account, this vault's sync switch,
// pauses that need a decision, and the conflict center).

import { useCallback, useEffect, useState } from "react";
import { Check, Cloud, CloudOff, FolderSync, GitMerge, LogIn, RefreshCw, TriangleAlert } from "lucide-react";
import { asApiError, commands, events } from "../api";
import type { DriveAccount, SyncConflict, SyncStatus } from "../bindings";
import { relativeTime } from "../format";
import { useApp } from "../store";
import { DriveImportCard } from "./DriveImport";
import { Modal } from "./Modal";
import { Switch } from "./Switch";

type Tone = "ok" | "busy" | "warn" | "bad" | "off";

const toneIcon = (tone: Tone) => (tone === "off" ? CloudOff : tone === "busy" ? RefreshCw : tone === "ok" ? Cloud : TriangleAlert);

/** Minutes east of UTC: the backend has no timezone; this names conflict copies in local time. */
export const utcOffset = () => -new Date().getTimezoneOffset();

const KIND_LABEL: Record<string, string> = {
  edit_edit: "Edited on two devices: the other version is in the copy",
  create_create: "Created on two devices with the same name: the other one is in the copy",
  rename_rename: "Renamed differently on two devices: kept both names",
  raced_overwrite: "Another device saved at the same moment: its version is in the copy",
  merged: "Edited on two devices: merged automatically",
  merged_append: "Added to on two devices: merged automatically",
};

export function syncLabel(s: SyncStatus | null): { text: string; tone: Tone } {
  if (!s || !s.enabled) return { text: "Sync off", tone: "off" };
  switch (s.state) {
    case "syncing":
    case "starting":
      return { text: "Syncing…", tone: "busy" };
    case "idle":
      return { text: s.last_synced_ms ? `Synced ${relativeTime(s.last_synced_ms)}` : "Synced", tone: "ok" };
    case "paused":
      return { text: "Sync paused", tone: "warn" };
    case "offline":
      return { text: "Offline", tone: "warn" };
    case "needs_sign_in":
      return { text: "Sync: sign in", tone: "bad" };
    case "error":
      return { text: "Sync error", tone: "bad" };
    default:
      return { text: "Sync off", tone: "off" };
  }
}

/** Status-bar button: shows the sync state; opens the Sync page. */
export function SyncIndicator() {
  const { sync, setMainView, mainView } = useApp();
  const [, tick] = useState(0);
  useEffect(() => {
    const t = window.setInterval(() => tick((n) => n + 1), 30_000); // keep "Synced 2 min ago" fresh
    return () => window.clearInterval(t);
  }, []);
  const { text, tone } = syncLabel(sync);
  const Icon = toneIcon(tone);
  const conflicts = sync?.open_conflicts ?? 0;
  return (
    <button
      className={`link sync-indicator ${tone}`}
      title={sync?.message ?? "Google Drive sync"}
      aria-current={mainView === "sync" ? "page" : undefined}
      onClick={() => setMainView("sync")}
    >
      <Icon size={13} aria-hidden className={tone === "busy" ? "spin" : undefined} />
      {text}
      {conflicts > 0 && <span className="sync-conflicts">{conflicts} conflict{conflicts === 1 ? "" : "s"}</span>}
    </button>
  );
}

function AccountCard({ account, onChange }: { account: DriveAccount | null; onChange: (a: DriveAccount) => void }) {
  const { flash } = useApp();
  const [busy, setBusy] = useState(false);
  const [confirmOut, setConfirmOut] = useState(false);
  if (!account) return null;

  if (!account.configured) {
    return (
      <section className="card">
        <h2>Google Drive</h2>
        <p className="hint">
          Google Drive isn't set up on this device. Put the app's Google OAuth client file at <span className="mono">~/.config/synapse/google-oauth-client.json</span> (or set{" "}
          <span className="mono">SYNAPSE_GOOGLE_CLIENT_FILE</span>), then restart Synapse.
        </p>
      </section>
    );
  }

  async function signIn() {
    setBusy(true);
    try {
      onChange(await commands.driveSignIn());
      flash("Connected to Google Drive");
    } catch (e) {
      flash(asApiError(e).message);
    } finally {
      setBusy(false);
    }
  }

  async function signOut() {
    setConfirmOut(false);
    try {
      onChange(await commands.driveSignOut());
      flash("Signed out of Google Drive");
    } catch (e) {
      flash(asApiError(e).message);
    }
  }

  return (
    <section className="card sync-card">
      <h2 className="sync-card-title">Google Drive account</h2>
      {account.email ? (
        <>
          <div className="sync-account">
            <span className="sync-avatar" aria-hidden>
              {(account.name || account.email).trim().charAt(0).toUpperCase()}
            </span>
            <div className="sync-account-who">
              <div className="sync-account-name">
                {account.name || account.email}
                <span className="sync-pill ok">
                  <Check size={11} aria-hidden /> Connected
                </span>
              </div>
              <div className="muted">{account.email}</div>
            </div>
            <button onClick={() => setConfirmOut(true)}>Sign out…</button>
          </div>
          <p className="hint">Synapse can only see the files it creates in your Drive, and files you choose to import.</p>
        </>
      ) : (
        <>
          <p className="hint first">Sign in to keep this vault in your Google Drive and on your other devices. Synapse only gets access to the files it creates and files you choose to import.</p>
          <div className="row">
            <button className="primary with-icon" disabled={busy} onClick={() => void signIn()}>
              <LogIn size={14} aria-hidden />
              {busy ? "Waiting for the browser…" : "Sign in with Google"}
            </button>
          </div>
          {busy && <p className="hint">Finish signing in in your browser, then come back here.</p>}
        </>
      )}
      {confirmOut && (
        <Modal title="Sign out of Google Drive" onClose={() => setConfirmOut(false)}>
          <h2>Sign out of Google Drive?</h2>
          <p>Sync stops on this device and Synapse's access to your Drive is revoked. Your notes stay on this device and in Drive.</p>
          <div className="row">
            <button className="primary" onClick={() => void signOut()}>
              Sign out
            </button>
            <button onClick={() => setConfirmOut(false)}>Cancel</button>
          </div>
        </Modal>
      )}
    </section>
  );
}

function PauseBanner({ status }: { status: SyncStatus }) {
  const { flash } = useApp();
  const [confirm, setConfirm] = useState(false);
  const pause = status.pause;
  if (!pause) return null;
  const run = (p: Promise<unknown>) => void p.catch((e) => flash(asApiError(e).message));
  return (
    <div className="banner conflict" role="alert">
      <strong>Sync is paused.</strong> {pause.message}
      <div className="banner-actions">
        {pause.kind === "mass_delete" ? (
          <>
            <button onClick={() => setConfirm(true)}>Delete them everywhere…</button>
            <span className="muted">If you didn't mean to delete them, restore the files (they're in the system trash), then press “Sync now”.</span>
          </>
        ) : (
          <button onClick={() => run(commands.syncNow(utcOffset()))}>Try again</button>
        )}
      </div>
      {confirm && (
        <Modal title="Confirm deletes" onClose={() => setConfirm(false)}>
          <h2>Delete {pause.deletes} files on all devices?</h2>
          <p>They go to the Google Drive trash and to each device's trash, so they can still be restored.</p>
          <div className="row">
            <button
              className="primary"
              onClick={() => {
                setConfirm(false);
                run(commands.syncConfirmDeletes());
              }}
            >
              Delete {pause.deletes} files
            </button>
            <button onClick={() => setConfirm(false)}>Cancel</button>
          </div>
        </Modal>
      )}
    </div>
  );
}

function Conflicts({ refreshKey }: { refreshKey: number }) {
  const { openNote, flash } = useApp();
  const [rows, setRows] = useState<SyncConflict[] | null>(null);
  const [showAll, setShowAll] = useState(false);
  const load = useCallback(() => void commands.syncConflicts().then(setRows).catch(() => setRows([])), []);
  useEffect(load, [load, refreshKey]);
  if (rows === null) return null;
  const open = rows.filter((r) => r.status === "open" && r.copy_path);
  const shown = showAll ? rows : open;

  async function setResolved(id: number, resolved: boolean) {
    try {
      await commands.syncSetConflictResolved(id, resolved);
      load();
    } catch (e) {
      flash(asApiError(e).message);
    }
  }

  return (
    <section className="card sync-card">
      <div className="page-head">
        <h2 className="sync-card-title">
          <GitMerge size={15} aria-hidden /> Conflicts
          {open.length > 0 && <span className="sync-pill bad">{open.length} open</span>}
        </h2>
        {rows.length > open.length && (
          <button className="small" aria-pressed={showAll} onClick={() => setShowAll(!showAll)}>
            {showAll ? "Show open conflicts only" : `Show history (${rows.length})`}
          </button>
        )}
      </div>
      {shown.length === 0 ? (
        <p className="hint">No conflicts. When the same note changes on two devices and can't be merged, both versions are kept and listed here.</p>
      ) : (
        <ul className="conflict-list">
          {shown.map((c) => (
            <li key={c.id} className={c.status === "resolved" || !c.copy_path ? "resolved" : undefined}>
              <div className="conflict-text">
                <span>{KIND_LABEL[c.kind] ?? c.kind}</span>
                <span className="muted"> · {relativeTime(c.at)}</span>
              </div>
              <div className="conflict-actions">
                <button className="link" onClick={() => openNote(c.path)}>
                  {c.path}
                </button>
                {c.copy_path && (
                  <button className="link" onClick={() => openNote(c.copy_path!)}>
                    {c.copy_path}
                  </button>
                )}
                {c.copy_path &&
                  (c.status === "open" ? (
                    <button className="small" onClick={() => void setResolved(c.id, true)}>
                      Mark resolved
                    </button>
                  ) : (
                    <button className="small" onClick={() => void setResolved(c.id, false)}>
                      Reopen
                    </button>
                  ))}
              </div>
            </li>
          ))}
        </ul>
      )}
      {open.length > 0 && <p className="hint">Compare the two notes, keep what you need in the original, delete the copy, then mark it resolved.</p>}
    </section>
  );
}

export function SyncView() {
  const { sync, vault, flash } = useApp();
  const [account, setAccount] = useState<DriveAccount | null>(null);
  useEffect(() => void commands.driveAccount().then(setAccount).catch(() => setAccount(null)), []);
  const status = sync;
  const signedIn = !!account?.configured && !!account.email;

  async function setEnabled(enabled: boolean) {
    try {
      useApp.getState().setSync(await commands.syncSetEnabled(enabled, utcOffset()));
    } catch (e) {
      flash(asApiError(e).message);
    }
  }

  async function syncNow() {
    try {
      useApp.getState().setSync(await commands.syncNow(utcOffset()));
    } catch (e) {
      flash(asApiError(e).message);
    }
  }

  const { text, tone } = syncLabel(status);
  const StatusIcon = toneIcon(tone);
  const busy = status?.state === "syncing" || status?.state === "starting";
  return (
    <div className="page sync-page">
      <div className="page-head">
        <h1>Sync</h1>
      </div>
      <p className="sync-intro muted">Keep your notes in your own Google Drive and on your other devices. Your Markdown files stay the source of truth.</p>
      <AccountCard account={account} onChange={setAccount} />
      {signedIn && (
        <section className="card sync-card">
          <div className="sync-vault">
            <span className={`sync-vault-icon${status?.enabled ? " on" : ""}`} aria-hidden>
              <FolderSync size={18} />
            </span>
            <div className="sync-vault-text">
              <div className="sync-vault-name">
                Sync “{vault?.name}”
              </div>
              <div className="muted">
                to <span className="mono sync-path">My Drive/Synapse/{vault?.name}</span>
              </div>
            </div>
            <Switch checked={!!status?.enabled} onChange={(on) => void setEnabled(on)} label={`Sync “${vault?.name}” with Google Drive`} />
          </div>
          {status?.enabled && (
            <div className={`sync-status ${tone}`}>
              <StatusIcon size={15} aria-hidden className={busy ? "spin" : undefined} />
              <div className="sync-status-text" role="status">
                <span>{text}</span>
                {status.message && status.state !== "paused" && <span className="muted">{status.message}</span>}
              </div>
              <button className="with-icon" disabled={busy} onClick={() => void syncNow()}>
                <RefreshCw size={13} aria-hidden /> Sync now
              </button>
            </div>
          )}
          {!status?.enabled && <p className="hint">Sync is off for this vault on this device. Turn it on to upload it and keep it up to date.</p>}
        </section>
      )}
      {status?.enabled && <PauseBanner status={status} />}
      {status?.enabled && <Conflicts refreshKey={status.open_conflicts + (status.last_synced_ms ?? 0)} />}
      {account?.configured && <DriveImportCard />}
    </div>
  );
}

/** Keep the store's sync status current (initial fetch + backend events). */
export function useSyncStatus() {
  const setSync = useApp((s) => s.setSync);
  useEffect(() => {
    void commands.syncStatus().then(setSync).catch(() => undefined);
    const un = events.syncStatusChanged.listen((e) => setSync(e.payload));
    return () => void un.then((f) => f());
  }, [setSync]);
}
