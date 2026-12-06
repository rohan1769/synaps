# ADR-003: Google Drive synchronisation — built-in engine, `drive.file` scope, three-way reconciliation

- **Status:** Accepted (2026-11-28, M0 approval). The `drive.file` spike condition was met on 2026-12-06 ([spike write-up](../implementation/spikes/drive-file.md)).
- **Date:** 2026-11-28
- **Details:** [sync-architecture](../architecture/sync-architecture.md), [research](../research/google-drive-sync-research.md)

## Context
Canonical files must sync across desktops through Google Drive, with offline edits, no silent overwrites, preserved conflicts, version recovery and a provider-independent engine. Drive v3 lacks conditional writes, keeps blob revisions briefly and gates broad scopes behind costly verification.

## Decision
1. Build a **provider-independent sync engine** in Rust (`RemoteProvider` trait with capability flags) with **three-way reconciliation** (local / remote / per-device base), a durable **intent journal**, **content-hash** (not timestamp) change detection, and **emulated CAS** for Drive.
2. Use OAuth **Desktop client + PKCE + loopback**, tokens in the OS keyring, and request **only `drive.file`**. The vault is a visible folder `My Drive/Synapse/<Vault>/`. Provide "Import from Google Drive…" via the Picker for files added outside Synapse.
3. Conflicts: conservative diff3 auto-merge for Markdown (true base, zero overlap, sanity checks); otherwise a conflict copy with the extension preserved, plus a resolution UI. Edit beats delete. Sync never hard-deletes.
4. Local content-addressed **version store** is the primary history; Drive revisions are secondary.
5. Support **external-sync mode** (Syncthing, rclone, Drive for Desktop) as a first-class alternative, and refuse built-in sync on folders managed by another engine.
6. Thin hand-written Drive client over `reqwest` (≈12 endpoints) instead of the generated `google-drive3` crate, for control over resumable uploads and fault injection.

## Alternatives considered
| Option | Why not |
|---|---|
| Full `drive` scope | Restricted scope: special verification, likely annual CASA security assessment. Disproportionate for a personal app; offered later as "bring your own OAuth client". |
| `appDataFolder` | Invisible to the user, deleted with the app, so not portable |
| Rely solely on Drive for Desktop | No official Linux client; online-only placeholders; violates "built-in, reliable sync" |
| Last-writer-wins by `modifiedTime` | Silent data loss; explicitly prohibited |
| CRDT text sync (Automerge/Yjs) | Requires storing CRDT history alongside Markdown and breaks the "plain files" model. Overkill for a single user with occasional concurrency. Revisit only if real-time multi-device editing becomes a goal. |

## Consequences
- **+** No verification burden; the user owns visible files; deterministic, testable engine; future providers plug in.
- **−** Files dropped into the Drive folder by other tools are invisible without an import step.
- **−** Drive's lack of CAS leaves a small race window; mitigated by post-write audit + `keepForever` rescue.
- **−** Sync is the highest-risk subsystem; it gets the heaviest test investment (deterministic simulation + property tests) and ships behind a "beta" label until two-device dogfooding passes.
