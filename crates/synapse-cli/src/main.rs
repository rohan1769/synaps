//! `synapse`: headless tooling for Synapse vaults.
//!
//! File-based commands (no database):
//!   synapse parse <file>              structured parse of one note as JSON
//!   synapse scan <vault>              vault health: notes, links, tasks, tags, problems
//!   synapse backlinks <vault> <note>  which notes link to a note
//! Index-based commands (SQLite in the device's app-data dir, rebuildable):
//!   synapse index <vault> [--init] [--rebuild]
//!   synapse search <vault> <query>
//!   synapse tasks <vault> [--all] [--due YYYY-MM-DD] [--in folder]
//!   synapse unresolved <vault>

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use synapse_core::VaultPath;
use synapse_index::{Index, TaskFilter, reindex};
use synapse_markdown::parse::{LinkKind, TaskStatus};
use synapse_markdown::{LinkResolver, ParsedNote, parse_note};
use synapse_vault::{IgnoreRules, Scanner, Vault};

#[derive(Parser)]
#[command(name = "synapse", version, about = "Synapse vault tooling")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Parse one Markdown file and print the result as JSON.
    Parse { file: PathBuf },
    /// Scan a vault and report links, tasks, tags and problems.
    Scan {
        vault: PathBuf,
        /// Print the full report as JSON instead of a summary.
        #[arg(long)]
        json: bool,
    },
    /// List notes linking to the given note (path relative to the vault, or a note name).
    Backlinks { vault: PathBuf, note: String },
    /// Build or update the vault's index (incremental; only changed files are re-parsed).
    Index {
        vault: PathBuf,
        /// Make this folder a Synapse vault (writes `.synapse/vault.json`) if it isn't one yet.
        #[arg(long)]
        init: bool,
        /// Delete the index and rebuild it from the files.
        #[arg(long)]
        rebuild: bool,
    },
    /// Keyword search (BM25-ranked) over the indexed vault.
    Search {
        vault: PathBuf,
        query: Vec<String>,
        #[arg(long, default_value_t = 10)]
        limit: usize,
    },
    /// List tasks from the index (open tasks by default).
    Tasks {
        vault: PathBuf,
        /// Include done and cancelled tasks.
        #[arg(long)]
        all: bool,
        /// Only tasks due on or before this date (YYYY-MM-DD).
        #[arg(long)]
        due: Option<String>,
        /// Only tasks in this folder or note.
        #[arg(long = "in")]
        within: Option<String>,
    },
    /// List links whose target doesn't exist.
    Unresolved { vault: PathBuf },
}

struct ScannedVault {
    notes: BTreeMap<VaultPath, ParsedNote>,
    attachments: Vec<VaultPath>,
    resolver: LinkResolver,
}

fn load_vault(root: &Path) -> Result<ScannedVault> {
    if !root.is_dir() {
        bail!("{} is not a directory", root.display());
    }
    let root = root.canonicalize()?;
    let mut notes = BTreeMap::new();
    let mut attachments = vec![];
    let rules = IgnoreRules::default();
    let walker = walkdir::WalkDir::new(&root).follow_links(false).into_iter().filter_entry(|e| {
        e.depth() == 0 || !(e.file_type().is_dir() && rules.is_ignored_dir(&e.file_name().to_string_lossy()))
    });
    for entry in walker {
        let entry = entry?;
        if !entry.file_type().is_file() {
            continue;
        }
        let vp = match VaultPath::from_absolute(&root, entry.path()) {
            Ok(vp) if rules.is_ignored(&vp) => continue,
            Ok(vp) => vp,
            Err(e) => {
                eprintln!("skipping {}: {e}", entry.path().display());
                continue;
            }
        };
        if vp.is_markdown() {
            let text = std::fs::read_to_string(entry.path()).with_context(|| format!("reading {vp}"))?;
            notes.insert(vp, parse_note(&text));
        } else {
            attachments.push(vp);
        }
    }
    let mut resolver = LinkResolver::new();
    for (p, n) in &notes {
        resolver.add(p.clone(), &n.aliases);
    }
    for a in &attachments {
        resolver.add(a.clone(), &[]);
    }
    Ok(ScannedVault { notes, attachments, resolver })
}

fn main() -> Result<()> {
    match Cli::parse().cmd {
        Cmd::Parse { file } => {
            let text = std::fs::read_to_string(&file).with_context(|| format!("reading {}", file.display()))?;
            println!("{}", serde_json::to_string_pretty(&parse_note(&text))?);
        }
        Cmd::Scan { vault, json } => scan(&load_vault(&vault)?, json)?,
        Cmd::Backlinks { vault, note } => backlinks(&load_vault(&vault)?, &note)?,
        Cmd::Index { vault, init, rebuild } => index_cmd(&vault, init, rebuild)?,
        Cmd::Search { vault, query, limit } => {
            let (_v, idx) = open_indexed(&vault)?;
            for h in idx.search(&query.join(" "), limit)? {
                let snippet = h
                    .snippet
                    .replace('\n', " ")
                    .replace(synapse_index::HIGHLIGHT_START, "\x1b[1;33m")
                    .replace(synapse_index::HIGHLIGHT_END, "\x1b[0m");
                println!("{:>7.2}  {}  — {snippet}", -h.score, h.path);
            }
        }
        Cmd::Tasks { vault, all, due, within } => {
            let (_v, idx) = open_indexed(&vault)?;
            let filter = TaskFilter { open_only: !all, due_before: due, path_prefix: within };
            for t in idx.tasks(&filter)? {
                let due = t.due.map(|d| format!(" 📅 {d}")).unwrap_or_default();
                let pri = t.priority.map(|p| format!(" [{p}]")).unwrap_or_default();
                println!("[{}] {}{due}{pri}   ({}:{})", status_box(&t.status), t.text, t.path, t.line);
            }
        }
        Cmd::Unresolved { vault } => {
            let (_v, idx) = open_indexed(&vault)?;
            for u in idx.unresolved_links()? {
                println!("{}:{} → [[{}]]", u.from, u.line, u.target_raw);
            }
        }
    }
    Ok(())
}

fn status_name(s: TaskStatus) -> &'static str {
    match s {
        TaskStatus::Todo => "todo",
        TaskStatus::InProgress => "in_progress",
        TaskStatus::Done => "done",
        TaskStatus::Cancelled => "cancelled",
        TaskStatus::Deferred => "deferred",
        TaskStatus::Other => "other",
    }
}

fn scan(v: &ScannedVault, json: bool) -> Result<()> {
    let mut resolved = 0usize;
    let mut unresolved: Vec<(String, String, usize)> = vec![];
    let mut tasks: BTreeMap<&str, usize> = BTreeMap::new();
    let mut tags: HashMap<String, usize> = HashMap::new();
    let mut types: BTreeMap<&str, usize> = BTreeMap::new();
    let mut fm_errors = vec![];
    let mut collisions: HashMap<String, Vec<&VaultPath>> = HashMap::new();

    for (path, n) in &v.notes {
        *types.entry(n.note_type.as_str()).or_default() += 1;
        collisions.entry(path.collision_key()).or_default().push(path);
        if let Some(e) = &n.frontmatter_error {
            fm_errors.push((path.to_string(), e.lines().next().unwrap_or_default().to_owned()));
        }
        for l in n.links.iter().filter(|l| l.kind != LinkKind::External) {
            match v.resolver.resolve(&l.target, path) {
                Some(_) => resolved += 1,
                None => unresolved.push((path.to_string(), l.target.clone(), l.line)),
            }
        }
        for t in &n.tasks {
            *tasks.entry(status_name(t.status)).or_default() += 1;
        }
        for t in &n.tags {
            *tags.entry(t.name.to_lowercase()).or_default() += 1;
        }
    }
    let collisions: Vec<Vec<String>> = collisions
        .into_values()
        .filter(|v| v.len() > 1)
        .map(|v| v.into_iter().map(ToString::to_string).collect())
        .collect();
    let mut tags: Vec<_> = tags.into_iter().collect();
    tags.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));

    if json {
        let report = serde_json::json!({
            "notes": v.notes.len(), "attachments": v.attachments.len(), "types": types,
            "links_resolved": resolved, "links_unresolved": unresolved, "tasks": tasks, "tags": tags,
            "frontmatter_errors": fm_errors, "case_collisions": collisions,
        });
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }
    let join = |m: &BTreeMap<&str, usize>| m.iter().map(|(k, n)| format!("{k}={n}")).collect::<Vec<_>>().join(" ");
    println!("Notes: {}   Attachments: {}", v.notes.len(), v.attachments.len());
    println!("Types: {}", join(&types));
    println!("Links: {resolved} resolved, {} unresolved", unresolved.len());
    for (from, target, line) in &unresolved {
        println!("  ⚠ {from}:{line} → [[{target}]]");
    }
    println!("Tasks: {}", join(&tasks));
    println!("Tags:  {}", tags.iter().take(15).map(|(t, n)| format!("#{t}({n})")).collect::<Vec<_>>().join(" "));
    for (p, e) in &fm_errors {
        println!("  ⚠ invalid frontmatter in {p}: {e}");
    }
    for c in &collisions {
        println!("  ⚠ case-only name collision (breaks on Windows/macOS): {}", c.join(", "));
    }
    Ok(())
}

fn backlinks(v: &ScannedVault, note: &str) -> Result<()> {
    let target = match VaultPath::new(note).ok().filter(|p| v.notes.contains_key(p)) {
        Some(p) => p,
        None => {
            let anchor = VaultPath::new("_.md")?;
            v.resolver.resolve(note, &anchor).with_context(|| format!("no note matches {note:?}"))?
        }
    };
    println!("Backlinks to {target}:");
    let mut count = 0;
    for (path, n) in &v.notes {
        for l in &n.links {
            let points_here = v.resolver.resolve(&l.target, path).as_ref() == Some(&target);
            if l.kind != LinkKind::External && path != &target && points_here {
                let via = l.property.as_deref().map(|p| format!(" (property `{p}`)")).unwrap_or_default();
                let anchor = l.anchor.as_deref().map(|a| format!("#{a}")).unwrap_or_default();
                println!("  {path}:{}  [[{}{anchor}]]{via}", l.line, l.target);
                count += 1;
            }
        }
    }
    if count == 0 {
        println!("  (none)");
    }
    Ok(())
}

/// Per-vault, per-device data directory, e.g. `~/.local/share/synapse/vaults/<vault-id>/`.
fn data_dir_for(id: synapse_core::VaultId) -> Result<PathBuf> {
    let dirs = directories::ProjectDirs::from("", "", "synapse").context("cannot determine app-data directory")?;
    Ok(dirs.data_dir().join("vaults").join(id.to_string()))
}

fn open_vault(root: &Path, init: bool) -> Result<Vault> {
    let id = match Vault::manifest_at(root)? {
        Some(m) => m.id,
        None if init => {
            let tmp = tempfile_dir()?;
            Vault::open(root, &tmp, true)?.id() // creates .synapse/vault.json
        }
        None => {
            bail!("{} is not a Synapse vault yet. Re-run with --init to create .synapse/vault.json", root.display())
        }
    };
    Ok(Vault::open(root, &data_dir_for(id)?, false)?)
}

/// Scratch history dir used only while creating a brand-new manifest (nothing is written to it).
fn tempfile_dir() -> Result<PathBuf> {
    let d = std::env::temp_dir().join(format!("synapse-init-{}", std::process::id()));
    std::fs::create_dir_all(&d)?;
    Ok(d)
}

fn open_indexed(root: &Path) -> Result<(Vault, Index)> {
    let vault = open_vault(root, false)?;
    let db = data_dir_for(vault.id())?.join("synapse.db");
    if !db.exists() {
        bail!("no index yet — run `synapse index {}` first", root.display());
    }
    let idx = Index::open(&db)?;
    Ok((vault, idx))
}

fn index_cmd(root: &Path, init: bool, rebuild: bool) -> Result<()> {
    let vault = open_vault(root, init)?;
    let dir = data_dir_for(vault.id())?;
    let db = dir.join("synapse.db");
    let scanner_state = dir.join("scanner.json");
    if rebuild {
        for f in [&db, &scanner_state] {
            let _ = std::fs::remove_file(f);
        }
        for suffix in ["-wal", "-shm"] {
            let _ = std::fs::remove_file(dir.join(format!("synapse.db{suffix}")));
        }
    }
    let mut scanner: Scanner =
        std::fs::read(&scanner_state).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    scanner.rules = IgnoreRules::default();
    let mut idx = Index::open(&db)?;
    let t0 = std::time::Instant::now();
    let rep = reindex(&vault, &mut scanner, &mut idx)?;
    std::fs::write(&scanner_state, serde_json::to_vec(&scanner)?)?;
    println!(
        "Indexed {} · unchanged {} · removed {} · unresolved links {} · {:.0} ms",
        rep.indexed,
        rep.unchanged,
        rep.removed,
        rep.unresolved_links,
        t0.elapsed().as_secs_f64() * 1000.0
    );
    for (p, e) in &rep.errors {
        println!("  ⚠ {p}: {e}");
    }
    println!("Contents: {}", idx.stats()?.iter().map(|(k, n)| format!("{k}={n}")).collect::<Vec<_>>().join(" "));
    println!("Index: {}", db.display());
    Ok(())
}

fn status_box(s: &str) -> &'static str {
    match s {
        "done" => "x",
        "in_progress" => "/",
        "cancelled" => "-",
        "deferred" => ">",
        _ => " ",
    }
}
