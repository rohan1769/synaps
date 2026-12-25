// In-memory stand-in for the Rust backend, typed against the generated `commands` object:
// adding a command in Rust without a fake here fails the TypeScript check.

import type { commands as RealCommands } from "../bindings";
import type { SearchFilterInput_Deserialize } from "../bindings";

type Commands = typeof RealCommands;
type Listener = (e: { payload: unknown }) => void;

export interface FakeOptions {
  vaultOpen?: boolean;
  recent?: { name: string; root: string; opened_at: number }[];
  files?: Record<string, string>;
  /** Make openVault fail (e.g. a recent vault that no longer exists). */
  openVaultFails?: boolean;
  /** Start with no templates (default: one "Meeting" template with a prompt). */
  noTemplates?: boolean;
  /** Home overview with nothing due (fresh vault). */
  homeEmpty?: boolean;
  /** Google Drive: "signed_out" (default), "on" (signed in, syncing, one conflict), "paused" (mass-delete guard), "unconfigured". */
  sync?: "signed_out" | "on" | "paused" | "unconfigured";
  /** The Drive import never finishes (the user is still choosing files in the browser). */
  importWaits?: boolean;
  /** Running as a Linux AppImage that isn't in the app menu yet (shows the "Add to app menu" offer). */
  appImage?: boolean;
  /** A newer release is available (shows the update card once checked). */
  update?: boolean;
}

const hashOf = (s: string) => {
  let h = 5381;
  for (let i = 0; i < s.length; i++) h = ((h << 5) + h + s.charCodeAt(i)) | 0;
  return (h >>> 0).toString(16).padStart(64, "0");
};

export function createFakeBackend(opts: FakeOptions = {}) {
  const files = new Map<string, string>(
    Object.entries(
      opts.files ?? {
        "Projects/Alpha.md": "---\ntype: project\n---\n# Alpha\nSee [[Beta]] and ![[pic.png]].\n- [ ] do it\n",
        "Beta.md": "# Beta\nBack to [[Alpha]].\n",
        "Inbox/2026-11-29 0900 an idea.md": "---\ntype: inbox\ncaptured: \"2026-11-29T09:00:00+05:30\"\ncapture_kind: thought\n---\nAn idea\n",
        "Attachments/pic.png": "PNG",
      },
    ),
  );
  // templates live outside the file listing (like .synapse/templates in a real vault)
  const templates = new Map<string, string>(opts.noTemplates ? [] : [[".synapse/templates/Meeting.md", "# {{title}}\nWith {{prompt:Attendees|team}}\n"]]);
  const promptsOf = (t: string) => [...t.matchAll(/\{\{prompt:([^}|]+)(?:\|([^}]*))?\}\}/g)].map((m) => ({ question: m[1], default: m[2] ?? null }));
  let vaultOpen = opts.vaultOpen ?? true;
  const calls: string[] = [];
  const listeners = new Map<string, Set<Listener>>();
  const vault = () => ({
    id: "01TESTVAULT0000000000000000",
    name: "Test vault",
    root: "/tmp/test-vault",
    notes: [...files.keys()].filter((p) => p.endsWith(".md")).length,
    attachments: [...files.keys()].filter((p) => !p.endsWith(".md")).length,
    unresolved_links: 0,
  });
  const err = (kind: string, message: string) => ({ kind, message, current_hash: null });
  const graph = () => ({
    nodes: [
      { id: "Projects/Alpha.md", title: "Alpha", note_type: "project", degree: 1, mtime: Date.now(), project: "Alpha", area: "Eng", folder: "Projects", tags: ["rag"], created: Date.now() - 86400000 },
      { id: "Beta.md", title: "Beta", note_type: "note", degree: 1, mtime: Date.now(), project: "Alpha", area: null, folder: "", tags: [], created: Date.now() },
    ],
    edges: [{ source: "Beta.md", target: "Projects/Alpha.md", kind: "property:project", origin: "explicit" }],
  });
  const decision = (path: string, title: string, status: string, supersedes: string | null, superseded_by: string | null, review_on: string | null = null) => ({
    path,
    title,
    status,
    decided: "2026-11-01",
    review_on,
    project: "Alpha",
    project_path: "Projects/Alpha.md",
    supersedes,
    superseded_by,
    mtime: Date.now(),
  });
  const project = () => ({
    path: "Projects/Alpha.md",
    title: "Alpha",
    status: "active",
    objective: "Ship it",
    area: "Areas/Eng.md",
    start: "2026-11-01",
    target: null,
    notes: 1,
    open_tasks: 1,
    last_activity: Date.now(),
  });
  const need = (path: string) => {
    if (!files.has(path)) throw err("not_found", `${path} not found`);
    return files.get(path)!;
  };
  const stem = (p: string) => p.slice(p.lastIndexOf("/") + 1).replace(/\.md$/, "");
  const track =
    <A extends unknown[], R>(name: string, fn: (...a: A) => R) =>
    async (...a: A): Promise<Awaited<R>> => {
      calls.push(name);
      return await fn(...a);
    };

  const syncMode = opts.sync ?? "signed_out";
  const account = { configured: syncMode !== "unconfigured", email: syncMode === "on" || syncMode === "paused" ? "me@example.com" : null, name: "Me" as string | null };
  const syncStatus = {
    state: syncMode === "paused" ? "paused" : syncMode === "on" ? "idle" : "off",
    enabled: syncMode === "on" || syncMode === "paused",
    account: account.email,
    message: syncMode === "paused" ? "This sync would delete 60 of 100 synced files. Nothing was deleted yet." : null,
    last_synced_ms: syncMode === "on" ? Date.now() - 60_000 : null,
    pause: syncMode === "paused" ? { kind: "mass_delete", deletes: 60, total: 100, message: "This sync would delete 60 of 100 synced files. Nothing was deleted yet." } : null,
    open_conflicts: syncMode === "on" ? 1 : 0,
  };
  const conflicts = [
    { id: 2, kind: "edit_edit", path: "Beta.md", copy_path: "Beta (conflict 2026-12-06 1031 laptop).md", at: Date.now() - 3_600_000, status: "open" },
    { id: 1, kind: "merged", path: "Projects/Alpha.md", copy_path: null, at: Date.now() - 7_200_000, status: "open" },
  ];
  const emitSync = () => listeners.get("sync-status-changed")?.forEach((l) => l({ payload: { ...syncStatus } }));

  const desktopEntry = { available: !!opts.appImage, installed: false };
  const commands: Commands = {
    driveAccount: track("driveAccount", () => ({ ...account })),
    desktopEntryStatus: track("desktopEntryStatus", () => ({ ...desktopEntry })),
    checkUpdate: track("checkUpdate", () => (opts.update ? { version: "0.2.0", current_version: "0.1.0", notes: "Faster graph" } : null)),
    installUpdate: track("installUpdate", () => {
      listeners.get("update-progress")?.forEach((l) => l({ payload: { downloaded: 50, total: 100 } }));
      return null;
    }),
    appVersion: track("appVersion", () => "0.1.0"),
    installDesktopEntry: track("installDesktopEntry", () => {
      desktopEntry.installed = true;
      return { ...desktopEntry };
    }),
    driveSignIn: track("driveSignIn", () => {
      account.email = "me@example.com";
      return { ...account };
    }),
    driveSignOut: track("driveSignOut", () => {
      account.email = null;
      syncStatus.enabled = false;
      syncStatus.state = "off";
      emitSync();
      return { ...account };
    }),
    driveVaults: track("driveVaults", () => {
      if (!account.email) throw err("needs_sign_in", "Sign in to Google Drive first");
      return [
        { folder_id: "f-personal", vault_id: "01PERSONAL0000000000000000", name: "Personal", modified: "2026-12-01T10:00:00.000Z", local_root: null },
        { folder_id: "f-test", vault_id: "01TESTVAULT0000000000000000", name: "Test vault", modified: "2026-12-05T10:00:00.000Z", local_root: "/tmp/test-vault" },
      ];
    }),
    driveLinkVault: track("driveLinkVault", (_folderId: string, _path: string) => {
      vaultOpen = true;
      return vault();
    }),
    driveImport: track("driveImport", (notes: string, attachments: string) => {
      if (opts.importWaits) return new Promise<never>(() => undefined);
      listeners.get("drive-import-progress")?.forEach((l) => l({ payload: { done: 0, total: 5 } }));
      const note = notes ? `${notes}/Trip.md` : "Trip.md";
      files.set(note, "# Trip\n");
      files.set(`${attachments}/Budget.xlsx`, "BIN");
      return [
        { name: "Trip", status: "imported", path: note, message: null },
        { name: "Budget", status: "imported", path: `${attachments}/Budget.xlsx`, message: null },
        { name: "Beta.md", status: "already_here", path: "Beta.md", message: null },
        { name: "synced.md", status: "in_vault", path: null, message: null },
        { name: "Survey", status: "failed", path: null, message: "this kind of Google file can't be exported" },
      ];
    }),
    driveImportCancel: track("driveImportCancel", () => undefined),
    syncStatus: track("syncStatus", () => ({ ...syncStatus })),
    syncSetEnabled: track("syncSetEnabled", (enabled: boolean, _offset: number) => {
      syncStatus.enabled = enabled;
      syncStatus.state = enabled ? "idle" : "off";
      emitSync();
      return { ...syncStatus };
    }),
    syncNow: track("syncNow", (_offset: number) => {
      syncStatus.state = "syncing";
      emitSync();
      return { ...syncStatus };
    }),
    syncConfirmDeletes: track("syncConfirmDeletes", () => null),
    syncConflicts: track("syncConflicts", () => (syncStatus.enabled ? conflicts.map((c) => ({ ...c })) : [])),
    syncSetConflictResolved: track("syncSetConflictResolved", (id: number, resolved: boolean) => {
      const c = conflicts.find((x) => x.id === id);
      if (!c) throw err("not_found", "no such conflict");
      c.status = resolved ? "resolved" : "open";
      return null;
    }),
    openVault: track("openVault", (_path: string, _init: boolean) => {
      if (opts.openVaultFails) throw err("internal", "vault folder is gone");
      vaultOpen = true;
      return vault();
    }),
    currentVault: track("currentVault", () => (vaultOpen ? vault() : null)),
    recentVaults: track("recentVaults", () => opts.recent ?? []),
    listFiles: track("listFiles", () =>
      [...files.keys()].sort().map((path) => ({
        path,
        kind: path.endsWith(".md") ? "markdown" : "attachment",
        note_type: path.endsWith(".md") ? (/type: (\w+)/.exec(files.get(path)!)?.[1] ?? "note") : null,
        title: stem(path),
      })),
    ),
    readNote: track("readNote", (path: string) => ({ path, text: need(path), hash: hashOf(need(path)) })),
    saveNote: track("saveNote", (path: string, text: string, expected: string) => {
      if (hashOf(need(path)) !== expected) throw { kind: "conflict", message: "changed", current_hash: hashOf(need(path)) };
      files.set(path, text);
      return hashOf(text);
    }),
    createNote: track("createNote", (path: string, text: string) => {
      if (files.has(path)) throw err("exists", `${path} already exists`);
      files.set(path, text);
      return { path, text, hash: hashOf(text) };
    }),
    search: track("search", (q: string, filter: SearchFilterInput_Deserialize) =>
      [...files.entries()]
        .filter(([p, t]) => p.endsWith(".md") && t.toLowerCase().includes(q.toLowerCase()))
        .filter(([p, t]) => (!filter.folder || p.startsWith(`${filter.folder}/`)) && filter.tags.every((tag) => t.includes(`#${tag}`)))
        .map(([path]) => ({ path, title: stem(path), snippet: q ? `…\u0002${q}\u0003…` : "", note_type: path.startsWith("Projects/") ? "project" : null, mtime: Date.now() - 3_600_000 })),
    ),
    searchFacets: track("searchFacets", () => ({
      types: [
        { value: "note", count: 3 },
        { value: "project", count: 1 },
      ],
      folders: ["Projects"],
      projects: [{ path: "Projects/Alpha.md", title: "Alpha" }],
      tags: [{ value: "rag", count: 2 }],
    })),
    backlinks: track("backlinks", (path: string) =>
      [...files.entries()]
        .filter(([p, t]) => p !== path && t.includes(`[[${stem(path)}]]`))
        .map(([from]) => ({ from, line: 1, kind: "wiki", property: null })),
    ),
    resolveLink: track("resolveLink", (_from: string, target: string) => [...files.keys()].find((p) => stem(p) === target || p.endsWith(`/${target}`) || p === target) ?? null),
    planRename: track("planRename", (from: string, to: string) => {
      need(from);
      if (files.has(to)) throw err("exists", `${to} already exists`);
      return { from, to, edits: [{ path: "Beta.md", links: 1 }], total_links: 1 };
    }),
    applyRename: track("applyRename", (from: string, to: string) => {
      files.set(to, need(from));
      files.delete(from);
      return { updated: ["Beta.md"], failed: [] };
    }),
    deleteFile: track("deleteFile", (path: string, _h: string | null) => {
      need(path);
      files.delete(path);
      return null;
    }),
    fileHistory: track("fileHistory", (_path: string) => [{ hash: hashOf("old"), at: Date.now() - 60_000, reason: "overwrite", size: 120 }]),
    historyVersion: track("historyVersion", (_hash: string) => "# Old version\n"),
    restoreVersion: track("restoreVersion", (path: string, _hash: string) => {
      files.set(path, "# Old version\n");
      return hashOf("# Old version\n");
    }),
    saveAttachment: track("saveAttachment", (folder: string, name: string, _b64: string) => {
      files.set(`${folder}/${name}`, "BIN");
      return { path: `${folder}/${name}`, link: name };
    }),
    importAttachment: track("importAttachment", (folder: string, src: string) => {
      const name = src.slice(src.lastIndexOf("/") + 1);
      files.set(`${folder}/${name}`, "BIN");
      return { path: `${folder}/${name}`, link: name };
    }),
    readImage: track("readImage", (_path: string) => "data:image/png;base64,iVBORw0KGgo="),
    capture: track("capture", (text: string, now: { date: string }, _src: string | null) => {
      const path = `Inbox/${now.date} capture.md`;
      files.set(path, `---\ntype: inbox\n---\n${text}\n`);
      return { path, spooled: false };
    }),
    hideCapture: track("hideCapture", () => undefined),
    captureOnTop: track("captureOnTop", (_on: boolean) => undefined),
    inboxItems: track("inboxItems", () =>
      [...files.entries()]
        .filter(([p]) => p.startsWith("Inbox/"))
        .map(([path, t]) => ({ path, captured: "2026-11-29T09:00:00+05:30", kind: "thought", source: null, preview: t.split("---\n").pop()!.trim() })),
    ),
    inboxToTask: track("inboxToTask", (path: string, now: { date: string }) => {
      files.delete(path);
      return `Journal/Daily/2026/${now.date}.md`;
    }),
    inboxMerge: track("inboxMerge", (path: string, _t: string, _now: unknown) => {
      files.delete(path);
      return null;
    }),
    inboxMove: track("inboxMove", (path: string, folder: string) => {
      const to = `${folder}/${path.slice(path.lastIndexOf("/") + 1)}`;
      files.set(to, need(path));
      files.delete(path);
      return to;
    }),
    inboxArchive: track("inboxArchive", (path: string, _now: unknown) => {
      files.delete(path);
      return `Archive/Inbox/${path}`;
    }),
    openDaily: track("openDaily", (day: { date: string; weekday: string }) => {
      const path = `Journal/Daily/${day.date.slice(0, 4)}/${day.date}.md`;
      if (!files.has(path)) files.set(path, `---\ntype: daily\n---\n# ${day.date} · ${day.weekday}\n`);
      return path;
    }),
    pasteClipboardImage: track("pasteClipboardImage", (_f: string, _n: string) => null),
    listProjects: track("listProjects", () => [project()]),
    projectPage: track("projectPage", (path: string) => {
      need(path);
      return {
        project: project(),
        members: [{ path: "Beta.md", title: "Beta", note_type: "note", mtime: Date.now(), via: "property" }],
        tasks: [{ path: "Projects/Alpha.md", line: 6, status: "todo", text: "do it", due: "2026-12-01", priority: null }],
        decisions: [{ path: "Decisions/Use X.md", title: "Use X", note_type: "decision", mtime: Date.now(), via: "property" }],
      };
    }),
    listAreas: track("listAreas", () => [
      { path: "Areas/Eng.md", title: "Eng", status: "active", projects: [project()], notes: [{ path: "Beta.md", title: "Beta", note_type: null, mtime: Date.now(), via: "property" }], last_activity: Date.now() },
    ]),
    createProject: track("createProject", (name: string, _o: string, _a: string | null, _s: string, _n: unknown) => {
      const path = `Projects/${name}/${name}.md`;
      files.set(path, `---\ntype: project\n---\n# ${name}\n`);
      return path;
    }),
    createArea: track("createArea", (name: string, _d: string) => {
      files.set(`Areas/${name}.md`, "---\ntype: area\n---\n");
      return `Areas/${name}.md`;
    }),
    setProjectStatus: track("setProjectStatus", (_p: string, _s: string, _n: unknown) => null),
    graphGlobal: track("graphGlobal", (_t: string[], _o: boolean, _a: boolean) => graph()),
    graphLocal: track("graphLocal", (_c: string, _d: number) => graph()),
    renderNote: track("renderNote", (path: string) => ({
      html: `<h1 data-sourcepos="1:1-1:7">${stem(path)}</h1><ul><li class="task-list-item" data-sourcepos="2:1-2:12"><input type="checkbox" class="task-list-item-checkbox" disabled="" /> do it</li></ul><p><a href="Beta" data-wikilink="true">Beta</a> <a href="https://example.com">ext</a></p>`,
      body_start_line: 4,
      hash: hashOf(need(path)),
      properties: [{ key: "type", value_json: JSON.stringify("project") }],
    })),
    toggleTaskAt: track("toggleTaskAt", (_p: string, _l: number, _d: boolean, _t: string, _h: string) => hashOf("y")),
    listDecisions: track("listDecisions", () => [decision("Decisions/Old.md", "Old way", "superseded", null, "Decisions/Use X.md"), decision("Decisions/Use X.md", "Use X", "accepted", "Decisions/Old.md", null, "2020-01-01")]),
    decisionChain: track("decisionChain", (_p: string) => [decision("Decisions/Old.md", "Old way", "superseded", null, "Decisions/Use X.md"), decision("Decisions/Use X.md", "Use X", "accepted", "Decisions/Old.md", null)]),
    createDecision: track("createDecision", (title: string, _p: string | null, _s: string, _n: unknown) => {
      files.set(`Decisions/${title}.md`, "---\ntype: decision\n---\n");
      return `Decisions/${title}.md`;
    }),
    setDecisionStatus: track("setDecisionStatus", (_p: string, _s: string, _n: unknown) => null),
    supersedeDecision: track("supersedeDecision", (_p: string, title: string, _n: unknown) => {
      files.set(`Decisions/${title}.md`, "---\ntype: decision\n---\n");
      return `Decisions/${title}.md`;
    }),
    listTasks: track("listTasks", (_includeDone: boolean) => [
      { path: "Projects/Alpha.md", line: 6, status: "todo", text: "do it", due: "2020-01-01", scheduled: null, priority: "high", recurrence: null, project: "Alpha", project_path: "Projects/Alpha.md", projects: [{ path: "Projects/Alpha.md", title: "Alpha" }, { path: "Beta.md", title: "Beta" }] },
      { path: "Beta.md", line: 3, status: "todo", text: "someday", due: null, scheduled: null, priority: null, recurrence: "every week", project: null, project_path: null, projects: [] },
    ]),
    listTemplates: track("listTemplates", () =>
      [...templates.entries()].map(([path, t]) => ({ path, name: stem(path), source: "synapse", prompts: promptsOf(t) })),
    ),
    createFromTemplate: track("createFromTemplate", (template: string, folder: string, title: string, answers: { question: string; value: string }[], _now: unknown) => {
      const path = `${folder ? `${folder}/` : ""}${title}.md`;
      if (files.has(path)) throw err("exists", `${path} already exists`);
      let text = (templates.get(template) ?? "").replaceAll("{{title}}", title);
      for (const a of answers) text = text.replace(new RegExp(`\\{\\{prompt:${a.question}[^}]*\\}\\}`, "g"), a.value);
      files.set(path, text);
      return path;
    }),
    createTemplate: track("createTemplate", (name: string) => {
      const path = `.synapse/templates/${name}.md`;
      templates.set(path, "# {{title}}\n");
      files.set(path, "# {{title}}\n"); // so the editor can open it
      return path;
    }),
    addStarterTemplates: track("addStarterTemplates", () => {
      const added = ["Meeting", "Resource"].map((n) => `.synapse/templates/${n}.md`).filter((p) => !templates.has(p));
      added.forEach((p) => templates.set(p, "# {{title}}\n"));
      return added;
    }),
    journalActivity: track("journalActivity", (start: string, end: string, _s: number | null, _e: number | null) => {
      const inRange = (d: string) => d >= start && d <= end;
      const daily = [...files.keys()]
        .map((p) => /^Journal\/Daily\/\d{4}\/(\d{4}-\d{2}-\d{2})\.md$/.exec(p))
        .filter((m): m is RegExpExecArray => !!m && inRange(m[1]))
        .map((m) => ({ date: m[1], path: m[0] }));
      const day = start <= end ? end.slice(0, 8) + "15" : start; // mid-range sample day
      const today = new Date();
      const todayKey = `${today.getFullYear()}-${String(today.getMonth() + 1).padStart(2, "0")}-${String(today.getDate()).padStart(2, "0")}`;
      const sample = inRange(todayKey) ? todayKey : inRange(day) ? day : start;
      return {
        daily,
        created: [{ path: "Beta.md", title: "Beta", note_type: null, date: sample, mtime: Date.now() }],
        edited: [{ path: "Projects/Alpha.md", title: "Alpha", note_type: "project", date: "", mtime: Date.now() }],
        tasks_done: [{ path: "Projects/Alpha.md", line: 6, text: "shipped it", done: sample }],
        truncated: false,
      };
    }),
    onThisDay: track("onThisDay", (date: string) => [{ path: "Beta.md", title: "Beta", note_type: null, date: `${Number(date.slice(0, 4)) - 1}${date.slice(4)}`, mtime: null }]),
    listResources: track("listResources", () => [
      { path: "Resources/Databases/Qdrant.md", title: "Qdrant", note_type: "resource", topic: "Databases", tags: ["vectors"], source: "https://qdrant.tech", mtime: Date.now() },
      { path: "Ideas/Zettel.md", title: "Zettelkasten", note_type: "concept", topic: "", tags: [], source: null, mtime: null },
    ]),
    archiveOverview: track("archiveOverview", () => ({
      projects: [{ ...project(), path: "Archive/Old.md", title: "Old", status: "completed" }],
      areas: [{ path: "Areas/Gone.md", title: "Gone", status: "inactive" }],
      notes: [{ path: "Archive/2025/note.md", title: "note", note_type: null, group: "2025", mtime: null }],
    })),
    projectTimeline: track("projectTimeline", (path: string) => [
      { kind: "log", date: "2026-11-02", mtime: null, text: "status: planned → active", path, line: 9 },
      { kind: "edited", date: "", mtime: Date.now(), text: "Beta", path: "Beta.md", line: null },
      { kind: "task_done", date: "2026-11-01", mtime: null, text: "write spec", path, line: 6 },
    ]),
    homeOverview: track("homeOverview", (today: string) => {
      const task = (text: string, due: string, line: number) => ({ path: "Projects/Alpha.md", line, status: "todo", text, due, scheduled: null, priority: null, recurrence: null, project: "Alpha", project_path: "Projects/Alpha.md", projects: [{ path: "Projects/Alpha.md", title: "Alpha" }] });
      const empty = !!opts.homeEmpty;
      return {
        today,
        daily_path: `Journal/Daily/${today.slice(0, 4)}/${today}.md`,
        daily_exists: files.has(`Journal/Daily/${today.slice(0, 4)}/${today}.md`),
        inbox_count: empty ? 0 : 2,
        overdue: empty ? [] : [task("late thing", "2020-01-01", 6)],
        overdue_total: empty ? 0 : 1,
        due_today: empty ? [] : [task("today thing", today, 7)],
        due_today_total: empty ? 0 : 1,
        upcoming: empty ? [] : [task("soon thing", "2999-01-01", 8)],
        upcoming_total: empty ? 0 : 12,
        decisions: empty ? [] : [decision("Decisions/Use X.md", "Use X", "accepted", null, null, "2020-01-01")],
        active_projects: empty ? [] : [project()],
        active_projects_total: empty ? 0 : 9,
        recent: empty ? [] : [{ path: "Beta.md", title: "Beta", note_type: null, mtime: Date.now() - 60_000 }],
      };
    }),
    setTaskDone: track("setTaskDone", (_p: string, _l: number, _t: string, _d: boolean, _today: string) => hashOf("x")),
    toggleTaskLine: track("toggleTaskLine", (line: string, done: boolean, _today: string) => line.replace(/\[.\]/, done ? "[x]" : "[ ]")),
    parseProperties: track("parseProperties", (text: string) => {
      const m = /^---\n([\s\S]*?)\n---/.exec(text);
      const properties = (m?.[1] ?? "")
        .split("\n")
        .filter((l) => l.includes(":") && !l.startsWith(" "))
        .map((l) => ({ key: l.split(":")[0], value_json: JSON.stringify(l.slice(l.indexOf(":") + 1).trim()) }));
      return { properties, error: null };
    }),
    editProperty: track("editProperty", (text: string, key: string, value: string | null) =>
      value === null ? text.replace(new RegExp(`^${key}:.*\n`, "m"), "") : text.replace(/^---\n/, `---\n${key}: ${JSON.parse(value)}\n`),
    ),
  } satisfies Commands;

  const events = {
    updateProgress: {
      listen: async (cb: Listener) => {
        const set = listeners.get("update-progress") ?? new Set();
        set.add(cb);
        listeners.set("update-progress", set);
        return () => set.delete(cb);
      },
    },
    driveImportProgress: {
      listen: async (cb: Listener) => {
        const set = listeners.get("drive-import-progress") ?? new Set();
        set.add(cb);
        listeners.set("drive-import-progress", set);
        return () => set.delete(cb);
      },
    },
    syncStatusChanged: {
      listen: async (cb: Listener) => {
        const set = listeners.get("sync-status-changed") ?? new Set();
        set.add(cb);
        listeners.set("sync-status-changed", set);
        return () => set.delete(cb);
      },
    },
    vaultChanged: {
      listen: async (cb: Listener) => {
        const set = listeners.get("vault-changed") ?? new Set();
        set.add(cb);
        listeners.set("vault-changed", set);
        return () => set.delete(cb);
      },
      emit: async (payload: unknown) => listeners.get("vault-changed")?.forEach((l) => l({ payload })),
    },
  };

  return { commands, events, files, calls };
}

export type FakeBackend = ReturnType<typeof createFakeBackend>;
