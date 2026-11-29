// Live preview: hide Markdown syntax (heading marks, [[ ]] brackets, emphasis marks) except on the
// line being edited, and style headings and wikilinks. The file on disk is never changed; this only
// decorates the view. Decorations are rebuilt for the visible viewport only (performance budget from
// the editor-latency spike).

import { syntaxTree } from "@codemirror/language";
import { RangeSetBuilder } from "@codemirror/state";
import { Decoration, type DecorationSet, EditorView, ViewPlugin, type ViewUpdate, WidgetType } from "@codemirror/view";
import { commands } from "../api";
import { localNow } from "../time";

const hide = Decoration.replace({});
const wikilink = Decoration.mark({ class: "cm-wikilink" });
const headingLine = [1, 2, 3, 4, 5, 6].map((l) => Decoration.line({ class: `cm-h cm-h${l}` }));
const strong = Decoration.mark({ class: "cm-strong" });
const em = Decoration.mark({ class: "cm-em" });

export const WIKILINK_RE = /\[\[([^\[\]]+)\]\]/g;
const TASK_RE = /^(\s*(?:[-*+]|\d+[.)])\s+)\[(.)\]/;

/** Clickable checkbox for `- [ ]` / `- [x]`; toggling uses the same Rust logic as the Tasks view. */
class CheckboxWidget extends WidgetType {
  constructor(readonly checked: boolean, readonly lineFrom: number) {
    super();
  }
  eq(o: CheckboxWidget) {
    return o.checked === this.checked && o.lineFrom === this.lineFrom;
  }
  toDOM(view: EditorView) {
    const box = document.createElement("input");
    box.type = "checkbox";
    box.checked = this.checked;
    box.className = "cm-task-checkbox";
    box.setAttribute("aria-label", this.checked ? "Reopen task" : "Complete task");
    box.addEventListener("mousedown", (e) => e.preventDefault()); // keep the cursor where it is
    box.addEventListener("click", (e) => {
      e.preventDefault();
      const line = view.state.doc.lineAt(this.lineFrom);
      void commands.toggleTaskLine(line.text, !this.checked, localNow().date).then((replacement) => {
        const current = view.state.doc.lineAt(this.lineFrom);
        if (replacement == null || current.text !== line.text) return; // line changed meanwhile
        view.dispatch({ changes: { from: current.from, to: current.to, insert: replacement } });
      });
    });
    return box;
  }
  ignoreEvent() {
    return false;
  }
}

function build(view: EditorView): DecorationSet {
  const { state } = view;
  const activeLines = new Set<number>();
  for (const r of state.selection.ranges) {
    const from = state.doc.lineAt(r.from).number;
    const to = state.doc.lineAt(r.to).number;
    for (let l = from; l <= to; l++) activeLines.add(l);
  }
  const isActive = (pos: number) => activeLines.has(state.doc.lineAt(pos).number);
  const out: { from: number; to: number; deco: Decoration; replace?: boolean }[] = [];

  for (const { from, to } of view.visibleRanges) {
    syntaxTree(state).iterate({
      from,
      to,
      enter: (node) => {
        const h = /^(?:ATX|Setext)Heading(\d)$/.exec(node.name);
        if (h) {
          const line = state.doc.lineAt(node.from);
          out.push({ from: line.from, to: line.from, deco: headingLine[Number(h[1]) - 1] });
        } else if (node.name === "HeaderMark" && !isActive(node.from)) {
          const line = state.doc.lineAt(node.from);
          // hide "## " (mark plus following space) at line start only
          if (node.from === line.from) out.push({ from: node.from, to: Math.min(node.to + 1, line.to), deco: hide });
        } else if (node.name === "StrongEmphasis") {
          out.push({ from: node.from, to: node.to, deco: strong });
        } else if (node.name === "Emphasis") {
          out.push({ from: node.from, to: node.to, deco: em });
        } else if (node.name === "EmphasisMark" && !isActive(node.from)) {
          out.push({ from: node.from, to: node.to, deco: hide });
        }
      },
    });
    // task checkboxes (on lines not being edited)
    for (let pos = from; pos <= to; ) {
      const line = state.doc.lineAt(pos);
      const m = TASK_RE.exec(line.text);
      if (m && !isActive(line.from)) {
        const start = line.from + m[1].length;
        out.push({ from: start, to: start + 3, deco: Decoration.replace({ widget: new CheckboxWidget(/[xX]/.test(m[2]), line.from) }), replace: true });
      }
      pos = line.to + 1;
    }
    const text = state.doc.sliceString(from, to);
    for (const m of text.matchAll(WIKILINK_RE)) {
      const start = from + m.index!;
      const end = start + m[0].length;
      const active = isActive(start);
      // show alias text for [[target|alias]] when not editing that line
      const pipe = m[1].indexOf("|");
      if (!active) {
        out.push({ from: start, to: pipe >= 0 ? start + 2 + pipe + 1 : start + 2, deco: hide });
        out.push({ from: end - 2, to: end, deco: hide });
      }
      out.push({ from: pipe >= 0 && !active ? start + 2 + pipe + 1 : start + 2, to: end - 2, deco: wikilink });
    }
  }
  out.sort((a, b) => a.from - b.from || a.to - b.to);
  const b = new RangeSetBuilder<Decoration>();
  let lastEnd = -1;
  for (const d of out) {
    // replace-decorations must not overlap; skip any that would
    if (d.deco === hide || d.replace) {
      if (d.from < lastEnd) continue;
      lastEnd = d.to;
    }
    b.add(d.from, d.to, d.deco);
  }
  return b.finish();
}

export const livePreview = ViewPlugin.fromClass(
  class {
    decorations: DecorationSet;
    constructor(view: EditorView) {
      this.decorations = build(view);
    }
    update(u: ViewUpdate) {
      if (u.docChanged || u.viewportChanged || u.selectionSet) this.decorations = build(u.view);
    }
  },
  { decorations: (v) => v.decorations },
);
