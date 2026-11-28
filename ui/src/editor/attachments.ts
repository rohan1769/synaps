// Attachments in the editor: paste images/files, and inline previews of embedded images.
// Image previews are block widgets, which CodeMirror only allows from a StateField (not a plugin).

import { type EditorState, RangeSetBuilder, StateField } from "@codemirror/state";
import { Decoration, type DecorationSet, EditorView, WidgetType } from "@codemirror/view";
import { asApiError, commands } from "../api";

const IMAGE_EXT = /\.(png|jpe?g|gif|webp|avif|bmp|svg)$/i;

/** Attachment folder for new files: `Attachments/YYYY/MM` (local time). */
export function attachmentFolder(d = new Date()): string {
  return `Attachments/${d.getFullYear()}/${String(d.getMonth() + 1).padStart(2, "0")}`;
}

function stamp(d = new Date()): string {
  const p = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}${p(d.getMonth() + 1)}${p(d.getDate())}${p(d.getHours())}${p(d.getMinutes())}${p(d.getSeconds())}`;
}

async function toBase64(file: Blob): Promise<string> {
  const buf = new Uint8Array(await file.arrayBuffer());
  let bin = "";
  for (let i = 0; i < buf.length; i += 0x8000) bin += String.fromCharCode(...buf.subarray(i, i + 0x8000));
  return btoa(bin);
}

/** Insert `![[link]]` lines at `pos` (or the cursor). */
export function insertEmbeds(view: EditorView, links: string[], pos?: number) {
  if (!links.length) return;
  const at = pos ?? view.state.selection.main.head;
  const line = view.state.doc.lineAt(at);
  const prefix = at > line.from && line.text.trim() ? "\n" : "";
  const text = prefix + links.map((l) => `![[${l}]]`).join("\n") + "\n";
  view.dispatch({ changes: { from: at, insert: text }, selection: { anchor: at + text.length } });
  view.focus();
}

/**
 * Save pasted/dropped browser `File`s as vault attachments (shared by the editor and the capture
 * window). Returns the `![[…]]` link texts of the files that were saved; errors go to `onError`.
 */
export async function saveFiles(files: File[], onError: (msg: string) => void): Promise<string[]> {
  const links: string[] = [];
  for (const f of files) {
    const ext = f.name.includes(".") ? f.name.slice(f.name.lastIndexOf(".") + 1) : (f.type.split("/")[1] ?? "bin");
    // clipboard images are usually called "image.png": give them a meaningful, unique name
    const generic = !f.name || /^image\.\w+$/i.test(f.name);
    const name = generic ? `Pasted image ${stamp()}.${ext.replace("jpeg", "jpg")}` : f.name;
    try {
      const saved = await commands.saveAttachment(attachmentFolder(), name, await toBase64(f));
      links.push(saved.link);
    } catch (e) {
      const err = asApiError(e);
      onError(err.kind === "no_vault" ? "Images can only be captured while a vault is open" : `Could not save ${name}: ${err.message}`);
    }
  }
  return links;
}

/** Files carried by a paste event: `files`, or `items` of kind "file" (WebKitGTK uses either). */
function pastedFiles(dt: DataTransfer): File[] {
  const files = [...dt.files];
  if (files.length) return files;
  return [...dt.items].filter((i) => i.kind === "file").map((i) => i.getAsFile()).filter((f): f is File => !!f);
}

/**
 * Decide synchronously how to handle a paste (the browser needs to know right away whether we take
 * over). `null` = ordinary text paste, leave it alone. Otherwise returns a function that completes
 * the paste asynchronously and yields embed links (or plain text to insert if no image was found).
 */
export function claimPaste(
  dt: DataTransfer | null,
  onError: (msg: string) => void,
): (() => Promise<{ links: string[]; text: string }>) | null {
  if (!dt) return null;
  const files = pastedFiles(dt);
  const text = dt.getData("text/plain");
  const types = [...dt.types];
  if (files.length) return async () => ({ links: await saveFiles(files, onError), text: "" });
  const looksLikeImage = types.some((t) => t.startsWith("image/"));
  if (text && !looksLikeImage) return null; // normal text paste
  // WebKitGTK often exposes no data for pasted screenshots: read the OS clipboard natively.
  return async () => {
    try {
      const saved = await commands.pasteClipboardImage(attachmentFolder(), `Pasted image ${stamp()}.png`);
      if (saved) return { links: [saved.link], text: "" };
    } catch (e) {
      const err = asApiError(e);
      onError(err.kind === "no_vault" ? "Images can only be captured while a vault is open" : `Clipboard: ${err.message}`);
      return { links: [], text };
    }
    if (!text) onError(`The clipboard has no image or text (types: ${types.join(", ") || "none"})`);
    return { links: [], text };
  };
}

/** Paste handler: clipboard images/files (e.g. screenshots) become attachments; text pastes are untouched. */
export function pasteAttachments(onError: (msg: string) => void) {
  return EditorView.domEventHandlers({
    paste(event, view) {
      const complete = claimPaste(event.clipboardData, onError);
      if (!complete) return false;
      event.preventDefault();
      const pos = view.state.selection.main.head;
      void complete().then(({ links, text }) => {
        if (links.length) insertEmbeds(view, links, pos);
        else if (text) view.dispatch({ changes: { from: pos, insert: text }, selection: { anchor: pos + text.length } });
      });
      return true;
    },
  });
}

// ---------- inline image previews ----------
const cache = new Map<string, Promise<string>>();

/** Resolve an embed target from `notePath` and load it as a data: URL (cached). */
export function loadImage(notePath: string, target: string): Promise<string> {
  const key = `${notePath}\u0000${target}`;
  let p = cache.get(key);
  if (!p) {
    p = (async () => {
      const path = await commands.resolveLink(notePath, target);
      if (!path) throw new Error(`not found: ${target}`);
      return commands.readImage(path);
    })();
    cache.set(key, p);
    if (cache.size > 200) cache.delete(cache.keys().next().value!);
    p.catch(() => cache.delete(key)); // retry later (file may appear after sync)
  }
  return p;
}

/** Forget cached previews (call when files change on disk). */
export function clearImageCache() {
  cache.clear();
}

class ImageWidget extends WidgetType {
  constructor(
    readonly notePath: string,
    readonly target: string,
  ) {
    super();
  }
  eq(other: ImageWidget) {
    return other.target === this.target && other.notePath === this.notePath;
  }
  toDOM() {
    const wrap = document.createElement("div");
    wrap.className = "cm-image";
    const img = document.createElement("img");
    img.alt = this.target;
    img.loading = "lazy";
    wrap.append(img);
    loadImage(this.notePath, this.target)
      .then((src) => (img.src = src))
      .catch((e) => {
        wrap.textContent = `⚠ ${asApiError(e).message || String(e)}`;
        wrap.classList.add("cm-image-missing");
      });
    return wrap;
  }
  get estimatedHeight() {
    return 200;
  }
  ignoreEvent() {
    return false;
  }
}

const EMBED_RE = /!\[\[([^\[\]|#]+)(?:#[^\[\]|]*)?(?:\|[^\[\]]*)?\]\]|!\[[^\]]*\]\(([^)\s]+)\)/g;

function buildImages(state: EditorState, notePath: string): DecorationSet {
  const b = new RangeSetBuilder<Decoration>();
  const text = state.doc.toString();
  let inFence = false;
  let lineStart = 0;
  for (const line of text.split("\n")) {
    if (/^\s*(```|~~~)/.test(line)) inFence = !inFence;
    if (!inFence && line.includes("![")) {
      for (const m of line.matchAll(EMBED_RE)) {
        const raw = (m[1] ?? decodeURI(m[2] ?? "")).trim();
        if (!IMAGE_EXT.test(raw) || raw.includes("://")) continue;
        const end = lineStart + line.length;
        b.add(end, end, Decoration.widget({ widget: new ImageWidget(notePath, raw), block: true, side: 1 }));
      }
    }
    lineStart += line.length + 1;
  }
  return b.finish();
}

export function imagePreviews(notePath: string) {
  return StateField.define<DecorationSet>({
    create: (s) => buildImages(s, notePath),
    update: (deco, tr) => (tr.docChanged ? buildImages(tr.state, notePath) : deco),
    provide: (f) => EditorView.decorations.from(f),
  });
}

/** Explicitly paste an image from the OS clipboard (button / command; no paste event needed). */
export async function pasteImageFromClipboard(onError: (msg: string) => void): Promise<string | null> {
  try {
    const saved = await commands.pasteClipboardImage(attachmentFolder(), `Pasted image ${stamp()}.png`);
    if (!saved) onError("The clipboard has no image. Copy a screenshot first (e.g. Spectacle → Copy)");
    return saved?.link ?? null;
  } catch (e) {
    const err = asApiError(e);
    onError(err.kind === "no_vault" ? "Images can only be captured while a vault is open" : `Clipboard: ${err.message}`);
    return null;
  }
}
