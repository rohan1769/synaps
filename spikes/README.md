# M1.0 Risk Spikes

Throwaway experiments that settle open questions before M1 code depends on them. Results are written up in `docs/implementation/spikes/`. Spike code is **not** product code.

| Spike | Question | Status | How to run |
|---|---|---|---|
| (a) editor-latency | CodeMirror 6 typing latency in WebKitGTK on NVIDIA/Wayland (ADR-001 exit criterion: < 16 ms p95, 5k-line note) | Needs toolchain | Built after `pacman` install |
| (b) wayland-shortcut | XDG GlobalShortcuts portal (`ashpd`) works on KDE Plasma 6 for quick capture | Needs toolchain | Built after `pacman` install |
| (c) drive-file | **Blocker for ADR-003:** `drive.file` cross-device visibility, checksums, If-Match, generateIds | ✅ Done 2026-12-06 (`docs/implementation/spikes/drive-file.md`) | `SYNAPSE_GCP_CLIENT_FILE=~/.config/synapse/google-oauth-client.json python3 -I spikes/drive-file/drive_spike.py` |
| (d) qdrant-sidecar | Startup time, RSS, filtered query latency, loopback-only binding, graceful shutdown | Ready | `bash spikes/qdrant-sidecar/run.sh 50000 384` (then `200000 384`) |

## (c) Google Cloud setup (≈ 10 minutes, one-off; this becomes Synapse's real OAuth project)

1. https://console.cloud.google.com → **New project** `synapse-personal`.
2. **APIs & Services → Library → Google Drive API → Enable**.
3. **Google Auth Platform → Branding**: app name "Synapse", your email as support/developer contact. **Audience**: External, then add yourself as a test user. (Testing status is fine for the spike. Before daily use, switch to *In production*, otherwise refresh tokens expire after 7 days.)
4. **Data Access → Add scopes** → `.../auth/drive.file` only.
5. **Clients → Create client → Desktop app** → name `synapse-desktop`. Copy the ID and secret.
6. Optional (tests a future mobile/second client): create a second Desktop client `synapse-desktop-2`.
7. Run in your terminal. The credentials stay in your shell; the script never prints or stores tokens:
   ```bash
   export SYNAPSE_GCP_CLIENT_ID=...  SYNAPSE_GCP_CLIENT_SECRET=...
   # optional: export SYNAPSE_GCP_CLIENT_ID_2=...  SYNAPSE_GCP_CLIENT_SECRET_2=...
   python3 -I spikes/drive-file/drive_spike.py
   ```
   The browser opens 2–3 times. Approve with the **same** Google account each time. The script creates a `synapse-spike-*` folder in My Drive, tests it, then moves it to the trash.
8. Paste the printed RESULTS JSON back to Claude.
