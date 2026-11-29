//! Deterministic synthetic vaults for benchmarks (`synapse gen-vault`).
//!
//! The shape imitates a real knowledge base rather than a random graph:
//! * topics (≈ 1 per 150 notes), each with its own folder and tag pool, so clusters exist;
//! * links mostly stay inside a topic and prefer already-popular notes (preferential
//!   attachment), giving the hub-and-spoke, power-law degree distribution real vaults have;
//! * projects (`Projects/<P>/<P>.md`) with member notes in their folder (derived edges) and
//!   `project:` property links, areas, decisions, and daily journal notes;
//! * creation dates spread over two years so the time-lapse has something to show.
//!
//! Every link points at a note that exists, so the generated vault has no unresolved links.

use std::fmt::Write as _;
use std::path::Path;

use anyhow::{Result, bail};

/// SplitMix64: tiny, fast, good enough for test data, and identical on every platform.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn chance(&mut self, pct: u64) -> bool {
        self.next() % 100 < pct
    }
}

const WORDS: &[&str] = &[
    "Retrieval",
    "Embedding",
    "Sync",
    "Graph",
    "Index",
    "Memory",
    "Habit",
    "Garden",
    "Budget",
    "Travel",
    "Reading",
    "Writing",
    "Health",
    "Fitness",
    "Cooking",
    "Rust",
    "Tauri",
    "SQLite",
    "Design",
    "Research",
    "Career",
    "Family",
    "Music",
    "Physics",
    "History",
    "Language",
    "Security",
    "Testing",
    "Release",
    "Hiring",
];
const AREAS: &[&str] = &["Engineering", "Health", "Finance", "Learning", "Home", "Relationships"];

pub struct GenStats {
    pub notes: usize,
    pub links: usize,
}

struct Note {
    /// Link target text (the file stem; unique by construction).
    name: String,
    topic: usize,
}

/// Civil date `days` after 2024-12-01 (no time zone involved).
fn date(days: usize) -> String {
    let d = synapse_core::Date::parse("2024-12-01").expect("valid").add_days(days as i64);
    d.to_string()
}

pub fn generate(dir: &Path, count: usize, seed: u64) -> Result<GenStats> {
    if dir.exists() && std::fs::read_dir(dir)?.next().is_some() {
        bail!("{} is not empty; pick a new folder", dir.display());
    }
    if count < 20 {
        bail!("use at least 20 notes");
    }
    let mut rng = Rng(seed);
    let topics = (count / 150).max(4);
    let topic_name = |t: usize| format!("{} {}", WORDS[t % WORDS.len()], t / WORDS.len() + 1);
    let projects: Vec<(String, usize)> =
        (0..(count / 100).max(3)).map(|p| (format!("Project {:03}", p + 1), p % topics)).collect();

    let mut notes: Vec<Note> = vec![];
    // popularity pools per topic and globally: a note appears once per link it receives (+1)
    let mut pool: Vec<Vec<usize>> = vec![vec![]; topics];
    let mut global: Vec<usize> = vec![];
    let mut links = 0;
    let span = 730; // two years of creation dates

    let write = |rel: &str, body: &str| -> Result<()> {
        let p = dir.join(rel);
        std::fs::create_dir_all(p.parent().expect("has parent"))?;
        std::fs::write(p, body)?;
        Ok(())
    };

    for a in AREAS {
        write(
            &format!("Areas/{a}.md"),
            &format!("---\ntype: area\nstatus: active\ncreated: {}\n---\n# {a}\n", date(0)),
        )?;
    }
    for (i, (p, t)) in projects.iter().enumerate() {
        let created = date(i * span / projects.len() / 2);
        let area = AREAS[i % AREAS.len()];
        write(
            &format!("Projects/{p}/{p}.md"),
            &format!(
                "---\ntype: project\nstatus: active\narea: \"[[{area}]]\"\ncreated: {created}\n---\n# {p}\n\nWork on {}.\n",
                topic_name(*t)
            ),
        )?;
    }

    let journal_every = 10; // 10% daily notes
    let mut last_journal: Option<usize> = None;
    for i in 0..count.saturating_sub(AREAS.len() + projects.len()) {
        let day = i * span / count;
        // at most one daily note per day (big vaults have more notes than days)
        let is_journal = i % journal_every == journal_every - 1 && last_journal != Some(day);
        if is_journal {
            last_journal = Some(day);
        }
        let topic = rng.below(topics);
        let (path, name, ty) = if is_journal {
            let d = date(day);
            (format!("Journal/{d}.md"), d, "daily")
        } else {
            let name = format!("{} note {i:05}", topic_name(topic));
            let in_project =
                projects.iter().enumerate().filter(|(_, (_, t))| *t == topic).map(|(k, _)| k).collect::<Vec<_>>();
            let decision = rng.chance(2) && !in_project.is_empty();
            if !in_project.is_empty() && rng.chance(30) {
                let (p, _) = &projects[in_project[rng.below(in_project.len())]];
                (format!("Projects/{p}/{name}.md"), name, if decision { "decision" } else { "note" })
            } else {
                (format!("Notes/{}/{name}.md", topic_name(topic)), name, if decision { "decision" } else { "note" })
            }
        };

        let mut fm = format!("---\ntype: {ty}\ncreated: {}\n", date(day));
        let tags = [topic_name(topic).to_lowercase().replace(' ', "-"), format!("t{}", rng.below(8))];
        let _ = writeln!(fm, "tags: [{}, {}]", tags[0], tags[1]);
        if !is_journal && rng.chance(25) {
            let cands: Vec<_> = projects.iter().filter(|(_, t)| *t == topic).collect();
            if let Some((p, _)) = cands.get(rng.below(cands.len().max(1))) {
                let _ = writeln!(fm, "project: \"[[{p}]]\"");
                links += 1;
            }
        }
        fm.push_str("---\n");

        let mut body = format!("# {name}\n\n");
        let want = if notes.is_empty() { 0 } else { 1 + rng.below(5) };
        let mut chosen: Vec<usize> = vec![];
        for _ in 0..want {
            let local = !pool[topic].is_empty() && rng.chance(82);
            let target =
                if local { pool[topic][rng.below(pool[topic].len())] } else { global[rng.below(global.len())] };
            if chosen.contains(&target) {
                continue;
            }
            chosen.push(target);
        }
        for (k, &t) in chosen.iter().enumerate() {
            let _ = writeln!(body, "{} relates to [[{}]].", if k == 0 { "This" } else { "It also" }, notes[t].name);
            pool[notes[t].topic].push(t);
            global.push(t);
            links += 1;
        }
        if rng.chance(20) {
            body.push_str("\n- [ ] Follow up\n");
        }
        write(&path, &(fm + &body))?;
        let idx = notes.len();
        pool[topic].push(idx);
        global.push(idx);
        notes.push(Note { name, topic });
    }
    Ok(GenStats { notes: notes.len() + AREAS.len() + projects.len(), links })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deterministic_and_fully_resolved() {
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        let sa = generate(a.path(), 300, 42).unwrap();
        generate(b.path(), 300, 42).unwrap();
        assert_eq!(sa.notes, 300);
        let read = |d: &Path, rel: &str| std::fs::read_to_string(d.join(rel)).unwrap();
        let first = walkdir::WalkDir::new(a.path())
            .into_iter()
            .filter_map(Result::ok)
            .filter(|e| e.file_type().is_file())
            .count();
        assert_eq!(first, 300);
        assert_eq!(read(a.path(), "Areas/Health.md"), read(b.path(), "Areas/Health.md"));
        let vault = crate::load_vault(a.path()).unwrap();
        let mut unresolved = 0;
        for (p, n) in &vault.notes {
            for l in &n.links {
                if vault.resolver.resolve(&l.target, p).is_none() {
                    unresolved += 1;
                }
            }
        }
        assert_eq!(unresolved, 0);
        assert!(generate(a.path(), 300, 42).is_err(), "refuses a non-empty folder");
    }
}
