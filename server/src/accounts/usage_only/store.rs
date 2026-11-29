//! The usage-only accounts and their sign-ins, in one private file beside gxserver's auth token.
//! Each account's `Credential` JSON is sealed with gxserver's vault (`crate::vault`) and stored in
//! `usage-accounts.vault.json` (0600, atomic rename). Legacy plain-text `usage-accounts.json` files
//! are migrated on gxserver start (read, seal, write, read back and verify, then delete the plain
//! file); if the vault is unavailable, the plain copy is kept and still read so no token is lost.
//!
//! CDXC:AgentProviders 2026-11-05 WHY:
//! These logins are Ghostex's own (no helper keeps them), so they live in one private file in the
//! 0700 auth folder, written 0600 through a rename. No endpoint ever returns a token.
//!
//! CDXC:AgentProviders 2026-11-29 DECISION:
//! User (Q5490): move Ghostex's own plain-text Copilot and Cursor tokens into gxserver's vault.
//! Kept in `usage-accounts.vault.json` rather than modifying `usage-accounts.json` in place so an
//! older gxserver run on rollback sees no plain file (cleanly treating it as empty instead of
//! failing `InvalidData` on a missing `credential` field) and lets the user sign in again.

use std::collections::HashSet;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock};

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::http::Failure;
use super::UsageProvider;
use crate::logging::{GxserverLogInput, GxserverLogger, LogLevel};
use crate::paths::GxserverPaths;
use crate::vault::{self, UnsealError};

const LEGACY_FILE_NAME: &str = "usage-accounts.json";
const VAULT_FILE_NAME: &str = "usage-accounts.vault.json";

/// A sign-in's tokens. `extra` holds what a provider needs besides them.
/// Intentionally does not implement `Debug` so tokens are never printed.
#[derive(Clone, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Credential {
    pub access_token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_token: Option<String>,
    /// Milliseconds since the epoch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub extra: Map<String, Value>,
}

/// How an account's credential is kept in memory: sealed (the vaulted store) or plain (only when
/// the vault is unavailable and the legacy plain file has not been migrated yet).
#[derive(Clone)]
pub(crate) enum StoredCredential {
    Sealed(String),
    Plain(Credential),
}

impl std::fmt::Debug for StoredCredential {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Sealed(_) => formatter.write_str("StoredCredential::Sealed(..)"),
            Self::Plain(_) => formatter.write_str("StoredCredential::Plain(..)"),
        }
    }
}

#[derive(Clone)]
pub(crate) struct UsageAccount {
    pub id: String,
    pub provider: UsageProvider,
    /// The provider's own user id, which tells two sign-ins to one account apart from two accounts.
    pub identity: String,
    pub name: String,
    pub email: String,
    pub show_in_titlebar: bool,
    pub user_disabled: bool,
    pub credential: StoredCredential,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct LegacyUsageAccount {
    id: String,
    provider: UsageProvider,
    identity: String,
    name: String,
    #[serde(default)]
    email: String,
    #[serde(default)]
    show_in_titlebar: bool,
    #[serde(default)]
    user_disabled: bool,
    credential: Credential,
}

#[derive(Default, Deserialize, Serialize)]
struct LegacyFile {
    #[serde(default)]
    accounts: Vec<LegacyUsageAccount>,
}

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct VaultUsageAccount {
    id: String,
    provider: UsageProvider,
    identity: String,
    name: String,
    #[serde(default)]
    email: String,
    #[serde(default)]
    show_in_titlebar: bool,
    #[serde(default)]
    user_disabled: bool,
    credential_sealed: String,
}

#[derive(Default, Deserialize, Serialize)]
struct VaultFile {
    #[serde(default)]
    accounts: Vec<VaultUsageAccount>,
}

impl From<LegacyUsageAccount> for UsageAccount {
    fn from(account: LegacyUsageAccount) -> Self {
        Self {
            id: account.id,
            provider: account.provider,
            identity: account.identity,
            name: account.name,
            email: account.email,
            show_in_titlebar: account.show_in_titlebar,
            user_disabled: account.user_disabled,
            credential: StoredCredential::Plain(account.credential),
        }
    }
}

impl From<VaultUsageAccount> for UsageAccount {
    fn from(account: VaultUsageAccount) -> Self {
        Self {
            id: account.id,
            provider: account.provider,
            identity: account.identity,
            name: account.name,
            email: account.email,
            show_in_titlebar: account.show_in_titlebar,
            user_disabled: account.user_disabled,
            credential: StoredCredential::Sealed(account.credential_sealed),
        }
    }
}

fn legacy_path(paths: &GxserverPaths) -> PathBuf {
    paths.auth_dir.join(LEGACY_FILE_NAME)
}

fn vault_path(paths: &GxserverPaths) -> PathBuf {
    paths.auth_dir.join(VAULT_FILE_NAME)
}

/// Every reader and writer holds this across read, change and write.
pub(crate) fn lock() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Seals a credential JSON payload with gxserver's vault.
pub(crate) fn seal_credential(
    paths: &GxserverPaths,
    credential: &Credential,
) -> Result<StoredCredential, String> {
    seal_credential_raw(paths, credential).map(StoredCredential::Sealed)
}

fn seal_credential_raw(paths: &GxserverPaths, credential: &Credential) -> Result<String, String> {
    let json = serde_json::to_string(credential)
        .map_err(|_| "Couldn't serialize the account credential.".to_string())?;
    vault::seal(paths, &json)
}

fn unseal_credential_raw(paths: &GxserverPaths, sealed: &str) -> Result<Credential, UnsealError> {
    let json = vault::unseal(paths, sealed)?;
    serde_json::from_str::<Credential>(&json).map_err(|_| UnsealError::Unreadable)
}

/// Opens a stored credential for a usage read.
pub(crate) fn open_credential(
    paths: &GxserverPaths,
    stored: &StoredCredential,
) -> Result<Credential, Failure> {
    match stored {
        StoredCredential::Plain(credential) => Ok(credential.clone()),
        StoredCredential::Sealed(sealed) => match unseal_credential_raw(paths, sealed) {
            Ok(credential) => Ok(credential),
            Err(UnsealError::Unreadable) => Err(Failure::SignInExpired),
            Err(UnsealError::Vault(message)) => Err(Failure::Unavailable(message)),
        },
    }
}

fn read_vault_file(paths: &GxserverPaths) -> std::io::Result<Option<Vec<VaultUsageAccount>>> {
    match fs::read_to_string(vault_path(paths)) {
        Ok(text) => serde_json::from_str::<VaultFile>(&text)
            .map(|file| Some(file.accounts))
            .map_err(|error| {
                std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    format!("{VAULT_FILE_NAME} can't be read ({error})"),
                )
            }),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn read_legacy_file(paths: &GxserverPaths) -> std::io::Result<Option<Vec<LegacyUsageAccount>>> {
    match fs::read_to_string(legacy_path(paths)) {
        Ok(text) => serde_json::from_str::<LegacyFile>(&text)
            .map(|file| Some(file.accounts))
            .map_err(|error| {
                std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    format!("{LEGACY_FILE_NAME} can't be read ({error})"),
                )
            }),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn write_vault_file(paths: &GxserverPaths, accounts: &[VaultUsageAccount]) -> std::io::Result<()> {
    ensure_auth_dir(paths)?;
    let target = vault_path(paths);
    let temp = target.with_extension("json.tmp");
    let _ = fs::remove_file(&temp);
    let write_result = (|| -> std::io::Result<()> {
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&temp)?;
        let body = serde_json::to_vec(&VaultFile {
            accounts: accounts.to_vec(),
        })
        .map_err(std::io::Error::other)?;
        file.write_all(&body)?;
        file.sync_all()?;
        Ok(())
    })();
    if let Err(error) = write_result {
        let _ = fs::remove_file(&temp);
        return Err(error);
    }
    if let Err(error) = fs::rename(&temp, &target) {
        let _ = fs::remove_file(&temp);
        return Err(error);
    }
    Ok(())
}

fn ensure_auth_dir(paths: &GxserverPaths) -> std::io::Result<()> {
    let existed = paths.auth_dir.exists();
    fs::create_dir_all(&paths.auth_dir)?;
    #[cfg(unix)]
    if !existed {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&paths.auth_dir, fs::Permissions::from_mode(0o700));
    }
    let _ = existed;
    Ok(())
}

/// The saved accounts; a missing file has none. A file that can't be read is an error, so a change
/// never writes over accounts it could not read. Reads `usage-accounts.vault.json` first and falls
/// back to any unmigrated plain `usage-accounts.json` entries so tokens are never lost while the
/// vault is unavailable.
pub(crate) fn read(paths: &GxserverPaths) -> std::io::Result<Vec<UsageAccount>> {
    let vaulted = read_vault_file(paths)?;
    let legacy = read_legacy_file(paths)?;
    match (vaulted, legacy) {
        (Some(vaulted), None) => Ok(vaulted.into_iter().map(UsageAccount::from).collect()),
        (None, Some(legacy)) => Ok(legacy.into_iter().map(UsageAccount::from).collect()),
        (Some(vaulted), Some(legacy)) => {
            let mut accounts: Vec<UsageAccount> =
                vaulted.into_iter().map(UsageAccount::from).collect();
            let seen: HashSet<String> = accounts.iter().map(|account| account.id.clone()).collect();
            for account in legacy {
                if !seen.contains(&account.id) {
                    accounts.push(UsageAccount::from(account));
                }
            }
            Ok(accounts)
        }
        (None, None) => Ok(Vec::new()),
    }
}

pub(crate) fn write(paths: &GxserverPaths, accounts: &[UsageAccount]) -> std::io::Result<()> {
    let mut vaulted = Vec::with_capacity(accounts.len());
    let mut plain_to_verify: Vec<(VaultUsageAccount, Credential)> = Vec::new();
    for account in accounts {
        let credential_sealed = match &account.credential {
            StoredCredential::Sealed(sealed) => sealed.clone(),
            StoredCredential::Plain(credential) => {
                let sealed =
                    seal_credential_raw(paths, credential).map_err(std::io::Error::other)?;
                let entry = VaultUsageAccount {
                    id: account.id.clone(),
                    provider: account.provider,
                    identity: account.identity.clone(),
                    name: account.name.clone(),
                    email: account.email.clone(),
                    show_in_titlebar: account.show_in_titlebar,
                    user_disabled: account.user_disabled,
                    credential_sealed: sealed.clone(),
                };
                plain_to_verify.push((entry, credential.clone()));
                sealed
            }
        };
        vaulted.push(VaultUsageAccount {
            id: account.id.clone(),
            provider: account.provider,
            identity: account.identity.clone(),
            name: account.name.clone(),
            email: account.email.clone(),
            show_in_titlebar: account.show_in_titlebar,
            user_disabled: account.user_disabled,
            credential_sealed,
        });
    }
    write_vault_file(paths, &vaulted)?;
    let legacy = legacy_path(paths);
    if legacy.is_file() {
        if !plain_to_verify.is_empty() {
            verify_vault_readback(paths, &plain_to_verify).map_err(std::io::Error::other)?;
        } else if !vaulted.is_empty() {
            verify_vault_entries_readable(paths, &vaulted).map_err(std::io::Error::other)?;
        }
        if let Err(error) = fs::remove_file(&legacy) {
            if error.kind() != std::io::ErrorKind::NotFound {
                return Err(error);
            }
        }
    }
    Ok(())
}

fn verify_vault_entries_readable(
    paths: &GxserverPaths,
    expected: &[VaultUsageAccount],
) -> Result<(), String> {
    let read_back = read_vault_file(paths)
        .map_err(|error| format!("Couldn't read back {VAULT_FILE_NAME}: {error}"))?
        .ok_or_else(|| format!("{VAULT_FILE_NAME} was missing on read-back."))?;
    for expected_account in expected {
        let Some(found) = read_back
            .iter()
            .find(|account| account.id == expected_account.id)
        else {
            return Err("A saved usage account was missing on read-back.".to_string());
        };
        if found != expected_account {
            return Err("A saved usage account changed on read-back.".to_string());
        }
        unseal_credential_raw(paths, &found.credential_sealed).map_err(|error| match error {
            UnsealError::Unreadable => {
                "A saved usage account credential couldn't be unsealed on read-back.".to_string()
            }
            UnsealError::Vault(message) => message,
        })?;
    }
    Ok(())
}

/// Changes one account under the lock and saves the file; `false` when it is no longer saved.
pub(crate) fn update(
    paths: &GxserverPaths,
    id: &str,
    change: impl FnOnce(&mut UsageAccount),
) -> std::io::Result<bool> {
    let _lock = lock();
    let mut accounts = read(paths)?;
    let Some(account) = accounts.iter_mut().find(|account| account.id == id) else {
        return Ok(false);
    };
    change(account);
    write(paths, &accounts)?;
    Ok(true)
}

fn verify_vault_readback(
    paths: &GxserverPaths,
    expected: &[(VaultUsageAccount, Credential)],
) -> Result<(), String> {
    let read_back = read_vault_file(paths)
        .map_err(|error| format!("Couldn't read back {VAULT_FILE_NAME}: {error}"))?
        .ok_or_else(|| format!("{VAULT_FILE_NAME} was missing on read-back."))?;
    for (expected_account, expected_credential) in expected {
        let Some(found) = read_back
            .iter()
            .find(|account| account.id == expected_account.id)
        else {
            return Err("A migrated usage account was missing on read-back.".to_string());
        };
        if found.provider != expected_account.provider
            || found.identity != expected_account.identity
            || found.name != expected_account.name
            || found.email != expected_account.email
            || found.show_in_titlebar != expected_account.show_in_titlebar
            || found.user_disabled != expected_account.user_disabled
        {
            return Err("A migrated usage account changed on read-back.".to_string());
        }
        let actual =
            unseal_credential_raw(paths, &found.credential_sealed).map_err(
                |error| match error {
                    UnsealError::Unreadable => {
                        "A migrated usage account credential couldn't be unsealed on read-back."
                            .to_string()
                    }
                    UnsealError::Vault(message) => message,
                },
            )?;
        if actual != *expected_credential {
            return Err(
                "A migrated usage account credential didn't match on read-back.".to_string(),
            );
        }
    }
    Ok(())
}

fn file_is_newer(candidate: &Path, other: &Path) -> bool {
    let candidate_mtime = fs::metadata(candidate)
        .and_then(|meta| meta.modified())
        .ok();
    let other_mtime = fs::metadata(other).and_then(|meta| meta.modified()).ok();
    match (candidate_mtime, other_mtime) {
        (Some(a), Some(b)) => a > b,
        (Some(_), None) => true,
        _ => false,
    }
}

enum MigrationOutcome {
    NothingToDo,
    Migrated(usize),
}

fn migrate_usage_accounts(paths: &GxserverPaths) -> Result<MigrationOutcome, String> {
    let legacy = legacy_path(paths);
    if !legacy.is_file() {
        return Ok(MigrationOutcome::NothingToDo);
    }
    let _lock = lock();
    if !legacy.is_file() {
        return Ok(MigrationOutcome::NothingToDo);
    }
    let Some(plain_accounts) = read_legacy_file(paths).map_err(|error| error.to_string())? else {
        return Ok(MigrationOutcome::NothingToDo);
    };
    if plain_accounts.is_empty() {
        let _ = fs::remove_file(&legacy);
        return Ok(MigrationOutcome::NothingToDo);
    }

    let vault_file = vault_path(paths);
    let had_vault_file = vault_file.is_file();
    let legacy_is_newer = !had_vault_file || file_is_newer(&legacy, &vault_file);
    let mut vaulted = read_vault_file(paths)
        .map_err(|error| error.to_string())?
        .unwrap_or_default();
    let mut vault_changed = !had_vault_file;
    let mut expected: Vec<(VaultUsageAccount, Credential)> =
        Vec::with_capacity(plain_accounts.len());

    for plain in &plain_accounts {
        if let Some(existing) = vaulted.iter_mut().find(|account| account.id == plain.id) {
            match unseal_credential_raw(paths, &existing.credential_sealed) {
                Ok(existing_credential) if existing_credential == plain.credential => {
                    expected.push((existing.clone(), existing_credential));
                }
                Ok(existing_credential) => {
                    if legacy_is_newer {
                        let sealed = seal_credential_raw(paths, &plain.credential)?;
                        existing.provider = plain.provider;
                        existing.identity = plain.identity.clone();
                        existing.name = plain.name.clone();
                        existing.email = plain.email.clone();
                        existing.show_in_titlebar = plain.show_in_titlebar;
                        existing.user_disabled = plain.user_disabled;
                        existing.credential_sealed = sealed;
                        vault_changed = true;
                        expected.push((existing.clone(), plain.credential.clone()));
                    } else {
                        expected.push((existing.clone(), existing_credential));
                    }
                }
                Err(UnsealError::Unreadable) => {
                    let sealed = seal_credential_raw(paths, &plain.credential)?;
                    existing.provider = plain.provider;
                    existing.identity = plain.identity.clone();
                    existing.name = plain.name.clone();
                    existing.email = plain.email.clone();
                    existing.show_in_titlebar = plain.show_in_titlebar;
                    existing.user_disabled = plain.user_disabled;
                    existing.credential_sealed = sealed;
                    vault_changed = true;
                    expected.push((existing.clone(), plain.credential.clone()));
                }
                Err(UnsealError::Vault(message)) => return Err(message),
            }
        } else {
            let sealed = seal_credential_raw(paths, &plain.credential)?;
            let entry = VaultUsageAccount {
                id: plain.id.clone(),
                provider: plain.provider,
                identity: plain.identity.clone(),
                name: plain.name.clone(),
                email: plain.email.clone(),
                show_in_titlebar: plain.show_in_titlebar,
                user_disabled: plain.user_disabled,
                credential_sealed: sealed,
            };
            expected.push((entry.clone(), plain.credential.clone()));
            vaulted.push(entry);
            vault_changed = true;
        }
    }

    if vault_changed {
        write_vault_file(paths, &vaulted)
            .map_err(|error| format!("Couldn't write {VAULT_FILE_NAME}: {error}"))?;
    }
    verify_vault_readback(paths, &expected)?;
    if let Err(error) = fs::remove_file(&legacy) {
        if error.kind() != std::io::ErrorKind::NotFound {
            return Err(format!("Couldn't remove {LEGACY_FILE_NAME}: {error}"));
        }
    }
    Ok(MigrationOutcome::Migrated(plain_accounts.len()))
}

fn should_log_migration_warning(paths: &GxserverPaths) -> bool {
    static WARNED: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();
    let set = WARNED.get_or_init(|| Mutex::new(HashSet::new()));
    set.lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(paths.root_dir.clone())
}

/// One-time migration on gxserver start: seals legacy plain-text Copilot and Cursor tokens into
/// `usage-accounts.vault.json`, reads back to verify, and only then removes `usage-accounts.json`.
/// If the vault is unavailable, keeps the plain file and logs once so no token is ever lost.
pub(crate) fn migrate_usage_accounts_to_vault_at_startup(
    paths: &GxserverPaths,
    logger: &GxserverLogger,
) {
    match migrate_usage_accounts(paths) {
        Ok(MigrationOutcome::NothingToDo) => {}
        Ok(MigrationOutcome::Migrated(count)) => {
            let _ = logger.log(GxserverLogInput {
                level: LogLevel::Info,
                event: "usageAccountsMigratedToVault".to_string(),
                server_id: None,
                request_id: None,
                client: None,
                duration_ms: None,
                error: None,
                details: Some(json!({ "count": count })),
            });
        }
        Err(reason) => {
            if should_log_migration_warning(paths) {
                let _ = logger.log(GxserverLogInput {
                    level: LogLevel::Warn,
                    event: "usageAccountsVaultMigrationDeferred".to_string(),
                    server_id: None,
                    request_id: None,
                    client: None,
                    duration_ms: None,
                    error: Some(reason),
                    details: None,
                });
            }
        }
    }
}
