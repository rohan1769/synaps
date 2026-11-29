/** "just now", "5 min ago", "3 h ago", "yesterday", "12 d ago", or a date. */
export function relativeTime(ms: number | null | undefined, now = Date.now()): string {
  if (!ms) return "—";
  const s = Math.round((now - ms) / 1000);
  if (s < 60) return "just now";
  if (s < 3600) return `${Math.floor(s / 60)} min ago`;
  if (s < 86400) return `${Math.floor(s / 3600)} h ago`;
  if (s < 2 * 86400) return "yesterday";
  if (s < 60 * 86400) return `${Math.floor(s / 86400)} d ago`;
  return new Date(ms).toLocaleDateString();
}

export const STATUSES = ["idea", "planned", "active", "paused", "completed", "abandoned"] as const;
export const STATUS_ORDER: Record<string, number> = { active: 0, planned: 1, paused: 2, idea: 3, completed: 4, abandoned: 5 };
