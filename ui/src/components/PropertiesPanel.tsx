// Properties (frontmatter) editor. Reads from the editor's current text and returns edited text;
// the editor applies it as one change, so undo works and autosave does the (compare-and-swap) write.
// Edits are surgical in Rust: other keys, comments and formatting are preserved byte-for-byte.

import { useEffect, useState } from "react";
import { asApiError, commands } from "../api";
import type { Property } from "../bindings";
import { STATUSES } from "../format";

const TYPES = ["note", "project", "area", "resource", "concept", "decision", "daily", "review", "person", "inbox"];

function display(p: Property): string {
  try {
    const v = JSON.parse(p.value_json);
    if (typeof v === "string") return v;
    if (Array.isArray(v) && v.every((x) => typeof x === "string")) return v.join(", ");
    return p.value_json;
  } catch {
    return p.value_json;
  }
}

/** Turn what the user typed back into JSON, keeping the original value's shape where sensible. */
function toJson(input: string, original: Property | null): string {
  const trimmed = input.trim();
  if (original) {
    try {
      const v = JSON.parse(original.value_json);
      if (Array.isArray(v)) return JSON.stringify(trimmed ? trimmed.split(",").map((s) => s.trim()).filter(Boolean) : []);
      if (typeof v === "number" && trimmed !== "" && !Number.isNaN(Number(trimmed))) return String(Number(trimmed));
      if (typeof v === "boolean" && (trimmed === "true" || trimmed === "false")) return trimmed;
    } catch {
      /* fall through */
    }
  }
  return JSON.stringify(trimmed);
}

function ValueEditor({ p, onSave }: { p: Property; onSave: (json: string) => void }) {
  const [value, setValue] = useState(display(p));
  useEffect(() => setValue(display(p)), [p]);
  if (p.key === "status") {
    const options = STATUSES.includes(value as (typeof STATUSES)[number]) ? [...STATUSES] : [value, ...STATUSES];
    return (
      <select aria-label={`Value of ${p.key}`} value={value} onChange={(e) => onSave(JSON.stringify(e.target.value))}>
        {options.map((o) => (
          <option key={o}>{o}</option>
        ))}
      </select>
    );
  }
  if (p.key === "type") {
    const options = TYPES.includes(value) ? TYPES : [value, ...TYPES];
    return (
      <select aria-label={`Value of ${p.key}`} value={value} onChange={(e) => onSave(JSON.stringify(e.target.value))}>
        {options.map((o) => (
          <option key={o}>{o}</option>
        ))}
      </select>
    );
  }
  const commit = () => {
    if (value !== display(p)) onSave(toJson(value, p));
  };
  return (
    <input
      aria-label={`Value of ${p.key}`}
      value={value}
      onChange={(e) => setValue(e.target.value)}
      onBlur={commit}
      onKeyDown={(e) => {
        if (e.key === "Enter") {
          e.preventDefault();
          commit();
        }
        if (e.key === "Escape") setValue(display(p));
      }}
    />
  );
}

export function PropertiesPanel({ text, apply }: { text: string; apply: (newText: string) => void }) {
  const [props, setProps] = useState<Property[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [newKey, setNewKey] = useState("");
  const [newValue, setNewValue] = useState("");

  useEffect(() => {
    let alive = true;
    void commands.parseProperties(text).then((r) => {
      if (!alive) return;
      setProps(r.properties);
      setError(r.error);
    });
    return () => {
      alive = false;
    };
  }, [text]);

  async function edit(key: string, valueJson: string | null) {
    try {
      apply(await commands.editProperty(text, key, valueJson));
      setError(null);
    } catch (e) {
      setError(asApiError(e).message);
    }
  }

  return (
    <div className="properties" aria-label="Properties">
      {error && <p className="error">Frontmatter problem: {error}. Fix it in the text before editing here.</p>}
      {props.length === 0 && !error && <p className="muted">No properties yet.</p>}
      <table>
        <tbody>
          {props.map((p) => (
            <tr key={p.key}>
              <th scope="row">{p.key}</th>
              <td>
                <ValueEditor p={p} onSave={(json) => void edit(p.key, json)} />
              </td>
              <td>
                <button className="link" aria-label={`Remove ${p.key}`} title={`Remove ${p.key}`} onClick={() => void edit(p.key, null)}>
                  ✕
                </button>
              </td>
            </tr>
          ))}
          <tr>
            <th scope="row">
              <input aria-label="New property name" placeholder="new property" value={newKey} onChange={(e) => setNewKey(e.target.value)} />
            </th>
            <td>
              <input
                aria-label="New property value"
                placeholder={'value (e.g. "[[Project]]")'}
                value={newValue}
                onChange={(e) => setNewValue(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter" && newKey.trim()) {
                    e.preventDefault();
                    void edit(newKey.trim(), toJson(newValue, null)).then(() => {
                      setNewKey("");
                      setNewValue("");
                    });
                  }
                }}
              />
            </td>
            <td>
              <button
                className="link"
                disabled={!newKey.trim()}
                onClick={() =>
                  void edit(newKey.trim(), toJson(newValue, null)).then(() => {
                    setNewKey("");
                    setNewValue("");
                  })
                }
              >
                Add
              </button>
            </td>
          </tr>
        </tbody>
      </table>
    </div>
  );
}
