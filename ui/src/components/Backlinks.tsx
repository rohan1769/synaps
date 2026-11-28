import { useEffect, useState } from "react";
import { asApiError, commands, events, stem, type BacklinkItem } from "../api";
import { useApp } from "../store";

export function Backlinks({ path }: { path: string }) {
  const [links, setLinks] = useState<BacklinkItem[]>([]);
  const [error, setError] = useState<string | null>(null);
  const openNote = useApp((s) => s.openNote);

  useEffect(() => {
    let alive = true;
    const load = () =>
      commands
        .backlinks(path)
        .then((l) => alive && (setLinks(l), setError(null)))
        .catch((e) => alive && setError(asApiError(e).message));
    void load();
    const un = events.vaultChanged.listen(() => void load());
    return () => {
      alive = false;
      void un.then((f) => f());
    };
  }, [path]);

  return (
    <aside className="right-panel" aria-label="Backlinks">
      <div className="panel-head">
        <span>Backlinks</span>
        <span className="count">{links.length}</span>
      </div>
      {error && <p className="empty">{error}</p>}
      {!error && links.length === 0 && <p className="empty">No other notes link to “{stem(path)}” yet.</p>}
      <ul className="results">
        {links.map((l, i) => (
          <li key={`${l.from}:${l.line}:${i}`}>
            <button className="result" onClick={() => openNote(l.from)}>
              <span className="result-title">{stem(l.from)}</span>
              <span className="result-path">
                {l.from}:{l.line}
                {l.property ? ` · via “${l.property}”` : l.kind.includes("embed") ? " · embed" : ""}
              </span>
            </button>
          </li>
        ))}
      </ul>
    </aside>
  );
}
