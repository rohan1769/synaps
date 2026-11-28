import { useEffect } from "react";
import { commands, events } from "./api";
import { Backlinks } from "./components/Backlinks";
import { NoteEditor } from "./components/NoteEditor";
import { FilesPanel, SearchPanel } from "./components/Sidebar";
import { Welcome } from "./components/Welcome";
import { useApp, type SaveState } from "./store";

const SAVE_LABEL: Record<SaveState, string> = {
  saved: "Saved",
  dirty: "Editing…",
  saving: "Saving…",
  conflict: "Conflict: needs your decision",
  error: "Save failed",
};

function StatusBar() {
  const { vault, saveState, openPath, message, flash, closeVault } = useApp();
  useEffect(() => {
    if (!message) return;
    const t = window.setTimeout(() => flash(null), 6000);
    return () => window.clearTimeout(t);
  }, [message, flash]);
  return (
    <footer className="statusbar">
      <span title={vault?.root}>
        {vault?.name} · {vault?.notes} notes
      </span>
      {openPath && <span className={`save-state ${saveState}`}>{SAVE_LABEL[saveState]}</span>}
      {message && (
        <span className="message" role="status">
          {message}
        </span>
      )}
      <span className="spacer" />
      <button className="link" onClick={closeVault}>
        Switch vault
      </button>
    </footer>
  );
}

function Workspace() {
  const { sidebar, setSidebar, openPath, refreshFiles } = useApp();

  // keep the file list fresh when files change on disk
  useEffect(() => {
    const un = events.vaultChanged.listen(() => void refreshFiles());
    return () => void un.then((f) => f());
  }, [refreshFiles]);

  // global shortcuts: Ctrl+Shift+F search, Ctrl+Shift+E files
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (!(e.ctrlKey || e.metaKey) || !e.shiftKey) return;
      if (e.key.toLowerCase() === "f") {
        e.preventDefault();
        setSidebar("search");
      } else if (e.key.toLowerCase() === "e") {
        e.preventDefault();
        setSidebar("files");
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [setSidebar]);

  return (
    <div className="workspace">
      <nav className="rail" aria-label="Views">
        <button className={sidebar === "files" ? "active" : ""} onClick={() => setSidebar("files")} title="Files (Ctrl+Shift+E)">
          Files
        </button>
        <button className={sidebar === "search" ? "active" : ""} onClick={() => setSidebar("search")} title="Search (Ctrl+Shift+F)">
          Search
        </button>
      </nav>
      <div className="sidebar">{sidebar === "files" ? <FilesPanel /> : <SearchPanel />}</div>
      <main className="main">
        {openPath ? (
          <NoteEditor key={openPath} path={openPath} />
        ) : (
          <div className="empty-main">
            <p>Open a note from the file tree, or press Ctrl+Shift+F to search.</p>
          </div>
        )}
      </main>
      {openPath && <Backlinks path={openPath} />}
      <StatusBar />
    </div>
  );
}

let launched = false; // StrictMode runs effects twice in dev; open the last vault only once

export function App() {
  const { vault, openVault, loadRecent } = useApp();

  // reopen the most recent vault on launch (like Obsidian); fall back to the welcome screen
  useEffect(() => {
    if (launched) return;
    launched = true;
    void (async () => {
      const current = await commands.currentVault().catch(() => null);
      if (current) {
        useApp.setState({ vault: current });
        await useApp.getState().refreshFiles();
        return;
      }
      await loadRecent();
      const last = useApp.getState().recent[0];
      if (last) await openVault(last.root, false).catch(() => undefined);
    })();
  }, [openVault, loadRecent]);

  return vault ? <Workspace /> : <Welcome />;
}
