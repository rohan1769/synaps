// "New note from template" dialog (FR-24): pick a template, title, folder and answer its prompts.
// Templates live in .synapse/templates (hidden from the file tree), so they are created and opened
// for editing from here.

import { useEffect, useMemo, useState } from "react";
import { asApiError, commands } from "../api";
import type { TemplateItem } from "../bindings";
import { useApp } from "../store";
import { localNow } from "../time";
import { Modal } from "./Modal";

export function TemplateDialog({ onClose }: { onClose: () => void }) {
  const { files, openPath, refreshFiles, openNote, flash } = useApp();
  const [templates, setTemplates] = useState<TemplateItem[] | null>(null);
  const [selected, setSelected] = useState<string | null>(null);
  const [title, setTitle] = useState("");
  const [folder, setFolder] = useState(() => (openPath && openPath.includes("/") && !openPath.startsWith(".") ? openPath.slice(0, openPath.lastIndexOf("/")) : ""));
  const [answers, setAnswers] = useState<Record<string, string>>({});
  const [newName, setNewName] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const load = (select?: string) =>
    commands.listTemplates().then(
      (t) => {
        setTemplates(t);
        setSelected((cur) => select ?? cur ?? t[0]?.path ?? null);
      },
      (e) => setError(asApiError(e).message),
    );
  useEffect(() => void load(), []); // eslint-disable-line react-hooks/exhaustive-deps

  const template = templates?.find((t) => t.path === selected) ?? null;
  // prompts start with their defaults
  useEffect(() => {
    if (template) setAnswers(Object.fromEntries(template.prompts.map((p) => [p.question, p.default ?? ""])));
  }, [template]);

  const folders = useMemo(() => {
    const set = new Set<string>();
    for (const f of files) {
      const parts = f.path.split("/");
      for (let i = 1; i < parts.length; i++) set.add(parts.slice(0, i).join("/"));
    }
    return [...set].sort();
  }, [files]);

  async function create() {
    if (!template) return;
    if (!title.trim()) return setError("Give the note a title");
    try {
      const path = await commands.createFromTemplate(
        template.path,
        folder,
        title,
        template.prompts.map((p) => ({ question: p.question, value: answers[p.question] ?? "" })),
        localNow(),
      );
      await refreshFiles();
      openNote(path);
      onClose();
    } catch (e) {
      setError(asApiError(e).message);
    }
  }

  async function addStarters() {
    try {
      const created = await commands.addStarterTemplates();
      flash(created.length ? `Added ${created.length} starter template${created.length === 1 ? "" : "s"}` : "The starter templates are already there");
      await load();
    } catch (e) {
      setError(asApiError(e).message);
    }
  }

  async function createTemplate() {
    if (!newName?.trim()) return setError("Give the template a name");
    try {
      const path = await commands.createTemplate(newName);
      openNote(path); // edit it right away
      onClose();
    } catch (e) {
      setError(asApiError(e).message);
    }
  }

  const editTemplate = (path: string) => {
    openNote(path);
    onClose();
  };

  return (
    <Modal title="New note from template" onClose={onClose} wide>
      <h2>New note from template</h2>
      {!templates ? (
        <p className="muted">Loading…</p>
      ) : templates.length === 0 ? (
        <div className="template-empty">
          <p>
            No templates yet. Templates are Markdown files in <code>.synapse/templates</code>, synced with your vault. Start with a few ready-made ones or write
            your own.
          </p>
        </div>
      ) : (
        <form
          className="form template-form"
          onSubmit={(e) => {
            e.preventDefault();
            void create();
          }}
        >
          <div className="template-list" role="listbox" aria-label="Templates">
            {templates.map((t) => (
              <div key={t.path} className="template-item">
                <button
                  type="button"
                  role="option"
                  aria-selected={t.path === selected}
                  aria-pressed={t.path === selected}
                  className={t.path === selected ? "on" : ""}
                  onClick={() => setSelected(t.path)}
                >
                  {t.name}
                  {t.source === "obsidian" && <span className="muted"> · Obsidian</span>}
                </button>
                <button type="button" className="link" onClick={() => editTemplate(t.path)} title={`Edit ${t.path}`}>
                  Edit
                </button>
              </div>
            ))}
          </div>
          <div className="template-fields">
            <label className="field">
              <span>Title</span>
              <input autoFocus value={title} onChange={(e) => setTitle(e.target.value)} placeholder="Note title" />
            </label>
            <label className="field">
              <span>Folder</span>
              <select value={folder} onChange={(e) => setFolder(e.target.value)} aria-label="Folder for the new note">
                <option value="">(vault root)</option>
                {folders.map((f) => (
                  <option key={f} value={f}>
                    {f}
                  </option>
                ))}
              </select>
            </label>
            {template?.prompts.map((p) => (
              <label className="field" key={p.question}>
                <span>{p.question}</span>
                <input value={answers[p.question] ?? ""} onChange={(e) => setAnswers({ ...answers, [p.question]: e.target.value })} />
              </label>
            ))}
            <p className="muted">
              Creates {folder ? `${folder}/` : ""}
              {title.trim() || "Title"}.md
            </p>
          </div>
          {error && (
            <p className="error" role="alert">
              {error}
            </p>
          )}
          <div className="row">
            <button className="primary" type="submit" disabled={!template}>
              Create note
            </button>
            <button type="button" onClick={onClose}>
              Cancel
            </button>
          </div>
        </form>
      )}
      {templates && templates.length === 0 && error && (
        <p className="error" role="alert">
          {error}
        </p>
      )}
      <div className="template-manage">
        {newName === null ? (
          <>
            <button type="button" className="small" onClick={() => setNewName("")}>
              New template…
            </button>
            <button type="button" className="small" onClick={() => void addStarters()}>
              Add starter templates
            </button>
          </>
        ) : (
          <form
            className="row"
            onSubmit={(e) => {
              e.preventDefault();
              void createTemplate();
            }}
          >
            <input autoFocus aria-label="Template name" placeholder="Template name, e.g. Book" value={newName} onChange={(e) => setNewName(e.target.value)} />
            <button className="primary small" type="submit">
              Create and edit
            </button>
            <button type="button" className="small" onClick={() => setNewName(null)}>
              Cancel
            </button>
          </form>
        )}
        <details className="template-help">
          <summary>Placeholders</summary>
          <ul>
            <li>
              <code>{"{{title}}"}</code> <code>{"{{date}}"}</code> <code>{"{{time}}"}</code> <code>{"{{weekday}}"}</code>
            </li>
            <li>
              <code>{"{{date:dddd, D MMMM YYYY}}"}</code> (tokens YYYY MM DD MMMM ddd HH mm; <code>[text]</code> is literal)
            </li>
            <li>
              <code>{"{{prompt:Question}}"}</code> asks when you create the note; <code>{"{{prompt:Question|default}}"}</code> pre-fills it
            </li>
            <li>Same syntax as Obsidian's Templates plugin; other <code>{"{{…}}"}</code> is left as written.</li>
          </ul>
        </details>
      </div>
    </Modal>
  );
}
