//! The sealed copy of the usage-only accounts: `usage-accounts.vault.json`, the same accounts as
//! `usage-accounts.json` with each sign-in sealed by the vault, kept in step with the plain file
//! for the release that keeps both (CDXC:Security 2026-11-29 in crate::sealed_copy).
//!
//! CDXC:AgentProviders 2026-11-29 DECISION:
//! User (Q216, Q5490): Ghostex's own Copilot and Cursor tokens move into gxserver's vault. Going back must keep working, so this release only adds the sealed copy; the plain file stays the one reads use.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::store::{self, UsageAccount};
use super::UsageProvider;
use crate::logging::{GxserverLogInput, GxserverLogger, LogLevel};
use crate::paths::GxserverPaths;
use crate::sealed_copy;

const FILE_NAME: &str = "usage-accounts.vault.json";

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SealedFile {
    plain_stamp: String,
    accounts: Vec<SealedAccount>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SealedAccount {
    id: String,
    provider: UsageProvider,
    identity: String,
    name: String,
    email: String,
    show_in_titlebar: bool,
    user_disabled: bool,
    /// The account's `Credential` as JSON, sealed with the vault.
    credential_sealed: String,
}

fn path(paths: &GxserverPaths) -> PathBuf {
    paths.auth_dir.join(FILE_NAME)
}

/// Seals what the plain file holds now (`accounts`, read under `store::lock`) into the copy's body.
fn seal(
    paths: &GxserverPaths,
    accounts: Vec<UsageAccount>,
    plain_stamp: String,
) -> Result<Vec<u8>, String> {
    let mut sealed = Vec::with_capacity(accounts.len());
    for account in accounts {
        let credential = serde_json::to_string(&account.credential)
            .map_err(|_| "Couldn't write out a sign-in to seal it.".to_string())?;
        sealed.push(SealedAccount {
            credential_sealed: crate::vault::seal(paths, &credential)?,
            id: account.id,
            provider: account.provider,
            identity: account.identity,
            name: account.name,
            email: account.email,
            show_in_titlebar: account.show_in_titlebar,
            user_disabled: account.user_disabled,
        });
    }
    serde_json::to_vec(&SealedFile {
        plain_stamp,
        accounts: sealed,
    })
    .map_err(|error| error.to_string())
}

/// Brings the sealed copy in step with the plain file (crate::sealed_copy::refresh): sealed with
/// `store::lock` released, deleted when it can't be remade. Touches no vault key while both are in
/// step.
fn refresh(paths: &GxserverPaths) -> Result<(), String> {
    sealed_copy::refresh(
        &store::path(paths),
        &path(paths),
        store::lock,
        || store::read(paths).map_err(|error| error.to_string()),
        |accounts, stamp| seal(paths, accounts, stamp),
    )
}

/// After a save (the caller may still hold `store::lock`): remakes the copy on its own thread.
pub(super) fn refresh_after_save(paths: &GxserverPaths) {
    let paths = paths.clone();
    sealed_copy::refresh_soon(path(&paths), move || {
        let _ = refresh(&paths);
    });
}

/// On gxserver's start (off its startup path): remakes the sealed copy when the plain file changed
/// since it was made, an older Ghostex's sign-ins among the changes. Touches no vault key while
/// both are in step, so a start with nothing new never asks the Keychain.
pub(crate) fn sync_sealed_usage_accounts_at_startup(
    paths: &GxserverPaths,
    logger: &GxserverLogger,
) {
    if let Err(reason) = refresh(paths) {
        let _ = logger.log(GxserverLogInput {
            level: LogLevel::Warn,
            event: "usageAccountsSealedCopyDeferred".to_string(),
            server_id: None,
            request_id: None,
            client: None,
            duration_ms: None,
            error: Some(reason),
            details: None,
        });
    }
}
