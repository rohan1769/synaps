import { useEffect, useState, type ComponentType } from "react";
import {
  CalendarDays,
  Command,
  Files,
  FolderKanban,
  Home as HomeIcon,
  BookOpen,
  Library,
  Archive as ArchiveIcon,
  Inbox as InboxIcon,
  ListChecks,
  Network,
  Scale,
  Search as SearchIcon,
  Target,
} from "lucide-react";
import { commands, events } from "./api";
import { RightPanel } from "./components/Backlinks";
import { ImageViewer, isImagePath } from "./components/ImageViewer";
import { InboxView } from "./components/Inbox";
import { HomeView } from "./components/Home";
import { JournalView } from "./components/Journal";
import { ArchiveView, ResourcesView } from "./components/Resources";
import { AreasView, ProjectsView } from "./components/Projects";
import { TasksView } from "./components/Tasks";
import { DecisionsView } from "./components/Decisions";
import { GraphView } from "./components/GraphView";
import { Modal } from "./components/Modal";
import { ensureTodayExists, openToday, resetEnsuredDay } from "./actions";
import { NoteEditor } from "./components/NoteEditor";
import { CommandPalette, type DialogKind, PaletteDialogs, QuickSwitcher, SearchEverywhere } from "./components/Palettes";
import { FilesPanel, SearchPanel } from "./components/Sidebar";
import { SyncIndicator, SyncView, useSyncStatus } from "./components/Sync";
import { Welcome } from "./components/Welcome";
import { UpdateToast } from "./components/UpdateToast";
import { useApp, type SaveState } from "./store";
import { keys } from "./platform";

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
      <SyncIndicator />
      <button className="link" onClick={closeVault}>
        Switch vault
      </button>
    </footer>
  );
}

/** A left-rail navigation item: icon over a short label, optional count badge. */
function RailItem({
  icon: Icon,
  label,
  title,
  active,
  count,
  onClick,
}: {
  icon: ComponentType<{ size?: number; strokeWidth?: number; "aria-hidden"?: boolean }>;
  label: string;
  title: string;
  active?: boolean;
  count?: number;
  onClick: () => void;
}) {
  return (
    <button className={`rail-item${active ? " active" : ""}`} aria-pressed={active === undefined ? undefined : active} onClick={onClick} title={title}>
      <Icon size={18} strokeWidth={1.8} aria-hidden />
      <span className="rail-label">{label}</span>
      {!!count && <span className="rail-count">{count > 99 ? "99+" : count}</span>}
    </button>
  );
}

function Workspace() {
  const { sidebar, setSidebar, openPath, refreshFiles, requestNoteAction, mainView, setMainView, inboxCount, refreshInboxCount, diagnostic, showDiagnostic } =
    useApp();
  const [palette, setPalette] = useState<"switcher" | "commands" | "everything" | null>(null);
  useSyncStatus();
  const [paletteDialog, setPaletteDialog] = useState<DialogKind | null>(null);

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
      if (mod && !e.shiftKey && e.key.toLowerCase() === "k") {
        e.preventDefault();
        setPalette("everything");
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
      if (mod && !e.shiftKey && e.key.toLowerCase() === "e" && useApp.getState().openPath) {
        e.preventDefault();
        requestNoteAction("toggle-mode");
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
        <RailItem icon={HomeIcon} label="Home" title="Home: what needs attention today" active={mainView === "home"} onClick={() => setMainView("home")} />
        <RailItem icon={CalendarDays} label="Today" title={`Today's daily note (${keys("Ctrl+T")})`} onClick={() => void openToday()} />
        <RailItem icon={BookOpen} label="Journal" title="Journal: calendar, week and month views" active={mainView === "journal"} onClick={() => setMainView("journal")} />
        <RailItem icon={InboxIcon} label="Inbox" title={`Process captured items (${keys("Ctrl+I")})`} active={mainView === "inbox"} count={inboxCount} onClick={() => setMainView("inbox")} />
        <RailItem icon={ListChecks} label="Tasks" title="Tasks across the vault" active={mainView === "tasks"} onClick={() => setMainView("tasks")} />
        <span className="rail-sep" />
        <RailItem icon={FolderKanban} label="Projects" title="Projects" active={mainView === "projects"} onClick={() => setMainView("projects")} />
        <RailItem icon={Target} label="Areas" title="Areas of responsibility" active={mainView === "areas"} onClick={() => setMainView("areas")} />
        <RailItem icon={Library} label="Resources" title="Resources: reference material by topic" active={mainView === "resources"} onClick={() => setMainView("resources")} />
        <RailItem icon={ArchiveIcon} label="Archive" title="Finished projects, inactive areas, archived notes" active={mainView === "archive"} onClick={() => setMainView("archive")} />
        <RailItem icon={Scale} label="Decisions" title="Decision journal" active={mainView === "decisions"} onClick={() => setMainView("decisions")} />
        <RailItem icon={Network} label="Graph" title="Knowledge graph" active={mainView === "graph"} onClick={() => useApp.getState().openGraph(null)} />
        <span className="rail-sep" />
        <RailItem icon={Files} label="Files" title={`File tree (${keys("Ctrl+Shift+E")})`} active={sidebar === "files"} onClick={() => setSidebar("files")} />
        <RailItem icon={SearchIcon} label="Search" title={`Search notes (${keys("Ctrl+Shift+F")})`} active={sidebar === "search"} onClick={() => setSidebar("search")} />
        <span className="rail-spacer" />
        <RailItem icon={Command} label="Commands" title={`Command palette (${keys("Ctrl+P")})`} onClick={() => setPalette("commands")} />
      </nav>
      {palette === "switcher" && <QuickSwitcher onClose={() => setPalette(null)} />}
      {palette === "everything" && <SearchEverywhere onClose={() => setPalette(null)} onQuickSwitcher={() => setPalette("switcher")} onOpenDialog={setPaletteDialog} />}
      {palette === "commands" && (
        <CommandPalette onClose={() => setPalette(null)} onQuickSwitcher={() => setPalette("switcher")} onOpenDialog={setPaletteDialog} />
      )}
      <PaletteDialogs dialog={paletteDialog} onClose={() => setPaletteDialog(null)} />
      <div className="sidebar">{sidebar === "files" ? <FilesPanel /> : <SearchPanel />}</div>
      <main className="main">
        {mainView === "home" ? (
          <HomeView />
        ) : mainView === "journal" ? (
          <JournalView />
        ) : mainView === "resources" ? (
          <ResourcesView />
        ) : mainView === "archive" ? (
          <ArchiveView />
        ) : mainView === "inbox" ? (
          <InboxView />
        ) : mainView === "graph" ? (
          <GraphView />
        ) : mainView === "decisions" ? (
          <DecisionsView />
        ) : mainView === "tasks" ? (
          <TasksView />
        ) : mainView === "projects" ? (
          <ProjectsView />
        ) : mainView === "areas" ? (
          <AreasView />
        ) : mainView === "sync" ? (
          <SyncView />
        ) : openPath && isImagePath(openPath) ? (
          <ImageViewer path={openPath} />
        ) : openPath ? (
          <NoteEditor key={openPath} path={openPath} />
        ) : (
          <HomeView />
        )}
      </main>
      {openPath && mainView === "note" && <RightPanel path={openPath} />}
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

  return (
    <>
      {vault ? <Workspace /> : <Welcome />}
      <UpdateToast />
    </>
  );
}
