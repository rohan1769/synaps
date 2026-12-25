// In-app updates: state shared by the update card (components/UpdateToast.tsx) and the
// "Check for updates" command. The backend checks GitHub's latest release and verifies the
// download's signature (src-tauri/src/updates.rs); development builds always report "up to date".

import { create } from "zustand";
import { asApiError, commands, events } from "./api";
import type { UpdateInfo_Serialize as UpdateInfo } from "./bindings";

const CHECK_EVERY_MS = 6 * 60 * 60 * 1000;

interface UpdateState {
  update: UpdateInfo | null;
  /** The card was closed with "Later" for this version (until the next start). */
  hidden: boolean;
  installing: boolean;
  /** 0..1 while downloading, null when the size is unknown. */
  progress: number | null;
  error: string | null;
  /** Check now. `manual` reports "up to date" and errors; background checks stay quiet. */
  check(manual?: boolean): Promise<string | null>;
  install(): Promise<void>;
  later(): void;
}

export const useUpdates = create<UpdateState>((set, get) => ({
  update: null,
  hidden: false,
  installing: false,
  progress: null,
  error: null,
  async check(manual = false) {
    try {
      const update = await commands.checkUpdate();
      set({ update, hidden: manual ? false : get().hidden, error: null });
      if (!manual) return null;
      if (update) return null; // the card shows it
      return `You're on the latest version (${await commands.appVersion()}).`;
    } catch (e) {
      return manual ? `Couldn't check for updates: ${asApiError(e).message}` : null;
    }
  },
  async install() {
    set({ installing: true, progress: 0, error: null });
    const un = events.updateProgress.listen((e) => {
      const { downloaded, total } = e.payload;
      set({ progress: total ? Math.min(1, (downloaded ?? 0) / total) : null });
    });
    try {
      await commands.installUpdate(); // restarts Synapse when it succeeds
    } catch (e) {
      set({ installing: false, error: asApiError(e).message });
    } finally {
      void un.then((f) => f());
    }
  },
  later() {
    set({ hidden: true });
  },
}));

let started = false;

/** Check a few seconds after launch, then every six hours. */
export function startUpdateChecks() {
  // tests drive checks themselves; a timer firing in a later test would look like a click's effect
  if (started || import.meta.env.MODE === "test") return;
  started = true;
  window.setTimeout(() => void useUpdates.getState().check(), 5000);
  window.setInterval(() => void useUpdates.getState().check(), CHECK_EVERY_MS);
}
