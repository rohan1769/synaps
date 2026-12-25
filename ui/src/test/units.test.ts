import { describe, expect, it } from "vitest";
import { fuzzyScore } from "../components/Modal";
import { summarize } from "../diagnostics";
import { keys } from "../platform";
import { importFolders } from "../components/DriveImport";
import { syncLabel } from "../components/Sync";
import { DAILY_RE, localDay, localNow } from "../time";

describe("fuzzyScore", () => {
  it("rejects non-subsequences and ranks prefix/word-start matches higher", () => {
    expect(fuzzyScore("xyz", "Alpha")).toBe(-1);
    expect(fuzzyScore("alp", "Alpha")).toBeGreaterThan(fuzzyScore("alp", "Mail parser"));
    expect(fuzzyScore("ps", "Projects/Synapse")).toBeGreaterThan(0);
    expect(fuzzyScore("", "anything")).toBe(0);
  });
});

describe("time helpers", () => {
  it("formats local time with offset", () => {
    const t = localNow(new Date(2026, 0, 5, 7, 3, 9));
    expect(t.date).toBe("2026-01-05");
    expect(t.time).toBe("07:03");
    expect(t.iso).toMatch(/^2026-01-05T07:03:09[+-]\d{2}:\d{2}$/);
    expect(t.weekday.length).toBeGreaterThan(0);
  });
  it("builds a LocalTime for a calendar date", () => {
    expect(localDay("2026-02-28").date).toBe("2026-02-28");
  });
  it("recognises daily note paths only", () => {
    expect(DAILY_RE.exec("Journal/Daily/2026/2026-11-29.md")?.[1]).toBe("2026-11-29");
    expect(DAILY_RE.test("Journal/Daily/2026/notes.md")).toBe(false);
  });
});

describe("diagnostics summary", () => {
  it("counts frames missed at 60 Hz", () => {
    const s = summarize([5, 8, 12, 16, 17, 40]);
    expect(s).toContain("6 keys");
    expect(s).toContain("1 missed frame");
  });
});

describe("syncLabel", () => {
  const st = (state: string, enabled = true) => ({ state, enabled, account: null, message: null, last_synced_ms: null, pause: null, open_conflicts: 0 });
  it("maps engine states to short status-bar labels", () => {
    expect(syncLabel(null)).toEqual({ text: "Sync off", tone: "off" });
    expect(syncLabel(st("idle", false)).tone).toBe("off");
    expect(syncLabel(st("syncing")).tone).toBe("busy");
    expect(syncLabel({ ...st("idle"), last_synced_ms: Date.now() - 10_000 }).text).toBe("Synced just now");
    expect(syncLabel(st("paused")).tone).toBe("warn");
    expect(syncLabel(st("offline")).text).toBe("Offline");
    expect(syncLabel(st("needs_sign_in")).tone).toBe("bad");
  });
});

describe("keys (shortcut labels)", () => {
  it("keeps Ctrl on Windows and Linux and uses Mac symbols on macOS", () => {
    expect(keys("Ctrl+Shift+F", false)).toBe("Ctrl+Shift+F");
    expect(keys("Ctrl+Shift+F", true)).toBe("⌘⇧F");
    expect(keys("Ctrl+Alt+Space", true)).toBe("⌘⌥Space");
    expect(keys("F2", true)).toBe("F2");
  });
});

describe("importFolders", () => {
  it("offers the top level, the Inbox and visible folders, not attachments or hidden ones", () => {
    const paths = ["a.md", "Projects/Synapse/x.md", "Attachments/2026/12/p.png", ".synapse/templates/t.md", "Notes/.x/y.md"];
    expect(importFolders(paths)).toEqual(["", "Inbox", "Notes", "Projects", "Projects/Synapse"]);
  });
});
