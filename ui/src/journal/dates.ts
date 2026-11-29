// Calendar arithmetic on local `YYYY-MM-DD` strings (pure, unit-tested). Weeks start on Monday
// and are numbered ISO-8601 style, matching the `YYYY-Www` review naming.

const pad = (n: number) => String(n).padStart(2, "0");

export const toKey = (d: Date) => `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;

export function fromKey(key: string): Date {
  const [y, m, d] = key.split("-").map(Number);
  return new Date(y, m - 1, d);
}

export const addDays = (key: string, n: number) => {
  const d = fromKey(key);
  d.setDate(d.getDate() + n);
  return toKey(d);
};

/** 0 = Monday … 6 = Sunday. */
export const weekday = (key: string) => (fromKey(key).getDay() + 6) % 7;

export const startOfWeek = (key: string) => addDays(key, -weekday(key));

/** ISO week: [week-year, week number]. */
export function isoWeek(key: string): [number, number] {
  const thursday = fromKey(addDays(key, 3 - weekday(key)));
  const year = thursday.getFullYear();
  const jan4 = toKey(new Date(year, 0, 4));
  const week1 = startOfWeek(jan4);
  const days = Math.round((fromKey(startOfWeek(key)).getTime() - fromKey(week1).getTime()) / 86400000);
  return [year, Math.floor(days / 7) + 1];
}

/** The 6×7 (or fewer rows) grid of days shown for a month, Monday first. */
export function monthGrid(year: number, month0: number): string[][] {
  const first = toKey(new Date(year, month0, 1));
  let day = startOfWeek(first);
  const rows: string[][] = [];
  do {
    rows.push(Array.from({ length: 7 }, (_, i) => addDays(day, i)));
    day = addDays(day, 7);
  } while (fromKey(day).getMonth() === month0 && fromKey(day).getFullYear() === year);
  return rows;
}

/** Local midnight of `key` as unix ms (DST-correct: uses the local time zone). */
export const dayStartMs = (key: string) => fromKey(key).getTime();

export const monthOf = (key: string): [number, number] => {
  const d = fromKey(key);
  return [d.getFullYear(), d.getMonth()];
};
