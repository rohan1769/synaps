# Spike M1.0(c) / G6: Google Drive with the `drive.file` scope

> Script: `spikes/drive-file/drive_spike.py` (stdlib Python; tokens kept in memory only) · Run 2026-12-06 · Desktop OAuth client, PKCE + loopback, project in *Testing* status, one Google account, two independent consent sessions ("device A" and "device B")

## Question
ADR-003 chose the narrow `drive.file` scope (no restricted-scope audit). That is only viable if a file created by one installation is visible to another installation of the same app. Second, the sync engine (`crates/synapse-sync`) assumes several Drive behaviours that had not been checked against the real API.

## Results

| Check | Result | Verdict / consequence |
|---|---|---|
| **Device B sees, lists and downloads device A's file** (blocker) | GET 200, list 1, download matches | ✅ **ADR-003 condition met.** `drive.file` works across installations |
| Device B can update device A's file | 200 | ✅ |
| Device B's change feed (`changes.list`) shows A's edits | yes | ✅ polling design works |
| `sha256Checksum` / `md5Checksum` right after upload | both present; md5 matches local | ✅ remote hashes are available immediately |
| Second create with the same pre-generated ID (`generateIds`) | **409** | ✅ idempotent creates work. The Drive provider maps 409 to "already exists" (`stat`, then return it), as `FakeRemote` does |
| Update with a stale `If-Match` header | **200, applied** | ❌ as expected: **no CAS in Drive v3**. The engine's emulated CAS (pre-check + revision audit + journal) is required |
| Rename keeps `headRevisionId`; content update changes it | yes / yes | ✅ matches the engine's model (renames don't look like content changes) |
| Revisions after 4 writes / download the first revision / `keepForever` | 4 / matches original / 200 | ✅ raced-overwrite rescue is possible |
| Content update of a **trashed** file | **200, accepted** | ⚠️ Drive writes into the trash. The provider's pre-check **must** refuse trashed files (the engine contract and `FakeRemote` already do; the real provider must too, or an edit could vanish into the trash) |

The spike moved its test folders to the Drive trash (also one left by an interrupted run).

## Still open
- **Picker:** does picking a folder with the Google Picker grant access to its existing children? This decides "adopt an existing Drive folder" and is needed for "Import from Google Drive…". It requires a web page with the Picker API key, so it gets tested with the real provider.
- Before daily use: switch the OAuth consent screen to **In production** (in *Testing*, refresh tokens expire after 7 days and only listed test users can sign in).
