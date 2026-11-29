import { describe, expect, it } from "vitest";
import { fuzzyScore } from "../components/Modal";
import { summarize } from "../diagnostics";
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
