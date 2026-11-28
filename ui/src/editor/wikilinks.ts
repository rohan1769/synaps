// Wikilink support: `[[` autocomplete from the vault's notes, and Ctrl/Cmd+click to follow a link.

import { autocompletion, type CompletionContext, type CompletionResult } from "@codemirror/autocomplete";
import { EditorView } from "@codemirror/view";
import { WIKILINK_RE } from "./livePreview";

export interface LinkTarget {
  /** Text inserted inside [[ ]] (the note name without .md). */
  name: string;
  /** Vault path, shown as detail. */
  path: string;
}

export function wikilinkCompletion(getTargets: () => LinkTarget[]) {
  return autocompletion({
    override: [
      (ctx: CompletionContext): CompletionResult | null => {
        const m = ctx.matchBefore(/\[\[[^\[\]|#]*$/);
        if (!m) return null;
        const after = ctx.state.sliceDoc(ctx.pos, ctx.pos + 2);
        return {
          from: m.from + 2,
          options: getTargets().map((t) => ({
            label: t.name,
            detail: t.path.includes("/") ? t.path.slice(0, t.path.lastIndexOf("/")) : "",
            type: "text",
            apply: after === "]]" ? t.name : `${t.name}]]`,
          })),
          validFor: /^[^\[\]|#]*$/,
        };
      },
    ],
    activateOnTyping: true,
  });
}

/** Extract the link target (without alias and anchor) under document position `pos`, if any. */
export function linkAt(view: EditorView, pos: number): string | null {
  const line = view.state.doc.lineAt(pos);
  for (const m of line.text.matchAll(WIKILINK_RE)) {
    const start = line.from + m.index!;
    if (pos >= start && pos <= start + m[0].length) {
      return m[1].split("|")[0].split("#")[0].trim();
    }
  }
  return null;
}

export function followLinkOnClick(onFollow: (target: string) => void) {
  return EditorView.domEventHandlers({
    mousedown(event, view) {
      if (!(event.ctrlKey || event.metaKey) || event.button !== 0) return false;
      const pos = view.posAtCoords({ x: event.clientX, y: event.clientY });
      if (pos == null) return false;
      const target = linkAt(view, pos);
      if (target === null) return false;
      event.preventDefault();
      onFollow(target);
      return true;
    },
  });
}
