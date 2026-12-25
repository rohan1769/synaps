// The quick-capture window (separate Tauri window, opened by Ctrl+Alt+Space, ⌘⇧Space on macOS, from any app).
// Enter saves to the Inbox and hides; Shift+Enter adds a line; Esc hides without saving
// (the draft is kept until the next capture). Pasted images/screenshots are saved as attachments
// and embedded in the capture as ![[…]].

import { useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { open } from "@tauri-apps/plugin-dialog";
import { asApiError, commands } from "../api";
import { attachmentFolder, claimPaste, pasteImageFromClipboard } from "../editor/attachments";
import { recordCaptureShow } from "../diagnostics";
import { localNow } from "../time";

function kindOf(text: string): string {
  const t = text.trim();
  if (/^(t |\[\] |- \[ \] )/.test(t)) return "Task";
  if (/^https?:\/\/\S+$/.test(t)) return "Link";
  if (/!\[\[[^\]]+\]\]/.test(t)) return "Image";
  return "Thought";
}

interface Thumb {
  link: string;
  url: string; // object URL of the pasted file (local preview only)
}

export function CaptureWindow() {
  const [text, setText] = useState("");
  const [thumbs, setThumbs] = useState<Thumb[]>([]);
  const [status, setStatus] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const area = useRef<HTMLTextAreaElement>(null);

  useEffect(() => {
    const un = listen<number>("capture-shown", (e) => {
      setStatus(null);
      area.current?.focus();
      area.current?.select();
      // Diagnostics: time from "show window" in Rust to the first painted frame here.
      requestAnimationFrame(() => recordCaptureShow(Date.now() - e.payload));
    });
    area.current?.focus();
    return () => void un.then((f) => f());
  }, []);

  async function onPaste(e: React.ClipboardEvent<HTMLTextAreaElement>) {
    const errors: string[] = [];
    const complete = claimPaste(e.clipboardData, (m) => errors.push(m));
    if (!complete) return; // ordinary text paste
    e.preventDefault();
    const localFiles = [...e.clipboardData.files];
    const at = e.currentTarget.selectionStart ?? text.length;
    setBusy(true);
    setStatus("Saving image…");
    const { links, text: fallbackText } = await complete();
    setBusy(false);
    if (links.length) {
      const insert = (at > 0 && !text.slice(0, at).endsWith("\n") ? "\n" : "") + links.map((l) => `![[${l}]]`).join("\n") + "\n";
      setText(text.slice(0, at) + insert + text.slice(at));
      const thumbsNew = await Promise.all(
        links.map(async (link, i) => {
          const f = localFiles[i];
          if (f && f.type.startsWith("image/")) return { link, url: URL.createObjectURL(f) };
          // natively-read clipboard image: load the saved file for the thumbnail
          try {
            const path = await commands.resolveLink("Inbox/_capture.md", link);
            return { link, url: path ? await commands.readImage(path) : "" };
          } catch {
            return { link, url: "" };
          }
        }),
      );
      setThumbs((t) => [...t, ...thumbsNew]);
    } else if (fallbackText) {
      setText(text.slice(0, at) + fallbackText + text.slice(at));
    }
    setStatus(errors.length ? `Not saved: ${errors.join("; ")}` : links.length ? "Image attached. Add a note or press Enter" : null);
    area.current?.focus();
  }

  const IMG = /\.(png|jpe?g|gif|webp|avif|bmp|svg)$/i;

  /** Copy files from disk into the vault and append their embeds (drag & drop / file picker). */
  async function attachPaths(paths: string[]) {
    if (!paths.length) return;
    setBusy(true);
    setStatus("Attaching…");
    const errors: string[] = [];
    const added: Thumb[] = [];
    for (const p of paths) {
      try {
        const saved = await commands.importAttachment(attachmentFolder(), p);
        let url = "";
        if (IMG.test(saved.path)) url = await commands.readImage(saved.path).catch(() => "");
        added.push({ link: saved.link, url });
      } catch (e) {
        const err = asApiError(e);
        errors.push(err.kind === "no_vault" ? "Files can only be attached while a vault is open" : `${p.split("/").pop()}: ${err.message}`);
      }
    }
    setBusy(false);
    if (added.length) {
      setText((t) => `${t}${t && !t.endsWith("\n") ? "\n" : ""}${added.map((a) => `![[${a.link}]]`).join("\n")}\n`);
      setThumbs((t) => [...t, ...added]);
    }
    setStatus(errors.length ? `Not saved: ${errors.join("; ")}` : `${added.length} file(s) attached. Add a note or press Enter`);
    area.current?.focus();
  }

  async function pickFiles() {
    setStatus("Choose file(s) in the dialog…");
    await commands.captureOnTop(false); // otherwise the dialog can open behind this window
    let picked: string | string[] | null = null;
    try {
      picked = await open({ multiple: true, title: "Attach files to this capture" });
    } finally {
      await commands.captureOnTop(true);
    }
    const paths = Array.isArray(picked) ? picked : picked ? [picked] : [];
    if (!paths.length) {
      setStatus("No file chosen");
      return;
    }
    await attachPaths(paths);
  }

  // drag & drop files onto the capture window
  useEffect(() => {
    const un = getCurrentWebview().onDragDropEvent((e) => {
      if (e.payload.type === "drop") void attachPaths(e.payload.paths);
    });
    return () => void un.then((f) => f());
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  async function pasteButton() {
    setBusy(true);
    let err: string | null = null;
    const link = await pasteImageFromClipboard((m) => (err = m));
    setBusy(false);
    if (link) {
      const sep = text && !text.endsWith("\n") ? "\n" : "";
      setText(`${text}${sep}![[${link}]]\n`);
      try {
        const path = await commands.resolveLink("Inbox/_capture.md", link);
        if (path) {
          const url = await commands.readImage(path);
          setThumbs((t) => [...t, { link, url }]);
        }
      } catch {
        /* thumbnail is optional */
      }
      setStatus("Image attached. Add a note or press Enter");
    } else {
      setStatus(`Not saved: ${err ?? "no image"}`);
    }
    area.current?.focus();
  }

  async function save() {
    if (!text.trim() || busy) return;
    setBusy(true);
    try {
      const r = await commands.capture(text, localNow(), null);
      setStatus(r.spooled ? "Saved locally. It will go to the Inbox when a vault is opened ✓" : "Captured to Inbox ✓");
      setText("");
      thumbs.forEach((t) => t.url.startsWith("blob:") && URL.revokeObjectURL(t.url));
      setThumbs([]);
      window.setTimeout(() => void commands.hideCapture(), r.spooled ? 1400 : 500);
    } catch (e) {
      setStatus(`Not saved: ${asApiError(e).message}`);
    } finally {
      setBusy(false);
    }
  }

  const visibleThumbs = thumbs.filter((t) => t.url && text.includes(`![[${t.link}]]`));
  const attachedFiles = thumbs.filter((t) => !t.url && text.includes(`![[${t.link}]]`));

  return (
    <main className="capture">
      <div className="capture-head">
        <strong>Capture</strong>
        <span className="badge">{kindOf(text)}</span>
        <span className="muted">→ Inbox</span>
        <span className="capture-buttons">
          <button className="small" disabled={busy} onClick={() => void pasteButton()} title="Paste a screenshot or image from the clipboard">
            Paste image
          </button>
          <button className="small" disabled={busy} onClick={() => void pickFiles()} title="Attach image or file from disk">
            Attach file…
          </button>
        </span>
      </div>
      <textarea
        ref={area}
        aria-label="Capture text"
        placeholder="Type a thought, “t task…”, paste a link, paste or drop a screenshot"
        value={text}
        onChange={(e) => setText(e.target.value)}
        onPaste={(e) => void onPaste(e)}
        onKeyDown={(e) => {
          if (e.key === "Enter" && !e.shiftKey) {
            e.preventDefault();
            void save();
          } else if (e.key === "Escape") {
            e.preventDefault();
            void commands.hideCapture();
          }
        }}
      />
      {visibleThumbs.length > 0 && (
        <div className="capture-thumbs" aria-label="Attached images">
          {visibleThumbs.map((t) => (
            <img key={t.link} src={t.url} alt={t.link} title={t.link} />
          ))}
        </div>
      )}
      {attachedFiles.length > 0 && (
        <div className="capture-files">{attachedFiles.map((t) => <span key={t.link} className="badge">📎 {t.link}</span>)}</div>
      )}
      <div className="capture-foot">
        {status ? (
          <span className={status.startsWith("Not") ? "error" : "ok"}>{status}</span>
        ) : (
          <span className="muted">Enter save · Shift+Enter new line · Esc close</span>
        )}
      </div>
    </main>
  );
}
