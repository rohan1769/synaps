import { useEffect, useState } from "react";
import { commands, events } from "./api";
import { Backlinks } from "./components/Backlinks";
import { ImageViewer, isImagePath } from "./components/ImageViewer";
import { InboxView } from "./components/Inbox";
import { AreasView, ProjectsView } from "./components/Projects";
import { TasksView } from "./components/Tasks";
import { DecisionsView } from "./components/Decisions";
import { Modal } from "./components/Modal";
import { ensureTodayExists, openToday, resetEnsuredDay } from "./actions";
import { NoteEditor } from "./components/NoteEditor";
import { CommandPalette, PaletteDialogs, QuickSwitcher } from "./components/Palettes";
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
  const { sidebar, setSidebar, openPath, refreshFiles, requestNoteAction, mainView, setMainView, inboxCount, refreshInboxCount, diagnostic, showDiagnostic } =
    useApp();
  const [palette, setPalette] = useState<"switcher" | "commands" | null>(null);
  const [paletteDialog, setPaletteDialog] = useState<"project" | "area" | "decision" | null>(null);

  // FR-16: today's daily note exists from the first open of the day (and after midnight)
  useEffect(() => {
    resetEnsuredDay();
    void ensureTodayExists();
    const onFocus = () => void ensureTodayExists();
    window.addEventListener("focus", onFocus);
    const timer = window.setInterval(onFocus, 5 * 60 * 1000);
    return () => {
      window.removeEventListener("focus", onFocus);
      window.clearInterval(timer);
    };
  }, []);

  // keep the file list fresh when files change on disk
  useEffect(() => {
    const un = events.vaultChanged.listen(() => {
      void refreshFiles();
      void refreshInboxCount();
    });
    return () => void un.then((f) => f());
  }, [refreshFiles, refreshInboxCount]);

  // global shortcuts: Ctrl+O switcher, Ctrl+P commands, F2 rename, Ctrl+Shift+F search, Ctrl+Shift+E files
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const mod = e.ctrlKey || e.metaKey;
      if (mod && !e.shiftKey && e.key.toLowerCase() === "o") {
        e.preventDefault();
        setPalette("switcher");
        return;
      }
      if (mod && !e.shiftKey && e.key.toLowerCase() === "p") {
        e.preventDefault();
        setPalette("commands");
        return;
      }
      if (mod && !e.shiftKey && e.key.toLowerCase() === "t") {
        e.preventDefault();
        void openToday();
        return;
      }
      if (mod && !e.shiftKey && e.key.toLowerCase() === "i") {
        e.preventDefault();
        setMainView("inbox");
        return;
      }
      if (e.key === "F2" && useApp.getState().openPath) {
        e.preventDefault();
        requestNoteAction("rename");
        return;
      }
      if (mod && e.shiftKey && e.key.toLowerCase() === "v" && useApp.getState().openPath) {
        e.preventDefault();
        requestNoteAction("paste-image");
        return;
      }
      if (!mod || !e.shiftKey) return;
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
  }, [setSidebar, requestNoteAction, setMainView]);

  return (
    <div className="workspace">
      <nav className="rail" aria-label="Views">
        <button onClick={() => void openToday()} title="Today's daily note (Ctrl+T)">
          Today
        </button>
        <button
          className={mainView === "inbox" ? "active" : ""}
          aria-pressed={mainView === "inbox"}
          onClick={() => setMainView("inbox")}
          title="Process captured items (Ctrl+I)"
        >
          Inbox{inboxCount > 0 && <span className="rail-count">{inboxCount}</span>}
        </button>
        <button className={mainView === "tasks" ? "active" : ""} aria-pressed={mainView === "tasks"} onClick={() => setMainView("tasks")} title="Tasks across the vault">
          Tasks
        </button>
        <button className={mainView === "decisions" ? "active" : ""} aria-pressed={mainView === "decisions"} onClick={() => setMainView("decisions")} title="Decision journal">
          Decisions
        </button>
        <button className={mainView === "projects" ? "active" : ""} aria-pressed={mainView === "projects"} onClick={() => setMainView("projects")} title="Projects">
          Projects
        </button>
        <button className={mainView === "areas" ? "active" : ""} aria-pressed={mainView === "areas"} onClick={() => setMainView("areas")} title="Areas">
          Areas
        </button>
        <span className="rail-sep" />
        <button className={sidebar === "files" ? "active" : ""} aria-pressed={sidebar === "files"} onClick={() => setSidebar("files")} title="Files (Ctrl+Shift+E)">
          Files
        </button>
        <button className={sidebar === "search" ? "active" : ""} aria-pressed={sidebar === "search"} onClick={() => setSidebar("search")} title="Search (Ctrl+Shift+F)">
          Search
        </button>
        <span className="rail-spacer" />
        <button onClick={() => setPalette("commands")} title="Command palette (Ctrl+P)">
          ⌘ Cmds
        </button>
      </nav>
      {palette === "switcher" && <QuickSwitcher onClose={() => setPalette(null)} />}
      {palette === "commands" && (
        <CommandPalette onClose={() => setPalette(null)} onQuickSwitcher={() => setPalette("switcher")} onOpenDialog={setPaletteDialog} />
      )}
      <PaletteDialogs dialog={paletteDialog} onClose={() => setPaletteDialog(null)} />
      <div className="sidebar">{sidebar === "files" ? <FilesPanel /> : <SearchPanel />}</div>
      <main className="main">
        {mainView === "inbox" ? (
          <InboxView />
        ) : mainView === "decisions" ? (
          <DecisionsView />
        ) : mainView === "tasks" ? (
          <TasksView />
        ) : mainView === "projects" ? (
          <ProjectsView />
        ) : mainView === "areas" ? (
          <AreasView />
        ) : openPath && isImagePath(openPath) ? (
          <ImageViewer path={openPath} />
        ) : openPath ? (
          <NoteEditor key={openPath} path={openPath} />
        ) : (
          <div className="empty-main">
            <p>Ctrl+T today's note · Ctrl+I inbox · Ctrl+O go to note · Ctrl+P all commands · Ctrl+Alt+Space capture from anywhere</p>
          </div>
        )}
      </main>
      {openPath && mainView === "note" && <Backlinks path={openPath} />}
      {diagnostic && (
        <Modal title="Diagnostics" onClose={() => showDiagnostic(null)}>
          <h2>Diagnostics</h2>
          <p className="mono">{diagnostic}</p>
          <div className="row">
            <button onClick={() => showDiagnostic(null)}>Close</button>
          </div>
        </Modal>
      )}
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
