//! "Enable leads for this project": the switch under Power User Flags on a project's page in
//! Settings > Projects. While it is on, every chat of that project may start leads without the
//! user's word in each chat (consent.rs).
//!
//! CDXC:LeadLinks 2026-12-29 DECISION:
//! GitHub #1697 (fixed leads, one per project, that each had to be unlocked in their own chat). User: "I'll add a toggle on a project settings under power user flags". Off at first, because leads use far more tokens than coordinators, so nobody should start one by mistake. An exception to the per-chat rule of 2026-12-16 in consent.rs, which stays as it is for every project without the switch. It covers every chat of the project, so also one that an agent starts there or moves there.
//!
//! Only the user turns it on, and only from the desktop app's owner session (`may_change`): it
//! unlocks the very agents that would ask. So it is a record of its own in this computer's
//! `metadata`, not a field of the project (agents may update those), not a setting (those reach
//! `updateSettingsPatch`, `ghostex settings` and settings sync) and not a command of the app
//! (`/api/dispatchRendererCommand` would hand it the app's owner session).
//! SEE-ALSO: server/src/security/policy.rs `DOOR_SESSION_ENDPOINTS` and apps/desktop/src/app/owner_security/mod.rs `is_door_call` (the app's owner session on this route), apps/desktop/src/app/window/settings_modal/tabs/projects/leads.rs (the row).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OptionalExtension as _};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::records::{read_json_metadata, write_json_metadata};
use crate::coordinators::{in_write_transaction, now_iso, sql_error};
use crate::domain::DomainStateError;
use crate::security::Principal;

/// `{op: "list"}`: the projects with the switch on. `{op: "set", projectId, on}`: the user's click.
pub const PROJECT_LEADS_ENDPOINT: &str = "/api/projectLeads";

const LEAD_PROJECTS_METADATA_KEY: &str = "leadEnabledProjects.v1";

const ONLY_THE_USER: &str = "Only the user can enable leads for a project, in the Ghostex app: Settings > Projects > the project > Power User Flags.";

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LeadProjectsStore {
    /// When the user turned it on, by project id.
    #[serde(default)]
    projects: BTreeMap<String, String>,
}

/// Anything unreadable counts as off.
fn read_store(db: &Connection) -> LeadProjectsStore {
    read_json_metadata(db, LEAD_PROJECTS_METADATA_KEY)
        .ok()
        .flatten()
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_default()
}

/// Whether `caller` may turn the switch `on` or off. On: the desktop app's owner session alone,
/// never the token file, which any agent on this computer can read. Off, which only takes away:
/// also the user's own terminal.
fn may_change(caller: &Principal, on: bool) -> bool {
    matches!(caller, Principal::Owner { .. }) || (!on && caller.is_users_own_caller())
}

/// The repository's own git folder for the checkout at `path`: `.git` itself, or for a bare
/// repository the folder.
fn main_git_dir(path: &Path) -> Option<PathBuf> {
    let dot_git = path.join(".git");
    if dot_git.is_dir() {
        return dot_git.canonicalize().ok();
    }
    if dot_git.is_file() {
        return linked_git_dir(path);
    }
    path.join("HEAD")
        .is_file()
        .then(|| path.canonicalize().ok())
        .flatten()
}

/// The folder a checkout's `.git` file points to.
fn linked_git_dir(path: &Path) -> Option<PathBuf> {
    let text = std::fs::read_to_string(path.join(".git")).ok()?;
    path.join(text.trim().strip_prefix("gitdir:")?.trim())
        .canonicalize()
        .ok()
}

/// Whether git itself has `worktree` as a linked worktree of the checkout at `parent`: its git
/// folder is one of the parent repository's, and names this worktree back.
pub(crate) fn is_git_worktree_of(worktree: &Path, parent: &Path) -> bool {
    let linked = || {
        let own = linked_git_dir(worktree)?;
        let shared = std::fs::read_to_string(own.join("commondir")).ok()?;
        let shared = own.join(shared.trim()).canonicalize().ok()?;
        let named = std::fs::read_to_string(own.join("gitdir")).ok()?;
        let named = own.join(named.trim()).canonicalize().ok()?;
        Some(
            shared == main_git_dir(parent)?
                && own.starts_with(shared.join("worktrees"))
                && named == worktree.join(".git").canonicalize().ok()?,
        )
    };
    linked().unwrap_or(false)
}

fn project_row(
    db: &Connection,
    project_id: &str,
) -> Result<Option<(Option<String>, Option<String>)>, DomainStateError> {
    db.query_row(
        "SELECT path, worktreeJson FROM projects WHERE projectId = ?1",
        [project_id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )
    .optional()
    .map_err(sql_error)
}

/// Whether the chats of `project_id` may start leads: the user turned the switch on for it, or for
/// the project it is a worktree of. An agent may write which project a worktree says it belongs
/// to, so git has to agree.
pub fn project_allows_leads(db: &Connection, project_id: &str) -> Result<bool, DomainStateError> {
    let on = read_store(db).projects;
    if on.is_empty() {
        return Ok(false);
    }
    if on.contains_key(project_id) {
        return Ok(true);
    }
    let Some((Some(path), Some(worktree))) = project_row(db, project_id)? else {
        return Ok(false);
    };
    let parent = serde_json::from_str::<Value>(&worktree)
        .ok()
        .and_then(|worktree| Some(worktree.get("parentProjectId")?.as_str()?.to_string()))
        .filter(|parent| on.contains_key(parent));
    let Some(parent) = parent else {
        return Ok(false);
    };
    Ok(project_row(db, &parent)?
        .and_then(|(path, _)| path)
        .is_some_and(|parent| is_git_worktree_of(Path::new(&path), Path::new(&parent))))
}

/// Drops the switch of a removed project, so a later project with the same id starts with it off.
pub(crate) fn forget_project(db: &Connection, project_id: &str) -> Result<(), DomainStateError> {
    let mut store = read_store(db);
    if store.projects.remove(project_id).is_some() {
        write_store(db, &store)?;
    }
    Ok(())
}

fn write_store(db: &Connection, store: &LeadProjectsStore) -> Result<(), DomainStateError> {
    let value = serde_json::to_value(store).unwrap_or_else(|_| json!({}));
    write_json_metadata(db, LEAD_PROJECTS_METADATA_KEY, &value)
}

fn list(db: &Connection) -> Value {
    json!({ "projectIds": read_store(db).projects.into_keys().collect::<Vec<_>>() })
}

pub fn handle_project_leads_endpoint(
    caller: &Principal,
    db: &Connection,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    match params.get("op").and_then(Value::as_str).unwrap_or("list") {
        "list" => Ok(list(db)),
        "set" => {
            let on = params.get("on").and_then(Value::as_bool).ok_or_else(|| {
                DomainStateError::bad_request("projectLeads set needs on: true or false.")
            })?;
            let project_id = params
                .get("projectId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|id| !id.is_empty())
                .ok_or_else(|| {
                    DomainStateError::bad_request("projectLeads set needs projectId.")
                })?;
            let result = if may_change(caller, on) {
                set(db, project_id, on)
            } else {
                Err(DomainStateError {
                    code: "forbidden",
                    message: ONLY_THE_USER.to_string(),
                })
            };
            crate::audit::record(
                crate::audit::Action::new(
                    "leads.project",
                    if on {
                        "Enable leads for a project"
                    } else {
                        "Turn leads off for a project"
                    },
                )
                .target(if crate::ids::is_gxserver_project_id(project_id) {
                    project_id
                } else {
                    ""
                }),
                crate::audit::Actor::current(),
                crate::audit::Outcome::of(&result.as_ref().map_err(|error| &error.message)),
                None,
            );
            result
        }
        other => Err(DomainStateError::bad_request(format!(
            "Unknown project leads op \"{other}\": use list or set."
        ))),
    }
}

fn set(db: &Connection, project_id: &str, on: bool) -> Result<Value, DomainStateError> {
    in_write_transaction(db, |db| {
        let mut store = read_store(db);
        if on {
            if project_row(db, project_id)?.is_none() {
                return Err(DomainStateError::not_found(
                    "That project was not found on this computer.",
                ));
            }
            store
                .projects
                .entry(project_id.to_string())
                .or_insert_with(now_iso);
        } else {
            store.projects.remove(project_id);
        }
        write_store(db, &store)?;
        Ok(list(db))
    })
}
