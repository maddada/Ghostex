//! A folder that is a project only because an agent's worker or subworker started in it.
//!
//! CDXC:Projects 2026-12-30 SEE-ALSO: the user's decision in packages/gx-core/src/sidebar_view/assemble.rs
//! (`is_empty_worker_folder`). Such a chat is listed under the chat that started it (subworker_links/,
//! coordinators/), but it needs a project for its folder's Files and Changes, so the project is made
//! with a mark and the lists leave it out while it holds no chat of its own. The mark goes once the
//! folder is anyone's own: the user adds it, or a chat that stands on its own starts there.
//! SEE-ALSO: gbots/project.rs `add_create_project_path` (which makes the project).

use rusqlite::Connection;
use serde_json::{json, Map, Value};

use super::subworker_links::{create_makes_subworker, opener_for, REMOTE_SUBWORKER_KEY};
use crate::domain::{DomainRepository, DomainStateError};
use crate::security::{Principal, SessionRole};
use crate::server::{schedule_presentation_project_delta, AppState};

/// The mark in the project's `launchSettings` (a project's `systemKind` can't hold a new value
/// without a table rebuild), and the field clients read.
pub(crate) const ADDED_BY_AGENT_KEY: &str = "addedByAgent";

/// Whether the session this create makes is listed under the chat that starts it. Not what Ghostex
/// AI starts, which stays in the project it works in, nor a coordinator or a `--standalone` chat.
pub(crate) fn starts_worker(
    db: &Connection,
    repository: &DomainRepository<'_>,
    caller: &Principal,
    params: &Map<String, Value>,
) -> bool {
    if !create_makes_subworker(params) {
        return false;
    }
    match caller {
        Principal::Session {
            role: SessionRole::Head,
            ..
        } => false,
        Principal::Session {
            project_id,
            session_id,
            ..
        } => {
            opener_for(db, repository, caller).is_some()
                || crate::coordinators::read_coordinator(db, project_id, session_id)
                    .ok()
                    .flatten()
                    .is_some()
        }
        // Another computer's agent: its create says whose worker the session is.
        Principal::Peer { .. } => {
            let runtime = params.get("runtimeSettings");
            let named = |key: &str| {
                [
                    params.get(key),
                    runtime.and_then(|settings| settings.get(key)),
                ]
                .into_iter()
                .flatten()
                .any(|opener| opener.as_str().is_some_and(|text| !text.trim().is_empty()))
            };
            named(REMOTE_SUBWORKER_KEY)
                || named(crate::coordinators::REMOTE_COORDINATOR_THREAD_KEY)
                || params.get(super::codex_lean::COORDINATOR_THREAD_KEY) == Some(&json!(true))
        }
        _ => false,
    }
}

fn is_marked(project: &Value) -> bool {
    project
        .get("launchSettings")
        .and_then(|launch| launch.get(ADDED_BY_AGENT_KEY))
        == Some(&Value::Bool(true))
}

/// Whether the lists leave `project` out while no chat is listed in it. One the user pinned or made
/// a favorite is theirs.
pub(crate) fn is_worker_folder(project: &Value) -> bool {
    let chosen = |key: &str| project.get(key) == Some(&Value::Bool(true));
    is_marked(project) && !chosen("isPinned") && !chosen("isFavorite")
}

/// Marks the session folder just made for a chat in `parent` (worktree_ops/multi_repo.rs) when that
/// project is marked: it holds the same worker, and one without the mark would keep the empty
/// parent in the lists. A chat of the user's took the parent's mark before (`note_create`).
pub(crate) fn mark_like_parent(
    state: &AppState,
    parent_id: &str,
    project: &Value,
) -> Result<(), DomainStateError> {
    let db =
        crate::storage::open_gxserver_database(&state.paths).map_err(|error| DomainStateError {
            code: "internalError",
            message: format!("SQLite gxserver state error: {error}"),
        })?;
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let parent = repository.get_project_without_session_history(parent_id)?;
    if !parent.as_ref().is_some_and(is_marked) || is_marked(project) {
        return Ok(());
    }
    let mut launch = project["launchSettings"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    launch.insert(ADDED_BY_AGENT_KEY.into(), json!(true));
    let mut update = Map::new();
    update.insert("projectId".into(), project["projectId"].clone());
    update.insert("launchSettings".into(), Value::Object(launch));
    repository.update_project(&update)?;
    let project_id = project["projectId"].as_str().unwrap_or_default();
    schedule_presentation_project_delta(state, &db, &repository, project_id, "projectUpdated")
}

/// Takes the mark off `project` once the user added its folder.
pub(crate) fn keep_as_project(
    repository: &DomainRepository<'_>,
    project: Value,
) -> Result<Value, DomainStateError> {
    if !is_marked(&project) {
        return Ok(project);
    }
    let mut launch = project["launchSettings"].clone();
    if let Some(launch) = launch.as_object_mut() {
        launch.remove(ADDED_BY_AGENT_KEY);
    }
    let mut update = Map::new();
    update.insert("projectId".into(), project["projectId"].clone());
    update.insert("launchSettings".into(), launch);
    repository.update_project(&update)
}

/// [`keep_as_project`] for a create in `project` that starts a chat of its own. Opening a closed
/// chat again changes nothing.
pub(crate) fn note_create(
    state: &AppState,
    db: &Connection,
    repository: &DomainRepository<'_>,
    caller: &Principal,
    params: &Map<String, Value>,
    project: &Value,
) -> Result<(), DomainStateError> {
    let reopens = ["restoredFromSessionId", "restoredFromHistoryId"]
        .iter()
        .any(|key| params.get(*key).is_some_and(|value| !value.is_null()));
    if !is_marked(project) || reopens || starts_worker(db, repository, caller, params) {
        return Ok(());
    }
    let project = keep_as_project(repository, project.clone())?;
    let project_id = project["projectId"].as_str().unwrap_or_default();
    schedule_presentation_project_delta(state, db, repository, project_id, "projectUpdated")
}
