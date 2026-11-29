import { describe, expect, it } from "vitest";
import { relativeTime } from "./Home";

describe("relativeTime", () => {
  const now = Date.UTC(2026, 10, 29, 12);
  it("reads naturally at every scale", () => {
    expect(relativeTime(now - 10_000, now)).toBe("just now");
    expect(relativeTime(now - 5 * 60_000, now)).toBe("5 min ago");
    expect(relativeTime(now - 3 * 3600_000, now)).toBe("3 h ago");
    expect(relativeTime(now - 30 * 3600_000, now)).toBe("yesterday");
    expect(relativeTime(now - 4 * 86400_000, now)).toBe("4 days ago");
    expect(relativeTime(now + 5000, now)).toBe("just now"); // clock skew never shows negative
  });
});
