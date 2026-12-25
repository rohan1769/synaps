//! Google Drive provider for `synapse-sync` (M3, ADR-003).
//!
//! | Module | Role |
//! |---|---|
//! | [`oauth`] | PKCE + loopback sign-in, refresh, revoke |
//! | [`account`] | signed-in account: keyring refresh token + public details file |
//! | [`api`] | authenticated HTTP, retries for idempotent calls only |
//! | [`mapping`] | Drive JSON → engine model (pure) |
//! | [`audit`] | post-write revision audit for emulated compare-and-swap (pure) |
//! | [`provider`] | [`DriveProvider`]: the engine's `RemoteProvider` |
//! | [`import`] | copy files the user picked (not created by Synapse) into a vault |
//! | [`vaults`] | vaults already on Drive; download a vault's sentinel to link it on another device |
//!
//! Scope is `drive.file` only: the app sees the files it created and those the user picked for it,
//! nothing else in the user's Drive.

pub mod account;
pub mod api;
pub mod audit;
pub mod import;
pub mod mapping;
pub mod oauth;
pub mod provider;
pub mod vaults;

pub use account::{AccountError, AccountFile, DriveUser, Picked, connect, load_client, pick_files, sign_in, sign_out};
pub use provider::DriveProvider;
pub use vaults::DriveVault;
