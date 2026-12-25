// "No dead buttons" gate (CLAUDE.md rule 9, M1 gap G1).
// For every screen, click every enabled button, each on a fresh app instance, and fail if a click
// throws, logs an error, rejects a promise, or does nothing at all (no DOM change and no backend call).

import { act, cleanup, fireEvent, render } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createFakeBackend, type FakeBackend, type FakeOptions } from "./fakeBackend";

declare global {
  // eslint-disable-next-line no-var
  var __fake: FakeBackend;
}

vi.mock("../bindings", () => ({
  get commands() {
    return globalThis.__fake.commands;
  },
  get events() {
    return globalThis.__fake.events;
  },
}));
vi.mock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
vi.mock("@tauri-apps/api/webview", () => ({ getCurrentWebview: () => ({ onDragDropEvent: async () => () => {} }) }));
vi.mock("@tauri-apps/plugin-opener", () => ({
  openUrl: async () => void globalThis.__fake.calls.push("opener.openUrl"),
}));
vi.mock("@tauri-apps/plugin-dialog", () => ({
  open: async () => {
    globalThis.__fake.calls.push("dialog.open"); // the native picker opened (user cancelled)
    return null;
  },
}));

// The WebGL canvas can't run in jsdom; WebGL scenarios render this stand-in so the controls
// that only exist with WebGL (time-lapse, display panel, right-panel graph tab) are crawled too.
vi.mock("../graph/GraphCanvas", () => ({
  GraphCanvas: (p: { data: { nodes: unknown[] } }) => <div className="graph-canvas" data-nodes={p.data.nodes.length} />,
}));
const realGetContext = HTMLCanvasElement.prototype.getContext;

const settle = async (ms = 30) => {
  for (let i = 0; i < 4; i++) await act(async () => void (await new Promise((r) => setTimeout(r, ms))));
};

interface Scenario {
  name: string;
  fake: FakeOptions;
  /** Pretend WebGL is available (graph canvas replaced by a stand-in). */
  webgl?: boolean;
  /** Bring the freshly rendered app into the screen under test. */
  enter?: (store: typeof import("../store")) => Promise<void> | void;
}

const SCENARIOS: Scenario[] = [
  { name: "welcome (no vault)", fake: { vaultOpen: false, recent: [] } },
  { name: "welcome, Drive not configured", fake: { vaultOpen: false, recent: [], sync: "unconfigured" } },
  {
    name: "welcome, running as an AppImage (app menu offer)",
    fake: { vaultOpen: false, recent: [], appImage: true },
    enter: async () => {
      await settle();
      if (!document.body.textContent?.includes("Add Synapse to your app menu?")) throw new Error("no app menu offer");
    },
  },
  {
    name: "welcome, Drive vaults listed",
    fake: { vaultOpen: false, recent: [], sync: "on" },
    enter: async () => {
      await settle();
      const b = [...document.querySelectorAll<HTMLButtonElement>("button")].find((x) => x.textContent === "Link a vault from Google Drive…");
      if (!b) throw new Error("no link button");
      await act(async () => void fireEvent.click(b));
    },
  },
  {
    name: "welcome with recent vaults",
    // currentVault=null and auto-open fails → stays on welcome with the recent list
    fake: { vaultOpen: false, recent: [{ name: "Old", root: "/nonexistent", opened_at: 1 }], openVaultFails: true },
  },
  { name: "workspace, no note open", fake: {} },
  {
    name: "update available (update card)",
    fake: { update: true },
    enter: async () => {
      const { useUpdates } = await import("../updates");
      await act(async () => void (await useUpdates.getState().check()));
      await settle();
      if (!document.body.textContent?.includes("Synapse 0.2.0 is available")) throw new Error("no update card");
    },
  },
  {
    name: "workspace, note open",
    fake: {},
    enter: async ({ useApp }) => {
      await act(async () => useApp.getState().openNote("Projects/Alpha.md"));
    },
  },
  {
    name: "home (nothing due, empty inbox)",
    fake: { homeEmpty: true },
  },
  {
    name: "search with filters open",
    fake: {},
    enter: async ({ useApp }) => {
      await act(async () => useApp.getState().setSidebar("search"));
      await act(async () => useApp.getState().setSearch("a", { types: ["note"], folder: "Projects", project: null, tags: ["rag"], modified_after: null, modified_before: null }));
      await settle();
      const f = [...document.querySelectorAll<HTMLButtonElement>("button")].find((b) => b.textContent?.startsWith("Filters"));
      if (f && f.getAttribute("aria-pressed") !== "true") await act(async () => void fireEvent.click(f));
    },
  },
  {
    name: "new note from template",
    fake: {},
    enter: async ({ useApp }) => {
      await act(async () => useApp.getState().setSidebar("files"));
      await settle();
      const b = [...document.querySelectorAll<HTMLButtonElement>("button")].find((x) => x.textContent === "Template…");
      if (!b) throw new Error("no Template… button");
      await act(async () => void fireEvent.click(b));
      await settle();
      const title = document.querySelector<HTMLInputElement>('[aria-modal="true"] input[placeholder="Note title"]');
      if (!title) throw new Error("template form not shown");
      await act(async () => void fireEvent.change(title, { target: { value: "Standup" } }));
    },
  },
  {
    name: "templates: none yet",
    fake: { noTemplates: true },
    enter: async ({ useApp }) => {
      await act(async () => useApp.getState().setSidebar("files"));
      await settle();
      const b = [...document.querySelectorAll<HTMLButtonElement>("button")].find((x) => x.textContent === "Template…");
      await act(async () => void fireEvent.click(b!));
    },
  },
  ...(["day", "week", "month"] as const).map((m) => ({
    name: `journal (${m})`,
    fake: { files: { "Journal/Daily/2026/2026-11-28.md": "# 2026-11-28\n- [x] done ✅ 2026-11-28\n", "Beta.md": "# Beta\n", "Projects/Alpha.md": "---\ntype: project\n---\n# Alpha\n" } },
    enter: async ({ useApp }: typeof import("../store")) => {
      localStorage.setItem("synapse.journalMode", m);
      await act(async () => useApp.getState().setMainView("journal"));
    },
  })),
  ...(["signed_out", "on", "paused", "unconfigured"] as const).map((m) => ({
    name: `sync (${m})`,
    fake: { sync: m },
    enter: async ({ useApp }: typeof import("../store")) => void (await act(async () => useApp.getState().setMainView("sync"))),
  })),
  { name: "import from Drive", fake: { sync: "signed_out" }, enter: openDriveImport },
  { name: "import from Drive, waiting for the browser", fake: { sync: "on", importWaits: true }, enter: (s) => openDriveImport(s).then(chooseFiles) },
  { name: "import from Drive, results", fake: { sync: "on" }, enter: (s) => openDriveImport(s).then(chooseFiles) },
  { name: "resources", fake: {}, enter: async ({ useApp }) => void (await act(async () => useApp.getState().setMainView("resources"))) },
  { name: "archive", fake: {}, enter: async ({ useApp }) => void (await act(async () => useApp.getState().setMainView("archive"))) },
  {
    name: "search everywhere",
    fake: {},
    enter: async () => {
      await act(async () => void fireEvent.keyDown(window, { key: "k", ctrlKey: true }));
      await settle();
      const input = document.querySelector<HTMLInputElement>('input[aria-label="Search everywhere"]');
      if (!input) throw new Error("search everywhere did not open");
      await act(async () => void fireEvent.change(input, { target: { value: "a" } }));
      await settle(60);
      if (!document.querySelector(".palette-section")) throw new Error("no grouped results");
    },
  },
  {
    name: "inbox",
    fake: {},
    enter: async ({ useApp }) => {
      await act(async () => useApp.getState().setMainView("inbox"));
    },
  },
  {
    name: "graph (list fallback without WebGL)",
    fake: {},
    enter: async ({ useApp }) => {
      await act(async () => useApp.getState().openGraph(null));
      await settle();
      const first = document.querySelector<HTMLButtonElement>(".graph-fallback .row-button");
      if (first) await act(async () => void fireEvent.click(first)); // select a node so its panel is crawled too
    },
  },
  {
    name: "graph with WebGL (time-lapse, display panel)",
    fake: {},
    webgl: true,
    enter: async ({ useApp }) => {
      await act(async () => useApp.getState().openGraph(null));
      await settle();
      const tl = [...document.querySelectorAll<HTMLButtonElement>("button")].find((b) => b.textContent === "Time-lapse");
      if (!tl) throw new Error("no Time-lapse button");
      await act(async () => void fireEvent.click(tl)); // open the time-lapse bar so its controls are crawled
    },
  },
  {
    name: "note with WebGL (right panel graph tab)",
    fake: {},
    webgl: true,
    enter: async ({ useApp }) => {
      await act(async () => useApp.getState().openNote("Projects/Alpha.md"));
    },
  },
  {
    name: "graph path mode",
    fake: {},
    enter: async ({ useApp }) => {
      await act(async () => useApp.getState().openGraph(null));
      await settle();
      const rows = () => [...document.querySelectorAll<HTMLButtonElement>(".graph-fallback .row-button")];
      await act(async () => void fireEvent.click(rows()[0]));
      const start = [...document.querySelectorAll<HTMLButtonElement>("button")].find((b) => b.textContent === "Path from here…");
      if (!start) throw new Error("no Path button");
      await act(async () => void fireEvent.click(start));
      await act(async () => void fireEvent.click(rows()[1]));
      const banner = document.querySelector(".path-banner")?.textContent ?? "";
      if (!banner.includes("Path found")) throw new Error(`path not found: ${banner}`);
      if (!document.querySelector(".path-steps")) throw new Error("no path steps");
    },
  },
  {
    name: "decisions",
    fake: {},
    enter: async ({ useApp }) => {
      await act(async () => useApp.getState().setMainView("decisions"));
    },
  },
  {
    name: "tasks",
    fake: {},
    enter: async ({ useApp }) => {
      await act(async () => useApp.getState().setMainView("tasks"));
    },
  },
  {
    name: "projects list",
    fake: {},
    enter: async ({ useApp }) => {
      await act(async () => useApp.getState().setMainView("projects"));
    },
  },
  {
    name: "project page",
    fake: {},
    enter: async ({ useApp }) => {
      await act(async () => useApp.getState().openProject("Projects/Alpha.md"));
    },
  },
  {
    name: "areas",
    fake: {},
    enter: async ({ useApp }) => {
      await act(async () => useApp.getState().setMainView("areas"));
    },
  },
  {
    name: "note in reading mode",
    fake: {},
    enter: async ({ useApp }) => {
      localStorage.setItem("synapse.mode", "read");
      await act(async () => useApp.getState().openNote("Projects/Alpha.md"));
    },
  },
  {
    name: "note with properties panel",
    fake: {},
    enter: async ({ useApp }) => {
      localStorage.setItem("synapse.mode", "edit");
      localStorage.setItem("synapse.propsOpen", "1");
      await act(async () => useApp.getState().openNote("Projects/Alpha.md"));
    },
  },
  {
    name: "command palette",
    fake: {},
    enter: async () => {
      await act(async () => void fireEvent.keyDown(window, { key: "p", ctrlKey: true }));
    },
  },
  {
    name: "search sidebar with results",
    fake: {},
    enter: async ({ useApp }) => {
      await act(async () => useApp.getState().setSidebar("search"));
      await settle();
      const input = document.querySelector<HTMLInputElement>(".search-input");
      if (input) await act(async () => void fireEvent.change(input, { target: { value: "alpha" } }));
      await settle(200);
    },
  },
];

function clickButton(label: string) {
  const b = [...document.querySelectorAll<HTMLButtonElement>("button")].find((x) => x.textContent === label);
  if (!b) throw new Error(`no "${label}" button`);
  return act(async () => void fireEvent.click(b));
}

async function openDriveImport({ useApp }: typeof import("../store")) {
  await act(async () => useApp.getState().setMainView("sync"));
  await settle();
  await clickButton("Import from Google Drive…");
  await settle();
}

const chooseFiles = async () => {
  await clickButton("Choose files…");
  await settle();
};

async function mount(s: Scenario) {
  vi.resetModules(); // fresh store and launch state per instance
  localStorage.clear(); // UI preferences persist between runs; each scenario sets what it needs
  globalThis.__fake = createFakeBackend(s.fake);
  HTMLCanvasElement.prototype.getContext = s.webgl ? ((() => ({})) as unknown as typeof realGetContext) : realGetContext;
  const store = await import("../store");
  const { App } = await import("../App");
  render(<App />);
  await settle();
  await s.enter?.(store);
  await settle();
  return store;
}

/**
 * Buttons a user could actually click: enabled, inside the open dialog if there is one (an overlay
 * covers everything else), and not the control for the state that is already current
 * (`aria-pressed=true` / `aria-current`): clicking those is a correct no-op.
 */
const enabledButtons = () => {
  const modal = document.querySelector('[aria-modal="true"]');
  const scope: ParentNode = modal ?? document;
  return [...scope.querySelectorAll<HTMLButtonElement | HTMLInputElement>('button, input[type="checkbox"]')].filter(
    (b) => !b.disabled && b.getAttribute("aria-pressed") !== "true" && !b.hasAttribute("aria-current"),
  );
};

let errors: string[] = [];
const onRejection = (e: unknown) => errors.push(`unhandled rejection: ${String((e as { message?: string })?.message ?? e)}`);

beforeEach(() => {
  errors = [];
  vi.spyOn(console, "error").mockImplementation((...a: unknown[]) => void errors.push(a.map(String).join(" ")));
  process.on("unhandledRejection", onRejection);
});
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  process.off("unhandledRejection", onRejection);
});

describe("import from Google Drive", () => {
  const dialog = () => document.querySelector('[aria-label="Import from Google Drive"]');

  it("reports every outcome and lists the new note", async () => {
    const { useApp } = await mount({ name: "", fake: { sync: "on" }, enter: (s) => openDriveImport(s).then(chooseFiles) });
    const text = dialog()?.textContent ?? "";
    expect(text).toContain("Inbox/Trip.md");
    expect(text).toContain("already here, not copied again");
    expect(text).toContain("1 file is already in this vault's Drive folder. The next sync brings it in");
    expect(text).toContain("Survey: this kind of Google file can't be exported");
    expect(useApp.getState().files.map((f) => f.path)).toContain("Inbox/Trip.md");
    expect(globalThis.__fake.calls).not.toContain("driveImportCancel");
  });

  it("closing the dialog while waiting cancels the import", async () => {
    await mount({ name: "", fake: { sync: "on", importWaits: true }, enter: (s) => openDriveImport(s).then(chooseFiles) });
    expect(dialog()?.textContent).toContain("Choose files in your browser");
    await act(async () => void fireEvent.keyDown(window, { key: "Escape" }));
    await settle();
    expect(dialog()).toBeNull();
    expect(globalThis.__fake.calls).toContain("driveImportCancel");
  });
});

describe("no dead buttons", () => {
  for (const s of SCENARIOS) {
    it(s.name, async () => {
      await mount(s);
      const labels = enabledButtons().map((b) => b.textContent?.trim() || b.title || b.getAttribute("aria-label") || "(unlabelled)");
      expect(labels.length, `${s.name}: expected some buttons`).toBeGreaterThan(0);
      expect(errors, `${s.name}: errors while rendering`).toEqual([]);
      cleanup();

      const dead: string[] = [];
      const broken: string[] = [];
      for (let i = 0; i < labels.length; i++) {
        await mount(s);
        const btn = enabledButtons()[i];
        if (!btn) continue;
        errors = [];
        const before = document.body.innerHTML;
        const callsBefore = globalThis.__fake.calls.length;
        await act(async () => void fireEvent.click(btn));
        await settle();
        const changed = document.body.innerHTML !== before || globalThis.__fake.calls.length > callsBefore;
        if (errors.length) broken.push(`"${labels[i]}": ${errors.join(" | ")}`);
        else if (!changed) dead.push(`"${labels[i]}"`);
        cleanup();
      }
      expect(broken, `${s.name}: buttons that error`).toEqual([]);
      expect(dead, `${s.name}: buttons that do nothing`).toEqual([]);
    });
  }
});
