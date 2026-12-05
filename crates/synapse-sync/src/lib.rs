//! Synapse sync: a provider-independent, three-way reconciling sync engine (ADR-003).
//!
//! Start with `docs/architecture/sync-engine-plan.md`. In short:
//! * [`reconcile`] decides what to do (pure, golden-tested),
//! * [`engine`] does it safely (CAS everywhere, journal, guards),
//! * [`merge`] auto-merges Markdown conservatively,
//! * `testkit` (feature) simulates many devices against a fake Drive with faults and crashes.
//!
//! Rules this crate enforces (CLAUDE.md non-negotiables 5 and 2): never hard-delete, never
//! decide by timestamps, never silently overwrite (edit beats delete; conflicts keep both
//! versions); sync state lives in app-data, never in the vault.

pub mod engine;
pub mod local;
pub mod merge;
pub mod model;
pub mod reconcile;
pub mod remote;
pub mod state;
pub mod vault_fs;

#[cfg(feature = "testkit")]
pub mod testkit;

pub use engine::{Begin, Engine, EngineConfig, Env, Options, PauseReason, Report, Step, SyncError, SystemEnv};
pub use local::{Expect, LocalError, LocalFile, LocalFs};
pub use remote::{Capabilities, RemoteError, RemoteProvider, WriteOutcome};
pub use state::State;
