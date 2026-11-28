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
