import { asApiError, commands } from "./api";
import { useApp } from "./store";
import { localNow } from "./time";

/** Open (creating from the template if needed) today's daily note. */
export async function openToday() {
  const { openNote, refreshFiles, flash } = useApp.getState();
  try {
    const path = await commands.openDaily(localNow());
    await refreshFiles();
    openNote(path);
  } catch (e) {
    flash(asApiError(e).message);
  }
}

let ensuredFor: string | null = null;

/**
 * Make sure today's daily note exists (FR-16), without opening it. Runs when a vault opens and
 * whenever the window regains focus on a new day; cheap no-op otherwise.
 */
export async function ensureTodayExists() {
  const today = localNow();
  if (ensuredFor === today.date) return;
  try {
    await commands.openDaily(today);
    ensuredFor = today.date;
    await useApp.getState().refreshFiles();
  } catch {
    /* no vault open yet: try again later */
  }
}

/** Forget which day was ensured (call when switching vaults). */
export function resetEnsuredDay() {
  ensuredFor = null;
}
