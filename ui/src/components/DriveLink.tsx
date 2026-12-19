// Welcome screen: link a vault that another device already syncs to Google Drive.
// Shown only when Google Drive is configured on this device (no placeholder UI).

import { useEffect, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { asApiError, commands } from "../api";
import type { DriveAccount, DriveVaultItem_Serialize as DriveVault } from "../bindings";
import { useApp } from "../store";

function modifiedLabel(iso: string | null): string | null {
  if (!iso) return null;
  const d = new Date(iso);
  return Number.isNaN(d.getTime()) ? null : `changed ${d.toLocaleDateString(undefined, { day: "numeric", month: "short", year: "numeric" })}`;
}

export function DriveLink({ disabled, onOpenLocal }: { disabled: boolean; onOpenLocal: (root: string) => void }) {
  const linkDriveVault = useApp((s) => s.linkDriveVault);
  const [account, setAccount] = useState<DriveAccount | null>(null);
  const [vaults, setVaults] = useState<DriveVault[] | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => void commands.driveAccount().then(setAccount).catch(() => setAccount(null)), []);

  if (!account?.configured) return null;

  async function load() {
    setError(null);
    setBusy("Looking for your vaults on Google Drive…");
    try {
      if (!account?.email) setAccount(await commands.driveSignIn());
      setVaults(await commands.driveVaults());
    } catch (e) {
      setError(asApiError(e).message);
    } finally {
      setBusy(null);
    }
  }

  async function link(v: DriveVault) {
    const dir = await open({ directory: true, multiple: false, title: `Choose an empty folder for “${v.name}”` });
    if (typeof dir !== "string") return;
    setError(null);
    setBusy(`Linking “${v.name}”…`);
    try {
      await linkDriveVault(v.folder_id, dir);
    } catch (e) {
      setError(asApiError(e).message);
      setBusy(null);
    }
  }

  const locked = disabled || busy !== null;
  return (
    <section className="card">
      <h2>Already use Synapse on another device?</h2>
      {vaults === null ? (
        <>
          <p className="hint">
            Bring a vault you sync to Google Drive onto this device. Synapse downloads its notes into an empty folder you choose and keeps the two in sync.
          </p>
          <div className="row">
            <button disabled={locked} onClick={() => void load()}>
              {busy ?? (account.email ? "Link a vault from Google Drive…" : "Sign in to Google Drive…")}
            </button>
          </div>
        </>
      ) : vaults.length === 0 ? (
        <p className="hint">
          No Synapse vaults on {account.email ?? "this Google account"} yet. Switch sync on for a vault on your other device (Sync page), then{" "}
          <button className="link" disabled={locked} onClick={() => void load()}>
            look again
          </button>
          .
        </p>
      ) : (
        <>
          <p className="hint">Vaults on {account.email}:</p>
          <ul className="recent drive-vaults">
            {vaults.map((v) => (
              <li key={v.folder_id}>
                <div className="drive-vault">
                  <div className="drive-vault-who">
                    <strong>{v.name}</strong>
                    <span className="mono">{v.local_root ? `on this device: ${v.local_root}` : (modifiedLabel(v.modified) ?? "on Google Drive")}</span>
                  </div>
                  {v.local_root ? (
                    <button disabled={locked} onClick={() => onOpenLocal(v.local_root!)}>
                      Open
                    </button>
                  ) : (
                    <button className="primary" disabled={locked} onClick={() => void link(v)}>
                      Link…
                    </button>
                  )}
                </div>
              </li>
            ))}
          </ul>
          {busy && <p className="hint">{busy}</p>}
        </>
      )}
      {error && (
        <p className="error" role="alert">
          {error}
        </p>
      )}
    </section>
  );
}
