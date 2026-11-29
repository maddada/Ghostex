//! The sealed copy of the tokens in the private credentials file: `work-mode-credentials.vault.json`
//! holds the Linear keys (shared, per workspace, per project) and each workspace's Jira sign-in,
//! each sealed on its own by the vault, kept in step with `work-mode-credentials.json` for the
//! release that keeps both (CDXC:Security 2026-11-29 in crate::sealed_copy). Which keys exist stays
//! readable without opening any of them.
//!
//! CDXC:WorkMode 2026-11-29 DECISION:
//! User (Q216, Q5490): Ghostex's own Linear keys move into gxserver's vault, and the Jira API token (Jira Cloud as a ticket source, #814) gets the same treatment. Going back must keep working, so this release only adds the sealed copy; the plain file stays the one reads use, and the tracker and the team's copy of the member's key are decided from it as before.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::Serialize;
use serde_json::{Map, Value};

use super::credentials::{credentials_lock, credentials_path, read_credentials_strictly};
use super::JIRA_CREDENTIALS_KEY;
use crate::logging::{GxserverLogInput, GxserverLogger, LogLevel};
use crate::paths::GxserverPaths;
use crate::sealed_copy;

const FILE_NAME: &str = "work-mode-credentials.vault.json";
const SHARED_LINEAR_KEY: &str = "linearApiKey";
const WORKSPACE_LINEAR_KEYS: &str = "workspaceLinearApiKeys";
const PROJECT_LINEAR_KEYS: &str = "projectLinearApiKeys";

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct SealedFile {
    plain_stamp: String,
    linear: SealedLinear,
    /// `workspaceId → sealed Jira entry` (the entry's JSON: site, email, token, account).
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    jira: BTreeMap<String, String>,
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct SealedLinear {
    #[serde(skip_serializing_if = "Option::is_none")]
    shared: Option<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    workspaces: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    projects: BTreeMap<String, String>,
}

fn path(paths: &GxserverPaths) -> PathBuf {
    paths.auth_dir.join(FILE_NAME)
}

fn key_text(value: &Value) -> Option<&str> {
    value
        .as_str()
        .map(str::trim)
        .filter(|text| !text.is_empty())
}

/// Each non-empty key of one map field, sealed.
fn seal_map(
    paths: &GxserverPaths,
    credentials: &Map<String, Value>,
    field: &str,
) -> Result<BTreeMap<String, String>, String> {
    let mut sealed = BTreeMap::new();
    let Some(keys) = credentials.get(field).and_then(Value::as_object) else {
        return Ok(sealed);
    };
    for (id, value) in keys {
        if let Some(key) = key_text(value) {
            sealed.insert(id.clone(), crate::vault::seal(paths, key)?);
        }
    }
    Ok(sealed)
}

/// Makes the sealed copy from `credentials`, just written to the plain file (the caller holds
/// `credentials_lock`); with no plain file there is no copy. A file with no Linear key or Jira
/// sign-in gets a copy with only its stamp, which opens no vault key. An error leaves the old copy,
/// whose stamp no longer matches, so it is remade later.
pub(super) fn sync(paths: &GxserverPaths, credentials: &Map<String, Value>) -> Result<(), String> {
    let target = path(paths);
    let Some(plain_stamp) = sealed_copy::plain_stamp(&credentials_path(paths)) else {
        return sealed_copy::remove(&target).map_err(|error| error.to_string());
    };
    let mut file = SealedFile {
        plain_stamp,
        ..SealedFile::default()
    };
    if let Some(key) = credentials.get(SHARED_LINEAR_KEY).and_then(key_text) {
        file.linear.shared = Some(crate::vault::seal(paths, key)?);
    }
    file.linear.workspaces = seal_map(paths, credentials, WORKSPACE_LINEAR_KEYS)?;
    file.linear.projects = seal_map(paths, credentials, PROJECT_LINEAR_KEYS)?;
    if let Some(entries) = credentials
        .get(JIRA_CREDENTIALS_KEY)
        .and_then(Value::as_object)
    {
        for (workspace_id, entry) in entries {
            if entry.is_object() {
                file.jira.insert(
                    workspace_id.clone(),
                    crate::vault::seal(paths, &entry.to_string())?,
                );
            }
        }
    }
    let body = serde_json::to_vec(&file).map_err(|error| error.to_string())?;
    sealed_copy::write_private(&target, &body).map_err(|error| error.to_string())
}

/// On gxserver's start (off its startup path): remakes the sealed copy when the plain file changed
/// since it was made, an older Ghostex's keys among the changes. Touches no vault key while both
/// are in step, so a start with nothing new never asks the Keychain.
pub(crate) fn sync_sealed_work_credentials_at_startup(
    paths: &GxserverPaths,
    logger: &GxserverLogger,
) {
    let _guard = credentials_lock();
    if sealed_copy::in_step(&credentials_path(paths), &path(paths)) {
        return;
    }
    let result = read_credentials_strictly(paths)
        .map_err(|error| error.to_string())
        .and_then(|credentials| sync(paths, &credentials));
    if let Err(reason) = result {
        let _ = logger.log(GxserverLogInput {
            level: LogLevel::Warn,
            event: "workCredentialsSealedCopyDeferred".to_string(),
            server_id: None,
            request_id: None,
            client: None,
            duration_ms: None,
            error: Some(reason),
            details: None,
        });
    }
}
