# Sync engine + simulation harness — implementation plan (M3 weeks 1–2)

> Status: **done** (2026-12-05); results in §5 · Design: [sync-architecture](sync-architecture.md), [ADR-003](../decisions/ADR-003-google-drive-sync.md), [research §4–5](../research/google-drive-sync-research.md#4-sync-algorithm-design)

## 1. Problem

Sync is the riskiest part of Synapse: a bug here can lose notes on every device at once. Bugs in sync
are usually rare interleavings: device A uploads while device B is half-way through a cycle, the app
is killed between "file written" and "state saved", the network times out *after* the server applied
a write. Hand-written tests don't reach them. So the roadmap builds the **simulation harness first**
and develops the engine inside it.

## 2. Solution

A new crate, `crates/synapse-sync`, with no Tauri and no network code:

| Module | Role |
|---|---|
| `model` | `NodeId`, `RemoteId`, `Rev`, `RemoteEntry`, `RemoteChange`, `Cursor` |
| `remote` | `RemoteProvider` trait (blocking) + `Capabilities` + `WriteOutcome` |
| `local` | `LocalFs` trait: scan, read, CAS write/rename/trash, version blobs, vault sentinel |
| `state` | Device-local SQLite (`sync.db`): `meta`, `remote_node`, `base`, `journal`, `conflict` |
| `reconcile` | **Pure** function (Local, Remote, Base) → decisions. One golden test per table row |
| `merge` | Conservative line diff3 (on `similar`), append-only union, sanity checks |
| `engine` | Cycle: preflight → scan → fetch → reconcile → plan (+guards) → execute (journal) |
| `testkit` (feature) | `FakeRemote` (Drive semantics, no CAS, faults), `MemFs`, the multi-device simulator |

### 2.1 How the simulator works

```text
seed ──► PRNG ──► for step in 0..N:
                     pick: a user action on device d   (create / edit / append / rename / delete)
                       or: one sync *step* on device d   (one op of its current cycle)
                       or: crash device d                (drop the engine; disk + sync.db survive)
                     faults on FakeRemote: transient errors, timeout-after-apply,
                                           racing write inside an upload, duplicate change pages
          then: faults off, every device syncs until quiet
          then: check invariants (below); on failure print the seed
```

Devices interleave **per operation**, not per cycle, so "B uploads while A is mid-cycle" happens
naturally and exercises the emulated compare-and-swap path.

### 2.2 Invariants checked after every simulated run

- **No lost edit.** Every line a user typed that no user later *saw* (edited, deleted or renamed a
  file containing it) still exists in some file after convergence: canonical, merged or conflict copy.
- **Convergence.** All devices and the remote hold byte-identical trees.
- **Idempotence.** One more cycle on any device plans zero operations.
- **Termination.** Quiescence within a bounded number of rounds.
- **No hard delete.** Structural: neither trait has a hard-delete method. Removed files go to the
  local trash (with a history copy) or to Drive trash.

### 2.3 Crash recovery: state-based, journal only where state can't tell

Reconcile compares *current reality* (local scan, remote feed) with the *base*. Most interrupted ops
heal on the next cycle without any journal. For example, if an upload finished but the base wasn't
saved, the next cycle sees "both sides changed, to identical content" and only refreshes the base.
The one case state can't resolve is a **remote create** whose ID never reached the base. Creates use
pre-generated IDs, the journal records the ID first, and startup recovery `stat`s it to re-link the
file. Conflict copies are de-duplicated by content, so a repeated conflict step never writes a copy twice.

## 3. Decisions and trade-offs

| Decision | Why | Cost |
|---|---|---|
| **Blocking** provider trait, engine on its own thread | Deterministic simulation without an async runtime; the app already runs vault work on threads. The research sketch used `async_trait`; this changes no ADR. | Upload concurrency comes later via a small worker pool |
| Own diff3 on `similar` (already in the dependency tree via `insta`) instead of `diffy` | No new dependency; the "zero overlapping hunks" rule is ours to define exactly | ~150 lines to own; covered by property tests |
| Paths compared by `collision_key` (NFC + lowercase) everywhere, Linux included | A vault must stay valid on Windows and macOS | Two notes differing only in case get a conflict rename |
| Remote duplicate names: the lowest remote ID keeps the name; the others get `(conflict <id>)` | Every device computes the same rename, so it converges | — |
| Folders exist only implicitly (files carry paths); empty folders aren't synced | Simpler model; Drive folders are created on demand with pre-generated IDs | Empty folders don't travel (known limitation) |
| Sync scope = index ignore rules **minus `.synapse/`** | `vault.json` (the sentinel), templates and feedback logs must sync | Two ignore lists to keep apart (tested) |
| Mass-delete guard pauses the whole cycle | Simple and safe | User confirms, then the cycle re-runs |

## 4. Acceptance for this step

1. Golden tests for every row of the research §4.2 reconcile table, plus renames, duplicates and create/create.
2. diff3: property tests (non-overlapping edits always merge and keep both; overlapping edits never auto-merge).
3. Simulator: 2–3 devices, ≥ 500 seeds in `cargo test` (more in `synapse sync-sim --seeds N`), all
   invariants green, crash and fault injection on, and the same seed reproduces the same run.
4. Guards: missing or foreign `vault.json` pauses; mass delete pauses until confirmed.
5. `LocalFs` adapter over the real `Vault` (atomic CAS writes, history), with an end-to-end test on
   temp folders against `FakeRemote`.

Next (week 3+): Google Drive client (OAuth PKCE + keyring, `drive.file`), done: see
[drive-provider.md](drive-provider.md). Then wiring into `src-tauri`, status bar, conflict center.

## 5. Results (2026-12-05)

All five acceptance points met:

| Check | Result |
|---|---|
| Reconcile golden tests (every §4.2 row, renames, duplicates, case variants, sentinel) | 30 tests in `reconcile.rs` |
| diff3 / append-union | unit + 3 property tests in `merge.rs` |
| Simulation in `cargo test` | 530 seeds (Drive semantics, CAS provider, two case-insensitive devices, long calm runs) + determinism check |
| Large sweeps (`just sync-sim`) | 5,000 Drive-semantics seeds (~92k injected crashes), 2,000 CAS seeds, 1,000 four-device seeds, 300 long two-device seeds, 3,000 calm seeds: all invariants green |
| Real folders (`tests/real_vault.rs`) | merge, conflict copy, `.synapse/` syncs, vault-missing pause, mass-delete pause, root-in-trash pause, edit beats delete |

### Bugs the simulator found before any real data was at risk

Each one is now a regression test.

1. **Two devices linking at once.** Both upload `vault.json`; the duplicate fix renamed one away,
   so that device lost its sentinel and paused forever. Fix: identical remote duplicates go to the
   trash instead of being renamed; a synced file whose remote copy vanished re-pairs with a new
   remote file at the same path; the sentinel is never trashed locally (re-uploaded instead).
2. **Crash right after an upload skipped Drive's race audit.** If another writer's revision landed
   between our pre-check and our upload, and the app died before the audit, that revision was
   buried in Drive's history. Fix: content uploads are journaled with the expected revision;
   recovery lists the revisions after it and rescues any that precede ours as conflict copies.
3. **Create recovery trusted the current remote revision.** A file created just before a crash and
   then edited on another device was recorded as "already seen", so the edit never arrived. Fix:
   recovery records the remote revision as unknown; the next cycle compares contents.
4. **Case variants on a case-sensitive disk** (`Daily.md` and `daily.md`): pairing picked the
   wrong one, then a case-only rename failed forever (livelock). Fix: prefer the exact spelling.
5. **Case-only respelling ran before the rename that freed its target** (livelock). Fix: its own
   phase after renames.

### How to use it

- `just sync-sim 0 5000` (add `--cas`, `--devices 4`, `--steps 2000`, `--calm`).
- A failure prints the seed and the last 80 actions; `SYNAPSE_SIM_TRACE=100000 synapse sync-sim --seed N`
  prints the whole run. The same seed always replays the same run.
