//! Deterministic multi-device simulation (research §5.6.3).
//!
//! A seeded PRNG drives user actions, sync steps, crashes and remote faults across N devices
//! sharing one [`FakeRemote`]. Afterwards faults stop, every device syncs until quiet, and the
//! invariants are checked. A failure reports the seed; the same seed replays the same run.
//!
//! **No-lost-edit invariant, precisely.** Every line a user types is a unique token. When a user
//! acts on a file (edit, append, rename, delete), every token in the content they acted on is
//! *acknowledged*: the user saw it, so removing it was their choice. At the end, every token that
//! was never acknowledged must still exist in some live file. Lines added by injected racing
//! writers ("phantoms") are held to the same rule.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use super::{FakeRemote, Faults, MemFs, SplitMix};
use crate::engine::{Begin, Engine, EngineConfig, Env, Options, Step, SyncError, stamp};
use crate::model::{NodeId, Stamp};
use crate::remote::RemoteProvider;
use crate::state::State;

#[derive(Debug, Clone)]
pub struct SimConfig {
    pub devices: usize,
    pub steps: usize,
    /// Remote faults during the random phase.
    pub faults: bool,
    /// Crashes during the random phase (at engine crash points and between steps).
    pub crashes: bool,
    /// Devices with a case-insensitive filesystem (Windows/macOS), by index.
    pub case_insensitive: Vec<usize>,
    /// Remote with real compare-and-swap instead of Drive's emulated one.
    pub remote_cas: bool,
}

impl Default for SimConfig {
    fn default() -> Self {
        Self { devices: 3, steps: 300, faults: true, crashes: true, case_insensitive: vec![2], remote_cas: false }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SimStats {
    pub user_actions: usize,
    pub sync_steps: usize,
    pub crashes: usize,
    pub conflicts: usize,
    pub merges: usize,
    pub final_files: usize,
    /// Hash of the whole trace: equal across runs of the same seed (determinism check).
    pub trace_hash: u64,
}

#[derive(Debug, Clone)]
pub struct SimFailure {
    pub seed: u64,
    pub message: String,
    /// The last actions before the failure.
    pub trace: Vec<String>,
}

impl std::fmt::Display for SimFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        writeln!(f, "sync simulation failed (seed {}): {}", self.seed, self.message)?;
        writeln!(f, "last actions:")?;
        for line in &self.trace {
            writeln!(f, "  {line}")?;
        }
        Ok(())
    }
}

const VAULT_ID: &str = "01SIMVAULT0000000000000000";

/// Shared simulation clock and chaos switch.
#[derive(Clone)]
struct World {
    clock_ms: Arc<AtomicU64>,
    chaos: Arc<AtomicBool>,
}

struct SimEnv {
    world: World,
    device: usize,
    ids: Arc<AtomicU64>,
    rng: SplitMix,
    crash_p: f64,
}

impl Env for SimEnv {
    fn now(&self) -> Stamp {
        stamp(self.world.clock_ms.load(Ordering::Relaxed), 0)
    }

    fn new_node_id(&mut self) -> NodeId {
        NodeId(format!("d{}n{}", self.device, self.ids.fetch_add(1, Ordering::Relaxed)))
    }

    fn crash_point(&mut self, at: &'static str) -> Result<(), SyncError> {
        if self.world.chaos.load(Ordering::Relaxed) && self.rng.f64() < self.crash_p {
            return Err(SyncError::Crashed(at));
        }
        Ok(())
    }
}

struct Device {
    name: String,
    fs: MemFs,
    engine: Option<Engine>,
    db: String,
    /// Keeps the shared in-memory database (this device's "disk") alive across crashes.
    _disk: State,
    ids: Arc<AtomicU64>,
    boots: u64,
}

struct Sim {
    seed: u64,
    cfg: SimConfig,
    rng: SplitMix,
    world: World,
    remote: Arc<FakeRemote>,
    devices: Vec<Device>,
    tokens: BTreeSet<String>,
    acked: BTreeSet<String>,
    next_token: u64,
    next_name: u64,
    trace: VecDeque<String>,
    trace_hash: u64,
    stats: SimStats,
}

static DB_SEQ: AtomicU64 = AtomicU64::new(0);

pub fn run(seed: u64, cfg: &SimConfig) -> Result<SimStats, SimFailure> {
    let mut sim = Sim::new(seed, cfg.clone());
    let res = sim.run();
    match res {
        Ok(()) => {
            sim.stats.trace_hash = sim.trace_hash;
            Ok(sim.stats)
        }
        Err(message) => Err(SimFailure { seed, message, trace: sim.trace.into_iter().collect() }),
    }
}

impl Sim {
    fn new(seed: u64, cfg: SimConfig) -> Self {
        let world =
            World { clock_ms: Arc::new(AtomicU64::new(1_764_000_000_000)), chaos: Arc::new(AtomicBool::new(true)) };
        let remote = Arc::new(FakeRemote::with_cas(seed, cfg.remote_cas));
        if cfg.faults {
            remote.set_faults(Faults::chaos());
        }
        let devices = (0..cfg.devices)
            .map(|i| {
                let db = format!("synapse-sim-{}-{seed}-{i}", DB_SEQ.fetch_add(1, Ordering::Relaxed));
                Device {
                    name: format!("dev{i}"),
                    fs: MemFs::vault(VAULT_ID, cfg.case_insensitive.contains(&i)),
                    engine: None,
                    _disk: State::open_shared_memory(&db).expect("sim state"),
                    db,
                    ids: Arc::new(AtomicU64::new(0)),
                    boots: 0,
                }
            })
            .collect();
        Self {
            seed,
            rng: SplitMix::new(seed),
            cfg,
            world,
            remote,
            devices,
            tokens: BTreeSet::new(),
            acked: BTreeSet::new(),
            next_token: 0,
            next_name: 0,
            trace: VecDeque::new(),
            trace_hash: 0xcbf2_9ce4_8422_2325,
            stats: SimStats::default(),
        }
    }

    fn log(&mut self, line: String) {
        for b in line.bytes() {
            self.trace_hash = (self.trace_hash ^ u64::from(b)).wrapping_mul(0x100_0000_01b3);
        }
        if self.trace.len() == trace_cap() {
            self.trace.pop_front();
        }
        self.trace.push_back(line);
    }

    fn engine(&mut self, d: usize) -> &mut Engine {
        let dev = &mut self.devices[d];
        if dev.engine.is_none() {
            dev.boots += 1;
            let env = SimEnv {
                world: self.world.clone(),
                device: d,
                ids: dev.ids.clone(),
                rng: SplitMix::new(self.seed ^ ((d as u64) << 32) ^ dev.boots.wrapping_mul(0x9E37)),
                crash_p: if self.cfg.crashes { 0.03 } else { 0.0 },
            };
            let state = State::open_shared_memory(&dev.db).expect("sim state");
            let remote: Arc<dyn RemoteProvider> = self.remote.clone();
            dev.engine = Some(Engine::new(
                Box::new(dev.fs.clone()),
                remote,
                state,
                Box::new(env),
                EngineConfig::new(VAULT_ID, "Sim", dev.name.clone()),
            ));
        }
        dev.engine.as_mut().expect("just created")
    }

    fn run(&mut self) -> Result<(), String> {
        for _ in 0..self.cfg.steps {
            self.world.clock_ms.fetch_add(1_000 + self.rng.below(60_000), Ordering::Relaxed);
            let d = self.rng.below(self.cfg.devices as u64) as usize;
            let roll = self.rng.f64();
            if roll < 0.35 {
                self.user_action(d);
            } else if roll < 0.95 || !self.cfg.crashes {
                self.sync_step(d)?;
            } else {
                self.crash(d, "between steps");
            }
        }
        // quiesce
        self.world.chaos.store(false, Ordering::Relaxed);
        self.remote.set_faults(Faults::default());
        let mut quiet = false;
        for round in 0..12 {
            quiet = true;
            for d in 0..self.cfg.devices {
                // like Engine::sync, but logging every op
                for cycle in 0..8 {
                    let planned = self
                        .engine(d)
                        .begin(Options { allow_mass_delete: true })
                        .map_err(|e| format!("quiesce: dev{d}: {e}"))?;
                    match planned {
                        Begin::Paused(p) => return Err(format!("dev{d} paused during quiesce: {p:?}")),
                        Begin::Planned(0) => break,
                        Begin::Planned(n) => {
                            quiet = false;
                            self.log(format!("quiesce r{round} dev{d} c{cycle}: {n} ops"));
                        }
                    }
                    loop {
                        let step = self.engine(d).step().map_err(|e| format!("quiesce: dev{d}: {e}"))?;
                        if step == Step::Idle {
                            break;
                        }
                        self.log(format!("quiesce dev{d}: {step:?}"));
                    }
                }
            }
            if quiet {
                break;
            }
        }
        if !quiet {
            return Err("termination: devices still had work after 12 rounds".into());
        }
        self.check()
    }

    fn sync_step(&mut self, d: usize) -> Result<(), String> {
        self.stats.sync_steps += 1;
        let engine = self.engine(d);
        let res = if engine.in_cycle() {
            engine.step().map(|s| format!("{s:?}"))
        } else {
            engine.begin(Options { allow_mass_delete: true }).map(|b| match b {
                Begin::Planned(n) => format!("begin: {n} ops"),
                Begin::Paused(p) => format!("paused: {p:?}"),
            })
        };
        match res {
            Ok(s) => {
                let s =
                    if s.chars().count() > 400 { format!("{}…", s.chars().take(400).collect::<String>()) } else { s };
                self.log(format!("dev{d} sync {s}"));
                Ok(())
            }
            Err(SyncError::Crashed(at)) => {
                self.crash(d, at);
                Ok(())
            }
            Err(SyncError::Remote(e)) => {
                self.log(format!("dev{d} sync remote error: {e}"));
                Ok(())
            }
            Err(e) => Err(format!("dev{d}: unexpected engine error: {e}")),
        }
    }

    fn crash(&mut self, d: usize, at: &str) {
        self.stats.crashes += 1;
        self.devices[d].engine = None;
        self.log(format!("dev{d} CRASH at {at}"));
    }

    fn token(&mut self) -> String {
        self.next_token += 1;
        let t = format!("t{}", self.next_token);
        self.tokens.insert(t.clone());
        t
    }

    fn ack(&mut self, content: &[u8]) {
        for t in tokens_in(content) {
            self.acked.insert(t);
        }
    }

    fn user_files(&self, d: usize) -> Vec<String> {
        self.devices[d]
            .fs
            .files()
            .keys()
            .filter(|p| p.as_str() != super::memfs::MANIFEST)
            .map(|p| p.as_str().to_owned())
            .collect()
    }

    fn user_action(&mut self, d: usize) {
        self.stats.user_actions += 1;
        let files = self.user_files(d);
        let fs = self.devices[d].fs.clone();
        let roll = self.rng.f64();
        if files.is_empty() || roll < 0.22 {
            // create
            const DIRS: [&str; 4] = ["", "A/", "A/B/", "C/"];
            let dir = DIRS[self.rng.below(4) as usize];
            self.next_name += 1;
            let shared = self.rng.f64();
            let name = if shared < 0.06 {
                "Daily.md".to_owned() // same name on several devices: create/create, appends
            } else if shared < 0.08 {
                "daily.md".to_owned() // case variant: clashes on case-insensitive devices
            } else if shared < 0.16 {
                format!("n{}.bin", self.next_name)
            } else {
                format!("n{}.md", self.next_name)
            };
            let path = format!("{dir}{name}");
            if fs.get(&path).is_some() {
                return;
            }
            let lines: Vec<String> = (0..1 + self.rng.below(4)).map(|_| self.token()).collect();
            let body = lines.iter().map(|l| format!("{l}\n")).collect::<String>();
            fs.put(&path, body.as_bytes());
            self.log(format!("dev{d} user create {path} {lines:?}"));
            return;
        }
        let path = files[self.rng.below(files.len() as u64) as usize].clone();
        let Some(old) = fs.get(&path) else { return };
        self.ack(&old);
        if roll < 0.62 {
            // edit: replace / insert / delete a line, or append
            let mut lines: Vec<String> = String::from_utf8_lossy(&old).lines().map(str::to_owned).collect();
            let kind = self.rng.below(4);
            let i = if lines.is_empty() { 0 } else { self.rng.below(lines.len() as u64) as usize };
            let what = match kind {
                0 if !lines.is_empty() => {
                    let t = self.token();
                    lines[i] = t.clone();
                    format!("replace line {i} with {t}")
                }
                1 => {
                    let t = self.token();
                    lines.insert(i.min(lines.len()), t.clone());
                    format!("insert {t} at {i}")
                }
                2 if lines.len() > 1 => {
                    lines.remove(i);
                    format!("delete line {i}")
                }
                _ => {
                    let t = self.token();
                    lines.push(t.clone());
                    format!("append {t}")
                }
            };
            let body: String = lines.iter().map(|l| format!("{l}\n")).collect();
            fs.put(&path, body.as_bytes());
            self.log(format!("dev{d} user edit {path}: {what}"));
        } else if roll < 0.82 {
            const DIRS: [&str; 3] = ["", "A/", "D/"];
            let dir = DIRS[self.rng.below(3) as usize];
            self.next_name += 1;
            let ext = path.rsplit('.').next().unwrap_or("md");
            let to = format!("{dir}m{}.{ext}", self.next_name);
            let ok = fs.mv(&path, &to);
            self.log(format!("dev{d} user rename {path} -> {to} ({ok})"));
        } else {
            fs.remove(&path);
            self.log(format!("dev{d} user delete {path}"));
        }
    }

    fn check(&mut self) -> Result<(), String> {
        let remote = self.remote.tree();
        // convergence: every device equals the remote tree (case-insensitive devices compare by key)
        for d in 0..self.cfg.devices {
            let local: BTreeMap<String, Vec<u8>> =
                self.devices[d].fs.files().into_iter().map(|(p, b)| (p.as_str().to_owned(), b)).collect();
            if local != remote {
                let only_local: Vec<_> = local.keys().filter(|k| !remote.contains_key(*k)).collect();
                let only_remote: Vec<_> = remote.keys().filter(|k| !local.contains_key(*k)).collect();
                let differ: Vec<_> =
                    local.iter().filter(|(k, v)| remote.get(*k).is_some_and(|r| r != *v)).map(|(k, _)| k).collect();
                let differ: Vec<String> = differ.into_iter().cloned().collect();
                let base: Vec<String> = self
                    .engine(d)
                    .state()
                    .read()
                    .base_rows()
                    .map_err(|e| e.to_string())?
                    .into_iter()
                    .filter(|b| differ.iter().chain(only_local.iter().copied()).any(|p| *p == b.path.as_str()))
                    .map(|b| format!("{b:?}"))
                    .collect();
                let ids: Vec<String> = differ
                    .iter()
                    .filter_map(|p| self.remote.find(p))
                    .map(|id| format!("{id} {:?}", self.remote.stat(&id)))
                    .collect();
                return Err(format!(
                    "convergence: dev{d} differs from remote: only local {only_local:?}, only remote {only_remote:?}, different content {differ:?}\n  base: {base:?}\n  remote: {ids:?}"
                ));
            }
        }
        // no journal leftovers, and idempotence: one more cycle plans nothing
        for d in 0..self.cfg.devices {
            let engine = self.engine(d);
            if !engine.state().read().journal().map_err(|e| e.to_string())?.is_empty() {
                return Err(format!("dev{d}: journal not empty after quiesce"));
            }
            match engine.begin(Options::default()).map_err(|e| e.to_string())? {
                Begin::Planned(0) => {}
                other => return Err(format!("idempotence: dev{d} planned {other:?} after quiesce")),
            }
            let _ = engine.step();
            if engine.step().map_err(|e| e.to_string())? != Step::Idle {
                return Err(format!("dev{d}: cycle not idle"));
            }
        }
        // no lost edit
        let live: BTreeSet<String> = remote.values().flat_map(|b| tokens_in(b)).collect();
        let mut must_survive: BTreeSet<String> = self.tokens.difference(&self.acked).cloned().collect();
        must_survive.extend(self.remote.phantom_tokens().into_iter().filter(|t| !self.acked.contains(t)));
        let lost: Vec<&String> = must_survive.iter().filter(|t| !live.contains(*t)).collect();
        if !lost.is_empty() {
            return Err(format!("lost edits: {lost:?}"));
        }
        // stats
        let st = self.engine(0).state().read().conflicts().map_err(|e| e.to_string())?;
        self.stats.conflicts = st.iter().filter(|c| !c.kind.starts_with("merged")).count();
        self.stats.merges = st.iter().filter(|c| c.kind.starts_with("merged")).count();
        self.stats.final_files = remote.len();
        Ok(())
    }
}

fn tokens_in(content: &[u8]) -> Vec<String> {
    String::from_utf8_lossy(content)
        .lines()
        .map(str::trim)
        .filter(|l| (l.starts_with('t') || l.starts_with("phantom")) && l.len() > 1)
        .filter(|l| l.trim_start_matches("phantom").trim_start_matches('t').chars().all(|c| c.is_ascii_digit()))
        .map(str::to_owned)
        .collect()
}

/// How many trace lines to keep (`SYNAPSE_SIM_TRACE=n` to see more when debugging a seed).
fn trace_cap() -> usize {
    std::env::var("SYNAPSE_SIM_TRACE").ok().and_then(|v| v.parse().ok()).unwrap_or(80)
}
