# Known Limitations & Open Questions

> Status: **M0** · Updated at every milestone.

## Accepted limitations (by design)
| Limitation | Why accepted | Revisit |
|---|---|---|
| `drive.file` scope: files added to the Drive vault folder outside Synapse are invisible until imported via the Picker | Avoids restricted-scope verification and annual security audits | "Bring your own OAuth client" full-scope mode, post-M7 |
| Drive is trusted storage (no end-to-end encryption) | Keeps files readable in Drive/other tools (portability) | E2EE option post-M7 |
| Polling, not push, for Drive changes | Push needs a public webhook server | — |
| Small race window on Drive writes (no CAS in API v3) | Mitigated by pre-check + post-audit + `keepForever` rescue | If Google adds preconditions |
| Same-OS-user processes can reach loopback Qdrant (API key required) | Same-user malware could read the vault directly anyway | — |
| Single user, no real-time collaboration | Non-goal | — |
| No macOS WebDriver E2E | tauri-driver limitation | Manual smoke tests on macOS |
| Qdrant sidecar can't run on iOS | Mobile is post-M7 | `VectorStore` trait → Qdrant Edge / sqlite-vec |

## Open questions → spikes (M1.0)
1. **Blocker for M3:** are `drive.file` files created by install A visible to install B? (sync research §8)
2. CodeMirror 6 typing latency in WebKitGTK on NVIDIA/Wayland (ADR-001 exit criterion).
3. XDG GlobalShortcuts portal behaviour on KDE Plasma 6 for quick capture.
4. Qdrant sidecar: measured RSS, startup time, query latency; Windows CTRL_BREAK handling.
5. Picker folder selection: does it grant access to existing children?

## Decisions deferred to measurement
- Default local embedding model (M5 eval on the user's own vault; starting candidate `multilingual-e5-small`).
- Whether to enable a reranker, Qdrant BM25/sparse, or contextual retrieval (M5/M6 eval).
- Graph renderer performance on WebKitGTK at 10k+ nodes (M2).
