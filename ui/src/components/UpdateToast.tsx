// "Synapse 0.1.1 is available": a small card in the corner, on every screen. Updating downloads
// the new version, checks its signature and restarts into it.

import { useEffect } from "react";
import { openUrl } from "@tauri-apps/plugin-opener";
import { startUpdateChecks, useUpdates } from "../updates";

const RELEASES = "https://github.com/rohan1769/synaps/releases/tag/v";

export function UpdateToast() {
  const { update, hidden, installing, progress, error, install, later } = useUpdates();

  useEffect(() => startUpdateChecks(), []);

  if (!update || hidden) return null;

  return (
    <aside className="update-toast card" role="status" aria-live="polite" aria-labelledby="update-title">
      <h2 id="update-title">Synapse {update.version} is available</h2>
      {installing ? (
        <>
          <p className="hint">
            {progress === null ? "Downloading…" : progress < 1 ? `Downloading… ${Math.round(progress * 100)}%` : "Installing… Synapse will restart."}
          </p>
          <progress max={1} value={progress ?? undefined} aria-label="Download progress" />
        </>
      ) : (
        <>
          <p className="hint">You have {update.current_version}. Your notes stay as they are; Synapse restarts into the new version.</p>
          {error && <p className="error" role="alert">{error}</p>}
          <div className="row">
            <button className="primary" onClick={() => void install()}>
              Update and restart
            </button>
            <button onClick={() => void openUrl(RELEASES + update.version)}>What's new</button>
            <button onClick={later}>Later</button>
          </div>
        </>
      )}
    </aside>
  );
}
