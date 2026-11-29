// Reading mode: the note rendered by Rust (same parser as the index; raw HTML escaped).
// Links, embeds and task checkboxes are interactive; everything else is read-only.

import { useCallback, useEffect, useRef, useState } from "react";
import { openUrl } from "@tauri-apps/plugin-opener";
import { asApiError, commands, events, stem } from "../api";
import type { RenderedNote } from "../bindings";
import { loadImage } from "../editor/attachments";
import { useApp } from "../store";
import { localNow } from "../time";

function displayValue(json: string): string {
  try {
    const v = JSON.parse(json);
    if (Array.isArray(v)) return v.join(", ");
    if (v === null) return "";
    return typeof v === "string" ? v : JSON.stringify(v);
  } catch {
    return json;
  }
}

/** `compact`: embedded use (journal): no properties table, no own scroll container. */
export function ReadingView({ path, compact = false }: { path: string; compact?: boolean }) {
  const { openNote, refreshFiles, flash } = useApp();
  const [note, setNote] = useState<RenderedNote | null>(null);
  const [error, setError] = useState<string | null>(null);
  const body = useRef<HTMLDivElement>(null);

  const load = useCallback(() => {
    commands
      .renderNote(path)
      .then((n) => {
        setNote(n);
        setError(null);
      })
      .catch((e) => setError(asApiError(e).message));
  }, [path]);

  useEffect(() => {
    load();
    const un = events.vaultChanged.listen((e) => {
      if (e.payload.paths.includes(path)) load();
    });
    return () => void un.then((f) => f());
  }, [load, path]);

  // resolve embedded images (src is the link target as written) to data URLs
  useEffect(() => {
    const root = body.current;
    if (!root || !note) return;
    for (const img of root.querySelectorAll<HTMLImageElement>("img")) {
      const raw = img.getAttribute("src") ?? "";
      if (!raw || raw.startsWith("data:") || /^[a-z]+:/i.test(raw)) continue;
      img.removeAttribute("src");
      img.classList.add("loading");
      loadImage(path, decodeURI(raw))
        .then((src) => {
          img.src = src;
          img.classList.remove("loading");
        })
        .catch(() => {
          img.replaceWith(Object.assign(document.createElement("span"), { className: "missing", textContent: `⚠ image not found: ${raw}` }));
        });
    }
    // checkboxes are disabled by the renderer; enable them (clicks are handled below)
    for (const box of root.querySelectorAll<HTMLInputElement>("input.task-list-item-checkbox")) {
      box.disabled = false;
      box.setAttribute("aria-label", box.checked ? "Reopen task" : "Complete task");
    }
  }, [note, path]);

  async function followLink(target: string) {
    try {
      const resolved = await commands.resolveLink(path, target);
      if (resolved) return openNote(resolved);
      const created = `${target.replace(/\.md$/i, "")}.md`;
      await commands.createNote(created, `# ${stem(created)}\n\n`);
      await refreshFiles();
      flash(`Created ${created}`);
      openNote(created);
    } catch (e) {
      flash(asApiError(e).message);
    }
  }

  async function onClick(e: React.MouseEvent<HTMLDivElement>) {
    const el = e.target as HTMLElement;
    const box = el.closest<HTMLInputElement>("input.task-list-item-checkbox");
    if (box && note) {
      e.preventDefault();
      const li = box.closest<HTMLElement>("[data-sourcepos]");
      const bodyLine = Number(li?.dataset.sourcepos?.split(":")[0]);
      if (!bodyLine) return;
      const fileLine = bodyLine + note.body_start_line - 1;
      try {
        await commands.toggleTaskAt(path, fileLine, !box.hasAttribute("checked"), localNow().date, note.hash);
      } catch (err) {
        flash(asApiError(err).message);
      }
      load();
      return;
    }
    const a = el.closest<HTMLAnchorElement>("a");
    if (!a) return;
    e.preventDefault();
    const href = a.getAttribute("href") ?? "";
    if (a.dataset.wikilink === "true") return void followLink(decodeURIComponent(href).split("#")[0].split("|")[0].trim());
    if (/^(https?:|mailto:)/i.test(href)) return void openUrl(href).catch((err) => flash(String(err)));
    if (href.startsWith("#")) {
      body.current?.querySelector(`[id="${CSS.escape(href.slice(1))}"]`)?.scrollIntoView({ behavior: "smooth" });
      return;
    }
    if (href) return void followLink(decodeURIComponent(href).split("#")[0]);
  }

  if (error) return <div className="banner error" role="alert">{error}</div>;
  if (!note) return <div className="reading muted">Loading…</div>;
  const props = note.properties.filter((p) => displayValue(p.value_json) !== "");

  return (
    <div className={compact ? "reading-embedded" : "reading-scroll"}>
      <article className="reading">
        {!compact && props.length > 0 && (
          <table className="reading-props" aria-label="Properties">
            <tbody>
              {props.map((p) => (
                <tr key={p.key}>
                  <th scope="row">{p.key}</th>
                  <td>{displayValue(p.value_json)}</td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
        <div ref={body} className="reading-body" onClick={(e) => void onClick(e)} dangerouslySetInnerHTML={{ __html: note.html }} />
      </article>
    </div>
  );
}
