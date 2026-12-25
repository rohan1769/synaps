// Platform differences the UI shows: macOS users press ⌘ where others press Ctrl (the key
// handlers accept both), and quick capture is ⌘⇧Space there (Ctrl+⌥Space switches the input
// source on macOS; see src-tauri/src/capture.rs).

export const isMac = typeof navigator !== "undefined" && /Mac|iPhone|iPad/.test(navigator.platform || navigator.userAgent);

/** The global quick-capture shortcut. */
export const CAPTURE_KEY = isMac ? "⌘⇧Space" : "Ctrl+Alt+Space";

/** A shortcut written the Windows/Linux way ("Ctrl+Shift+F"), as this platform writes it ("⌘⇧F" on macOS). */
export function keys(shortcut: string, mac = isMac): string {
  if (!mac) return shortcut;
  return shortcut.replace(/Ctrl\+/g, "⌘").replace(/Shift\+/g, "⇧").replace(/Alt\+/g, "⌥");
}
