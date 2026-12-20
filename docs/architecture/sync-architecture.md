# Sync Architecture

> Status: **M0 draft for approval** · Full research, API facts, prior-art failure analysis and pseudo-code: [google-drive-sync-research](../research/google-drive-sync-research.md) · Decision: [ADR-003](../decisions/ADR-003-google-drive-sync.md)

## 1. Concept primer: why sync is hard

Two devices edit offline, then reconnect. Comparing timestamps ("newest wins") silently destroys one side's work, and clocks lie. Robust sync instead asks, for each file: *what did both sides agree on last time (the **base**), and who changed what since?* That is **three-way reconciliation**. Changes on only one side propagate. Changes on both sides are a **conflict**, which is either merged automatically when the edits don't overlap or preserved as two versions for the user to resolve. Nothing is overwritten without a copy existing somewhere.

## 2. Boundary

| Synced (canonical) | Never synced |
|---|---|
| `*.md`, attachments, user source files, `.synapse/` (vault.json, templates, types, shared settings, per-device feedback logs) | `synapse.db`, Qdrant storage, embeddings, caches, history store, temp files, device UI state, credentials, `.synapse-tmp/` |

Ignore rules: built-in list + `.synapse/syncignore` (gitignore syntax).

## 3. Modes

| Mode | Who moves bytes | When to use |
|---|---|---|
| **Built-in Google Drive** (default offering) | Synapse sync engine | Primary design target (M3) |
| **External folder sync** | Syncthing / rclone bisync / Drive for Desktop / Dropbox | Zero-config fallback; supported from M1, since watcher + reconcile scan already exist. Synapse recognises other tools' conflict-file patterns and ignores their temp files. |
| Future adapters | Dropbox, OneDrive, WebDAV, S3 via the `RemoteProvider` trait | Post-M7 |

Built-in sync **refuses to enable** on a folder that another sync engine manages (detects `.stfolder`, `CloudStorage/`, `.dropbox`, rclone locks), because double sync is a classic data-loss source.

## 4. Google Drive specifics (decided)

- **OAuth:** Desktop-app client, **PKCE (S256) + loopback redirect** on `127.0.0.1:<random>` via the system browser (custom URI schemes are not supported by Google for desktop). The client secret ships in the binary and is not treated as secret. The refresh token lives in the OS keyring. The Cloud project must be **In production** (Testing status expires refresh tokens after 7 days).
- **Scope: `drive.file` only.** Non-sensitive: only brand verification, no restricted-scope review or annual CASA audit. Vault lives as a normal, **visible** folder `My Drive/Synapse/<Vault>/`, so notes remain accessible outside Synapse.
  - Consequence: files added to that folder *outside Synapse* (Drive web, Drive for Desktop) are invisible until imported via **"Import from Google Drive…"** (Google Picker grants access to the picked files). Documented clearly in UI copy.
  - Not `appDataFolder`: hidden from the user, deleted on app uninstall, which violates portability.
  - Future: an "advanced: use your own Google Cloud client" option for full-`drive` scope (rclone model).
- **Change detection:** `changes.list` with a persisted page token. Content equality via `sha256Checksum`/`md5Checksum` (blob files only). Revisions via `headRevisionId`. Our stable `node_id` is stored in `appProperties.synapseNodeId`.
- **No conditional writes in Drive v3** (no etag / `If-Match`). The engine **emulates compare-and-swap**: pre-check the head revision before upload, audit revisions after upload, and if a write raced in, pin it `keepForever`, download it and turn it into a conflict copy. Providers with real CAS (Dropbox, Graph, WebDAV, S3) use it natively; capability flags on the provider decide.
- **Idempotent creates** with pre-generated file IDs (`files.generateIds`), so retries never duplicate.
- **Quotas:** per-project and per-user unit quotas, so polling is adaptive (fast after local activity, slow when idle), with exponential backoff + jitter on 403/429/5xx (`backon`). Push notifications need a public webhook server, which a local-first app can't provide, so Synapse polls.
- **Revisions on Drive are short-lived** (~30 days / 100 versions for blobs). Version history is therefore primarily the **local content-addressed version store** (shared with the editor's file history), with Drive revisions as a secondary source.

## 5. Engine

> Implementation: `crates/synapse-sync`; plan, decisions and simulation results in [sync-engine-plan](sync-engine-plan.md).

### 5.1 State (device-local SQLite; authoritative schema in research §5.3)
`account`, `vault_link` (remote root, change cursor), `local_node`, `remote_node`, `base`, `journal` (intent log), `conflict`, `version` + `history` (content-addressed store). These **replace** the `sync_*` placeholders sketched in [data-model §6](data-model.md#6-sqlite-schema-device-local-synapsedb). The version store is shared with local file history.

### 5.2 Cycle
```text
trigger (watcher debounce | adaptive poll | manual | network-up)
 0 preflight    token? vault sentinel (vault.json id) matches? root reachable? → else pause with reason
 1 scan_local   walk + ignore rules; reuse hash when (size, mtime, file identity) unchanged and not "racy"
 2 fetch_remote changes_since(cursor) → remote_node; commit cursor in same txn
 3 reconcile    pair Local/Remote via Base; detect renames (file identity → unique hash match)
 4 plan         ordered ops (mkdir → renames → content → deletes last); safety guards; journal 'planned'
 5 execute      bounded concurrency; in_flight → I/O → verify → txn{update base; done}
                conflicts → conflict center, node re-queued
 6 commit       idle, or schedule another cycle if anything changed meanwhile
```

### 5.3 Decision rules (summary of research §4.2)
- One side changed → propagate. Both changed to identical content → refresh base.
- **Edit/edit on Markdown** → conservative **diff3** (`diffy::merge`) *only with a true base and zero overlapping hunks*, plus sanity checks (valid UTF-8, frontmatter parses, no duplicated blocks). Otherwise a **conflict copy**: canonical path takes the remote version (so all devices converge), local version saved as `Name (conflict 2026-11-28 1432 <device>).md`. Never `<<<<<<<` markers in notes.
- **Append-only special case** (daily notes, inbox lists): both sides appended at end of file → union merge (both appends kept, ordered by device then time). Covered by the same sanity checks.
- **Edit vs delete → edit wins**, and the user is notified.
- **Rename/rename** → remote name wins (no content risk; informational).
- **Binary edit/edit** → conflict copy always.
- Renames and content are reconciled independently: "renamed on A + edited on B" = renamed and edited.

### 5.4 Safety guards (non-negotiable)
1. **Vault sentinel:** abort if the local root is missing/empty or `vault.json` id mismatches (unmounted drive ≠ "user deleted everything").
2. **Mass-delete guard:** pause and ask if a run would trash > 20% of nodes or > 50 files.
3. **First sync / relink is a union** (no deletes); same path with different content → conflict copy.
4. **Sync never hard-deletes**: local → system/vault trash, remote → Drive trash.
5. **Editor coordination:** shared per-path lock + dirty-buffer flag. Sync never replaces a file with unsaved edits; it produces a merge or conflict instead.
6. **Atomic local writes:** download to `.synapse-tmp/` on the same volume → verify hash → fsync → local CAS (target still equals base?) → snapshot old bytes into the version store → atomic rename.
7. **Intent journal** with re-verification on startup (not blind replay), so a crash at any point is recoverable.

### 5.5 Cross-platform names
Portable-name policy on creation (Windows-illegal characters, reserved names, trailing dots/spaces). Paths compared as **NFC + case-fold**. Case-only collisions and Drive duplicate names are renamed with a conflict suffix. Incoming non-portable remote names are **blocked with a one-click fix**, not silently mangled. Long paths supported (`\\?\` on Windows).

## 6. UX
Status bar state (Synced / Syncing n / Paused (reason) / Offline / Error), sync activity log, **Conflict center** (3-way diff, keep mine / theirs / both / merge editor; auto-merges listed with "view diff" and "revert"), **Versions** panel per file, pause/resume, bandwidth limit, "Reset sync state" (safe full reconcile).

## 7. Testing (see research §5.6)
FakeProvider (Drive semantics without CAS, plus CAS variant) + FakeFs (case-insensitive, NFD, Windows names, crash points) + **deterministic multi-device simulation** with seeded fault injection and crashes at every journal state. Property invariants: **no lost write**, **convergence**, **idempotence**, **termination**, **no hard delete**. Golden tests for every decision-table row and for known failure stories from other tools. Nightly live contract tests against a real test account.

## 8. Spikes required before M3 implementation (from research §8)
1. **Blocker:** confirm `drive.file` files created on device A are visible to device B (same Cloud project, separate installs). If false, fallback: `drive` scope via user-supplied OAuth client, or external-sync mode as the primary recommendation.
2. ~~Does a Picker folder selection grant access to the folder's existing children?~~ **Resolved (2026-12-20):** no. Picking a folder grants only the folder itself (Synapse can create files in it), not its existing or later children; see docs/implementation/spikes/drive-picker.md. Existing Drive trees come in through the local disk; "Import from Google Drive…" picks files.
3. `If-Match` support, `sha256Checksum` latency after upload, revision download semantics, `changes.list` quota cost.

Recommendation: run spike 1 **early in M1** (it's a half-day script with two OAuth sessions), so M3 isn't blocked by a surprise.
