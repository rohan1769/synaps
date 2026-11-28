// Live preview: hide Markdown syntax (heading marks, [[ ]] brackets, emphasis marks) except on the
// line being edited, and style headings and wikilinks. The file on disk is never changed; this only
// decorates the view. Decorations are rebuilt for the visible viewport only (performance budget from
// the editor-latency spike).

import { syntaxTree } from "@codemirror/language";
import { RangeSetBuilder } from "@codemirror/state";
import { Decoration, type DecorationSet, EditorView, ViewPlugin, type ViewUpdate } from "@codemirror/view";

const hide = Decoration.replace({});
const wikilink = Decoration.mark({ class: "cm-wikilink" });
const headingLine = [1, 2, 3, 4, 5, 6].map((l) => Decoration.line({ class: `cm-h cm-h${l}` }));
const strong = Decoration.mark({ class: "cm-strong" });
const em = Decoration.mark({ class: "cm-em" });

export const WIKILINK_RE = /\[\[([^\[\]]+)\]\]/g;

function build(view: EditorView): DecorationSet {
  const { state } = view;
  const activeLines = new Set<number>();
  for (const r of state.selection.ranges) {
    const from = state.doc.lineAt(r.from).number;
    const to = state.doc.lineAt(r.to).number;
    for (let l = from; l <= to; l++) activeLines.add(l);
  }
  const isActive = (pos: number) => activeLines.has(state.doc.lineAt(pos).number);
  const out: { from: number; to: number; deco: Decoration }[] = [];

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
    if (d.deco === hide) {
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
