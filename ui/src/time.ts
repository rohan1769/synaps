import type { LocalTime } from "./bindings";

const pad = (n: number) => String(n).padStart(2, "0");

/** The user's local date/time in the shapes the backend expects (it has no local timezone). */
export function localNow(d = new Date()): LocalTime {
  const off = -d.getTimezoneOffset();
  const sign = off >= 0 ? "+" : "-";
  const tz = `${sign}${pad(Math.floor(Math.abs(off) / 60))}:${pad(Math.abs(off) % 60)}`;
  const date = `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
  const time = `${pad(d.getHours())}:${pad(d.getMinutes())}`;
  return {
    date,
    time,
    iso: `${date}T${time}:${pad(d.getSeconds())}${tz}`,
    weekday: d.toLocaleDateString(undefined, { weekday: "long" }),
  };
}

/** LocalTime for a calendar date string (`YYYY-MM-DD`), at the current wall-clock time. */
export function localDay(date: string): LocalTime {
  const [y, m, d] = date.split("-").map(Number);
  const now = new Date();
  return localNow(new Date(y, m - 1, d, now.getHours(), now.getMinutes(), now.getSeconds()));
}

export const DAILY_RE = /^Journal\/Daily\/\d{4}\/(\d{4}-\d{2}-\d{2})\.md$/;
