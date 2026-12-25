# Google Drive provider (`synapse-gdrive`, `synapse-secrets`): M3 week 3

> Status: **done** (2026-12-06), live-tested against real Drive; wired into the desktop app (§5) · Design: [sync-architecture](sync-architecture.md), [ADR-003](../decisions/ADR-003-google-drive-sync.md), [G6 spike](../implementation/spikes/drive-file.md), [engine plan](sync-engine-plan.md)

## 1. Problem

The sync engine (`synapse-sync`) talks to an abstract `RemoteProvider`. It is proven in simulation against
`FakeRemote`, which models Drive's semantics. The real provider has to:

- sign the user in without ever exposing secrets;
- map Drive's API onto the trait exactly;
- emulate the compare-and-swap that Drive v3 lacks;
- never turn a network hiccup into data loss.

## 2. Solution

| Crate / module | Role |
|---|---|
| `synapse-secrets` | `SecretStore` trait; `KeyringStore` (OS keyring: KWallet/GNOME Keyring via Secret Service, Keychain, Credential Manager); `MemoryStore` for tests |
| `synapse-gdrive::oauth` | Desktop OAuth: authorization code + **PKCE (S256)** + **loopback redirect** on `127.0.0.1:<random port>`, `state` check, 5-minute timeout; refresh; revoke |
| `::account` | Sign in / connect / sign out. Refresh token → keyring key `gdrive:<permissionId>`; public details (email, name) → `~/.config/synapse/drive-account.json` |
| `::api` | Bearer auth; on `401`, refresh once and repeat; **retries only idempotent calls** (backoff + jitter on network errors, 429, 5xx, rate-limit 403s); errors mapped to `RemoteError` |
| `::mapping` | Pure Drive JSON → `RemoteEntry`/`RemoteChange`. Folders get a constant rev. Google Docs and shortcuts are *skipped*, never reported as deletions. Hashes are tagged `sha256:`/`md5:` |
| `::audit` | Pure post-write revision audit (which revisions were silently overwritten) |
| `::provider` | `DriveProvider: RemoteProvider` |
| `synapse-cli` | `synapse drive login\|status\|logout`, `synapse sync <vault> [--allow-mass-delete] [--every SECS] [--utc-offset MIN]` |

### 2.1 Drive layout

```text
My Drive/
  Synapse/                 appProperties.synapseRole = home
    <vault folder name>/   appProperties.synapseVaultId = <vault id>   ← the sync root
      .synapse/vault.json  (sentinel)
      …notes and attachments…
```

The vault folder is found by its `synapseVaultId` tag anywhere in Drive, so renaming or moving it in Drive
doesn't break sync. If two devices create a folder at the same moment, both pick the lowest ID, and the
loser trashes its own empty folder.

### 2.2 Emulated compare-and-swap

Drive ignores `If-Match` (G6). Each conditional write therefore runs as follows:

1. **Pre-check.** `files.get` first. If the head revision differs from what the engine expects, or the
   file is trashed, the provider returns `PreconditionFailed` and writes nothing.
2. **Write.** Content uploads use `uploadType=media`, or a resumable session above 5 MiB. Renames and
   moves use `PATCH` with `addParents`/`removeParents`. Trash uses `PATCH trashed=true`.
3. **Audit (content uploads).** `revisions.list` runs after the upload. Any revisions between the expected
   one and ours were overwritten unseen. They come back as `Raced { lost }`, and the engine pins each one
   (`keepForever`) and keeps it as a conflict copy. If Drive already purged the expected revision, every
   surviving unpinned revision counts as "after". The error goes toward an extra conflict copy, never a
   lost edit.
4. **Two races the pre-check can't close** are reversed in favour of the edit (rule 5: edit beats delete):
   - an upload that lands in a file trashed meanwhile untrashes it;
   - a trash that lands on a file edited meanwhile (the revision changed) is undone and reported as
     `PreconditionFailed`.

Creates are idempotent: IDs come from `files.generateIds`, and a repeated create gets `409`, which the
provider answers with `stat`. A timeout after Drive applied the create can therefore never duplicate a file.

### 2.3 Listing and changes

- **`list_all`** takes the `startPageToken` *first*, then lists every file the app can see in one paginated
  query, and keeps the vault root's subtree. With `drive.file` the app only sees its own files, so this is
  far cheaper than walking folder by folder.
- **`changes_since`** uses `includeRemoved=true`. A rejected page token (400/404/410) becomes `InvalidCursor`,
  and the engine falls back to a full listing.

## 3. Decisions and trade-offs

| Decision | Why | Cost |
|---|---|---|
| Hand-written OAuth instead of the `oauth2` crate | ~300 lines; loopback server + refresh are simple; avoids an async stack in a blocking provider | We own PKCE correctness (RFC 7636 test vector in tests) |
| Blocking `reqwest` + rustls (aws-lc) | Matches the blocking engine; no OpenSSL | aws-lc needs cmake/clang to build |
| Writes are never retried by the HTTP layer | A retried upload could create an extra revision or re-apply a stale write; the engine's journal + reconcile already handle "unknown outcome" | A transient failure costs one cycle |
| Refresh token in the keyring only; account details in a plain JSON file | Rule 7; `status` works without unlocking the keyring | One account per device for now |
| Folder "revision" is a constant | Folders have no content revisions; a constant keeps pre-checks stable | — |
| One global listing filtered client-side | Few calls under `drive.file` | Also downloads other vaults' metadata (small) |

## 4. Acceptance

| Check | Result |
|---|---|
| Unit tests: PKCE vector, auth URL, loopback (ignores strangers, reports denial), mapping, audit, error classification | 22 tests |
| HTTP behaviour against a scripted local server: GET retried on 5xx, writes not retried, 401 → refresh → repeat, `invalid_grant` → `Auth` | in `api.rs` tests |
| Keyring round trip on KWallet 6 | `synapse-secrets` test |
| **Live, real Drive** (`tests/live.rs`, opt-in): idempotent create (409), stale write refused, revision history + download of an old revision, pin, rename keeps rev, **trash keeps rev**, trashed file refuses writes, listing, change feed | ✅ 2026-12-06 |
| **Live, two devices through real Drive**: 6 MiB resumable upload, join via `vault.json`, non-overlapping edits merge, rename + delete propagate, same-line edits → one conflict copy with both versions | ✅ 2026-12-06 |

Run the live tests (they create `My Drive/Synapse/synapse-live-*` and move it to the Drive trash afterwards):

```sh
synapse drive login
cargo test -p synapse-gdrive --test live -- --ignored --nocapture --test-threads 1
```

## 5. Desktop app wiring (2026-12-06)

| Piece | Where |
|---|---|
| Sync worker: one thread per open vault running the engine; cycles on local changes (3 s quiet, max 30 s debounce), a 60 s poll, "Sync now", or a confirmed mass delete; backoff when offline (30 s → 10 min); stops on auth errors until the user acts | `src-tauri/src/sync.rs` |
| Commands: `drive_account`, `drive_sign_in` (system browser via the opener plugin), `drive_sign_out`, `sync_status`, `sync_set_enabled`, `sync_now`, `sync_confirm_deletes`, `sync_conflicts`, `sync_set_conflict_resolved`; event `SyncStatusChanged` | `src-tauri/src/sync_cmd.rs`, `dto.rs` |
| Per-vault opt-in (`sync-settings.json`) in the device's app-data dir, never in the vault | `sync.rs` `Settings` |
| `VaultSession.vault` is now an `Arc<Vault>` shared by the editor and the engine; every write on both sides is compare-and-swap, so neither can overwrite the other unseen | `synapse-index::session` |
| UTC offset from the UI (`-getTimezoneOffset()`), used only for conflict-copy names | `utcOffset()` in `Sync.tsx` |
| Status-bar indicator (Synced 2 min ago / Syncing… / Offline / Sync paused / Sync: sign in, plus the open-conflict count) | `SyncIndicator` |
| Sync page: account (sign in/out), this vault's switch, Sync now, pause banner (mass delete needs explicit confirmation; others "Try again"), **conflict center** (open both versions, mark resolved; history incl. automatic merges) | `SyncView` (`mainView = "sync"`, palette: "Show sync and conflicts", "Sync now") |

States: `off`, `starting`, `syncing`, `idle`, `paused`, `offline`, `needs_sign_in`, `error`.

## 6. Link an existing Drive vault on another device (2026-12-19)

**Problem.** A second device could join a vault only by copying `.synapse/vault.json` by hand.

**Flow.** Welcome screen → "Already use Synapse on another device?" (shown only when Drive is configured)
→ sign in if needed → the vaults on this Google account → **Link…** → choose an empty folder → the vault
opens with sync on, and the first cycle downloads the notes. A vault already in this device's recent list
shows **Open** instead.

| Step | Where |
|---|---|
| List vaults: every non-trashed folder (cheap under `drive.file`) whose `appProperties.synapseVaultId` is set; one entry per vault ID, lowest folder ID (the one `ensure_root` syncs with) | `synapse-gdrive::vaults::list_vaults` |
| Download `<vault>/.synapse/vault.json` and check its `id` equals the tag | `download_sentinel`, `check_sentinel` |
| Write **the same bytes** into the chosen folder. Refuse a folder that holds anything (no accidental mixing of unrelated files into a vault), or is already a vault | `synapse-vault::Vault::adopt_manifest` |
| Sync state this device already has for the vault: **refused** if a recent vault folder holds it (sync that one); otherwise `sync.db` is **moved aside** (`sync.db.replaced-<ms>`, never deleted), because a stale base would make the empty folder look like "everything was deleted" | `vaults::link` (`StaleState`), `drive_link_vault` |
| Pin `remote_root` in the new `sync.db` to the chosen folder; switch sync on in `sync-settings.json`; open the vault | `vaults::link`, `src-tauri/src/sync_cmd.rs` |

Because the sentinel is byte-identical on both sides and there is no base, the first reconcile pulls
everything: no conflicts, no deletes, and the mass-delete guard can't trigger.

CLI: `synapse drive vaults`, `synapse drive link <vault-id> <dir> [--replace-state]`, then `synapse sync <dir>`.

Tests: pure listing/sentinel tests (`vaults.rs`), `adopt_manifest` tests (`synapse-vault`), live test
`link_existing_vault_on_a_second_device` (opt-in, real Drive: list → link → refused second link → first sync
equals device A, no conflicts), crawler scenarios for the Welcome card (Drive unconfigured → no card;
signed in → vault list).

## 7. Import from Google Drive (2026-12-25)

**Problem.** `drive.file` hides every file Synapse didn't create, including files the user drops into the
vault's Drive folder from the web. Google's Picker is the only way to grant access, and it grants files, not
folder contents ([Picker spike](../implementation/spikes/drive-picker.md)).

**Flow.** Sync page or command palette → "Import from Google Drive…" → choose the notes folder (default
`Inbox`) → **Choose files…** → Google's picker in the browser → Synapse copies the files and lists what
happened to each one. Works with sync off, and without being signed in.

| Step | Where |
|---|---|
| Consent URL + `trigger_onepick`, `allow_multiple`, `login_hint`; the loopback redirect brings `picked_file_ids`. Same PKCE code path as sign-in; can be cancelled | `oauth::pick` |
| Build a connection from the tokens just issued; keep the newest refresh token | `account::pick_files` |
| Per file: decide, fetch or export, save. One failure doesn't stop the rest; an unreachable Drive does | `import::plan`, `import::run` |
| Write into the vault: unique portable names, never overwrite, reuse an identical file | `VaultSession::import_note`, `import_attachment` |
| Commands `drive_import`, `drive_import_cancel`; event `DriveImportProgress` | `src-tauri/src/drive_import.rs` |
| Dialog and Sync page card | `ui/src/components/DriveImport.tsx` |

| Drive file | Becomes |
|---|---|
| `.md`, `.markdown` | a note, byte for byte |
| Google Doc | a Markdown note; embedded images are saved as attachments (Google exports them as `data:` text) |
| Google Sheet / Slides / Drawing | `.xlsx` / `.pdf` / `.png` attachment |
| anything else up to 100 MB | an attachment in `Attachments/YYYY/MM` |
| folder, shortcut, Form, Doc over Google's 10 MB export limit | not imported; the reason is shown |

Decisions:

- **A picked file inside this vault's own Drive folder is not copied.** The pick makes it visible to sync, so a
  copy would be a duplicate. Instead the next cycle does a full listing (`Engine::relist_remote`; the change
  feed needn't mention a file that only became visible) and sync brings it in at its own path. With sync off,
  the stored cursor is dropped so this happens when sync is switched on. Google Docs there are copied, because
  sync skips them.
- **The stored refresh token is replaced after a pick** by the same account. Google keeps at most 100 per
  account and app and silently drops the oldest, so repeated imports would otherwise sign sync out.
- **Another Google account may be used in the picker.** It serves that import only and isn't remembered.
- An import is a copy, not a link: later changes to the original don't follow.

Tests: picker URL, redirect and cancel (`oauth.rs`); token upkeep (`account.rs`); planning, Doc images, vault-folder
detection and failures against a scripted Drive (`import.rs`); re-listing (`synapse-sync/tests/real_vault.rs`);
name clashes (`ops.rs`); dialog states (crawler).

**Not yet checked against real Drive** (needs a person in the browser): the picker with the release's OAuth
client, a real Doc with images, and a file dropped into the vault's Drive folder arriving through sync.

## 8. Next

- User check: run the live tests (incl. the new link test) and link a vault in the app on a second device or folder.
- ~~Picker spike~~ done 2026-12-20 (`docs/implementation/spikes/drive-picker.md`: a picked folder grants only the folder, not its children). "Import from Google Drive…" done, see §7; its real-Drive check is open.
