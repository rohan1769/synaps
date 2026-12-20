# Spike M3 / Picker: adopt a Drive folder Synapse did not create (`drive.file` only)

> Script: `spikes/drive-picker/picker_spike.py` (stdlib Python, reuses the G6 helpers; tokens kept in memory only) · Run 2026-12-20 · Desktop OAuth client, PKCE + loopback, project in *Testing* status, Picker API enabled, one Google account, two consent sessions on one machine (the second, without the picker, stands in for "another device")

## Question
With only the `drive.file` scope, can a user point Synapse at a Drive folder that was created outside Synapse (Drive web UI, Drive for Desktop, another app) by picking it in the desktop Google Picker? The Picker docs list the parameters (`trigger_onepick`, `allow_folder_selection`) but do not say what a picked folder grants.

Fixtures, uploaded through drive.google.com: `Synapse picker spike/a.md`, `Synapse picker spike/sub/b.md`, `outside.md` in My Drive root (the control), and `c.md` uploaded into the folder after the pick.

## Results

| # | Check | Result | Verdict |
|---|---|---|---|
| P1 | Picker flow with Desktop client + PKCE + loopback | works; redirect carries `code` and `picked_file_ids`; granted scope is `drive.file` only | ✅ |
| P2 | `allow_folder_selection=true`: folder pickable, ID returned | yes (1 item, `application/vnd.google-apps.folder`) | ✅ |
| P3 | Existing direct children (`a.md`) listed / downloadable | **list 200 but empty** | ❌ picking a folder grants **only the folder** |
| P4 | Deeper files (`sub/b.md`) | not visible (not even `sub/`) | ❌ |
| P5 | Create a new file in the picked folder | 200 | ✅ the folder can be used as a parent |
| P5 | Update an existing child | not tested: no child was visible | n/a |
| P6 | File added to the folder after the pick (`c.md`) | not visible | ❌ (as with any `drive.file` folder) |
| P7 | Fresh sign-in without the picker sees the folder | folder metadata 200; lists only the app-created file | ✅ the grant is per user + app, not per token, and survives re-sign-in |
| control | `outside.md` visible | no | ✅ no broad access leaked |

The spike moved the one file it created (`created-by-spike.md`) to the Drive trash. The fixtures are untouched.

## Consequences
- **"Adopt an existing Drive folder as a vault" is not possible with `drive.file`.** Picking the folder gives Synapse the empty shell: it can write into it, but it can't see the notes the user already has there. Synapse-created vaults are unaffected: linking one on a second device works (`synapse-gdrive::vaults`), because every file in it was created by the app.
- **"Import from Google Drive…"** has to work on **picked files**, not folders: the Picker with `allow_multiple=true` (files only), then copy them into the vault, where they become app-created. Folder structure isn't preserved through the Picker, so this suits a handful of files, not a whole tree.
- **Bringing in a whole existing Drive tree** (e.g. an Obsidian vault already on Drive) goes through the local disk: the user gets the folder locally (Drive for Desktop or a download), opens it in Synapse (`--init`), and Synapse uploads it into a new, app-created Drive vault. A full-`drive` scope would avoid this but is a restricted scope (security assessment), which ADR-003 rules out; it stays the post-M7 "bring your own OAuth client" option in `known-limitations.md`.
- P7 also confirms that the Picker grant persists for the app, so a file picked once stays visible to all of the user's installations.
