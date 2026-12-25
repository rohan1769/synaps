// Linux AppImage only: offer, once, to add Synapse to the desktop's app menu. The .deb/.rpm and the
// Windows and macOS installers do that themselves; an AppImage is a single file that doesn't.
// Rendered only when the backend says it can do it (`desktopEntryStatus().available`).

import { useEffect, useState } from "react";
import { asApiError, commands } from "../api";

const DISMISSED = "synapse.appMenuOffer.dismissed";

export function AppMenuOffer() {
  const [show, setShow] = useState(false);
  const [busy, setBusy] = useState(false);
  const [done, setDone] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (localStorage.getItem(DISMISSED) === "1") return;
    commands
      .desktopEntryStatus()
      .then((s) => setShow(s.available && !s.installed))
      .catch(() => setShow(false));
  }, []);

  if (!show) return null;

  function dismiss() {
    localStorage.setItem(DISMISSED, "1");
    setShow(false);
  }

  async function add() {
    setBusy(true);
    setError(null);
    try {
      await commands.installDesktopEntry();
      localStorage.setItem(DISMISSED, "1");
      setDone(true);
    } catch (e) {
      setError(asApiError(e).message);
    } finally {
      setBusy(false);
    }
  }

  return (
    <section className="card app-menu-offer" aria-labelledby="app-menu-title">
      {done ? (
        <>
          <h2 id="app-menu-title">Synapse is in your app menu</h2>
          <p className="hint">Open it from the launcher like any other app. If you move this AppImage, Synapse updates the entry the next time it starts.</p>
          <div className="row">
            <button onClick={() => setShow(false)}>OK</button>
          </div>
        </>
      ) : (
        <>
          <h2 id="app-menu-title">Add Synapse to your app menu?</h2>
          <p className="hint">
            You're running the AppImage. Synapse can add itself to the launcher, with its icon, so you can open it like any
            other app.
          </p>
          {error && <p className="error" role="alert">{error}</p>}
          <div className="row">
            <button className="primary" disabled={busy} onClick={() => void add()}>
              {busy ? "Adding…" : "Add to app menu"}
            </button>
            <button disabled={busy} onClick={dismiss}>
              Not now
            </button>
          </div>
        </>
      )}
    </section>
  );
}
