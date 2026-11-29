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

/// Makes the sealed copy from `accounts`, just written to the plain file (the caller holds
/// `store::lock`); with no plain file there is no copy. An error leaves the old copy, whose stamp
/// no longer matches, so it is remade later.
pub(super) fn sync(paths: &GxserverPaths, accounts: &[UsageAccount]) -> Result<(), String> {
    let target = path(paths);
    let Some(plain_stamp) = sealed_copy::plain_stamp(&store::path(paths)) else {
        return sealed_copy::remove(&target).map_err(|error| error.to_string());
    };
    let mut sealed = Vec::with_capacity(accounts.len());
    for account in accounts {
        let credential = serde_json::to_string(&account.credential)
            .map_err(|_| "Couldn't write out a sign-in to seal it.".to_string())?;
        sealed.push(SealedAccount {
            id: account.id.clone(),
            provider: account.provider,
            identity: account.identity.clone(),
            name: account.name.clone(),
            email: account.email.clone(),
            show_in_titlebar: account.show_in_titlebar,
            user_disabled: account.user_disabled,
            credential_sealed: crate::vault::seal(paths, &credential)?,
        });
    }
    let body = serde_json::to_vec(&SealedFile {
        plain_stamp,
        accounts: sealed,
    })
    .map_err(|error| error.to_string())?;
    sealed_copy::write_private(&target, &body).map_err(|error| error.to_string())
}

/// On gxserver's start (off its startup path): remakes the sealed copy when the plain file changed
/// since it was made, an older Ghostex's sign-ins among the changes. Touches no vault key while
/// both are in step, so a start with nothing new never asks the Keychain.
pub(crate) fn sync_sealed_usage_accounts_at_startup(
    paths: &GxserverPaths,
    logger: &GxserverLogger,
) {
    let _lock = store::lock();
    if sealed_copy::in_step(&store::path(paths), &path(paths)) {
        return;
    }
    let result = store::read(paths)
        .map_err(|error| error.to_string())
        .and_then(|accounts| sync(paths, &accounts));
    if let Err(reason) = result {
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
