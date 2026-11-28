// The quick-capture window (separate Tauri window, opened by Ctrl+Alt+Space from any app).
// Enter saves to the Inbox and hides; Shift+Enter adds a line; Esc hides without saving
// (the draft is kept until the next capture).

import { useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { asApiError, commands } from "../api";
import { localNow } from "../time";

function kindOf(text: string): string {
  const t = text.trim();
  if (/^(t |\[\] |- \[ \] )/.test(t)) return "Task";
  if (/^https?:\/\/\S+$/.test(t)) return "Link";
  return "Thought";
}

export function CaptureWindow() {
  const [text, setText] = useState("");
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

  async function save() {
    if (!text.trim() || busy) return;
    setBusy(true);
    try {
      const r = await commands.capture(text, localNow(), null);
      setStatus(r.spooled ? "Saved locally. It will go to the Inbox when a vault is opened ✓" : "Captured to Inbox ✓");
      setText("");
      window.setTimeout(() => void commands.hideCapture(), r.spooled ? 1400 : 500);
    } catch (e) {
      setStatus(`Not saved: ${asApiError(e).message}`);
    } finally {
      setBusy(false);
    }
  }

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
        placeholder="Type a thought, “t task…”, or paste a link"
        value={text}
        onChange={(e) => setText(e.target.value)}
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
      <div className="capture-foot">
        {status ? <span className={status.startsWith("Not") ? "error" : "ok"}>{status}</span> : <span className="muted">Enter save · Shift+Enter new line · Esc close</span>}
      </div>
    </main>
  );
}
