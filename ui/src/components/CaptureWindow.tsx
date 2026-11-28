// The quick-capture window (separate Tauri window, opened by Ctrl+Alt+Space from any app).
// Enter saves to the Inbox and hides; Shift+Enter adds a line; Esc hides without saving
// (the draft is kept until the next capture). Pasted images/screenshots are saved as attachments
// and embedded in the capture as ![[…]].

import { useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { asApiError, commands } from "../api";
import { saveFiles } from "../editor/attachments";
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
    const un = listen("capture-shown", () => {
      setStatus(null);
      area.current?.focus();
      area.current?.select();
    });
    area.current?.focus();
    return () => void un.then((f) => f());
  }, []);

  async function onPaste(e: React.ClipboardEvent<HTMLTextAreaElement>) {
    const files = [...e.clipboardData.files];
    if (!files.length) return; // ordinary text paste
    e.preventDefault();
    const el = e.currentTarget;
    const at = el.selectionStart ?? text.length;
    setBusy(true);
    setStatus("Saving image…");
    const errors: string[] = [];
    const links = await saveFiles(files, (m) => errors.push(m));
    setBusy(false);
    if (links.length) {
      const insert = (at > 0 && !text.slice(0, at).endsWith("\n") ? "\n" : "") + links.map((l) => `![[${l}]]`).join("\n") + "\n";
      setText(text.slice(0, at) + insert + text.slice(at));
      setThumbs((t) => [
        ...t,
        ...links.map((link, i) => ({ link, url: files[i] && files[i].type.startsWith("image/") ? URL.createObjectURL(files[i]) : "" })),
      ]);
    }
    setStatus(errors.length ? `Not saved: ${errors.join("; ")}` : links.length ? "Image attached. Add a note or press Enter" : null);
    area.current?.focus();
  }

  async function save() {
    if (!text.trim() || busy) return;
    setBusy(true);
    try {
      const r = await commands.capture(text, localNow(), null);
      setStatus(r.spooled ? "Saved locally. It will go to the Inbox when a vault is opened ✓" : "Captured to Inbox ✓");
      setText("");
      thumbs.forEach((t) => t.url && URL.revokeObjectURL(t.url));
      setThumbs([]);
      window.setTimeout(() => void commands.hideCapture(), r.spooled ? 1400 : 500);
    } catch (e) {
      setStatus(`Not saved: ${asApiError(e).message}`);
    } finally {
      setBusy(false);
    }
  }

  const visibleThumbs = thumbs.filter((t) => t.url && text.includes(`![[${t.link}]]`));

  return (
    <main className="capture">
      <div className="capture-head">
        <strong>Capture</strong>
        <span className="badge">{kindOf(text)}</span>
        <span className="muted">→ Inbox</span>
      </div>
      <textarea
        ref={area}
        aria-label="Capture text"
        placeholder="Type a thought, “t task…”, paste a link or a screenshot"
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
