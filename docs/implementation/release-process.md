# Release process

> Linux only for now (AppImage, .deb, .rpm). Windows and macOS come with M7 packaging.

## Branches
- **`main`**: development. Every push runs CI (`.github/workflows/ci.yml`).
- **`prod`**: what users get. Every push to `prod` runs `.github/workflows/release.yml`, which tests, builds the installers and creates a **draft** GitHub Release `v<version>`. Nothing reaches users until you publish the draft.

## One-time setup
Repository secrets (GitHub → Settings → Secrets and variables → Actions → New repository secret), copied from the Desktop OAuth client JSON (`~/.config/synapse/google-oauth-client.json`, the `installed` object):
- `SYNAPSE_GOOGLE_CLIENT_ID`
- `SYNAPSE_GOOGLE_CLIENT_SECRET`

The release job refuses to build without them, because Google sign-in would not work.

### Why the client is built into the app
A release is used by people who have no Google Cloud project, so the app carries Synapse's own OAuth client (`synapse_gdrive::account::embedded_client`, read with `option_env!` at compile time). Google treats a desktop app's client secret as public; PKCE protects each sign-in. It still stays out of the repository (no secret-scanner alerts; forks don't silently reuse the project). Resolution order (`load_client`): an explicit path, then `SYNAPSE_GOOGLE_CLIENT_FILE` or `~/.config/synapse/google-oauth-client.json` if present (development), then the built-in client.

## Cutting a release
1. On `main`, bump the version in **both** `Cargo.toml` (`[workspace.package] version`) and `src-tauri/tauri.conf.json`, add a `CHANGELOG.md` entry, commit, push, and wait for CI to pass.
2. Fast-forward `prod`: `git push origin main:prod`.
3. Wait for the **release** workflow (about 15 minutes). It fails early if the secrets are missing or the tag already exists.
4. On GitHub → Releases, open the draft, write "What's new", check the assets (`.AppImage`, `.deb`, `.rpm`, `SHA256SUMS.txt`), and **Publish release**. Publishing creates the tag.
5. Smoke test the published AppImage on a machine (or a fresh user account) without `~/.config/synapse/google-oauth-client.json`: open a vault, sign in to Drive on the Sync page, sync.

## Building locally
```bash
export SYNAPSE_GOOGLE_CLIENT_ID=… SYNAPSE_GOOGLE_CLIENT_SECRET=…   # from the client JSON
cd ui && TAURI_APP_PATH=../src-tauri TAURI_FRONTEND_PATH=. pnpm exec tauri build
# → target/release/bundle/{deb,rpm,appimage}/
```
`tauri build` refuses mismatched versions of the `tauri` crate and `@tauri-apps/api`, so keep them on the same minor version (the crate is held at 2.12 by `rust-version = "1.90"`, so `ui/package.json` pins `@tauri-apps/api` to `~2.12`).

## Not yet
- Code signing and the in-app updater (`tauri-plugin-updater`, needs a signing key): M7.
- Windows/macOS installers: the desktop shell has only been built and tested on Linux.
