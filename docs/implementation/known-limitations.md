# Known Limitations & Open Questions

> Status: **M0** · Updated at every milestone.

## Accepted limitations (by design)
| Limitation | Why accepted | Revisit |
|---|---|---|
| `drive.file` scope: files added to the Drive vault folder outside Synapse are invisible until picked in "Import from Google Drive…". Files only: folders can't be imported, and an import is a one-time copy | Avoids restricted-scope verification and annual security audits | "Bring your own OAuth client" full-scope mode, post-M7 |
| Drive is trusted storage (no end-to-end encryption) | Keeps files readable in Drive/other tools (portability) | E2EE option post-M7 |
| Polling, not push, for Drive changes | Push needs a public webhook server | — |
| Small race window on Drive writes (no CAS in API v3) | Mitigated by pre-check + post-audit + `keepForever` rescue | If Google adds preconditions |
| Same-OS-user processes can reach loopback Qdrant (API key required) | Same-user malware could read the vault directly anyway | — |
| Single user, no real-time collaboration | Non-goal | — |
| No macOS WebDriver E2E | tauri-driver limitation | Manual smoke tests on macOS |
| Qdrant sidecar can't run on iOS | Mobile is post-M7 | `VectorStore` trait → Qdrant Edge / sqlite-vec |
| Home widgets are fixed (not hideable/reorderable, as IA §Home allows); no suggestions count | Ship the useful overview first; suggestions arrive with the AI queue | M5 (suggestions), widget layout after user feedback |
| Sync: empty folders don't sync (only files carry paths) | Simpler model; Drive folders are created on demand | If users ask |
| Sync: a local rename *cycle* (a→b and b→a in one offline period) degrades to trash + re-create (both files kept, in trash and as new files) | Rare; safe either way | Two-phase rename via temp names |
| Sync: `VaultFs::rename` checks the file's hash just before renaming (no atomic rename-if-unchanged on any OS) | Window of microseconds; a lost race only renames, never loses content | — |
| Sync mass-delete guard thresholds: > 50 files, or > 20 % of synced files once at least 10 are deleted | Deleting 1 of 3 notes shouldn't prompt | Make configurable if needed |
| Drive: one Google account per device; the CLI's `synapse sync` names conflict copies in UTC unless `--utc-offset` is given (the desktop app will pass the real offset) | First provider cut | Multi-account; app wiring |
| Drive: joining an existing vault on a second device means copying `.synapse/vault.json` into an empty folder (no "link existing Drive vault" flow yet) | CLI-only stage | Link flow in the desktop app |
| Drive: resumable uploads are sent in one PUT; an interrupted large upload restarts from zero | Simple; attachments are usually small | Chunked resume |
| Topic clusters at 20k notes take ~0.4 s on the UI thread; `local_graph` builds the full edge list (~0.25 s at 20k) | Only noticeable in very large vaults (see `spikes/graph-v2.md`) | Move to the worker / frontier query if reported |

## Open questions → spikes (M1.0)
1. ~~**Blocker for M3:** are `drive.file` files created by install A visible to install B?~~ **Resolved (2026-12-06):** yes; see spikes/drive-file.md (also: no If-Match, trashed files accept writes).
2. ~~CodeMirror 6 typing latency in WebKitGTK on NVIDIA/Wayland~~ **Resolved:** every keystroke within one frame; see spikes/editor-latency.md.
3. ~~XDG GlobalShortcuts portal on KDE Plasma 6~~ **Resolved:** works (5/5 activations).
4. ~~Qdrant sidecar measurements~~ **Resolved on Linux** (spikes/qdrant-sidecar.md); Windows shutdown handling still open.
5. ~~Picker folder selection: does it grant access to existing children?~~ **Resolved (2026-12-20):** no. Picking a folder grants only the folder itself (Synapse can create files in it), not its existing or later children; see docs/implementation/spikes/drive-picker.md.

## Decisions deferred to measurement
- Default local embedding model (M5 eval on the user's own vault; starting candidate `multilingual-e5-small`).
- Whether to enable a reranker, Qdrant BM25/sparse, or contextual retrieval (M5/M6 eval).
- Graph renderer performance on WebKitGTK at 10k+ nodes (M2).
