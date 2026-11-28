// Thin wrapper over the generated bindings: normalises errors to `CmdError`.

import { commands, events, type CmdError } from "./bindings";

export { commands, events };
export type { FileItem, NoteContent, RecentVault, SearchResult, VaultInfo, BacklinkItem } from "./bindings";

export type ApiError = { kind: string; message: string; current_hash: string | null };

export function asApiError(e: unknown): ApiError {
  if (e && typeof e === "object" && "kind" in e && "message" in e) {
    const c = e as CmdError;
    return { kind: c.kind, message: c.message, current_hash: c.current_hash ?? null };
  }
  return { kind: "internal", message: String(e), current_hash: null };
}

/** File name without extension, used as a note's link name (Obsidian convention). */
export function stem(path: string): string {
  const name = path.slice(path.lastIndexOf("/") + 1);
  const dot = name.lastIndexOf(".");
  return dot > 0 ? name.slice(0, dot) : name;
}
