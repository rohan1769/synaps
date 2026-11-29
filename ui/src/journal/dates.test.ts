import { describe, expect, it } from "vitest";
import { addDays, dayStartMs, isoWeek, monthGrid, startOfWeek, weekday } from "./dates";

describe("journal dates", () => {
  it("does day arithmetic across month and year ends", () => {
    expect(addDays("2026-12-31", 1)).toBe("2027-01-01");
    expect(addDays("2024-03-01", -1)).toBe("2024-02-29");
    expect(weekday("2026-11-30")).toBe(0); // Monday
    expect(startOfWeek("2026-12-06")).toBe("2026-11-30");
  });

  it("numbers weeks like ISO-8601", () => {
    expect(isoWeek("2026-11-29")).toEqual([2026, 48]);
    expect(isoWeek("2027-01-01")).toEqual([2026, 53]); // Friday → belongs to 2026's last week
    expect(isoWeek("2024-12-30")).toEqual([2025, 1]);
    expect(isoWeek("2021-01-03")).toEqual([2020, 53]);
  });

  it("builds Monday-first month grids that cover the whole month", () => {
    const nov = monthGrid(2026, 10);
    expect(nov[0][0]).toBe("2026-10-26");
    expect(nov.flat()).toContain("2026-11-30");
    expect(nov.every((w) => w.length === 7)).toBe(true);
    expect(monthGrid(2021, 1)).toHaveLength(4); // Feb 2021 starts on Monday, 28 days
  });

  it("gives local midnights one day apart (DST-safe)", () => {
    const a = dayStartMs("2026-03-29");
    const b = dayStartMs("2026-03-30");
    expect(new Date(a).getHours()).toBe(0);
    expect(new Date(b).getDate()).toBe(30);
    expect(b).toBeGreaterThan(a);
  });
});
