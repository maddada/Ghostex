//! Vault-backed storage and one-time migration for Linear API keys.
//!
//! Keys are sealed individually with gxserver's vault (`crate::vault`) and stored in
//! `<auth>/linear-keys.vault.json` (0600, atomic rename). Scope IDs (`shared`, `workspaces`,
//! `projects`) stay readable as JSON keys without waking the macOS Keychain for status reads.
//!
//! CDXC:WorkMode 2026-11-29 DECISION:
//! User (Q5490): move Ghostex's plain-text Linear API keys out of `work-mode-credentials.json`
//! into gxserver's vault. Stored in a dedicated `linear-keys.vault.json` file so other data in
//! `work-mode-credentials.json` (`teamSync`, command credentials) is untouched until the vaulted
//! copy has been written, read back from disk, and unseal-verified. If the vault is unavailable,
//! the plain keys remain in `work-mode-credentials.json`, a single warning is logged, and reads
//! fall back to the plain keys so nothing is lost.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock};

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::credentials::{
    credentials_lock, credentials_path, read_credentials, read_credentials_strictly,
    write_credentials, LinearKeyScope,
};
use crate::logging::{GxserverLogInput, GxserverLogger, LogLevel};
use crate::paths::GxserverPaths;
use crate::vault::{self, UnsealError};

const VAULT_FILE_NAME: &str = "linear-keys.vault.json";
const LEGACY_SHARED_KEY: &str = "linearApiKey";
const LEGACY_WORKSPACES_KEY: &str = "workspaceLinearApiKeys";
const LEGACY_PROJECTS_KEY: &str = "projectLinearApiKeys";

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct LinearVaultFile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    shared: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    workspaces: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    projects: BTreeMap<String, String>,
}

/// Never prints sealed or plain key material.
impl std::fmt::Debug for LinearVaultFile {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("LinearVaultFile { .. }")
    }
}

impl LinearVaultFile {
    fn is_empty(&self) -> bool {
        self.shared_sealed().is_none() && self.workspaces.is_empty() && self.projects.is_empty()
    }

    pub(super) fn shared_sealed(&self) -> Option<&str> {
        self.shared
            .as_deref()
            .map(str::trim)
            .filter(|text| !text.is_empty())
    }

    pub(super) fn workspace_sealed(&self, workspace_id: &str) -> Option<&str> {
        self.workspaces
            .get(workspace_id)
            .map(String::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
    }

    pub(super) fn project_sealed(&self, project_id: &str) -> Option<&str> {
        self.projects
            .get(project_id)
            .map(String::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
    }

    fn get_slot(&self, slot: &Slot) -> Option<&str> {
        match slot {
            Slot::Shared => self.shared_sealed(),
            Slot::Workspace(id) => self.workspace_sealed(id),
            Slot::Project(id) => self.project_sealed(id),
        }
    }

    fn set_slot(&mut self, slot: &Slot, sealed: Option<String>) -> bool {
        match slot {
            Slot::Shared => {
                let changed = self.shared != sealed;
                self.shared = sealed;
                changed
            }
            Slot::Workspace(id) => match sealed {
                Some(value) => {
                    self.workspaces.insert(id.clone(), value);
                    true
                }
                None => self.workspaces.remove(id).is_some(),
            },
            Slot::Project(id) => match sealed {
                Some(value) => {
                    self.projects.insert(id.clone(), value);
                    true
                }
                None => self.projects.remove(id).is_some(),
            },
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Slot {
    Shared,
    Workspace(String),
    Project(String),
}

impl Slot {
    fn from_scope(scope: LinearKeyScope<'_>) -> Self {
        match scope {
            LinearKeyScope::Project(id) => Self::Project(id.to_string()),
            LinearKeyScope::Workspace(id) if id != crate::workspaces::DEFAULT_WORKSPACE_ID => {
                Self::Workspace(id.to_string())
            }
            LinearKeyScope::Workspace(_) | LinearKeyScope::Shared => Self::Shared,
        }
    }
}

fn vault_path(paths: &GxserverPaths) -> PathBuf {
    paths.auth_dir.join(VAULT_FILE_NAME)
}

/// Lock ordering invariant: always acquire `linear_keys_lock()` BEFORE `credentials_lock()`.
fn linear_keys_lock() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(super) fn read_vault_lenient(paths: &GxserverPaths) -> LinearVaultFile {
    fs::read_to_string(vault_path(paths))
        .ok()
        .and_then(|text| serde_json::from_str::<LinearVaultFile>(&text).ok())
        .unwrap_or_default()
}

fn read_vault_strictly(paths: &GxserverPaths) -> std::io::Result<LinearVaultFile> {
    let unreadable = |detail: String| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!(
                "{VAULT_FILE_NAME} can't be read ({detail}); fix it or remove it, and try again"
            ),
        )
    };
    let text = match fs::read_to_string(vault_path(paths)) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(LinearVaultFile::default())
        }
        Err(error) => return Err(unreadable(error.to_string())),
    };
    serde_json::from_str::<LinearVaultFile>(&text).map_err(|error| unreadable(error.to_string()))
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

fn write_vault(paths: &GxserverPaths, file: &LinearVaultFile) -> std::io::Result<()> {
    let target = vault_path(paths);
    if file.is_empty() {
        if let Err(error) = fs::remove_file(&target) {
            if error.kind() != std::io::ErrorKind::NotFound {
                return Err(error);
            }
        }
        return Ok(());
    }
    ensure_auth_dir(paths)?;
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
        let mut handle = options.open(&temp)?;
        let body = serde_json::to_vec(file).map_err(std::io::Error::other)?;
        handle.write_all(&body)?;
        handle.sync_all()?;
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

pub(super) fn unseal_key(paths: &GxserverPaths, sealed: &str) -> Option<String> {
    vault::unseal(paths, sealed)
        .ok()
        .map(|plain| plain.trim().to_string())
        .filter(|plain| !plain.is_empty())
}

fn non_empty(value: Option<&Value>) -> Option<String> {
    value
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_string)
}

fn remove_legacy_slot(credentials: &mut Map<String, Value>, slot: &Slot) -> bool {
    match slot {
        Slot::Shared => {
            let mut removed = credentials.remove(LEGACY_SHARED_KEY).is_some();
            if let Some(workspaces) = credentials
                .get_mut(LEGACY_WORKSPACES_KEY)
                .and_then(Value::as_object_mut)
            {
                if workspaces
                    .remove(crate::workspaces::DEFAULT_WORKSPACE_ID)
                    .is_some()
                {
                    removed = true;
                }
                if workspaces.is_empty() {
                    credentials.remove(LEGACY_WORKSPACES_KEY);
                }
            }
            removed
        }
        Slot::Workspace(id) => {
            let Some(workspaces) = credentials
                .get_mut(LEGACY_WORKSPACES_KEY)
                .and_then(Value::as_object_mut)
            else {
                return false;
            };
            let removed = workspaces.remove(id).is_some();
            if workspaces.is_empty() {
                credentials.remove(LEGACY_WORKSPACES_KEY);
            }
            removed
        }
        Slot::Project(id) => {
            let Some(projects) = credentials
                .get_mut(LEGACY_PROJECTS_KEY)
                .and_then(Value::as_object_mut)
            else {
                return false;
            };
            let removed = projects.remove(id).is_some();
            if projects.is_empty() {
                credentials.remove(LEGACY_PROJECTS_KEY);
            }
            removed
        }
    }
}

fn write_or_remove_credentials(
    paths: &GxserverPaths,
    credentials: &Map<String, Value>,
) -> std::io::Result<()> {
    if credentials.is_empty() {
        if let Err(error) = fs::remove_file(credentials_path(paths)) {
            if error.kind() != std::io::ErrorKind::NotFound {
                return Err(error);
            }
        }
        Ok(())
    } else {
        write_credentials(paths, credentials)
    }
}

fn verify_vault_readback(paths: &GxserverPaths, expected: &[(Slot, String)]) -> Result<(), String> {
    let read_back = read_vault_strictly(paths)
        .map_err(|error| format!("Couldn't read back {VAULT_FILE_NAME}: {error}"))?;
    for (slot, expected_plain) in expected {
        let Some(sealed) = read_back.get_slot(slot) else {
            return Err("A migrated Linear key was missing on read-back.".to_string());
        };
        let actual = vault::unseal(paths, sealed).map_err(|error| match error {
            UnsealError::Unreadable => {
                "A migrated Linear key couldn't be unsealed on read-back.".to_string()
            }
            UnsealError::Vault(message) => message,
        })?;
        if actual.trim() != expected_plain {
            return Err("A migrated Linear key didn't match on read-back.".to_string());
        }
    }
    Ok(())
}

/// Stores (or, with `None`, removes) the shared Linear key, one workspace's key, or one project's
/// override in `linear-keys.vault.json`, sealing with the vault and stripping any legacy plain
/// entry for the same scope from `work-mode-credentials.json`.
pub(crate) fn store_linear_api_key(
    paths: &GxserverPaths,
    scope: LinearKeyScope<'_>,
    api_key: Option<&str>,
) -> std::io::Result<()> {
    let _linear_guard = linear_keys_lock();
    let _creds_guard = credentials_lock();
    let mut legacy = read_credentials_strictly(paths)?;
    let mut vault = read_vault_strictly(paths)?;
    let slot = Slot::from_scope(scope);
    let api_key = api_key.map(str::trim).filter(|key| !key.is_empty());

    let sealed = match api_key {
        Some(key) => Some(vault::seal(paths, key).map_err(std::io::Error::other)?),
        None => None,
    };
    let mut vault_changed = vault.set_slot(&slot, sealed);
    if matches!(slot, Slot::Shared) && api_key.is_none() {
        vault_changed |= vault
            .workspaces
            .remove(crate::workspaces::DEFAULT_WORKSPACE_ID)
            .is_some();
    }
    if vault_changed || api_key.is_some() {
        write_vault(paths, &vault)?;
    }

    let had_legacy = match &slot {
        Slot::Shared => {
            legacy.contains_key(LEGACY_SHARED_KEY)
                || legacy
                    .get(LEGACY_WORKSPACES_KEY)
                    .and_then(Value::as_object)
                    .is_some_and(|map| map.contains_key(crate::workspaces::DEFAULT_WORKSPACE_ID))
        }
        Slot::Workspace(id) => legacy
            .get(LEGACY_WORKSPACES_KEY)
            .and_then(Value::as_object)
            .is_some_and(|map| map.contains_key(id)),
        Slot::Project(id) => legacy
            .get(LEGACY_PROJECTS_KEY)
            .and_then(Value::as_object)
            .is_some_and(|map| map.contains_key(id)),
    };
    if had_legacy {
        if let Some(key) = api_key {
            verify_vault_readback(paths, &[(slot.clone(), key.to_string())])
                .map_err(std::io::Error::other)?;
        }
        if remove_legacy_slot(&mut legacy, &slot) {
            write_or_remove_credentials(paths, &legacy)?;
        }
    }
    Ok(())
}

/// Which Linear keys exist, without their values (combining vaulted keys and any unmigrated plain
/// keys still in `work-mode-credentials.json`). Never unseals or wakes the macOS Keychain.
pub(crate) fn linear_api_key_summary(paths: &GxserverPaths) -> Value {
    let vault = read_vault_lenient(paths);
    let credentials = read_credentials(paths);

    let mut project_overrides: BTreeSet<String> = vault
        .projects
        .iter()
        .filter(|(_, value)| !value.trim().is_empty())
        .map(|(project_id, _)| project_id.clone())
        .collect();
    if let Some(keys) = credentials
        .get(LEGACY_PROJECTS_KEY)
        .and_then(Value::as_object)
    {
        for (project_id, key) in keys {
            if non_empty(Some(key)).is_some() {
                project_overrides.insert(project_id.clone());
            }
        }
    }

    let mut workspaces: BTreeSet<String> = vault
        .workspaces
        .iter()
        .filter(|(_, value)| !value.trim().is_empty())
        .map(|(workspace_id, _)| workspace_id.clone())
        .collect();
    if let Some(keys) = credentials
        .get(LEGACY_WORKSPACES_KEY)
        .and_then(Value::as_object)
    {
        for (workspace_id, key) in keys {
            if non_empty(Some(key)).is_some() {
                workspaces.insert(workspace_id.clone());
            }
        }
    }

    let shared =
        vault.shared_sealed().is_some() || non_empty(credentials.get(LEGACY_SHARED_KEY)).is_some();

    json!({
        "shared": shared,
        "projectOverrides": project_overrides.into_iter().collect::<Vec<_>>(),
        "workspaces": workspaces.into_iter().collect::<Vec<_>>(),
    })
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

fn extract_plain_linear_keys(credentials: &Map<String, Value>) -> Vec<(Slot, String)> {
    let mut keys = Vec::new();
    if let Some(shared) = non_empty(credentials.get(LEGACY_SHARED_KEY)) {
        keys.push((Slot::Shared, shared));
    }
    if let Some(workspaces) = credentials
        .get(LEGACY_WORKSPACES_KEY)
        .and_then(Value::as_object)
    {
        for (workspace_id, value) in workspaces {
            if let Some(key) = non_empty(Some(value)) {
                keys.push((Slot::Workspace(workspace_id.clone()), key));
            }
        }
    }
    if let Some(projects) = credentials
        .get(LEGACY_PROJECTS_KEY)
        .and_then(Value::as_object)
    {
        for (project_id, value) in projects {
            if let Some(key) = non_empty(Some(value)) {
                keys.push((Slot::Project(project_id.clone()), key));
            }
        }
    }
    keys
}

fn has_any_legacy_linear_field(credentials: &Map<String, Value>) -> bool {
    credentials.contains_key(LEGACY_SHARED_KEY)
        || credentials.contains_key(LEGACY_WORKSPACES_KEY)
        || credentials.contains_key(LEGACY_PROJECTS_KEY)
}

fn migrate_linear_keys(paths: &GxserverPaths) -> Result<MigrationOutcome, String> {
    let legacy_file = credentials_path(paths);
    if !legacy_file.is_file() {
        return Ok(MigrationOutcome::NothingToDo);
    }
    let _linear_guard = linear_keys_lock();
    let _creds_guard = credentials_lock();
    if !legacy_file.is_file() {
        return Ok(MigrationOutcome::NothingToDo);
    }
    let mut credentials = read_credentials_strictly(paths).map_err(|error| error.to_string())?;
    if !has_any_legacy_linear_field(&credentials) {
        return Ok(MigrationOutcome::NothingToDo);
    }

    let plain_keys = extract_plain_linear_keys(&credentials);
    if plain_keys.is_empty() {
        credentials.remove(LEGACY_SHARED_KEY);
        credentials.remove(LEGACY_WORKSPACES_KEY);
        credentials.remove(LEGACY_PROJECTS_KEY);
        write_or_remove_credentials(paths, &credentials)
            .map_err(|error| format!("Couldn't clean empty Linear key fields: {error}"))?;
        return Ok(MigrationOutcome::NothingToDo);
    }

    let vault_file = vault_path(paths);
    let had_vault_file = vault_file.is_file();
    let legacy_is_newer = !had_vault_file || file_is_newer(&legacy_file, &vault_file);
    let mut vault = read_vault_strictly(paths).map_err(|error| error.to_string())?;
    let mut vault_changed = !had_vault_file;
    let mut expected: Vec<(Slot, String)> = Vec::with_capacity(plain_keys.len());

    for (slot, plain_key) in &plain_keys {
        if let Some(existing_sealed) = vault.get_slot(slot) {
            match vault::unseal(paths, existing_sealed) {
                Ok(existing_plain) if existing_plain.trim() == plain_key => {
                    expected.push((slot.clone(), plain_key.clone()));
                }
                Ok(existing_plain) => {
                    if legacy_is_newer {
                        let sealed = vault::seal(paths, plain_key)?;
                        vault.set_slot(slot, Some(sealed));
                        vault_changed = true;
                        expected.push((slot.clone(), plain_key.clone()));
                    } else {
                        expected.push((slot.clone(), existing_plain.trim().to_string()));
                    }
                }
                Err(UnsealError::Unreadable) => {
                    let sealed = vault::seal(paths, plain_key)?;
                    vault.set_slot(slot, Some(sealed));
                    vault_changed = true;
                    expected.push((slot.clone(), plain_key.clone()));
                }
                Err(UnsealError::Vault(message)) => return Err(message),
            }
        } else {
            let sealed = vault::seal(paths, plain_key)?;
            vault.set_slot(slot, Some(sealed));
            vault_changed = true;
            expected.push((slot.clone(), plain_key.clone()));
        }
    }

    if vault_changed {
        write_vault(paths, &vault)
            .map_err(|error| format!("Couldn't write {VAULT_FILE_NAME}: {error}"))?;
    }
    verify_vault_readback(paths, &expected)?;

    credentials.remove(LEGACY_SHARED_KEY);
    credentials.remove(LEGACY_WORKSPACES_KEY);
    credentials.remove(LEGACY_PROJECTS_KEY);
    write_or_remove_credentials(paths, &credentials)
        .map_err(|error| format!("Couldn't update work-mode-credentials.json: {error}"))?;
    Ok(MigrationOutcome::Migrated(plain_keys.len()))
}

fn should_log_migration_warning(paths: &GxserverPaths) -> bool {
    static WARNED: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();
    let set = WARNED.get_or_init(|| Mutex::new(HashSet::new()));
    set.lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(paths.root_dir.clone())
}

/// One-time migration on gxserver start: seals legacy plain-text Linear API keys from
/// `work-mode-credentials.json` into `linear-keys.vault.json`, reads back to verify, and only
/// then removes the plain Linear key fields (preserving `teamSync` and any other data). If the
/// vault is unavailable, keeps the plain keys and logs once so no key is ever lost.
pub(crate) fn migrate_linear_keys_to_vault_at_startup(
    paths: &GxserverPaths,
    logger: &GxserverLogger,
) {
    match migrate_linear_keys(paths) {
        Ok(MigrationOutcome::NothingToDo) => {}
        Ok(MigrationOutcome::Migrated(count)) => {
            let _ = logger.log(GxserverLogInput {
                level: LogLevel::Info,
                event: "linearKeysMigratedToVault".to_string(),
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
                    event: "linearKeysVaultMigrationDeferred".to_string(),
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
