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
//!   synapse graph <vault> [--json out.json]   graph size + query time (benchmarks)
//! Google Drive sync:
//!   synapse drive login|status|logout              sign in (browser), check, sign out (revokes)
//!   synapse drive vaults                           vaults this account synced to Drive
//!   synapse drive link <vault-id> <dir>            copy one into an empty folder (then `synapse sync <dir>`)
//!   synapse sync <vault> [--allow-mass-delete] [--every SECS]
//! Benchmarks:
//!   synapse gen-vault <dir> --notes N [--seed S]   deterministic synthetic vault

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};

mod drive;
mod synth;
use synapse_core::VaultPath;
use synapse_index::{Index, OpenError, TaskFilter, VaultSession};
use synapse_markdown::parse::{LinkKind, TaskStatus};
use synapse_markdown::{LinkResolver, ParsedNote, parse_note};
use synapse_vault::{IgnoreRules, Vault};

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
    /// Keyword search (BM25-ranked) over the indexed vault. Filters can be typed into the query:
    /// `#tag`, `type:decision`, `in:Folder`.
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
    /// Build the global graph from the index and report its size and timings.
    Graph {
        vault: PathBuf,
        /// Also write the graph (same shape the app receives) to this JSON file.
        #[arg(long)]
        json: Option<PathBuf>,
    },
    /// Write a deterministic synthetic vault (for benchmarks) into an empty folder.
    GenVault {
        dir: PathBuf,
        #[arg(long, default_value_t = 1000)]
        notes: usize,
        #[arg(long, default_value_t = 1)]
        seed: u64,
    },
    /// Google Drive account: sign in, check, sign out.
    Drive {
        #[command(subcommand)]
        cmd: DriveCmd,
        /// OAuth client JSON (default: $SYNAPSE_GOOGLE_CLIENT_FILE or ~/.config/synapse/google-oauth-client.json).
        #[arg(long, global = true)]
        client: Option<PathBuf>,
    },
    /// Sync a vault with Google Drive (My Drive/Synapse/<folder name>).
    Sync {
        vault: PathBuf,
        /// Confirm a sync that deletes many files (the mass-delete guard paused it).
        #[arg(long)]
        allow_mass_delete: bool,
        /// Keep running, syncing every SECS seconds.
        #[arg(long)]
        every: Option<u64>,
        /// UTC offset in minutes for conflict-copy names (the desktop app supplies the real one).
        #[arg(long, default_value_t = 0, allow_hyphen_values = true)]
        utc_offset: i32,
        #[arg(long)]
        client: Option<PathBuf>,
    },
    /// Run the multi-device sync simulation (fake Drive, faults, crashes) and check invariants.
    SyncSim {
        /// First seed.
        #[arg(long, default_value_t = 0)]
        seed: u64,
        /// How many consecutive seeds to run.
        #[arg(long, default_value_t = 1)]
        seeds: u64,
        #[arg(long, default_value_t = 3)]
        devices: usize,
        #[arg(long, default_value_t = 300)]
        steps: usize,
        /// Disable remote faults and crashes.
        #[arg(long)]
        calm: bool,
        /// Remote with real compare-and-swap (Dropbox/Graph-like) instead of Drive's emulation.
        #[arg(long)]
        cas: bool,
    },
}

#[derive(Subcommand)]
enum DriveCmd {
    /// Sign in with Google in the browser (drive.file access only).
    Login,
    /// Show the signed-in account and test the connection.
    Status,
    /// Revoke Synapse's access and forget the account on this device.
    Logout,
    /// List the vaults this account has synced to Google Drive.
    Vaults,
    /// Set up an empty folder as this device's copy of a vault on Drive (then run `synapse sync <dir>`).
    Link {
        /// The vault ID (from `synapse drive vaults`).
        vault_id: String,
        /// An empty or new folder.
        dir: PathBuf,
        /// This device has old sync state for the vault but no copy in use: move it aside.
        #[arg(long)]
        replace_state: bool,
    },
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
            let t0 = std::time::Instant::now();
            let hits = idx.search(&query.join(" "), limit)?;
            eprintln!("{} results in {:.1} ms", hits.len(), t0.elapsed().as_secs_f64() * 1e3);
            for h in hits {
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
        Cmd::GenVault { dir, notes, seed } => {
            let t0 = std::time::Instant::now();
            let s = synth::generate(&dir, notes, seed)?;
            println!(
                "Wrote {} notes ({} links) to {} in {:.0} ms",
                s.notes,
                s.links,
                dir.display(),
                t0.elapsed().as_secs_f64() * 1e3
            );
        }
        Cmd::Graph { vault, json } => graph_cmd(&vault, json.as_deref())?,
        Cmd::SyncSim { seed, seeds, devices, steps, calm, cas } => {
            use synapse_sync::testkit::sim::{SimConfig, run};
            let cfg = SimConfig {
                devices,
                steps,
                faults: !calm,
                crashes: !calm,
                case_insensitive: if devices > 2 { vec![devices - 1] } else { vec![] },
                remote_cas: cas,
            };
            let t0 = std::time::Instant::now();
            let (mut conflicts, mut merges, mut crashes) = (0, 0, 0);
            for s in seed..seed + seeds {
                match run(s, &cfg) {
                    Ok(st) => {
                        conflicts += st.conflicts;
                        merges += st.merges;
                        crashes += st.crashes;
                    }
                    Err(f) => {
                        eprintln!("{f}");
                        std::process::exit(1);
                    }
                }
            }
            println!(
                "{seeds} seeds OK in {:.1}s: {conflicts} conflict copies, {merges} automatic merges, {crashes} crashes",
                t0.elapsed().as_secs_f64()
            );
        }
        Cmd::Drive { cmd, client } => match cmd {
            DriveCmd::Login => drive::login(client.as_deref())?,
            DriveCmd::Status => drive::status(client.as_deref())?,
            DriveCmd::Logout => drive::logout()?,
            DriveCmd::Vaults => drive::vaults(client.as_deref())?,
            DriveCmd::Link { vault_id, dir, replace_state } => {
                drive::link(client.as_deref(), &vault_id, &dir, replace_state)?
            }
        },
        Cmd::Sync { vault, allow_mass_delete, every, utc_offset, client } => {
            drive::sync(drive::SyncArgs { vault, client, allow_mass_delete, every, utc_offset })?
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

fn open_session(root: &Path, init: bool) -> Result<VaultSession> {
    VaultSession::open(root, init).map_err(|e| match e {
        OpenError::NotAVault(p) => {
            anyhow::anyhow!(
                "{} is not a Synapse vault yet. Re-run with --init to create .synapse/vault.json",
                p.display()
            )
        }
        other => other.into(),
    })
}

fn open_indexed(root: &Path) -> Result<(std::sync::Arc<Vault>, Index)> {
    let session = open_session(root, false)?;
    if !session.data_dir().join("scanner.json").exists() {
        bail!("no index yet — run `synapse index {}` first", root.display());
    }
    Ok((session.vault, session.index))
}

fn index_cmd(root: &Path, init: bool, rebuild: bool) -> Result<()> {
    let mut session = open_session(root, init)?;
    let t0 = std::time::Instant::now();
    let rep = if rebuild { session.rebuild()? } else { session.refresh()? };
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
    println!(
        "Contents: {}",
        session.index.stats()?.iter().map(|(k, n)| format!("{k}={n}")).collect::<Vec<_>>().join(" ")
    );
    println!("Index: {}", session.data_dir().join("synapse.db").display());
    Ok(())
}

fn graph_cmd(root: &Path, json: Option<&Path>) -> Result<()> {
    let (_v, idx) = open_indexed(root)?;
    let filter = synapse_index::GraphFilter { types: vec![], hide_orphans: true, hide_archived: true };
    let mut times = vec![];
    let mut g = idx.global_graph(&filter)?;
    for _ in 0..5 {
        let t0 = std::time::Instant::now();
        g = idx.global_graph(&filter)?;
        times.push(t0.elapsed().as_secs_f64() * 1e3);
    }
    times.sort_by(f64::total_cmp);
    let t1 = std::time::Instant::now();
    let bytes = serde_json::to_vec(&g)?;
    let ser = t1.elapsed().as_secs_f64() * 1e3;
    let derived = g.edges.iter().filter(|e| e.origin == "derived").count();
    let local_center = g.nodes.iter().max_by_key(|n| n.degree).map(|n| n.id.clone());
    let local_ms = match &local_center {
        Some(c) => {
            let t = std::time::Instant::now();
            let l = idx.local_graph(c, 2)?;
            format!(
                "{:.1} ms ({} nodes, depth 2 around the biggest hub)",
                t.elapsed().as_secs_f64() * 1e3,
                l.nodes.len()
            )
        }
        None => "-".into(),
    };
    println!("Nodes: {}   Edges: {} ({} derived)", g.nodes.len(), g.edges.len(), derived);
    println!("global_graph: median {:.1} ms (min {:.1}, max {:.1})", times[2], times[0], times[4]);
    println!("JSON payload: {:.2} MB, serialised in {:.1} ms", bytes.len() as f64 / 1e6, ser);
    println!("local_graph: {local_ms}");
    if let Some(p) = json {
        std::fs::write(p, &bytes)?;
        println!("Wrote {}", p.display());
    }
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
