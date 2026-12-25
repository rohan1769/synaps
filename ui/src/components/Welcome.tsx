import { useEffect, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { asApiError } from "../api";
import { useApp } from "../store";
import { AppMenuOffer } from "./AppMenuOffer";
import { DriveLink } from "./DriveLink";

export function Welcome() {
  const { recent, loadRecent, openVault } = useApp();
  const [pendingInit, setPendingInit] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    void loadRecent();
  }, [loadRecent]);

  async function tryOpen(root: string, init = false) {
    setBusy(true);
    setError(null);
    try {
      const r = await openVault(root, init);
      if (r.notAVault) setPendingInit(root);
      else setPendingInit(null);
    } catch (e) {
      setError(asApiError(e).message);
    } finally {
      setBusy(false);
    }
  }

  async function pick() {
    const dir = await open({ directory: true, multiple: false, title: "Choose a folder for your vault" });
    if (typeof dir === "string") await tryOpen(dir);
  }

  return (
    <main className="welcome">
      <h1>Synapse</h1>
      <p className="tagline">Your notes stay plain Markdown files in a folder you choose.</p>

      <AppMenuOffer />

      {pendingInit ? (
        <section className="card" role="dialog" aria-labelledby="init-title">
          <h2 id="init-title">Use this folder as a vault?</h2>
          <p className="mono">{pendingInit}</p>
          <p>
            Synapse will add <strong>one small file</strong>, <code>.synapse/vault.json</code>, holding the vault's ID.
            Your existing notes are not changed. The search index is kept outside the folder.
          </p>
          <div className="row">
            <button className="primary" disabled={busy} onClick={() => void tryOpen(pendingInit, true)}>
              Use as vault
            </button>
            <button disabled={busy} onClick={() => setPendingInit(null)}>
              Cancel
            </button>
          </div>
        </section>
      ) : (
        <section className="card">
          <button className="primary" disabled={busy} onClick={() => void pick()}>
            {busy ? "Opening…" : "Open a folder…"}
          </button>
          <p className="hint">Pick an existing Obsidian vault, a folder of notes, or an empty folder.</p>
        </section>
      )}

      {error && <p className="error" role="alert">{error}</p>}

      {!pendingInit && <DriveLink disabled={busy} onOpenLocal={(root) => void tryOpen(root)} />}

      {recent.length > 0 && !pendingInit && (
        <section className="card">
          <h2>Recent vaults</h2>
          <ul className="recent">
            {recent.map((v) => (
              <li key={v.root}>
                <button disabled={busy} onClick={() => void tryOpen(v.root)}>
                  <strong>{v.name}</strong>
                  <span className="mono">{v.root}</span>
                </button>
              </li>
            ))}
          </ul>
        </section>
      )}
    </main>
  );
}
