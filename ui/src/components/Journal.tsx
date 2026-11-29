// Journal (FR-17/18): daily notes on a calendar with an activity heatmap; day, week and month
// views that gather the daily notes and what happened (notes created and edited, tasks
// completed, captures), plus "on this day" from earlier years.

import { useCallback, useEffect, useMemo, useState } from "react";
import { asApiError, commands, events } from "../api";
import type { JournalActivity, JournalNote } from "../bindings";
import { addDays, dayStartMs, fromKey, isoWeek, monthGrid, monthOf, startOfWeek, toKey } from "../journal/dates";
import { useApp } from "../store";
import { localDay, localNow } from "../time";
import { ReadingView } from "./ReadingView";

type Mode = "day" | "week" | "month";
const MODE_KEY = "synapse.journalMode";

interface Day {
  daily: string | null;
  created: JournalNote[];
  edited: JournalNote[];
  tasks: JournalActivity["tasks_done"];
}

const emptyDay = (): Day => ({ daily: null, created: [], edited: [], tasks: [] });
const fmt = (key: string, o: Intl.DateTimeFormatOptions) => fromKey(key).toLocaleDateString(undefined, o);

function bucket(a: JournalActivity): Map<string, Day> {
  const days = new Map<string, Day>();
  const get = (k: string) => days.get(k) ?? days.set(k, emptyDay()).get(k)!;
  for (const d of a.daily) get(d.date).daily = d.path;
  for (const n of a.created) get(n.date).created.push(n);
  for (const n of a.edited) if (n.mtime) get(toKey(new Date(n.mtime))).edited.push(n);
  for (const t of a.tasks_done) get(t.done).tasks.push(t);
  return days;
}

const total = (d: Day | undefined) => (d ? d.created.length + d.edited.length + d.tasks.length : 0);

export function JournalView() {
  const { openNote, refreshFiles, flash } = useApp();
  const today = localNow().date;
  const [selected, setSelected] = useState(today);
  const [mode, setModeState] = useState<Mode>(() => {
    try {
      const m = localStorage.getItem(MODE_KEY);
      return m === "week" || m === "month" ? m : "day";
    } catch {
      return "day";
    }
  });
  const setMode = (m: Mode) => {
    setModeState(m);
    try {
      localStorage.setItem(MODE_KEY, m);
    } catch {
      /* per-device convenience */
    }
  };
  const [view, setView] = useState<[number, number]>(() => monthOf(today)); // calendar month shown
  const grid = useMemo(() => monthGrid(view[0], view[1]), [view]);
  const [activity, setActivity] = useState<JournalActivity | null>(null);
  const [onThisDay, setOnThisDay] = useState<JournalNote[]>([]);
  const [error, setError] = useState<string | null>(null);

  // fetch range: the calendar grid plus the selected week (which may spill outside it)
  const range = useMemo(() => {
    const ws = startOfWeek(selected);
    const start = [grid[0][0], ws].sort()[0];
    const end = [grid[grid.length - 1][6], addDays(ws, 6)].sort().reverse()[0];
    return { start, end };
  }, [grid, selected]);

  const load = useCallback(() => {
    commands
      .journalActivity(range.start, range.end, dayStartMs(range.start), dayStartMs(addDays(range.end, 1)))
      .then((a) => (setActivity(a), setError(null)))
      .catch((e) => setError(asApiError(e).message));
  }, [range]);
  useEffect(() => {
    load();
    let t: ReturnType<typeof setTimeout> | undefined;
    const un = events.vaultChanged.listen(() => {
      clearTimeout(t);
      t = setTimeout(load, 300);
    });
    return () => {
      clearTimeout(t);
      void un.then((f) => f());
    };
  }, [load]);
  useEffect(() => {
    commands.onThisDay(selected).then(setOnThisDay, () => setOnThisDay([]));
  }, [selected]);

  const days = useMemo(() => (activity ? bucket(activity) : new Map<string, Day>()), [activity]);
  const max = useMemo(() => Math.max(1, ...grid.flat().map((k) => total(days.get(k)))), [grid, days]);

  const select = (key: string) => {
    setSelected(key);
    const [y, m] = monthOf(key);
    if (y !== view[0] || m !== view[1]) setView([y, m]);
  };
  const shiftMonth = (n: number) => {
    const d = new Date(view[0], view[1] + n, 1);
    setView([d.getFullYear(), d.getMonth()]);
  };

  async function openOrCreateDaily(key: string) {
    try {
      const path = await commands.openDaily(localDay(key));
      await refreshFiles();
      openNote(path);
    } catch (e) {
      flash(asApiError(e).message);
    }
  }

  // ----- the period being shown -----
  const period: string[] =
    mode === "day"
      ? [selected]
      : mode === "week"
        ? Array.from({ length: 7 }, (_, i) => addDays(startOfWeek(selected), i))
        : grid.flat().filter((k) => monthOf(k)[1] === view[1]);
  const agg = period.reduce(
    (acc, k) => {
      const d = days.get(k);
      if (d) {
        if (d.daily) acc.daily.push([k, d.daily]);
        acc.created.push(...d.created);
        acc.tasks.push(...d.tasks);
        for (const e of d.edited) if (!acc.edited.some((x) => x.path === e.path)) acc.edited.push(e);
      }
      return acc;
    },
    { daily: [] as [string, string][], created: [] as JournalNote[], edited: [] as JournalNote[], tasks: [] as Day["tasks"] },
  );
  const [wy, wn] = isoWeek(selected);
  const title =
    mode === "day"
      ? fmt(selected, { weekday: "long", day: "numeric", month: "long", year: "numeric" })
      : mode === "week"
        ? `Week ${wn}, ${wy} · ${fmt(period[0], { day: "numeric", month: "short" })} – ${fmt(period[6], { day: "numeric", month: "short" })}`
        : fmt(toKey(new Date(view[0], view[1], 1)), { month: "long", year: "numeric" });

  return (
    <div className="page journal">
      <div className="journal-layout">
        <aside className="journal-cal" aria-label="Calendar">
          <div className="cal-head">
            <button className="small" aria-label="Previous month" onClick={() => shiftMonth(-1)}>
              ‹
            </button>
            <strong>{fmt(toKey(new Date(view[0], view[1], 1)), { month: "long", year: "numeric" })}</strong>
            <button className="small" aria-label="Next month" onClick={() => shiftMonth(1)}>
              ›
            </button>
          </div>
          <table className="cal">
            <thead>
              <tr>
                <th scope="col" className="wk">
                  Wk
                </th>
                {["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"].map((d) => (
                  <th key={d} scope="col">
                    {d}
                  </th>
                ))}
              </tr>
            </thead>
            <tbody>
              {grid.map((week) => (
                <tr key={week[0]}>
                  <td className="wk">
                    <button
                      className="cal-week"
                      aria-current={mode === "week" && week.includes(selected) ? "true" : undefined}
                      onClick={() => (setSelected(week.includes(selected) ? selected : week[0]), setMode("week"))}
                      title={`Week ${isoWeek(week[0])[1]}`}
                    >
                      {isoWeek(week[0])[1]}
                    </button>
                  </td>
                  {week.map((k) => {
                    const d = days.get(k);
                    const level = total(d) === 0 ? 0 : Math.ceil((4 * total(d)) / max);
                    const out = monthOf(k)[1] !== view[1];
                    return (
                      <td key={k}>
                        <button
                          className={`cal-day heat-${level}${out ? " out" : ""}${k === today ? " today" : ""}`}
                          aria-current={k === selected && mode === "day" ? "date" : undefined}
                          aria-label={`${fmt(k, { weekday: "long", day: "numeric", month: "long" })}${d?.daily ? ", daily note" : ""}${total(d) ? `, ${total(d)} activities` : ""}`}
                          data-selected={k === selected || undefined}
                          onClick={() => (select(k), setMode("day"))}
                        >
                          {fromKey(k).getDate()}
                          {d?.daily && <span className="cal-dot" aria-hidden />}
                        </button>
                      </td>
                    );
                  })}
                </tr>
              ))}
            </tbody>
          </table>
          <div className="cal-foot">
            {selected !== today || monthOf(today)[1] !== view[1] ? (
              <button className="link" onClick={() => select(today)}>
                Today
              </button>
            ) : (
              <span />
            )}
            <span className="muted cal-legend" aria-hidden>
              less <i className="heat-1" />
              <i className="heat-2" />
              <i className="heat-3" />
              <i className="heat-4" /> more
            </span>
          </div>
        </aside>

        <section className="journal-main">
          <div className="page-head">
            <h1>{title}</h1>
            <div className="segmented" role="group" aria-label="Journal period">
              {(["day", "week", "month"] as Mode[]).map((m) => (
                <button key={m} className={mode === m ? "on" : ""} aria-pressed={mode === m} onClick={() => setMode(m)}>
                  {m[0].toUpperCase() + m.slice(1)}
                </button>
              ))}
            </div>
          </div>
          {error && <p className="error">{error}</p>}
          {activity?.truncated && <p className="muted">Very busy period: only the first 2,000 items of each kind are listed.</p>}

          <p className="journal-stats muted">
            {agg.daily.length} daily note{agg.daily.length === 1 ? "" : "s"} · {agg.created.length} created · {agg.edited.length} edited · {agg.tasks.length} task
            {agg.tasks.length === 1 ? "" : "s"} completed
          </p>

          {mode === "day" && (
            <div className="journal-daily">
              {agg.daily[0] ? (
                <>
                  <div className="row">
                    <button className="small" onClick={() => openNote(agg.daily[0][1])}>
                      Open in editor
                    </button>
                  </div>
                  <ReadingView path={agg.daily[0][1]} compact />
                </>
              ) : (
                <div className="empty-state">
                  <p>No daily note for this day.</p>
                  <button className="primary" onClick={() => void openOrCreateDaily(selected)}>
                    Create daily note
                  </button>
                </div>
              )}
            </div>
          )}

          {mode === "week" &&
            (agg.daily.length ? (
              agg.daily.map(([k, path]) => (
                <article key={k} className="journal-entry">
                  <h2>
                    <button className="link" onClick={() => openNote(path)}>
                      {fmt(k, { weekday: "long", day: "numeric", month: "short" })}
                    </button>
                  </h2>
                  <ReadingView path={path} compact />
                </article>
              ))
            ) : (
              <p className="muted">No daily notes this week.</p>
            ))}

          {mode === "month" && <MonthEntries daily={agg.daily} />}

          <div className="journal-activity">
            {agg.tasks.length > 0 && (
              <section>
                <h3 className="group-title">Completed</h3>
                <ul className="rows">
                  {agg.tasks.map((t) => (
                    <li key={`${t.path}:${t.line}`}>
                      <button className="row-button" onClick={() => openNote(t.path, t.line)}>
                        <span>✅ {t.text}</span>
                        <span className="muted">{mode === "day" ? t.path.replace(/\.md$/, "") : fmt(t.done, { weekday: "short", day: "numeric" })}</span>
                      </button>
                    </li>
                  ))}
                </ul>
              </section>
            )}
            {agg.created.length > 0 && (
              <section>
                <h3 className="group-title">Created</h3>
                <NoteList notes={agg.created} showDate={mode !== "day"} onOpen={openNote} />
              </section>
            )}
            {agg.edited.length > 0 && (
              <section>
                <h3 className="group-title">Edited</h3>
                <NoteList notes={agg.edited.slice(0, 30)} showTime onOpen={openNote} />
                {agg.edited.length > 30 && <p className="muted">and {agg.edited.length - 30} more</p>}
              </section>
            )}
            {mode === "day" && onThisDay.length > 0 && (
              <section>
                <h3 className="group-title">On this day</h3>
                <NoteList notes={onThisDay} showYear onOpen={openNote} />
              </section>
            )}
          </div>
        </section>
      </div>
    </div>
  );
}

function NoteList({ notes, onOpen, showDate, showTime, showYear }: { notes: JournalNote[]; onOpen: (p: string) => void; showDate?: boolean; showTime?: boolean; showYear?: boolean }) {
  return (
    <ul className="rows">
      {notes.map((n) => (
        <li key={`${n.path}:${n.date}`}>
          <button className="row-button" onClick={() => onOpen(n.path)} title={n.path}>
            <span>
              {n.title}
              {n.note_type && n.note_type !== "note" && <span className="type-badge">{n.note_type}</span>}
            </span>
            <span className="muted">
              {showYear && n.date.slice(0, 4)}
              {showDate && n.date && fmt(n.date, { weekday: "short", day: "numeric" })}
              {showTime && n.mtime && new Date(n.mtime).toLocaleString(undefined, { weekday: "short", hour: "2-digit", minute: "2-digit" })}
            </span>
          </button>
        </li>
      ))}
    </ul>
  );
}

/** Month view: each day's note collapsed; rendered only when opened (a month can hold 31). */
function MonthEntries({ daily }: { daily: [string, string][] }) {
  const [open, setOpen] = useState<Set<string>>(new Set());
  if (!daily.length) return <p className="muted">No daily notes this month.</p>;
  return (
    <div className="journal-month">
      {daily.map(([k, path]) => (
        <details
          key={k}
          className="journal-entry"
          open={open.has(k)}
          onToggle={(e) => {
            const isOpen = (e.target as HTMLDetailsElement).open;
            setOpen((s) => {
              const n = new Set(s);
              if (isOpen) n.add(k);
              else n.delete(k);
              return n;
            });
          }}
        >
          <summary>{fmt(k, { weekday: "long", day: "numeric", month: "long" })}</summary>
          {open.has(k) && <ReadingView path={path} compact />}
        </details>
      ))}
    </div>
  );
}
