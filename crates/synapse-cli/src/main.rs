//! `synapse`: headless tooling for Synapse vaults.
//!
//! M1.1 commands work directly on files (no database yet):
//!   synapse parse <file>              structured parse of one note as JSON
//!   synapse scan <vault>              vault health: notes, links, tasks, tags, problems
//!   synapse backlinks <vault> <note>  which notes link to a note

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use synapse_core::VaultPath;
use synapse_markdown::parse::{LinkKind, TaskStatus};
use synapse_markdown::{LinkResolver, ParsedNote, parse_note};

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
}

/// Folders that are never part of the knowledge base.
const IGNORED_DIRS: [&str; 7] =
    [".git", ".obsidian", ".synapse", ".synapse-tmp", ".trash", "node_modules", ".stversions"];

struct Vault {
    notes: BTreeMap<VaultPath, ParsedNote>,
    attachments: Vec<VaultPath>,
    resolver: LinkResolver,
}

fn load_vault(root: &Path) -> Result<Vault> {
    if !root.is_dir() {
        bail!("{} is not a directory", root.display());
    }
    let root = root.canonicalize()?;
    let mut notes = BTreeMap::new();
    let mut attachments = vec![];
    let walker = walkdir::WalkDir::new(&root).follow_links(false).into_iter().filter_entry(|e| {
        e.depth() == 0 || !(e.file_type().is_dir() && IGNORED_DIRS.contains(&e.file_name().to_string_lossy().as_ref()))
    });
    for entry in walker {
        let entry = entry?;
        if !entry.file_type().is_file() {
            continue;
        }
        let vp = match VaultPath::from_absolute(&root, entry.path()) {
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
    Ok(Vault { notes, attachments, resolver })
}

fn main() -> Result<()> {
    match Cli::parse().cmd {
        Cmd::Parse { file } => {
            let text = std::fs::read_to_string(&file).with_context(|| format!("reading {}", file.display()))?;
            println!("{}", serde_json::to_string_pretty(&parse_note(&text))?);
        }
        Cmd::Scan { vault, json } => scan(&load_vault(&vault)?, json)?,
        Cmd::Backlinks { vault, note } => backlinks(&load_vault(&vault)?, &note)?,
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

fn scan(v: &Vault, json: bool) -> Result<()> {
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

fn backlinks(v: &Vault, note: &str) -> Result<()> {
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
