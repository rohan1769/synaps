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
//! | [`vaults`] | vaults already on Drive; download a vault's sentinel to link it on another device |
//!
//! Scope is `drive.file` only: the app sees the files it created, nothing else in the user's Drive.

pub mod account;
pub mod api;
pub mod audit;
pub mod mapping;
pub mod oauth;
pub mod provider;
pub mod vaults;

pub use account::{AccountError, AccountFile, DriveUser, connect, load_client, sign_in, sign_out};
pub use provider::DriveProvider;
pub use vaults::DriveVault;
