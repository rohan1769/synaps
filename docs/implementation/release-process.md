# Release process

> Linux (AppImage, .deb, .rpm), Windows (NSIS setup .exe) and macOS (universal .dmg), built on GitHub's runners.

## Branches
- **`main`**: development. Every push runs CI (`.github/workflows/ci.yml`).
- **`prod`**: what users get. Every push to `prod` runs `.github/workflows/release.yml`: it checks the secrets and version, builds the three platforms in parallel (re-running the full tests on Linux; CI runs them on all three for every push to `main`), and creates a **draft** GitHub Release `v<version>`. Re-running replaces an unpublished draft of the same version. Nothing reaches users until you publish the draft.

## One-time setup
Repository secrets (GitHub → Settings → Secrets and variables → Actions → New repository secret), copied from the Desktop OAuth client JSON (`~/.config/synapse/google-oauth-client.json`, the `installed` object):
- `SYNAPSE_GOOGLE_CLIENT_ID`
- `SYNAPSE_GOOGLE_CLIENT_SECRET`

The release job refuses to build without them, because Google sign-in would not work.

The in-app updater's signing key (required; the release refuses to build without it):
- `TAURI_SIGNING_PRIVATE_KEY`: the contents of `~/.tauri/synapse-updater.key`
- `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`: the contents of `~/.tauri/synapse-updater.password`

**Back both files up** (a password manager). The public half is in `src-tauri/tauri.conf.json` (`plugins.updater.pubkey`) and is compiled into every installed copy: if the private key is lost, installed copies can never verify another update and every user has to reinstall by hand once. Never commit either file. To rotate the key, ship one release signed with the old key whose app carries the new public key.

Optional, for macOS signing and notarization (Apple Developer Program, about $99 a year). Without them the app is signed ad hoc and users allow it once in Privacy & Security:
- `APPLE_CERTIFICATE` (base64 of the Developer ID Application .p12), `APPLE_CERTIFICATE_PASSWORD`
- `APPLE_SIGNING_IDENTITY` (e.g. `Developer ID Application: Name (TEAMID)`)
- `APPLE_ID`, `APPLE_PASSWORD` (an app-specific password), `APPLE_TEAM_ID`

## In-app updates
`tauri-plugin-updater` (`src-tauri/src/updates.rs`, `ui/src/updates.ts`, `ui/src/components/UpdateToast.tsx`). Release builds fetch `https://github.com/rohan1769/synaps/releases/latest/download/latest.json` five seconds after start and every six hours (development builds never check). A newer version shows a card: **Update and restart** downloads the installer, verifies its signature against the built-in public key, installs and restarts. "Check for updates" is in the command palette.

`latest.json` is written by the release job: per platform and installer kind (`linux-x86_64-appimage|deb|rpm`, `windows-x86_64-nsis`, `darwin-aarch64|x86_64`), the download URL and the minisign signature. Each kind updates itself: the AppImage in place, `.deb`/`.rpm` through a system password prompt (pkexec), Windows by running the setup in passive mode, macOS by replacing the app bundle (`Synapse_<v>_universal.app.tar.gz`). Drafts are invisible to `releases/latest`, so nobody is offered an update until you publish.

## What each platform gets
| Platform | Runner | Installer | Notes |
|---|---|---|---|
| Linux | ubuntu-22.04 | AppImage, .deb, .rpm | 22.04 keeps the AppImage's glibc baseline old enough for Ubuntu 22.04 / Debian 12 and newer. The AppImage offers to add itself to the app menu (`src-tauri/src/desktop_entry.rs`) and repoints the entry if the file moves. |
| Windows | windows-latest | `*_x64-setup.exe` (NSIS) | Per-user install, no admin; Start menu entry and uninstaller. The WebView2 bootstrapper is embedded, so machines without WebView2 get it during setup. Unsigned: SmartScreen shows "Windows protected your PC" (More info → Run anyway). |
| macOS | macos-latest | `*_universal.dmg` | One app for Apple Silicon and Intel, macOS 11+. Ad hoc signed unless the Apple secrets are set. |

Platform behaviour in the app: closing the main window quits on Linux and Windows; on macOS it hides the window (the Dock icon brings it back, Cmd+Q quits). Quick capture is Ctrl+Alt+Space, or Cmd+Shift+Space on macOS, where Ctrl+Option+Space switches the input source. Secrets go to Secret Service, Windows Credential Manager or the macOS Keychain (`keyring`).

### Why the client is built into the app
A release is used by people who have no Google Cloud project, so the app carries Synapse's own OAuth client (`synapse_gdrive::account::embedded_client`, read with `option_env!` at compile time). Google treats a desktop app's client secret as public; PKCE protects each sign-in. It still stays out of the repository (no secret-scanner alerts; forks don't silently reuse the project). Resolution order (`load_client`): an explicit path, then `SYNAPSE_GOOGLE_CLIENT_FILE` or `~/.config/synapse/google-oauth-client.json` if present (development), then the built-in client.

## Cutting a release
1. On `main`, bump the version in **both** `Cargo.toml` (`[workspace.package] version`) and `src-tauri/tauri.conf.json`, add a `CHANGELOG.md` entry, commit, push, and wait for CI to pass.
2. Fast-forward `prod`: `git push origin main:prod`.
3. Wait for the **release** workflow (about 20–30 minutes; the universal macOS build is the slowest). It fails early if the secrets are missing, the two version numbers differ, or the version is already published.
4. On GitHub → Releases, open the draft, write "What's new", check the assets (`.AppImage`, `.deb`, `.rpm`, `_x64-setup.exe`, `_universal.dmg`, `SHA256SUMS.txt`), and **Publish release**. Publishing creates the tag.
5. Smoke test each installer on a machine (or a fresh user account) without the development client file (`~/.config/synapse/google-oauth-client.json`; on Windows `%APPDATA%\synapse\config\`, on macOS `~/Library/Application Support/synapse/`): install, open from the app menu / Start menu / Applications, open a vault, quick capture, sign in to Drive on the Sync page, sync, close and reopen.

## Building locally
```bash
export SYNAPSE_GOOGLE_CLIENT_ID=… SYNAPSE_GOOGLE_CLIENT_SECRET=…   # from the client JSON
cd ui && TAURI_APP_PATH=../src-tauri TAURI_FRONTEND_PATH=. pnpm exec tauri build
# → target/release/bundle/{deb,rpm,appimage}/
```
`tauri build` refuses mismatched versions of the `tauri` crate and `@tauri-apps/api`, so keep them on the same minor version (the crate is held at 2.12 by `rust-version = "1.90"`, so `ui/package.json` pins `@tauri-apps/api` to `~2.12`).

## Not yet
- Windows code signing (Azure Trusted Signing or a certificate).
- An AUR package (`synapse-bin`) for Arch-based distributions.
