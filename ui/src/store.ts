// Global UI state (Zustand). Note *content* lives in the editor; the store tracks what is open,
// its on-disk hash, and the save/conflict state.

import { create } from "zustand";
import { asApiError, commands, type FileItem, type RecentVault, type VaultInfo } from "./api";
import type { SearchFilterInput, SyncStatus } from "./bindings";

export const EMPTY_FILTER: SearchFilterInput = { types: [], folder: null, project: null, tags: [], modified_after: null, modified_before: null };

export type SaveState = "saved" | "dirty" | "saving" | "conflict" | "error";
export type SidebarView = "files" | "search";
export type NoteAction = "rename" | "delete" | "history" | "paste-image" | "toggle-mode";
export type MainView = "home" | "journal" | "note" | "inbox" | "resources" | "archive" | "projects" | "areas" | "tasks" | "decisions" | "graph" | "sync";

interface AppStore {
  vault: VaultInfo | null;
  recent: RecentVault[];
  files: FileItem[];
  sidebar: SidebarView;
  openPath: string | null;
  saveState: SaveState;
  message: string | null;
  expanded: Set<string>;
  noteAction: NoteAction | null;
  mainView: MainView;
  /** Note the local graph is centred on (null = current note). */
  graphCenter: string | null;
  /** Project page shown inside the Projects view (null = project list). */
  projectPath: string | null;
  inboxCount: number;
  diagnostic: string | null;
  /** Search panel state (kept while switching sidebar panels). */
  searchQuery: string;
  searchFilter: SearchFilterInput;
  setSearch(query: string, filter: SearchFilterInput): void;

  loadRecent(): Promise<void>;
  openVault(root: string, init: boolean): Promise<{ notAVault: boolean }>;
  /** Make the empty folder `root` this device's copy of a Drive vault, sync it and open it. */
  linkDriveVault(folderId: string, root: string): Promise<void>;
  closeVault(): void;
  refreshFiles(): Promise<void>;
  setSidebar(v: SidebarView): void;
  /** Open a note; `line` (1-based) scrolls the editor there. */
  openNote(path: string, line?: number): void;
  /** Line to reveal in the next opened note (consumed by the editor). */
  openLine: number | null;
  setSaveState(s: SaveState): void;
  flash(msg: string | null): void;
  toggleFolder(path: string): void;
  revealPath(path: string): void;
  requestNoteAction(a: NoteAction | null): void;
  setMainView(v: MainView): void;
  setGraphCenter(path: string | null): void;
  openGraph(center?: string | null): void;
  openProject(path: string | null): void;
  setInboxCount(n: number): void;
  refreshInboxCount(): Promise<void>;
  showDiagnostic(text: string | null): void;
  /** Google Drive sync status of the open vault (null until first fetched). */
  sync: SyncStatus | null;
  setSync(s: SyncStatus): void;
}

export const useApp = create<AppStore>((set, get) => {
  /** Show a freshly opened vault. */
  const opened = async (vault: VaultInfo) => {
    set({ vault, openPath: null, saveState: "saved", message: null, expanded: new Set(), mainView: "home", searchQuery: "", searchFilter: EMPTY_FILTER });
    await get().refreshFiles();
    await get().refreshInboxCount();
    await get().loadRecent();
  };
  return {
  vault: null,
  recent: [],
  files: [],
  sidebar: "files",
  openPath: null,
  saveState: "saved",
  message: null,
  expanded: new Set(),
  noteAction: null,
  openLine: null,
  mainView: "home",
  graphCenter: null,
  projectPath: null,
  inboxCount: 0,
  searchQuery: "",
  searchFilter: EMPTY_FILTER,
  diagnostic: null,
  sync: null,

  async loadRecent() {
    set({ recent: await commands.recentVaults() });
  },

  async openVault(root, init) {
    try {
      const vault = await commands.openVault(root, init);
      await opened(vault);
      return { notAVault: false };
    } catch (e) {
      const err = asApiError(e);
      if (err.kind === "not_a_vault") return { notAVault: true };
      set({ message: err.message });
      throw err;
    }
  },

  async linkDriveVault(folderId, root) {
    await opened(await commands.driveLinkVault(folderId, root));
  },

  closeVault() {
    set({ vault: null, files: [], openPath: null });
    void get().loadRecent();
  },

  async refreshFiles() {
    try {
      set({ files: await commands.listFiles() });
    } catch (e) {
      set({ message: asApiError(e).message });
    }
  },

  setSidebar(sidebar) {
    set({ sidebar });
  },

  openNote(path, line) {
    get().revealPath(path);
    set({ openPath: path, mainView: "note", openLine: line ?? null });
  },

  setMainView(mainView) {
    set({ mainView, ...(mainView === "projects" ? { projectPath: null } : {}) });
  },

  setGraphCenter(graphCenter) {
    set({ graphCenter });
  },

  openGraph(center = null) {
    set({ mainView: "graph", graphCenter: center });
  },

  openProject(projectPath) {
    set({ mainView: "projects", projectPath });
  },

  setSearch(searchQuery, searchFilter) {
    set({ searchQuery, searchFilter });
  },

  setInboxCount(inboxCount) {
    set({ inboxCount });
  },

  async refreshInboxCount() {
    try {
      set({ inboxCount: (await commands.inboxItems()).length });
    } catch {
      /* no vault yet */
    }
  },

  showDiagnostic(diagnostic) {
    set({ diagnostic });
  },

  setSync(sync) {
    set({ sync });
  },

  setSaveState(saveState) {
    set({ saveState });
  },

  flash(message) {
    set({ message });
  },

  toggleFolder(path) {
    const expanded = new Set(get().expanded);
    if (expanded.has(path)) expanded.delete(path);
    else expanded.add(path);
    set({ expanded });
  },

  requestNoteAction(noteAction) {
    set({ noteAction });
  },

  revealPath(path) {
    const expanded = new Set(get().expanded);
    const parts = path.split("/");
    for (let i = 1; i < parts.length; i++) expanded.add(parts.slice(0, i).join("/"));
    set({ expanded });
  },
};
});
