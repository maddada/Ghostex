//! The sealed copy of the tokens in the private credentials file: `work-mode-credentials.vault.json`
//! holds the Linear keys (shared, per workspace, per project), each workspace's Jira sign-in and
//! each workspace's team connection member token (`teamSync`, crate::team_sync), each sealed on its
//! own by the vault, kept in step with `work-mode-credentials.json` for the
//! release that keeps both (CDXC:Security 2026-11-29 in crate::sealed_copy). Which keys exist stays
//! readable without opening any of them.
//!
//! CDXC:WorkMode 2026-11-29 DECISION:
//! User (Q216, Q5490): Ghostex's own Linear keys move into gxserver's vault, and the Jira API token (Jira Cloud as a ticket source, #814) gets the same treatment. Going back must keep working, so this release only adds the sealed copy; the plain file stays the one reads use, and the tracker and the team's copy of the member's key are decided from it as before.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::Serialize;
use serde_json::{Map, Value};

use super::credentials::{
    credentials_lock, credentials_path, read_credentials_strictly, TEAM_CONNECTIONS_KEY,
};
use super::JIRA_CREDENTIALS_KEY;
use crate::logging::GxserverLogger;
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
    /// `workspaceId → sealed member token` of each team connection; the rest of a connection
    /// (deployment URL, names) is no secret and stays only in the plain file.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    team_sync: BTreeMap<String, String>,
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

/// Seals what the plain file holds now (`credentials`, read under `credentials_lock`) into the
/// copy's body. A file with no Linear key, Jira sign-in or member token gets a copy with only its
/// stamp, which opens no vault key.
fn seal(
    paths: &GxserverPaths,
    credentials: &Map<String, Value>,
    plain_stamp: String,
) -> Result<Vec<u8>, String> {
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
    if let Some(connections) = credentials
        .get(TEAM_CONNECTIONS_KEY)
        .and_then(Value::as_object)
    {
        for (workspace_id, connection) in connections {
            if let Some(token) = connection.get("memberToken").and_then(key_text) {
                file.team_sync
                    .insert(workspace_id.clone(), crate::vault::seal(paths, token)?);
            }
        }
    }
    serde_json::to_vec(&file).map_err(|error| error.to_string())
}

/// Brings the sealed copy in step with the plain file (crate::sealed_copy::refresh): sealed with
/// `credentials_lock` released, deleted when it can't be remade. Touches no vault key while both
/// are in step.
fn refresh(paths: &GxserverPaths) -> Result<(), String> {
    sealed_copy::refresh(
        &credentials_path(paths),
        &path(paths),
        credentials_lock,
        || read_credentials_strictly(paths).map_err(|error| error.to_string()),
        |credentials, stamp| seal(paths, &credentials, stamp),
    )
}

/// After a save, called under `credentials_lock`: deletes the old copy now, so a removed token can't
/// outlive the save (a thread that never starts, a gxserver killed mid-seal), then remakes it on
/// its own thread.
pub(super) fn refresh_after_save(paths: &GxserverPaths) {
    if let Err(error) = sealed_copy::remove(&path(paths)) {
        // The error's kind only: never the path or anything read from the file.
        let logger = GxserverLogger::new(paths.clone());
        let reason = format!("Couldn't delete the old sealed copy ({}).", error.kind());
        sealed_copy::log_deferred(&logger, "workModeKeysSealedCopyDeferred", reason);
    }
    let paths = paths.clone();
    sealed_copy::refresh_soon(path(&paths), move || {
        if let Err(reason) = refresh(&paths) {
            let logger = GxserverLogger::new(paths.clone());
            sealed_copy::log_deferred(&logger, "workModeKeysSealedCopyDeferred", reason);
        }
    });
}

/// On gxserver's start (off its startup path): remakes the sealed copy when the plain file changed
/// since it was made, an older Ghostex's keys among the changes. Touches no vault key while both
/// are in step, so a start with nothing new never asks the Keychain.
pub(crate) fn sync_sealed_work_credentials_at_startup(
    paths: &GxserverPaths,
    logger: &GxserverLogger,
) {
    if let Err(reason) = refresh(paths) {
        sealed_copy::log_deferred(logger, "workModeKeysSealedCopyDeferred", reason);
    }
}
