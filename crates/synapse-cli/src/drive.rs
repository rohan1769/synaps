//! `synapse drive login|status|logout` and `synapse sync <vault>`: real Google Drive sync from
//! the command line, ahead of the desktop UI.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use synapse_gdrive::vaults::StaleState;
use synapse_gdrive::{AccountFile, DriveProvider};
use synapse_index::vault_data_dir;
use synapse_secrets::KeyringStore;
use synapse_sync::vault_fs::VaultFs;
use synapse_sync::{Engine, EngineConfig, Options, PauseReason, RemoteProvider, State, SystemEnv};
use synapse_vault::Vault;

/// The command that opens `url` in the default browser.
fn browser_command(url: &str) -> std::process::Command {
    #[cfg(target_os = "windows")]
    let mut c = {
        // not `cmd /C start`: cmd would split the URL at its `&`s
        let mut c = std::process::Command::new("rundll32");
        c.arg("url.dll,FileProtocolHandler");
        c
    };
    #[cfg(target_os = "macos")]
    let mut c = std::process::Command::new("open");
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let mut c = std::process::Command::new("xdg-open");
    c.arg(url);
    c
}

fn account_file() -> Result<AccountFile> {
    AccountFile::default_location().context("cannot determine the config directory")
}

pub fn login(client: Option<&Path>) -> Result<()> {
    let cfg = synapse_gdrive::load_client(client)?;
    let open = |url: &str| {
        eprintln!("Opening your browser to sign in to Google. If it doesn't open, visit:\n\n  {url}\n");
        let _ = browser_command(url).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn();
    };
    let user = synapse_gdrive::sign_in(&cfg, &KeyringStore, &account_file()?, &open, Duration::from_secs(300))?;
    println!(
        "Signed in as {} <{}>. The refresh token is in the system keyring.",
        user.display_name, user.email_address
    );
    Ok(())
}

pub fn status(client: Option<&Path>) -> Result<()> {
    let file = account_file()?;
    let Some(user) = file.load()? else {
        println!("Not signed in. Run `synapse drive login`.");
        return Ok(());
    };
    println!("Account: {} <{}>", user.display_name, user.email_address);
    let cfg = synapse_gdrive::load_client(client)?;
    match synapse_gdrive::connect(&cfg, &KeyringStore, &file).and_then(|(_, p)| Ok(p.about()?)) {
        Ok(_) => println!("Connection: OK (scope drive.file)"),
        Err(e) => println!("Connection: FAILED: {e}"),
    }
    Ok(())
}

fn connect(client: Option<&Path>) -> Result<DriveProvider> {
    let cfg = synapse_gdrive::load_client(client)?;
    Ok(synapse_gdrive::connect(&cfg, &KeyringStore, &account_file()?)?.1)
}

pub fn vaults(client: Option<&Path>) -> Result<()> {
    let found = connect(client)?.list_vaults()?;
    if found.is_empty() {
        println!("No Synapse vaults on this Google Drive yet.");
    }
    for v in found {
        println!("{}  {}  (modified {})", v.vault_id, v.name, v.modified.as_deref().unwrap_or("?"));
    }
    Ok(())
}

pub fn link(client: Option<&Path>, vault_id: &str, dir: &Path, replace_state: bool) -> Result<()> {
    let provider = connect(client)?;
    let vault = provider
        .list_vaults()?
        .into_iter()
        .find(|v| v.vault_id == vault_id)
        .with_context(|| format!("no vault {vault_id} on this Google Drive (see `synapse drive vaults`)"))?;
    let stale = if replace_state { StaleState::MoveAside } else { StaleState::Refuse };
    let data_dir = |m: &synapse_vault::VaultManifest| vault_data_dir(m.id).map_err(|e| e.to_string());
    match synapse_gdrive::vaults::link(&provider, &vault, dir, data_dir, stale) {
        Ok(_) => {}
        Err(synapse_gdrive::vaults::LinkError::AlreadyOnDevice) => bail!(
            "this device already has sync state for {:?}. If another folder here syncs it, use that one; \
             if that copy is gone, run again with --replace-state",
            vault.name
        ),
        Err(e) => return Err(e.into()),
    }
    println!("Linked {:?} into {}. Run `synapse sync {}` to download it.", vault.name, dir.display(), dir.display());
    Ok(())
}

pub fn logout() -> Result<()> {
    match synapse_gdrive::sign_out(&KeyringStore, &account_file()?)? {
        Some(u) => println!("Signed out {} and revoked Synapse's access.", u.email_address),
        None => println!("Not signed in."),
    }
    Ok(())
}

fn device_name() -> String {
    std::env::var("HOSTNAME")
        .ok()
        .or_else(|| std::fs::read_to_string("/etc/hostname").ok())
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "device".into())
}

pub struct SyncArgs {
    pub vault: PathBuf,
    pub client: Option<PathBuf>,
    pub allow_mass_delete: bool,
    pub every: Option<u64>,
    pub utc_offset: i32,
}

pub fn sync(args: SyncArgs) -> Result<()> {
    let root = args.vault.canonicalize().with_context(|| format!("{}", args.vault.display()))?;
    let Some(manifest) = Vault::manifest_at(&root)? else {
        bail!("{} is not a Synapse vault (run `synapse index {} --init` first)", root.display(), root.display());
    };
    let data = vault_data_dir(manifest.id)?;
    std::fs::create_dir_all(&data)?;
    let vault = Arc::new(Vault::open(&root, &data, false)?);
    let cfg = synapse_gdrive::load_client(args.client.as_deref())?;
    let (user, provider) = synapse_gdrive::connect(&cfg, &KeyringStore, &account_file()?)?;
    let remote: Arc<dyn RemoteProvider> = Arc::new(provider) as Arc<DriveProvider>;
    let name = root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Vault".into());
    let mut engine = Engine::new(
        Box::new(VaultFs::new(vault.clone())),
        remote,
        State::open(&data.join("sync.db"))?,
        Box::new(SystemEnv { utc_offset_minutes: args.utc_offset }),
        EngineConfig::new(manifest.id.to_string(), &name, device_name()),
    );
    eprintln!("Syncing {} with {}'s Google Drive (My Drive/Synapse/{name})", root.display(), user.email_address);
    loop {
        let t0 = std::time::Instant::now();
        let mut total = (0, 0);
        let outcome = loop {
            let r = engine.sync(Options { allow_mass_delete: args.allow_mass_delete })?;
            total.0 += r.applied;
            total.1 += r.aborted;
            if r.paused.is_some() || !r.busy {
                break r.paused;
            }
        };
        let conflicts = engine.state().read().conflicts()?.len();
        match outcome {
            None => eprintln!(
                "Synced in {:.1}s: {} changes applied, {} retried later, {conflicts} conflict copies so far",
                t0.elapsed().as_secs_f64(),
                total.0,
                total.1
            ),
            Some(reason) => {
                eprintln!("{}", explain(&reason));
                if args.every.is_none() {
                    std::process::exit(2);
                }
            }
        }
        match args.every {
            Some(s) => std::thread::sleep(Duration::from_secs(s.max(5))),
            None => return Ok(()),
        }
    }
}

fn explain(r: &PauseReason) -> String {
    match r {
        PauseReason::VaultMissing => {
            "Paused: .synapse/vault.json is missing (is the folder unmounted or moved?)".into()
        }
        PauseReason::VaultMismatch { found } => format!("Paused: this folder now belongs to another vault ({found})"),
        PauseReason::RemoteRootMissing => {
            "Paused: the vault's Drive folder is gone or in the Drive trash. Restore it from the trash to continue."
                .into()
        }
        PauseReason::MassDelete { deletes, total } => format!(
            "Paused: this sync would delete {deletes} of {total} files. If that's intended, run again with --allow-mass-delete"
        ),
    }
}
