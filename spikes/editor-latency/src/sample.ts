// Generates a realistic ~5,000-line Markdown note: headings, paragraphs, lists, tasks,
// wikilinks, code blocks and tables, roughly in the proportions of a long project log.

const words = (
  "synapse vault note link graph qdrant embedding index sync drive markdown project area " +
  "resource decision review capture inbox daily journal context memory search rust tauri " +
  "editor latency chunk heading backlink task deadline research architecture tradeoff"
).split(" ");

function rand(seed: number) {
  let s = seed;
  return () => {
    s = (s * 1664525 + 1013904223) >>> 0;
    return s / 2 ** 32;
  };
}

export function sampleNote(lines = 5000): string {
  const r = rand(42);
  const pick = () => words[Math.floor(r() * words.length)];
  const sentence = (n: number) =>
    Array.from({ length: n }, (_, i) => {
      const w = pick();
      if (r() < 0.06) return `[[${w[0].toUpperCase()}${w.slice(1)} notes]]`;
      if (r() < 0.03) return `#${w}`;
      return i === 0 ? w[0].toUpperCase() + w.slice(1) : w;
    }).join(" ") + ".";
  const out: string[] = ["---", "type: project", "status: active", "---", "# Synapse project log", ""];
  let section = 1;
  while (out.length < lines) {
    const kind = r();
    if (kind < 0.06) {
      out.push(`## Section ${section++}: ${sentence(3)}`, "");
    } else if (kind < 0.09) {
      out.push(`### ${sentence(4)}`, "");
    } else if (kind < 0.45) {
      out.push(sentence(12 + Math.floor(r() * 20)), "");
    } else if (kind < 0.65) {
      for (let i = 0; i < 4; i++) out.push(`- ${sentence(6 + Math.floor(r() * 8))}`);
      out.push("");
    } else if (kind < 0.8) {
      for (let i = 0; i < 3; i++) out.push(`- [${r() < 0.3 ? "x" : " "}] ${sentence(5)} 📅 2026-12-0${1 + Math.floor(r() * 9)}`);
      out.push("");
    } else if (kind < 0.9) {
      out.push("```rust", "fn main() {", '    println!("hello {}", 42);', "}", "```", "");
    } else {
      out.push("| key | value |", "|---|---|", `| ${pick()} | ${pick()} |`, `| ${pick()} | ${pick()} |`, "");
    }
  }
  return out.slice(0, lines).join("\n");
}
