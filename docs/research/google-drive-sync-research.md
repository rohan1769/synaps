# Google Drive Sync — Research & Recommended Design

| | |
|---|---|
| **Project** | Synapse (local-first, Markdown-first Second Brain; Tauri 2 + Rust) |
| **Topic** | Built-in two-way sync with Google Drive; provider-independent sync engine |
| **Date** | 2026-11-28 |
| **Status** | Research (input to an ADR) |

Google API facts in this document were checked against developers.google.com on 2026-11-28. Items marked **[VERIFY]** could not be confirmed from official docs and must be settled by a spike against a real account before implementation.

---

## 0. Key decisions (TL;DR)

1. **OAuth:** "Desktop app" OAuth client, Authorization Code + **PKCE (S256)**, **loopback redirect** (`http://127.0.0.1:<random port>`), system browser. Custom URI schemes / deep links are **not supported** by Google for desktop clients. The client secret is embedded and treated as non-secret. The refresh token goes in the OS keyring.
2. **Scope:** request **only `https://www.googleapis.com/auth/drive.file`** (non-sensitive). The vault is mirrored into a **normal, user-visible folder** in My Drive (e.g. `My Drive/Synapse/<Vault name>/`), created by Synapse. The user can browse, download and share notes in the Drive UI. **Consequence:** Synapse **cannot see files that other apps or the Drive web UI *create*** in that folder. It *can* see edits, renames, moves and trashing of files Synapse created. Files from elsewhere can be adopted explicitly via the **desktop Google Picker** (`trigger_onepick=true`), which needs `drive.file` as the only scope. Do not request `drive.appdata` (it would break the Picker, and hidden data contradicts "my notes are mine").
3. **No full `drive` scope in the shipped client ID.** It is *restricted*: it needs restricted-scope verification and possibly an annual CASA assessment. Offer it later only as "bring your own OAuth client" for power users.
4. **No compare-and-swap on Drive v3.** There is no `etag` on the v3 File resource and no documented `If-Match`/412 precondition. Conflict safety must be emulated: pre-check `headRevisionId`/checksum, then post-write revision audit, and set `keepForever` to rescue an overwritten revision. The provider trait must model "has CAS / does not" because Dropbox, OneDrive, S3 and WebDAV *do* support conditional writes.
5. **Algorithm:** a Unison/Nucleus-style **three-way reconcile** (local scan vs remote change feed vs per-device *synced base*). Identity is the remote file ID plus content hashes, never timestamps. **Edits beat deletes.** Deletions go to trash, never hard delete. Mass-delete and empty-listing guards. Every operation goes through a durable intent journal. Every overwritten byte is first kept in a local version store.
6. **Markdown conflicts:** line-based **diff3 auto-merge only when hunks don't overlap**, then notify the user and keep both pre-merge versions in history. Overlapping hunks produce a **conflict copy** plus a resolution UI. Non-Markdown files always get conflict copies.
7. **Quotas constrain architecture.** One shared Cloud project means **all Synapse users share 1,000,000 quota units/min** (325,000/user/min). The new Standard/Scaled tiering applies from 2027-04-01. Change polling must be adaptive and cheap, and Drive push notifications need a public HTTPS webhook, which a desktop-only app can't host.
8. **Also support "external sync" mode** (point at a folder synced by Drive for Desktop, Syncthing or rclone). It costs little because the vault is already plain files. It needs conflict-file detection and a guard against running two sync engines on one folder.

---

## 1. OAuth 2.0 for a desktop app (2026)

### 1.1 Flow

Source: *OAuth 2.0 for iOS & Desktop Apps*, <https://developers.google.com/identity/protocols/oauth2/native-app>

| Topic | Fact (verified) | Implication for Synapse |
|---|---|---|
| Client type | Use the **"Desktop app"** client type for Windows/macOS/Linux apps. | One client ID for all desktop OSes. Mobile needs its own client IDs (iOS/Android types). |
| Public client | Desktop apps "cannot keep secrets" and are public clients. | The embedded client secret is not a security boundary. |
| `client_secret` | Google still issues one for Desktop clients, and the docs list it as **optional** in token exchange/refresh. **[VERIFY]**: some Google endpoints have historically rejected requests without it, so send it anyway. | Ship it in the binary. Do not treat leakage as an incident. |
| PKCE | "Always use PKCE". S256 is recommended. The verifier is 43–128 characters. | Required. |
| Redirect | **Loopback IP** (`127.0.0.1` or `[::1]`, any port) is the recommended mechanism. `localhost` works but may hit firewall issues. | Bind to an ephemeral port on 127.0.0.1 only. Accept a single request, validate `state`, then close. |
| Custom URI schemes | "no longer supported due to the risk of app impersonation" for desktop. | **Deep links (`synapse://`) are not usable for Google.** Keep `tauri-plugin-deep-link` for other providers or features. |
| OOB copy/paste | Deprecated, "no longer supported". | No manual-code fallback. A device-code flow exists only for limited-input devices, and Drive scopes are not allowed there. |
| Incremental auth | "not supported for installed apps or devices". | Request every needed scope in one consent. Another reason to keep the scope set to just `drive.file`. |
| Granular consent | Users can untick scopes. Check the `scope` field of the token response. | If `drive.file` was not granted, show "Sync needs Drive access" and stay local-only. |
| Revocation | `POST https://oauth2.googleapis.com/revoke?token=…`. It revokes **all** scopes granted to the project. | "Disconnect Google Drive" revokes, deletes the keyring entry, and keeps local files. |

**Implementation sketch (Rust/Tauri):**

```text
1. verifier = random 64 chars; challenge = BASE64URL(SHA256(verifier)); state = random
2. listener = TcpListener::bind("127.0.0.1:0"); port = listener.local_addr().port
3. open system browser (tauri-plugin-opener) →
   https://accounts.google.com/o/oauth2/v2/auth?client_id=…&redirect_uri=http://127.0.0.1:{port}
     &response_type=code&scope=https://www.googleapis.com/auth/drive.file
     &code_challenge={challenge}&code_challenge_method=S256&state={state}
     &access_type=offline&prompt=consent           # prompt=consent guarantees a refresh_token
4. accept one HTTP request on listener; check state; extract code; reply with a "you can close this tab" page
5. POST https://oauth2.googleapis.com/token (code, verifier, client_id, client_secret, redirect_uri)
6. store refresh_token in OS keyring (service="app.synapse", account="gdrive:{google_sub}")
   keep access_token in memory only (≈1h lifetime); refresh on 401 or ~5 min before expiry
```

The `oauth2` crate (v5) handles PKCE, state and token exchange. `tauri-plugin-oauth` provides a ready loopback server, or you can write a ~60-line one with `tokio`.

### 1.2 Refresh-token lifetime rules

Source: <https://developers.google.com/identity/protocols/oauth2> ("Refresh token expiration")

| Rule | Effect |
|---|---|
| Project in **"Testing"** publishing status, with scopes other than basic profile | Refresh token **expires in 7 days**. Users must log in weekly. **The project must be set to "In production" before release.** |
| **100 refresh tokens per Google Account per client ID** | The 101st silently invalidates the oldest. Each device or re-login uses one. This is fine, but never mint tokens in a loop. |
| Unused for **6 months** | The token is invalid. A machine that stays off for six months must re-auth. |
| User revoked access, or time-based access expired | The token is invalid. |
| Password change | Only affects tokens with Gmail scopes, so not Synapse. |

Handling: `invalid_grant` on refresh moves sync into the **`NeedsReauth`** state. Sync pauses, a banner appears, and local editing is never blocked.

### 1.3 Consent screen and verification

- **Non-sensitive scopes (`drive.file`, `drive.appdata`)** need only **brand verification** (app name, logo, homepage, privacy policy, authorized domain). Source: <https://developers.google.com/identity/protocols/oauth2/production-readiness/brand-verification>, <https://developers.google.com/workspace/drive/api/guides/api-specific-auth>
- **Restricted scopes (`drive`, `drive.readonly`, `drive.metadata*`, …)** need **restricted-scope verification**. Only certain app categories qualify, and "backup and sync" is one. Apps that can access restricted data "from or through a third-party server" also need a **security assessment by a Google-empanelled assessor (CASA)**, renewed **every 12 months**. Source: <https://developers.google.com/identity/protocols/oauth2/production-readiness/restricted-scope-verification>. Whether a purely on-device client is exempt from CASA is **not stated** **[VERIFY with Google]**. Expect an inquiry either way, and that the "capability" wording may still catch you.
- Unverified apps show an "unverified app" warning and have a user cap. Personal and testing use is exempt from verification.

### 1.4 Scope analysis

Source: <https://developers.google.com/workspace/drive/api/guides/api-specific-auth>, <https://developers.google.com/workspace/drive/api/guides/appdata>, <https://developers.google.com/workspace/drive/picker/guides/desktop-mobile-picker>

| | `drive.file` | `drive.appdata` (appDataFolder) | `drive` (full) |
|---|---|---|---|
| Classification | Non-sensitive | Non-sensitive | **Restricted** |
| Verification | Brand verification | Brand verification | Restricted-scope verification, likely CASA yearly, limited app categories |
| What the app sees | Files **the app created**, plus files the user **opened with / picked for** the app | Only its own hidden folder | Everything in My Drive (except other apps' appData) |
| Visible to the user in Drive UI | **Yes**, normal files and folders | **No**: "hidden from the user and from other Google Drive apps" | Yes |
| Portability outside Synapse | Full: download, share, open with other tools | **None**: data is trapped, and it is **deleted when the user removes the app** | Full |
| Sees files the user uploads via the web UI or Drive for Desktop | **No**, unless picked through the Picker | n/a | Yes |
| Sees edits/renames/moves/trash of app-created files made by other clients | Yes (same file ID, access already granted) | n/a | Yes |
| Can share or trash | Yes | **No**: sharing gives `notSupportedForAppDataFolderFiles`, and trashing is not allowed | Yes |
| Desktop Picker | **Allowed, and only when `drive.file` is the sole scope** | Breaks the Picker if combined | Breaks the Picker |
| `changes.list` | Accepted, and returns changes to accessible files | `spaces=appDataFolder` | Everything |

**Recommendation: `drive.file` only.**

- The vault lives in a visible folder that Synapse creates: `My Drive/Synapse/<VaultName>/…`. The folder carries `appProperties.synapseVaultId=<uuid>`, so other devices find it with `q = "appProperties has { key='synapseVaultId' and value='…' } and trashed=false"`.
- **User-visibility and portability trade-off.** The notes are ordinary `.md` files the user can open, download, share or back up from Drive at any time, which meets "accessible outside Synapse." The cost is that the folder is **write-mostly from Synapse's point of view**:
  - A file the user **creates** in that folder via drive.google.com, Drive for Desktop or another app is **invisible** to Synapse. Synapse can't even detect that it exists. Mitigations: (a) docs and UI copy: "Add files through Synapse or the 'Import from Drive' button"; (b) an **"Import from Google Drive…"** command that launches the desktop Picker (`prompt=consent&trigger_onepick=true&allow_multiple=true`), which grants `drive.file` access to the picked file IDs, then adopts them (moves them into the vault folder or copies them). Whether **picking a folder grants access to its children** is not documented; **verified 2026-12-20: it doesn't** (docs/implementation/spikes/drive-picker.md).
  - **Editing** an existing Synapse-created note in another tool that writes a *new revision of the same file ID* is visible and syncs normally. Tools that "save" by delete+create (some editors via Drive for Desktop) produce an invisible new file plus a visible deletion. The edit-beats-delete rule then resurrects the old version, so no data is lost, but the user's external edit is missed. Document this.
- **Cross-device access.** `drive.file` grants are believed to be per *user × Cloud project*, so a file created on device A is accessible from device B and from future mobile clients in the **same Cloud project** (mobile needs separate client IDs in that project). This is widely relied on (rclone documents the `drive.file` mode) but not stated verbatim on the Drive docs page **[VERIFY in spike — this is a blocker if false]**.
- **Future "full Drive" mode:** for users who want the app to see any file they drop into the folder, offer **"Use your own Google Cloud OAuth client"** (as rclone does) with the `drive` scope. Restricted-scope verification is then the user's own (personal-use exemption). Warn them to set their project to *In production*, or their tokens expire every 7 days.

---

## 2. Drive API v3 mechanics relevant to sync

### 2.1 Listing and change feed

- **Initial sync:** walk the vault folder tree with `files.list`, `q="'<folderId>' in parents and trashed=false"`, `pageSize=1000`, and explicit `fields=nextPageToken,files(id,name,mimeType,parents,md5Checksum,sha256Checksum,headRevisionId,version,size,modifiedTime,trashed,appProperties)`. Under `drive.file` you can also do one flat query, `q="appProperties has { key='synapseVaultId' and value='…' }"`, if every file is tagged. That avoids a BFS over folders and costs one list call per 1,000 files.
- **Take the start page token *before* the initial listing:** `changes.getStartPageToken` (5 quota units). Then changes that happen during the listing are replayed rather than lost. Replays must be idempotent.
- **Incremental:** `changes.list(pageToken, pageSize=1000, includeRemoved=true, spaces=drive, restrictToMyDrive=true, fields=nextPageToken,newStartPageToken,changes(fileId,removed,time,file(<same fields>)))`. Source: <https://developers.google.com/workspace/drive/api/reference/rest/v3/changes/list>, <https://developers.google.com/workspace/drive/api/guides/manage-changes>
  - Entries come oldest first. Follow `nextPageToken`. Persist **`newStartPageToken` only after the whole batch is durably applied** to the remote-state table, in the same SQLite transaction.
  - `removed=true` means the file was deleted or access was lost. Only `fileId` is reliable. Trashing shows up as `file.trashed=true`, not as removed.
  - The change feed covers the **whole accessible corpus**, not just the vault folder. Filter by ancestry: keep a `remote_nodes` table and test parent chains.
  - An invalid or expired page token means a full re-list, which is fine because the reconcile is idempotent.
- **Push (`changes.watch`)** needs a publicly reachable HTTPS webhook. A desktop-only app can't use it without a relay server, so **poll**.

### 2.2 Metadata for change detection

Source: <https://developers.google.com/workspace/drive/api/reference/rest/v3/files>

| Field | Use | Notes |
|---|---|---|
| `id` | **Stable identity** that survives rename and move | The primary key for remote nodes. |
| `md5Checksum`, `sha1Checksum`, `sha256Checksum` | Content equality with local files | **Binary (blob) files only.** Not set for Google Docs/Sheets/Slides or shortcuts. Compute SHA-256 locally to compare without downloading. Fall back to MD5 if `sha256Checksum` is missing **[VERIFY population latency on fresh uploads]**. |
| `headRevisionId` | "Remote version" token stored in base | Blob files only. Changes on every content upload. |
| `version` | Monotonic, but bumps on **metadata** changes too | Useful as a cheap "something changed" signal, not as a content signal. |
| `modifiedTime` | Display and tie-break hints only | Can be set by the client, so **never use it for decisions**. |
| `appProperties` | Private key-value pairs for this app | Store `synapseVaultId`, `synapseNodeId` (our UUID) and optionally `synapseBaseHash`. Max sizes apply. Keep values short. |
| `properties` | Public key-value pairs (visible to all apps) | Don't use. |
| `parents` | **Exactly one parent** in v3 ("specifying multiple parents isn't supported") | A tree, but **names are not unique** among siblings, `/` is legal in names, and names are case-sensitive. |
| `trashed`, `explicitlyTrashed` | Trashed directly, or because a parent was trashed | Treat a trashed node as deleted, but restore is possible. |

**Native Google Docs inside the vault** (e.g. the user converted a note) have no checksum or headRevisionId. Treat them as **unsupported, read-only foreign objects**: show them, don't sync them. Never upload Markdown with conversion enabled. Always upload as `text/markdown` blobs.

### 2.3 Uploads

Source: <https://developers.google.com/workspace/drive/api/guides/manage-uploads>

- **Simple** (≤5 MB, no metadata), **multipart** (≤5 MB, metadata and content together; use this for notes), **resumable** (above 5 MB, or flaky networks).
- Resumable sessions **expire after one week**. Chunks must be multiples of **256 KiB**. Resume with `PUT` and `Content-Range: bytes */TOTAL`, read `308` plus `Range`. A **404 means the session expired**, so restart. Retry 5xx. Restart on any other 4xx. Persist the session URI and byte offset in the journal.
- **Pre-generated IDs** (`files.generateIds`): creating with a pre-generated ID makes retries **idempotent**, because a retry returns **409** instead of creating a duplicate. **Always use this for creates.** It closes the "timeout after the server created the file leads to a duplicate on retry" hole that otherwise yields same-name duplicates.
- Daily upload cap: **750 GB/user/day**. Max file size is 5 TB.

### 2.4 Conditional updates (preconditions)

- **Drive v3 has no `etag` field on File and no documented `If-Match` precondition or 412 response.** The error guide (<https://developers.google.com/workspace/drive/api/guides/handle-errors>) lists no 412/`conditionNotMet`. The v2 API had etags. That is not a basis for new work **[VERIFY empirically whether v3 honors `If-Match` at all; assume not]**.
- **Consequence:** an update is last-writer-wins at the API level. Synapse must emulate optimistic concurrency:
  1. **Pre-check:** `files.get(id, fields=headRevisionId,md5Checksum,sha256Checksum,trashed)` (5 units). If it differs from `base.remote_rev`, stop and go down the conflict path.
  2. **Upload** the new content.
  3. **Post-check:** `revisions.list(id)` (or compare the change feed). If any revision exists between `base.remote_rev` and ours that we didn't write, a race happened. **Immediately set `keepForever=true` on that revision**, download it (downloading blob revisions requires keepForever), and materialize it as a conflict copy.
  4. The window between steps 1 and 2 is about one RTT plus the upload time. Step 3 makes the race **detectable and recoverable** rather than prevented.

### 2.5 Revisions

Source: <https://developers.google.com/workspace/drive/api/guides/manage-revisions>

- Blob revisions are kept for **about 30 days**, or are purged earlier once there are **100 non-keepForever revisions**. The head is never auto-purged.
- **Up to 200 `keepForever` revisions per file.** They count toward the user's storage.
- **Only `keepForever` blob revisions can be downloaded.**
- **Design consequence:** Drive revisions are a **rescue mechanism**, not Synapse's version history. History lives in a **local content-addressed version store** (app-data dir). Optionally, a "remote history" feature can pin daily snapshots with keepForever, within the 200 cap.

### 2.6 Trash vs delete

- `files.update {trashed:true}` is recoverable from the Drive UI for 30 days. `files.delete` is permanent. **Synapse only ever trashes.**
- A remote trash, or a `removed` change, becomes a local move to the **local trash** (app-data, not synced, retention N days). It is never a `unlink`.

### 2.7 Quotas, rate limits, backoff

Source: <https://developers.google.com/workspace/drive/api/guides/limits>, <https://developers.google.com/workspace/drive/api/guides/quotas>

Since **2026-05-01**, Drive quotas are measured in **quota units** rather than requests:

| Limit | Value |
|---|---|
| Per project per minute | **1,000,000 units** |
| Per user per project per minute | **325,000 units** |
| Read (`files.get` metadata) | 5 units |
| List (`files.list`, presumably `changes.list` **[VERIFY bucket]**) | 100 units |
| Write (`create`/`update`) | 50 units |
| Download (`alt=media`) | 200 units |
| `changes.getStartPageToken` | 5 units |

Timeline: from **2026-11-24**, projects can't request more quota without enrolling in **Scaled Tier** or claiming the internal-use exception. From **2027-04-01**, unenrolled projects revert to **Standard Tier** limits (no charges, throttled beyond the limits). Scaled Tier is billed beyond daily pooled allowances (Light 20M / Medium 7M / Plus 4M / Premium 1M units per day).

**Architectural impact:** all Synapse users share one project's 1M units/min. Example: 20,000 concurrently online users polling `changes.list` every 60 s costs 20,000 × 100 = 2M units/min, which is **over the project cap**. Mitigations:
- **Adaptive polling:** about 30 s while a window is focused and the user is editing, 2–5 min when idle or in the background, paused when offline or on battery saver. Add jitter, and back off when the feed is empty.
- One `changes.list` covers the whole account. Never poll per folder.
- Use `fields` masks everywhere, and batch metadata reads.
- **BYO client ID** setting for heavy users, and a budget-alert dashboard on the project.
- Plan for Scaled Tier enrollment if adoption grows. Compute expected cost before launch.

**Errors and backoff:** `403 userRateLimitExceeded`/`rateLimitExceeded`, `429`, and `5xx` all mean truncated exponential backoff: `wait = min(2^n s + rand(0..1000 ms), 32–64 s)`, then keep retrying at the cap with a bounded total. On 401, refresh the token once, then require re-auth. Use a global token bucket per account and at most about 4 concurrent transfers.

**Batch requests:** `POST https://www.googleapis.com/batch/drive/v3` accepts up to 100 calls per batch. Each inner call still counts against quota. This saves connections, not units. Use it for metadata updates such as renames, trashing and appProperties. Do not batch media uploads.

---

## 3. Prior art and failure stories

### 3.1 rclone bisync

Source: <https://rclone.org/bisync/>

- **Algorithm:** stores the prior listings of Path1 and Path2 (`*.lst`). Each run lists both sides, classifies each file per side as new, newer, older or deleted versus its prior listing, then propagates one-sided changes. A **conflict** is "new or changed on both sides … AND not currently identical".
- **Compare** defaults to size+modtime. `--compare checksum` is available. With Google Docs, the size is -1 and there's no checksum, so changes are undetectable.
- **Safety:** first run requires `--resync`. `--max-delete` (default **50%**) aborts the run. It aborts when every file appears changed (a clock or timestamp problem) and when a listing is empty. `--check-access` sentinel files guard against an unmounted remote. A lock file prevents concurrent runs. `--recover`/`--resilient` handle interruptions.
- **Conflicts:** non-destructive. Both get renamed `file.conflict1` / `file.conflict2` by default, or a winner is picked with `--conflict-resolve newer|larger|path1…`.
- **Renames:** look like delete+create unless `--track-renames` is set.
- **Lessons:** (1) keep snapshot listings and compare against them; (2) **empty-listing and mass-delete guards are essential**; (3) a failed run must leave a state that forces a careful resync, never silent continuation; (4) modtime comparisons are fragile, so prefer checksums.

### 3.2 Obsidian Remotely Save

Sources: <https://github.com/remotely-save/remotely-save>, issues below.

- The v3 algorithm stores **previous-sync records locally**, computes "true deletion status", and offers conflict policies *keep newer / keep larger / keep both and rename / warn*. Smarter merge is in the paid tier. It added a **"too many changes" abort threshold** (default 50%).
- **Reported failures:**
  - Deletions resurrected or not propagated: [#991](https://github.com/remotely-save/remotely-save/issues/991), [#472](https://github.com/remotely-save/remotely-save/issues/472), [#800](https://github.com/remotely-save/remotely-save/issues/800), [#1021](https://github.com/remotely-save/remotely-save/issues/1021).
  - Content emptied during sync: [#692](https://github.com/remotely-save/remotely-save/issues/692).
  - **An interrupted initial bidirectional sync deleted local files that were never uploaded**: [#960](https://github.com/remotely-save/remotely-save/issues/960).
  - A newer, larger local file was overwritten by "remote modified, pull": [#969](https://github.com/remotely-save/remotely-save/issues/969).
  - OneDrive files lost: [#40](https://github.com/remotely-save/remotely-save/issues/40).
- **Lessons:** (1) the **first sync must be a union merge**: never infer deletions without a committed base; (2) the base must be committed **per file, atomically with the operation's success**, not once per run; (3) "keep newer/larger" heuristics lose data, so the default is keep-both; (4) delete inference needs an explicit tombstone or base, never "missing on one side".

### 3.3 Syncthing

Source: <https://docs.syncthing.net/users/syncing.html>

- Conflict copy name: `<name>.sync-conflict-<YYYYMMDD>-<HHMMSS>-<deviceID7>.<ext>`. **The extension is preserved**, so the copy still opens in the right app. The older mtime loses, with device ID as the tie-break.
- **Modify vs delete:** if the deletion wins, the modified file is kept as a conflict copy, so data is never lost.
- Conflict copies **sync like normal files**, so every device sees the conflict.
- Lesson: put the suffix **before the extension**, so `Note.sync-conflict-….md` is still Markdown and still indexed. Encode the device in the name.

### 3.4 Unison

Source: <https://www.cis.upenn.edu/~bcpierce/unison/>, and the *Mysteries of Dropbox* paper by Pierce et al. (<https://www.cis.upenn.edu/~bcpierce/papers/mysteriesofdropbox.pdf>)

- Keeps an **archive (base) per replica pair**. Update detection is relative to the archive and uses fingerprints. A path changed on both sides is a **conflict that is left untouched** until the user decides. One-sided changes propagate. It has a formal specification and a safety proof: never overwrite an update that hasn't been seen.
- The *Mysteries of Dropbox* work property-tested real sync services against a formal model and found real anomalies, including in Dropbox. **Lesson:** specify the sync semantics as a model and test the implementation against it.

### 3.5 Dropbox Nucleus

Sources: <https://dropbox.tech/infrastructure/rewriting-the-heart-of-our-sync-engine>, <https://dropbox.tech/infrastructure/-testing-our-new-sync-engine>

- **Three trees:** Remote, Local, and **Synced**, where Synced is the merge base. The engine persists *observations*, not pending work items, and converges the trees.
- **Nodes are keyed by stable IDs, not paths.** A move is one attribute change.
- **Invalid states are designed out** of the data model (e.g. no file without a parent).
- **Single control thread.** I/O and hashing are offloaded, so behavior is deterministic given inputs.
- **CanopyCheck:** randomized planner tests. It generates one tree and perturbs it into the other two, executes planned operations in random order until a fixpoint, then asserts termination, no panics and convergence, with QuickCheck-style minimization.
- **Trinity:** whole-engine deterministic simulation with mocked filesystem, network and time, seeded PRNG fault injection, and a deterministic HashMap hasher. Each seed is re-run to check determinism. **Data loss is the top-severity failure.**
- **Lesson:** this is the architecture to copy, scaled down.

### 3.6 Obsidian Sync

Source: <https://obsidian.md/help/sync/troubleshoot>

- Markdown conflicts are **auto-merged with diff-match-patch**, the default "Automatically merge". Other file types are last-modified-wins. Since 1.9.7 there's an optional per-device "Create conflict file" mode.
- Known downside: **duplicated text sections** after merges (forum bug thread: <https://forum.obsidian.md/t/obsidian-sync-incorrectly-duplicates-sections-of-files/94732>), and iPhone overwrite reports (<https://forum.obsidian.md/t/obsidian-sync-on-iphone-overwrites-newer-data-causing-data-loss/85214>).
- **Lesson:** character-level fuzzy patching without a true common base duplicates text. Use **line-based diff3 with a real stored base**, and only auto-merge cleanly separated hunks. Last-modified-wins for attachments is data loss. Use conflict copies instead.

### 3.7 Consolidated lessons

| # | Lesson | Source |
|---|---|---|
| L1 | Persist a per-file synced base. Decide only by comparing each side to the base. | Unison, Nucleus, bisync |
| L2 | No base for a path means union merge, never a delete. | Remotely Save #960 |
| L3 | Commit the base per file, atomically with the op's success. | Remotely Save, Nucleus |
| L4 | Guard against empty listings, mass deletes, and an unmounted or missing vault root. | bisync |
| L5 | Use checksums, not mtimes. Clocks lie. | bisync, Syncthing |
| L6 | Stable IDs, not paths, for identity and renames. | Nucleus |
| L7 | Modify beats delete. Conflicts keep both, with the extension preserved. | Syncthing, bisync |
| L8 | Deterministic simulation and property tests are how sync engines get correct. | Dropbox, Pierce |
| L9 | Auto-merge only with a true base, and conservatively. | Obsidian Sync |

---

## 4. Sync algorithm design

### 4.1 Model

Each device keeps three views of the vault in SQLite (app-data, **never synced**):

- **Local (L):** result of the latest scan: `path → (hash, size, mtime, inode/fileId)`.
- **Remote (R):** materialized from the change feed: `remote_id → (name, parent_id, hash(sha256|md5), head_rev, trashed, mime)`, with paths derived from the parent chain.
- **Base (B):** the last state *this device* saw as identical on both sides: `node_id → (path, local_hash, remote_id, remote_rev, remote_hash, synced_at)`.

`node_id` is Synapse's own UUID. It is stored in remote `appProperties.synapseNodeId`, so a vault can be rebuilt from Drive. Locally, `node_id` is mapped through the base table (no xattrs, which don't survive many tools).

### 4.2 Reconcile table (per node, after pairing L and R via B)

Notation: `ΔL` means the local hash ≠ `B.local_hash`. `ΔR` means `R.head_rev` ≠ `B.remote_rev` **and** `R.hash` ≠ `B.remote_hash`. A revision bump with identical content is a no-op that just refreshes the base.

| Base | Local | Remote | Action |
|---|---|---|---|
| none | present | absent | **Upload (create)** |
| none | absent | present | **Download** |
| none | present | present | Same hash: adopt into base. Different: **conflict (create/create)**. Markdown: two-way merge isn't safe, so make a conflict copy. |
| ✓ | unchanged | unchanged | nothing |
| ✓ | ΔL | unchanged | **Upload (update)**, using the precondition protocol in §2.4 |
| ✓ | unchanged | ΔR | **Download (update)**, with a local CAS check before replacing |
| ✓ | ΔL | ΔR | Same new content: refresh base. Otherwise **edit/edit conflict**: Markdown tries diff3 (§4.6), anything else gets a conflict copy |
| ✓ | deleted | unchanged | **Trash remote** (subject to the mass-delete guard) |
| ✓ | unchanged | trashed/removed | **Move local to local trash** |
| ✓ | deleted | ΔR | **Edit wins**: re-download, notify |
| ✓ | ΔL | trashed/removed | **Edit wins**: re-upload as a new file (or untrash, then update), notify |
| ✓ | deleted | trashed/removed | Drop the base row |

Renames and moves are evaluated **orthogonally** to content (§4.3), so "renamed on A, edited on B" composes into "renamed and edited" with no conflict.

### 4.3 Renames and moves

- **Remote:** trivial. The file ID is stable, and the change carries the new `name`/`parents`. Apply it as a local `rename()` (atomic within a volume).
- **Local:** watcher events (`notify`) are hints only. On scan, pair *disappeared base paths* with *new unknown paths* using (a) the same OS file identity (inode+dev, or the Windows file ID) or, failing that, (b) an identical content hash with a unique match. A pair counts as a **rename** and becomes `files.update(addParents/removeParents, name)` remotely. Ambiguous matches (several identical files) degrade to delete+create, which is still safe because deletes go to trash.
- **Rename/rename conflict** (same node renamed differently on both sides): no content is at risk. **Remote name wins** deterministically, and the event is logged in the conflict center as informational.
- **Folder renames** are a single operation on the folder node. Children follow because identity is by ID.
- **Move into a deleted folder:** resurrect the folder (edit-beats-delete applied to ancestry).

### 4.4 Names across platforms

| Problem | Policy |
|---|---|
| **Duplicate names on Drive** (siblings may share a name; concurrent creates; non-idempotent retries) | Prevent with `generateIds`. When detected, keep the oldest under its name and **rename the others remotely** to `Name (conflict <device> <date>).md`. Never merge two remote IDs into one local path. |
| **Case-insensitive local FS** (Windows NTFS default, macOS APFS default) | Compare with a **case-fold + NFC** key. Remote siblings `Note.md` and `note.md` on a case-insensitive device get the same conflict-rename treatment. Case-only renames: on Windows/macOS use a two-step rename via a temp name. |
| **Unicode normalization** (macOS may hand back NFD) | Store and compare paths as NFC. Keep the on-disk spelling for I/O. |
| **Characters illegal on Windows** (`<>:"/\|?*`, control chars, trailing dot or space, reserved names `CON PRN AUX NUL COM1–9 LPT1–9`) and `/` in Drive names | The vault enforces a **portable-name policy** when Synapse creates a file. Incoming non-portable remote names are **not auto-mangled**: the node is marked `blocked(name)` and surfaced with a one-click "rename on Drive" fix. Reversible escaping causes round-trip bugs. |
| **Path length** (Windows MAX_PATH 260) | Use `\\?\` long paths in Rust I/O. Warn at more than 240 characters. |

### 4.5 Durability: journal, partial transfers, atomic writes

- **Intent journal** (SQLite, WAL, `synchronous=FULL` for journal tables). Every planned op is written as `planned` → `in_flight(attempt, session_uri, offset)` → `done`/`failed` **before** touching the world. On startup, every `in_flight` op is **re-verified against reality**, not blindly replayed: did the remote file with the pre-generated ID get created? Does the local temp file exist? Then it is completed or rolled back. All ops are idempotent by construction: pre-generated IDs, the target hash check, and rename-if-source-exists.
- **Base commit:** an op's success and its base-row update happen in **one transaction**. The change-feed page token is committed only after the fetched changes are stored.
- **Atomic local writes:** download to `<vault>/.synapse-tmp/<uuid>` (excluded from sync and from the watcher), on the same volume. Verify the hash against the remote checksum, then `fsync`. **Local CAS:** re-hash the target. If it no longer equals `B.local_hash`, the user edited it mid-sync, so abort into the conflict path. Otherwise atomically rename over it: `rename(2)` on Unix, `MoveFileExW(MOVEFILE_REPLACE_EXISTING|MOVEFILE_WRITE_THROUGH)` or `ReplaceFileW` on Windows. Then `fsync` the directory on Unix. Before replacing, the old bytes are copied into the **local version store**.
- **In-app editor coordination:** the editor and the sync engine share a per-path lock and an "unsaved buffer" flag. Sync never replaces a file with a dirty buffer: it produces a merge or conflict instead.
- **Large attachments:** resumable uploads with 8–32 MiB chunks (multiples of 256 KiB). Persist the session URI and offset so uploads resume across restarts within 7 days. Streaming hash. Downloads are ranged and resumable to a temp file. Use separate small-file and large-file queues so notes never wait behind a 2 GB video. Bandwidth limits are configurable.
- **Clock skew:** no decision uses wall-clock time. mtime+size+inode is only a **cache key to skip re-hashing**. Rehash when the mtime is within 2 s of the previous scan (the "racy git" problem) or on an FS with coarse timestamps (FAT/exFAT is 2 s).

### 4.6 Markdown auto-merge (diff3)

**Recommendation:** enable it by default for `.md`, conservatively:

1. Requires a **true base**: the base content is kept in the local version store (keyed by `B.local_hash`). Without a base, make a conflict copy.
2. Line-based diff3 (`diffy::merge`, or `imara-diff` plus a small merge layer). **Only if there are zero overlapping hunks**, write the merged result.
3. **Sanity checks** on the merged result: valid UTF-8; front matter still parses as YAML if it existed; no duplicated block larger than N lines that wasn't in either input; line count within the expected range. Any failure produces a conflict copy.
4. Record a `merged` event in the conflict center, with **"view diff" and "revert to mine/theirs"**. Both inputs are kept in the version store.
5. Overlapping hunks produce a **conflict copy**: the canonical name keeps the remote version (so every device converges) and `Note (conflict 2026-11-28 1432 laptop).md` holds the local version. The conflict center offers a side-by-side 3-way merge editor. Never write `<<<<<<<` markers into the canonical note, because that pollutes notes, links and the index.
6. Later: YAML-aware key-level front-matter merge.

### 4.7 Safety guards

- **Vault-root sentinel:** `.synapse/vault.json` contains `vaultId`. If the local root is missing, empty, or the sentinel `vaultId` mismatches, **abort**. This covers an unmounted USB or network drive.
- **Mass-delete guard:** if a run would trash more than 20% of nodes, or more than 50 files, pause and ask.
- **First sync and re-link are union merges** (no deletes). Identical paths with different content produce conflict copies.
- Remote deletes go to the local trash. Local deletes go to Drive trash. Nothing is ever hard deleted by sync.

---

## 5. Recommended provider-independent engine (Rust)

### 5.1 Provider capabilities

| Capability | Google Drive | Dropbox | OneDrive / Graph | WebDAV | S3 |
|---|---|---|---|---|---|
| Stable IDs across rename | yes | yes (`id:`) | yes | no (path) | no (key) |
| Change feed | `changes.list` | `list_folder/continue` cursor | `delta` | none, so full PROPFIND listing | none, so full listing (or event notifications) |
| Content hash | md5 / sha1 / sha256 | `content_hash` (block SHA-256) | quickXorHash / sha1 | ETag (opaque) | ETag (MD5 if not multipart) / optional SHA-256 checksum |
| Conditional write (CAS) | **no**, so emulate (§2.4) | yes (`mode=update` with `rev`) | yes (`If-Match` eTag) | yes (`If-Match`) | yes (`If-Match`/`If-None-Match`) |
| Server trash / versions | yes / limited | yes / yes | yes / yes | server-dependent | bucket versioning |
| Native rename | yes | yes | yes | MOVE | copy+delete |

The non-Drive columns come from general provider knowledge and need checking per adapter **[VERIFY per adapter]**.

### 5.2 Traits

```rust
pub struct RemoteEntry {
    pub id: RemoteId,                 // provider ID, or path for path-based providers
    pub parent: Option<RemoteId>,
    pub name: String,
    pub kind: EntryKind,              // File | Folder | Foreign (e.g. Google Doc)
    pub size: Option<u64>,
    pub hashes: ContentHashes,        // sha256 / md5 / provider-specific
    pub rev: RevToken,                // headRevisionId / rev / eTag
    pub trashed: bool,
    pub node_id: Option<NodeId>,      // our UUID from appProperties / metadata
}

pub enum RemoteChange { Upsert(RemoteEntry), Removed(RemoteId) }

pub struct Capabilities {
    pub stable_ids: bool, pub change_feed: bool, pub cas_writes: bool,
    pub server_trash: bool, pub hash_kinds: &'static [HashKind],
    pub max_simple_upload: u64,
}

#[async_trait::async_trait]
pub trait RemoteProvider: Send + Sync {
    fn capabilities(&self) -> &Capabilities;
    async fn ensure_root(&self, vault: &VaultId) -> Result<RemoteId>;
    async fn list_all(&self, root: &RemoteId) -> Result<(Vec<RemoteEntry>, Cursor)>;
    async fn changes_since(&self, c: &Cursor) -> Result<(Vec<RemoteChange>, Cursor)>;
    async fn stat(&self, id: &RemoteId) -> Result<Option<RemoteEntry>>;
    async fn download(&self, id: &RemoteId, rev: Option<&RevToken>, sink: &mut dyn ByteSink) -> Result<()>;
    /// `expected` = base rev; providers with CAS enforce it, others emulate (pre-check + post-audit)
    async fn upload(&self, req: UploadReq<'_>, expected: Option<&RevToken>) -> Result<WriteOutcome>;
    async fn create_folder(&self, parent: &RemoteId, name: &str, node: NodeId) -> Result<RemoteEntry>;
    async fn rename_move(&self, id: &RemoteId, new_parent: &RemoteId, name: &str, expected: Option<&RevToken>) -> Result<WriteOutcome>;
    async fn trash(&self, id: &RemoteId, expected: Option<&RevToken>) -> Result<WriteOutcome>;
    async fn pin_revision(&self, id: &RemoteId, rev: &RevToken) -> Result<()>; // keepForever; no-op if unsupported
}

pub enum WriteOutcome {
    Ok(RemoteEntry),
    PreconditionFailed(RemoteEntry),               // CAS or pre-check said someone else wrote
    RacedOverwrite { ours: RemoteEntry, lost: RevToken }, // emulated-CAS post-audit found an intervening revision
}

pub trait LocalFs { /* scan, read, atomic_replace_if(hash), rename, move_to_trash, identity(path) */ }
pub trait Clock { fn now(&self) -> Instant; }   // injected for simulation
```

Path-based providers (WebDAV, S3) get a shim that synthesizes IDs from paths and tracks renames through `node_id` metadata (S3 object metadata, a WebDAV dead property, or a sidecar manifest).

### 5.3 State tables (SQLite in the OS app-data dir)

```sql
CREATE TABLE account   (id TEXT PRIMARY KEY, provider TEXT, display TEXT, keyring_ref TEXT, state TEXT);
CREATE TABLE vault_link(vault_id TEXT, account_id TEXT, remote_root TEXT, cursor TEXT, last_full_scan INTEGER,
                        PRIMARY KEY(vault_id, account_id));
CREATE TABLE local_node(path_key TEXT PRIMARY KEY, path TEXT, hash BLOB, size INTEGER, mtime_ns INTEGER,
                        file_identity BLOB, scanned_at INTEGER);
CREATE TABLE remote_node(remote_id TEXT PRIMARY KEY, parent_id TEXT, name TEXT, kind TEXT, hash_sha256 BLOB,
                        hash_md5 BLOB, rev TEXT, trashed INTEGER, node_id TEXT, size INTEGER);
CREATE TABLE base      (node_id TEXT PRIMARY KEY, path TEXT, local_hash BLOB, remote_id TEXT,
                        remote_rev TEXT, remote_hash BLOB, is_dir INTEGER, synced_at INTEGER);
CREATE TABLE journal   (op_id INTEGER PRIMARY KEY, node_id TEXT, kind TEXT, payload BLOB,
                        state TEXT CHECK(state IN ('planned','in_flight','done','failed')),
                        attempts INTEGER, upload_session TEXT, offset INTEGER, last_error TEXT, updated_at INTEGER);
CREATE TABLE conflict  (id INTEGER PRIMARY KEY, node_id TEXT, kind TEXT, local_ver BLOB, remote_ver BLOB,
                        base_ver BLOB, copy_path TEXT, status TEXT, created_at INTEGER);
CREATE TABLE version   (hash BLOB PRIMARY KEY, size INTEGER, stored_path TEXT, refcount INTEGER); -- content-addressed history
CREATE TABLE history   (node_id TEXT, hash BLOB, reason TEXT, at INTEGER);
```

### 5.4 Phases (one sync cycle; single-threaded control loop, I/O offloaded)

```text
loop on trigger(local watcher debounce 2s | poll timer (adaptive) | manual | network-up):
  0. preflight   : token valid? vault sentinel OK? root reachable? else pause w/ reason
  1. scan_local  : walk vault (ignore rules), reuse hash if (size,mtime,identity) unchanged & not racy
  2. fetch_remote: changes_since(cursor) → upsert remote_node; commit new cursor in same txn
  3. reconcile   : pair L/R via base (node_id/remote_id/path_key); detect renames; produce Decisions
  4. plan        : Decisions → ordered Ops (mkdir parents first; renames before content; deletes last),
                   apply guards (mass delete, blocked names); write ops to journal as 'planned'
  5. execute     : bounded-concurrency executor; per-op: mark in_flight → do I/O → verify →
                   txn{ update base/remote_node/local_node; mark done }
                   PreconditionFailed/RacedOverwrite/local-CAS-fail → emit Conflict, re-queue node
  6. commit      : if no ops failed and no new changes arrived: state=Idle; else schedule another cycle
```

### 5.5 Conflict representation

```rust
enum ConflictKind {
    EditEdit { base: Hash, local: Hash, remote: Hash },
    EditDelete { edited_side: Side },        // auto-resolved: edit wins (informational)
    CreateCreate { local: Hash, remote: Hash },
    RenameRename { local_path: PathBuf, remote_path: PathBuf }, // auto: remote wins (informational)
    NameClash { reason: CaseFold | Duplicate | Illegal },
    RacedOverwrite { lost_rev: RevToken },   // Drive emulated-CAS loss, rescued via keepForever
}
enum Resolution { AutoMerged, ConflictCopy { path: PathBuf }, KeptMine, KeptTheirs, ManualMerge }
```

The conflict copy name is `<stem> (conflict <YYYY-MM-DD HHmm> <device-name>).<ext>`, with the extension preserved (Syncthing lesson). It syncs as a normal file so every device sees it. The UI conflict center lists open conflicts, shows a 3-way diff, offers "keep mine / keep theirs / keep both / merge", and resolving deletes the copy (to trash).

### 5.6 Test strategy

1. **FakeProvider:** in-memory Drive semantics (IDs, single parent, duplicate names allowed, revisions, change feed with pages, trash, *no CAS*), plus variants *with* CAS. Configurable faults: 429/403/5xx, timeouts **after** the server applied the write, expired upload sessions, reordered or duplicated change-feed entries, an invalid cursor.
2. **FakeFs:** in-memory, with case-insensitive and NFD modes, Windows-name rules, crash points (between temp write and rename), and coarse mtime.
3. **Deterministic simulation (Trinity-style):** N simulated devices plus one FakeProvider, a seeded PRNG drives user actions (edit, create, rename, move, delete, dir ops) and faults and scheduling, and a crash/restart is injected at every journal state. Use a single-threaded runtime (`tokio` current-thread with paused time, or `madsim`/`turmoil`) and a deterministic hasher. Print the seed on failure and re-run each seed to assert determinism.
4. **Invariants (property tests with `proptest`):**
   - **No lost write:** every content version any device ever saved is present at the end in the canonical file, a conflict copy, or the version store.
   - **Convergence:** after faults stop and every device runs to quiescence, all replicas and the remote are byte-identical, apart from per-device ignored paths.
   - **Idempotence:** a cycle immediately after a quiescent cycle plans zero ops.
   - **Termination:** the planner reaches a fixpoint within K iterations.
   - **Safety:** no hard delete is ever issued, and the guards fire on empty or missing roots.
5. **Planner unit tests (CanopyCheck-style):** generate a tree, perturb it into L/R/B, execute planned ops in shuffled order, assert convergence, and minimize failures.
6. **Golden scenarios:** each row of the §4.2 table, plus each Remotely Save bug above as a regression test.
7. **Live contract tests** (nightly, a dedicated Google test account in a project set to *In production*): verify `drive.file` cross-client visibility, `sha256Checksum` availability, revision download semantics, `If-Match` behavior, generateIds 409 behavior, and quota costs. These are the **[VERIFY]** items.

---

## 6. "External sync" mode (no built-in sync)

**Recommendation: yes, support it as a first-class mode.** It costs little: the vault is plain files, and the DB, index and embeddings already live in app-data, so there's no SQLite-on-Dropbox corruption risk. Users of Syncthing, Drive for Desktop, Dropbox, iCloud, Nextcloud or `rclone bisync` get Synapse with their existing setup.

Requirements and caveats:

| Topic | Handling |
|---|---|
| External changes | The watcher plus periodic rescan already exist for indexing. Treat every change as authoritative. |
| Conflict files from other tools | Recognize patterns: Syncthing `*.sync-conflict-YYYYMMDD-HHMMSS-XXXXXXX.*`, Dropbox `* (… conflicted copy YYYY-MM-DD).*`, rclone `*.conflict1`/`*.path1`, Nextcloud `* (conflicted copy …)`, and Obsidian-style `(Conflicted copy …)`. Show them in the same conflict center and exclude them from link resolution and duplicate search results. |
| Temp and partial files | Ignore `.syncthing.*.tmp`, `~$*`, `.~lock.*`, `*.partial`, `.dropbox.cache`, `.stversions/`, `.stfolder`, `.tmp.drivedownload`, `.tmp.driveupload`. |
| Google Drive for Desktop | Streaming mode exposes **online-only placeholders**. On Windows it's a virtual drive (e.g. `G:\My Drive`). On macOS it's File Provider under `~/Library/CloudStorage/GoogleDrive-*`. Indexing reads trigger downloads, and watcher events on virtual filesystems are less reliable. Recommend "Mirror files" mode or a "make available offline" folder, and rely more on periodic rescans. **No official Linux client** exists: use rclone bisync/mount, Insync or GNOME Online Accounts. |
| Double-sync hazard | **Never run built-in sync on a folder another engine also syncs.** Detect markers (`.stfolder`, a path under `CloudStorage/`, `.dropbox`, `My Drive` roots, an `rclone` bisync lock) and refuse or warn when enabling built-in sync. |
| Atomic saves | Synapse's own writes already use temp+rename, which other sync tools handle well. |

The **built-in engine and external mode share** the conflict center, ignore rules, version store and atomic-write layer. Only the reconcile and transfer pipeline differs.

---

## 7. Rust crates

Versions and dates are from crates.io on 2026-11-28.

| Crate | Latest | Last release | Role and assessment |
|---|---|---|---|
| `oauth2` | 5.0.0 | 2025-01 | Auth code + PKCE + refresh. Stable, widely used. **Recommended.** |
| `yup-oauth2` | 12.1.2 | 2026-01 | Google-oriented. Includes an installed-flow loopback server and token storage. Hyper-based. Acceptable alternative, but its token-storage hooks would need replacing with the keyring. |
| `google-drive3` (google-apis-rs) | 7.0.0+20251218 | 2026-01 | Generated full Drive v3 client (on `google-apis-common` 8.0). Regenerated periodically. Heavy, hyper-based, awkward for resumable-upload persistence and fault injection. **Recommendation: a hand-written thin client over `reqwest`** for the roughly 12 endpoints used, behind `RemoteProvider`. Use google-drive3 as a reference for request shapes. |
| `reqwest` | 0.13.5 | 2026-09 | HTTP client (rustls, streaming bodies). **Recommended.** |
| `keyring` | 4.2.0 | 2026-08 | OS keyring (macOS Keychain, Windows Credential Manager, Linux Secret Service/keyutils). v4 reorganized the store backends, so check the API. On Linux, Secret Service may be absent (minimal WMs, headless), so fall back to an encrypted file and tell the user. |
| `tauri-plugin-oauth` | 2.1.0 | 2026-07 | Ready-made localhost server for OAuth redirects in Tauri 2. Optional. |
| `tauri-plugin-deep-link` | 2.6.3 | 2026-10 | **Not usable for Google desktop OAuth** (custom schemes unsupported). Keep it for other providers or features. |
| `similar` | 3.2.1 | 2026-10 | Diffing and display (Myers/Patience). Good for the diff UI. No built-in 3-way merge **[VERIFY in 3.x]**. |
| `diffy` | 0.5.2 | 2026-08 | Unified diffs, patches and **3-way merge (`diffy::merge`) with conflict detection**. **Recommended for diff3.** |
| `imara-diff` | 0.2.0 | 2025-06 | Fastest line diff (used by gitoxide/Helix). No merge layer. Use it if performance demands a custom diff3. |
| `notify` | 9.0.0 | 2026-11 | FS watcher (hint source only). Use with a debouncer. |
| `blake3` / `sha2` / `md-5` | 1.8.8 / – / – | 2026-11 | BLAKE3 for local identity. SHA-256 (and MD5 as a fallback) for comparison with Drive checksums. |
| `backon` | 1.6.0 | 2025-10 | Retry with exponential backoff and jitter, async. **Recommended.** |
| `backoff` | 0.4.0 | 2021-12 | **Unmaintained** (no release since 2021; flagged by RustSec as unmaintained **[VERIFY advisory ID]**). Avoid. |
| `tokio-retry` | 0.3.2 | 2026-06 | Alternative to backon. |
| `proptest` | 1.12.0 | 2026-10 | Property tests and shrinking. **Recommended.** |
| `madsim` / `turmoil` | 0.2.34 / 0.7.2 | 2025-10 / 2026-04 | Deterministic simulation runtimes. A hand-rolled sim on tokio current-thread with paused time may be simpler, since the engine is mostly single-threaded. |
| `rusqlite` / `sqlx` | – | – | State DB (already in the stack). |

---

## 8. Open questions and spikes (do before the ADR is accepted)

1. **[Blocker]** Confirm `drive.file` files created by device A (Desktop client ID) are listable and visible in `changes.list` from device B, and from an Android or iOS client ID in the same project.
2. Does Picker folder selection (`allow_folder_selection=true`) grant `drive.file` access to the folder's **existing children**? This determines whether "adopt an existing Drive folder as a vault" is possible. **Resolved (2026-12-20):** no. Picking a folder grants only the folder itself (Synapse can create files in it), not its existing or later children; see docs/implementation/spikes/drive-picker.md.
3. Does Drive v3 honor `If-Match` at all (412)? Is `sha256Checksum` present immediately after upload? Can non-keepForever blob revisions be downloaded via `revisions.get?alt=media` despite the guide?
4. Which quota bucket does `changes.list` fall into? Model the cost per active user per day and per minute at 1k, 10k and 100k DAU against Standard Tier.
5. Is a local-only client with `drive` scope exempt from CASA? Only relevant for a future first-party full-Drive mode.

---

## Sources

- OAuth 2.0 for iOS & Desktop Apps — <https://developers.google.com/identity/protocols/oauth2/native-app>
- Using OAuth 2.0 to Access Google APIs (refresh token expiration) — <https://developers.google.com/identity/protocols/oauth2>
- Restricted scope verification — <https://developers.google.com/identity/protocols/oauth2/production-readiness/restricted-scope-verification>
- Brand verification — <https://developers.google.com/identity/protocols/oauth2/production-readiness/brand-verification>
- Choose Google Drive API scopes — <https://developers.google.com/workspace/drive/api/guides/api-specific-auth>
- Store application-specific data (appDataFolder) — <https://developers.google.com/workspace/drive/api/guides/appdata>
- Google Picker for desktop and mobile apps — <https://developers.google.com/workspace/drive/picker/guides/desktop-mobile-picker>
- Drive Files resource — <https://developers.google.com/workspace/drive/api/reference/rest/v3/files>
- changes.list — <https://developers.google.com/workspace/drive/api/reference/rest/v3/changes/list>
- Retrieve changes — <https://developers.google.com/workspace/drive/api/guides/manage-changes>
- Upload file data — <https://developers.google.com/workspace/drive/api/guides/manage-uploads>
- Manage revisions — <https://developers.google.com/workspace/drive/api/guides/manage-revisions>
- Usage limits — <https://developers.google.com/workspace/drive/api/guides/limits>
- Drive API and MCP server quotas (Standard/Scaled tier) — <https://developers.google.com/workspace/drive/api/guides/quotas>
- Resolve errors — <https://developers.google.com/workspace/drive/api/guides/handle-errors>
- rclone bisync — <https://rclone.org/bisync/>
- Remotely Save — <https://github.com/remotely-save/remotely-save> (issues #40, #472, #692, #800, #960, #969, #991, #1021)
- Syncthing: Understanding Synchronization — <https://docs.syncthing.net/users/syncing.html>
- Unison — <https://www.cis.upenn.edu/~bcpierce/unison/>; *Mysteries of Dropbox* — <https://www.cis.upenn.edu/~bcpierce/papers/mysteriesofdropbox.pdf>
- Dropbox: Rewriting the heart of our sync engine — <https://dropbox.tech/infrastructure/rewriting-the-heart-of-our-sync-engine>
- Dropbox: Testing sync at Dropbox — <https://dropbox.tech/infrastructure/-testing-our-new-sync-engine>
- Obsidian Sync troubleshooting / conflict resolution — <https://obsidian.md/help/sync/troubleshoot>
- crates.io API (versions and dates) — <https://crates.io/>
