import { useEffect, useMemo, useRef, useState } from "react";
import { asApiError, commands, type FileItem, type SearchResult } from "../api";
import type { SearchFacetsInfo, SearchFilterInput } from "../bindings";
import { EMPTY_FILTER } from "../store";
import { relativeTime } from "./Home";
import { TemplateDialog } from "./Templates";
import { useApp } from "../store";
import { isImagePath } from "./ImageViewer";

// ---------- file tree ----------
interface Folder {
  name: string;
  path: string;
  folders: Map<string, Folder>;
  files: FileItem[];
}

function buildTree(files: FileItem[]): Folder {
  const root: Folder = { name: "", path: "", folders: new Map(), files: [] };
  for (const f of files) {
    const parts = f.path.split("/");
    let node = root;
    for (let i = 0; i < parts.length - 1; i++) {
      const p = parts.slice(0, i + 1).join("/");
      if (!node.folders.has(parts[i])) node.folders.set(parts[i], { name: parts[i], path: p, folders: new Map(), files: [] });
      node = node.folders.get(parts[i])!;
    }
    node.files.push(f);
  }
  return root;
}

function FolderView({ folder, depth }: { folder: Folder; depth: number }) {
  const { expanded, toggleFolder, openNote, openPath } = useApp();
  const folders = [...folder.folders.values()].sort((a, b) => a.name.localeCompare(b.name));
  const files = [...folder.files].sort((a, b) => a.path.localeCompare(b.path));
  return (
    <ul className="tree" role={depth === 0 ? "tree" : "group"}>
      {folders.map((f) => {
        const open = expanded.has(f.path);
        return (
          <li key={f.path} role="treeitem" aria-expanded={open}>
            <button className="tree-row folder" style={{ paddingLeft: 8 + depth * 14 }} onClick={() => toggleFolder(f.path)}>
              <span className="chev">{open ? "▾" : "▸"}</span>
              {f.name}
            </button>
            {open && <FolderView folder={f} depth={depth + 1} />}
          </li>
        );
      })}
      {files.map((f) => {
        const name = f.path.slice(f.path.lastIndexOf("/") + 1);
        const openable = f.kind === "markdown" || isImagePath(f.path);
        return (
          <li key={f.path} role="treeitem">
            {openable ? (
              <button
                className={`tree-row file${openPath === f.path ? " active" : ""}`}
                aria-current={openPath === f.path ? "page" : undefined}
                style={{ paddingLeft: 22 + depth * 14 }}
                onClick={() => openNote(f.path)}
                title={f.path}
              >
                {f.kind === "markdown" ? name.replace(/\.md$/i, "") : name}
                {f.note_type && f.note_type !== "note" && <span className="badge">{f.note_type}</span>}
              </button>
            ) : (
              <span className="tree-row attachment" style={{ paddingLeft: 22 + depth * 14 }} title={`${f.path}: opening this file type arrives with document ingestion (M6)`}>
                {name}
              </span>
            )}
          </li>
        );
      })}
    </ul>
  );
}

function NewNote() {
  const [editing, setEditing] = useState(false);
  const [name, setName] = useState("");
  const { refreshFiles, openNote, flash, openPath } = useApp();
  const folder = openPath && openPath.includes("/") ? openPath.slice(0, openPath.lastIndexOf("/")) : "";

  async function create() {
    const title = name.trim().replace(/[\\/:*?"<>|]/g, "-");
    if (!title) return;
    const path = `${folder ? folder + "/" : ""}${title}.md`;
    try {
      await commands.createNote(path, `# ${title}\n\n`);
      await refreshFiles();
      openNote(path);
      setEditing(false);
      setName("");
    } catch (e) {
      flash(asApiError(e).message);
    }
  }

  if (!editing) {
    return (
      <button className="primary small" onClick={() => setEditing(true)} title="Create a note next to the open one">
        + New note
      </button>
    );
  }
  return (
    <form
      className="new-note"
      onSubmit={(e) => {
        e.preventDefault();
        void create();
      }}
    >
      <input
        autoFocus
        aria-label="New note name"
        placeholder={`Name${folder ? ` (in ${folder})` : ""}`}
        value={name}
        onChange={(e) => setName(e.target.value)}
        onKeyDown={(e) => e.key === "Escape" && setEditing(false)}
      />
    </form>
  );
}

export function FilesPanel() {
  const files = useApp((s) => s.files);
  const tree = useMemo(() => buildTree(files), [files]);
  const [fromTemplate, setFromTemplate] = useState(false);
  return (
    <div className="panel">
      <div className="panel-head">
        <span>Files</span>
        <span className="row-tight">
          <button className="small" onClick={() => setFromTemplate(true)} title="New note from a template">
            Template…
          </button>
          <NewNote />
        </span>
      </div>
      {fromTemplate && <TemplateDialog onClose={() => setFromTemplate(false)} />}
      {files.length === 0 ? (
        <p className="empty">This vault has no notes yet. Create the first one with “+ New note”.</p>
      ) : (
        <FolderView folder={tree} depth={0} />
      )}
    </div>
  );
}

// ---------- search ----------
function Snippet({ text }: { text: string }) {
  const parts = text.split(/\u0002|\u0003/);
  return (
    <span className="snippet">
      {parts.map((p, i) => (i % 2 === 1 ? <mark key={i}>{p}</mark> : <span key={i}>{p}</span>))}
    </span>
  );
}

const MODIFIED: { key: string; label: string; days: number | null }[] = [
  { key: "any", label: "Any time", days: null },
  { key: "1", label: "Today", days: 0 },
  { key: "7", label: "Past 7 days", days: 7 },
  { key: "30", label: "Past 30 days", days: 30 },
  { key: "365", label: "Past year", days: 365 },
];

/** Start of the local day `days` ago (unix ms). */
const daysAgo = (days: number) => {
  const d = new Date();
  d.setHours(0, 0, 0, 0);
  d.setDate(d.getDate() - days);
  return d.getTime();
};

const activeCount = (f: SearchFilterInput) => f.types.length + f.tags.length + (f.folder ? 1 : 0) + (f.project ? 1 : 0) + (f.modified_after !== null ? 1 : 0);

export function SearchPanel() {
  const { searchQuery: q, searchFilter: filter, setSearch } = useApp();
  const setQ = (v: string) => setSearch(v, filter);
  const setFilter = (f: SearchFilterInput) => setSearch(q, f);
  const [results, setResults] = useState<SearchResult[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [showFilters, setShowFilters] = useState(() => activeCount(filter) > 0);
  const [facets, setFacets] = useState<SearchFacetsInfo | null>(null);
  // which "Modified" option the current filter corresponds to (derived, so it survives remounts)
  const modifiedKey = filter.modified_after === null ? "any" : (MODIFIED.find((m) => m.days !== null && daysAgo(m.days) === filter.modified_after)?.key ?? "any");
  const [tagDraft, setTagDraft] = useState("");
  const openNote = useApp((s) => s.openNote);
  const seq = useRef(0);
  const active = activeCount(filter);
  const searching = q.trim() !== "" || active > 0;

  useEffect(() => {
    if (!showFilters || facets) return;
    commands.searchFacets().then(setFacets, (e) => setError(asApiError(e).message));
  }, [showFilters, facets]);

  useEffect(() => {
    const id = ++seq.current;
    const t = window.setTimeout(async () => {
      if (!searching) {
        setResults([]);
        return;
      }
      try {
        const r = await commands.search(q, filter);
        if (id === seq.current) {
          setResults(r);
          setError(null);
        }
      } catch (e) {
        setError(asApiError(e).message);
      }
    }, 150);
    return () => window.clearTimeout(t);
  }, [q, filter, searching]);

  const projectTitle = (p: string) => facets?.projects.find((x) => x.path === p)?.title ?? p.replace(/^.*\//, "").replace(/\.md$/, "");
  const chips: { label: string; clear: () => void }[] = [
    ...filter.types.map((t) => ({ label: `type: ${t}`, clear: () => setFilter({ ...filter, types: filter.types.filter((x) => x !== t) }) })),
    ...(filter.folder ? [{ label: `in: ${filter.folder}`, clear: () => setFilter({ ...filter, folder: null }) }] : []),
    ...(filter.project ? [{ label: `project: ${projectTitle(filter.project)}`, clear: () => setFilter({ ...filter, project: null }) }] : []),
    ...filter.tags.map((t) => ({ label: `#${t}`, clear: () => setFilter({ ...filter, tags: filter.tags.filter((x) => x !== t) }) })),
    ...(filter.modified_after !== null
      ? [{ label: `modified: ${MODIFIED.find((m) => m.key === modifiedKey)?.label.toLowerCase() ?? "recently"}`, clear: () => setFilter({ ...filter, modified_after: null }) }]
      : []),
  ];
  const addTag = () => {
    const t = tagDraft.trim().replace(/^#/, "");
    if (t && !filter.tags.includes(t)) setFilter({ ...filter, tags: [...filter.tags, t] });
    setTagDraft("");
  };

  return (
    <div className="panel">
      <div className="panel-head">
        <span>Search</span>
        <button
          className={`small${showFilters ? " on" : ""}`}
          aria-pressed={showFilters}
          aria-expanded={showFilters}
          onClick={() => setShowFilters((v) => !v)}
          title="Filter by type, folder, project, tag or date"
        >
          Filters{active > 0 ? ` (${active})` : ""}
        </button>
      </div>
      <input
        className="search-input"
        autoFocus
        aria-label="Search notes"
        placeholder="Search… (#tag, type:decision, in:Folder)"
        value={q}
        onChange={(e) => setQ(e.target.value)}
      />
      {showFilters && (
        <div className="search-filters" role="group" aria-label="Search filters">
          {!facets ? (
            <p className="muted">Loading…</p>
          ) : (
            <>
              <label>
                <span>Type</span>
                <select aria-label="Filter by type" value="" onChange={(e) => e.target.value && setFilter({ ...filter, types: [...filter.types, e.target.value] })}>
                  <option value="">Any type</option>
                  {facets.types
                    .filter((t) => !filter.types.includes(t.value))
                    .map((t) => (
                      <option key={t.value} value={t.value}>
                        {t.value} ({t.count})
                      </option>
                    ))}
                </select>
              </label>
              <label>
                <span>Folder</span>
                <select aria-label="Filter by folder" value={filter.folder ?? ""} onChange={(e) => setFilter({ ...filter, folder: e.target.value || null })}>
                  <option value="">Anywhere</option>
                  {facets.folders.map((f) => (
                    <option key={f} value={f}>
                      {f}
                    </option>
                  ))}
                </select>
              </label>
              {facets.projects.length > 0 && (
                <label>
                  <span>Project</span>
                  <select aria-label="Filter by project" value={filter.project ?? ""} onChange={(e) => setFilter({ ...filter, project: e.target.value || null })}>
                    <option value="">Any project</option>
                    {facets.projects.map((p) => (
                      <option key={p.path} value={p.path}>
                        {p.title}
                      </option>
                    ))}
                  </select>
                </label>
              )}
              {facets.tags.length > 0 && (
                <label>
                  <span>Tag</span>
                  <input
                    list="search-tag-options"
                    aria-label="Filter by tag"
                    placeholder="Type a tag, Enter"
                    value={tagDraft}
                    onChange={(e) => {
                      const v = e.target.value;
                      // picking from the suggestion list adds the tag immediately
                      if (facets.tags.some((t) => t.value === v.replace(/^#/, "").toLowerCase()) && v.length > tagDraft.length + 1) {
                        const t = v.replace(/^#/, "");
                        if (!filter.tags.includes(t)) setFilter({ ...filter, tags: [...filter.tags, t] });
                        setTagDraft("");
                      } else setTagDraft(v);
                    }}
                    onKeyDown={(e) => e.key === "Enter" && (e.preventDefault(), addTag())}
                  />
                  <datalist id="search-tag-options">
                    {facets.tags.map((t) => (
                      <option key={t.value} value={t.value}>
                        {t.count} notes
                      </option>
                    ))}
                  </datalist>
                </label>
              )}
              <label>
                <span>Modified</span>
                <select
                  aria-label="Filter by modification date"
                  value={modifiedKey}
                  onChange={(e) => {
                    const m = MODIFIED.find((x) => x.key === e.target.value)!;
                    setFilter({ ...filter, modified_after: m.days === null ? null : daysAgo(m.days) });
                  }}
                >
                  {MODIFIED.map((m) => (
                    <option key={m.key} value={m.key}>
                      {m.label}
                    </option>
                  ))}
                </select>
              </label>
            </>
          )}
        </div>
      )}
      {chips.length > 0 && (
        <div className="chips" aria-label="Active filters">
          {chips.map((c) => (
            <button key={c.label} className="chip" onClick={c.clear} title="Remove this filter">
              {c.label} <span aria-hidden>×</span>
            </button>
          ))}
          {chips.length > 1 && (
            <button className="link" onClick={() => setFilter(EMPTY_FILTER)}>
              Clear all
            </button>
          )}
        </div>
      )}
      {error && <p className="empty">{error}</p>}
      {searching && results.length === 0 && !error && <p className="empty">No matches.</p>}
      {results.length > 0 && <p className="muted result-count">{results.length === 50 ? "50+ results" : `${results.length} result${results.length === 1 ? "" : "s"}`}</p>}
      <ul className="results">
        {results.map((r) => (
          <li key={r.path}>
            <button className="result" onClick={() => openNote(r.path)}>
              <span className="result-title">
                {r.title}
                {r.note_type && r.note_type !== "note" && <span className="type-badge">{r.note_type}</span>}
              </span>
              <span className="result-path">
                {r.path}
                {r.mtime ? ` · ${relativeTime(r.mtime)}` : ""}
              </span>
              {r.snippet && <Snippet text={r.snippet} />}
            </button>
          </li>
        ))}
      </ul>
    </div>
  );
}
