// Editor typography & syntax colours, driven by the app's CSS tokens (so light/dark just work).
// Prose is proportional (Inter, like Obsidian); only code is monospace.

import { HighlightStyle, syntaxHighlighting } from "@codemirror/language";
import { tags as t } from "@lezer/highlight";

const markdownStyle = HighlightStyle.define([
  { tag: t.heading, fontWeight: "650", color: "var(--fg)" },
  { tag: t.strong, fontWeight: "650" },
  { tag: t.emphasis, fontStyle: "italic" },
  { tag: t.strikethrough, textDecoration: "line-through", color: "var(--fg-muted)" },
  { tag: t.link, color: "var(--accent)" },
  { tag: t.url, color: "var(--fg-muted)", textDecoration: "underline" },
  { tag: t.monospace, fontFamily: "var(--font-mono)", fontSize: "0.9em", backgroundColor: "var(--code-bg)", borderRadius: "3px" },
  { tag: t.quote, color: "var(--fg-muted)", fontStyle: "italic" },
  { tag: t.list, color: "var(--fg)" },
  { tag: [t.processingInstruction, t.meta, t.contentSeparator], color: "var(--fg-faint)" },
  { tag: t.comment, color: "var(--fg-faint)" },
  // code inside fenced blocks
  { tag: [t.keyword, t.operatorKeyword, t.modifier], color: "var(--syn-keyword)" },
  { tag: [t.string, t.special(t.string)], color: "var(--syn-string)" },
  { tag: [t.number, t.bool, t.null], color: "var(--syn-number)" },
  { tag: [t.function(t.variableName), t.function(t.propertyName)], color: "var(--syn-function)" },
  { tag: [t.typeName, t.className], color: "var(--syn-type)" },
]);

export const markdownHighlighting = syntaxHighlighting(markdownStyle);
