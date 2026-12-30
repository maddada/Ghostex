//! Where a Project Board bead goes when the user starts work on it: to the project's main
//! coordinator, or to a new session (`board_start_work.rs`). gxserver keeps each project's pick and
//! sends the bead to the coordinator, so the desktop board, the GPUI web build, the phone's bead
//! screen and `ghostex board start-work --coordinator` share one default and send the same words.
//!
//! SEE-ALSO: apps/desktop/src/app/native_kanban/panel.rs and actions.rs (the split button and its
//! menu),
//! apps/desktop/src/app/gx_store/create/board.rs (`getState`, `sendToCoordinator`,
//! `setStartWorkTarget`), apps/mobile/app/src/beads/startWork.ts (the phone's split button),
//! server/src/server/board_start_work_target_http.rs (the endpoints).

use std::process::Stdio;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};

use crate::board_start_work::{
    bead_link_match_key, find_usable_linked_session, global_beads_directory, link_store_key,
    project_id_of, read_trimmed, read_trimmed_value, resolve_board_project_and_bead,
    select_link_store_projects,
};
use crate::domain::{DomainRepository, DomainStateError};

pub const TARGET_COORDINATOR: &str = "coordinator";
pub const TARGET_NEW_SESSION: &str = "newSession";
/// The pick, kept with the project's other board details (`projectBoardConfig`). Every client
/// that writes `projectBoardConfig` copies the object and changes only its own key, so older
/// desktops and phones keep this one.
const TARGET_KEY: &str = "startWorkTarget";
/// Beads sent to the coordinator whose card has not been linked yet (`[{beadId, sentAt}]`).
const PENDING_KEY: &str = "coordinatorBeadSends";
const PENDING_MAX: usize = 50;
/// The bead statuses that mean "not started", which a link from the coordinator's session moves to
/// In Progress. A card already further along keeps its lane.
const NOT_STARTED_STATUSES: [&str; 3] = ["open", "backlog", "deferred"];
const BD_UPDATE_TIMEOUT: Duration = Duration::from_secs(20);

/// CDXC:ProjectBoard 2026-12-05 DECISION:
/// User: "we don't send to a worker, we send to either coordinator or a new session. i want a button with drop down next to it to be able to pick the default there. no need to change this on settings or have toggle for this in settings, just the last one i selected needs to be the one we use for each project. and if project doesn't have a coordinator then we just create a session (the button shouldn't have a dropdown to select coordinator or new Session)." Picks (Q496 to Q500): the button says where it goes ("Send to coordinator" or "Start new session"); picking a row in its menu sends the bead now and becomes the project's default; the pick is kept on the computer that owns the project, with its other board details, so the desktop, the web build and the phone share it; the phone gets the same split button; a bead sent to the coordinator moves to In Progress only once the coordinator's session links to it. A project whose main coordinator is gone starts a new session whatever was picked. Before any pick the default is the coordinator when the project has one.
pub fn start_work_target(
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    project_id: &str,
) -> Result<Value, DomainStateError> {
    let project = repository.get_project(project_id)?.ok_or_else(|| {
        DomainStateError::not_found(format!("Project {project_id} does not exist."))
    })?;
    let saved = saved_target(&project);
    let coordinator = crate::coordinators::main_coordinator_of(db, repository, project_id)
        .and_then(|(coordinator_project, coordinator_session)| {
            let session = repository
                .get_session(&coordinator_project, &coordinator_session)
                .ok()
                .flatten()?;
            Some(json!({
                "projectId": coordinator_project,
                "sessionId": coordinator_session,
                "title": crate::coordinators::session_title_of(&session),
            }))
        });
    let target = match (&coordinator, saved) {
        (None, _) | (Some(_), Some(TARGET_NEW_SESSION)) => TARGET_NEW_SESSION,
        (Some(_), _) => TARGET_COORDINATOR,
    };
    Ok(json!({
        "projectId": project_id,
        "target": target,
        "savedTarget": saved,
        "coordinator": coordinator,
    }))
}

/// The project's saved pick, if it is one this version knows.
fn saved_target(project: &Value) -> Option<&'static str> {
    match project
        .pointer(&format!("/projectBoardConfig/{TARGET_KEY}"))
        .and_then(Value::as_str)
    {
        Some(TARGET_COORDINATOR) => Some(TARGET_COORDINATOR),
        Some(TARGET_NEW_SESSION) => Some(TARGET_NEW_SESSION),
        _ => None,
    }
}

/// Validates a target a client sent.
pub fn requested_target(
    params: &Map<String, Value>,
) -> Result<Option<&'static str>, DomainStateError> {
    match read_trimmed(params, "target").as_deref() {
        None => Ok(None),
        Some(TARGET_COORDINATOR) => Ok(Some(TARGET_COORDINATOR)),
        Some(TARGET_NEW_SESSION) => Ok(Some(TARGET_NEW_SESSION)),
        Some(other) => Err(DomainStateError::bad_request(format!(
            "Unknown start-work target {other:?}: use \"coordinator\" or \"newSession\"."
        ))),
    }
}

/// Saves the project's pick next to its other board details.
pub fn set_start_work_target(
    repository: &DomainRepository<'_>,
    project_id: &str,
    target: &str,
) -> Result<(), DomainStateError> {
    update_board_config(repository, project_id, |config| {
        config.insert(TARGET_KEY.to_string(), json!(target));
    })
}

/// Re-reads the project row and changes only what `change` touches in its `projectBoardConfig`,
/// so a link written by another client in between is kept.
fn update_board_config(
    repository: &DomainRepository<'_>,
    project_id: &str,
    change: impl FnOnce(&mut Map<String, Value>),
) -> Result<(), DomainStateError> {
    let project = repository.get_project(project_id)?.ok_or_else(|| {
        DomainStateError::not_found(format!("Project {project_id} does not exist."))
    })?;
    let mut config = project
        .get("projectBoardConfig")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    change(&mut config);
    let mut update = Map::new();
    update.insert("projectId".to_string(), json!(project_id));
    update.insert("projectBoardConfig".to_string(), Value::Object(config));
    repository.update_project(&update)?;
    Ok(())
}

/// What `/api/sendBoardWorkToCoordinator` does once the bead is resolved.
pub enum CoordinatorSendPlan {
    /// The bead already has a session working it: nothing is sent. Carries the board's project id.
    AlreadyLinked {
        board_project_id: String,
        answer: Value,
    },
    Send(CoordinatorSend),
}

pub struct CoordinatorSend {
    pub project_id: String,
    pub session_id: String,
    pub title: String,
    pub bead_id: String,
    pub board_project_id: String,
    pub message: String,
}

/// Resolves the bead and the project's main coordinator without changing anything: the bead is
/// noted as sent (`record_coordinator_send`) only once the coordinator got it.
pub fn plan_coordinator_send(
    repository: &DomainRepository<'_>,
    db: &rusqlite::Connection,
    server_id: &str,
    params: &Map<String, Value>,
    bd_executable_path: &str,
) -> Result<CoordinatorSendPlan, DomainStateError> {
    let gate = std::sync::Mutex::new(());
    plan_coordinator_send_gated(repository, db, server_id, params, bd_executable_path, &gate)
}

/// Like [`plan_coordinator_send`], running `bd show` before acquiring `gate` so slow Beads CLI
/// lookups never hold the start-work gate across other projects.
pub fn plan_coordinator_send_gated(
    repository: &DomainRepository<'_>,
    db: &rusqlite::Connection,
    server_id: &str,
    params: &Map<String, Value>,
    bd_executable_path: &str,
    gate: &std::sync::Mutex<()>,
) -> Result<CoordinatorSendPlan, DomainStateError> {
    let bead_id = read_trimmed(params, "beadId").ok_or_else(|| {
        DomainStateError::bad_request("sendBoardWorkToCoordinator requires a bead id.")
    })?;
    if read_trimmed(params, "projectId").is_none() && read_trimmed(params, "projectPath").is_none()
    {
        return Err(DomainStateError::bad_request(
            "sendBoardWorkToCoordinator requires the project whose coordinator gets the bead (projectId or projectPath).",
        ));
    }
    let global_beads_directory = global_beads_directory();
    let initial_projects = repository.list_projects()?;
    let (board_project, bead) = resolve_board_project_and_bead(
        &initial_projects,
        params,
        &bead_id,
        bd_executable_path,
        &global_beads_directory,
    )?;
    let _gate = gate.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let projects = repository.list_projects()?;
    let board_project_id = project_id_of(&board_project)?;
    let board_project = projects
        .iter()
        .find(|project| {
            project.get("projectId").and_then(Value::as_str) == Some(board_project_id.as_str())
        })
        .cloned()
        .unwrap_or(board_project);
    // A link written on a worktree or sibling project that shares this Beads store counts too, as
    // in `associate_board_session`, so the coordinator never gets work a session already has.
    let store_projects =
        select_link_store_projects(&board_project, &projects, &global_beads_directory);
    if let Some((project_id, session_id)) =
        find_usable_linked_session(repository, db, server_id, &store_projects, &bead_id, None)?
    {
        return Ok(CoordinatorSendPlan::AlreadyLinked {
            answer: json!({
                "sent": false,
                "alreadyLinked": true,
                "projectId": project_id,
                "sessionId": session_id,
            }),
            board_project_id,
        });
    }
    let (project_id, session_id) =
        crate::coordinators::main_coordinator_of(db, repository, &board_project_id).ok_or_else(
            || {
                DomainStateError::bad_request(
                    "This project has no coordinator. Start a new session for the bead instead.",
                )
            },
        )?;
    let title = repository
        .get_session(&project_id, &session_id)?
        .map(|session| crate::coordinators::session_title_of(&session))
        .unwrap_or_default();
    let canonical_bead_id = read_trimmed_value(&bead, "id").unwrap_or_else(|| bead_id.clone());
    let message = coordinator_message(
        &canonical_bead_id,
        &board_project_id,
        read_trimmed_value(&bead, "title").as_deref().unwrap_or(""),
        read_trimmed_value(&bead, "description").as_deref(),
        read_trimmed_value(&bead, "external_ref").as_deref(),
    );
    Ok(CoordinatorSendPlan::Send(CoordinatorSend {
        project_id,
        session_id,
        title,
        bead_id: canonical_bead_id,
        board_project_id,
        message,
    }))
}

/// Notes a bead the coordinator got, so the link its session writes moves the card to In
/// Progress (`settle_coordinator_link`).
pub fn record_coordinator_send(
    repository: &DomainRepository<'_>,
    board_project_id: &str,
    bead_id: &str,
) -> Result<(), DomainStateError> {
    let sent_at = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    update_board_config(repository, board_project_id, |config| {
        let match_key = bead_link_match_key(bead_id);
        let mut pending: Vec<Value> = config
            .get(PENDING_KEY)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter(|entry| {
                entry
                    .get("beadId")
                    .and_then(Value::as_str)
                    .is_some_and(|id| bead_link_match_key(id) != match_key)
            })
            .collect();
        pending.push(json!({ "beadId": bead_id, "sentAt": sent_at }));
        let excess = pending.len().saturating_sub(PENDING_MAX);
        pending.drain(..excess);
        config.insert(PENDING_KEY.to_string(), Value::Array(pending));
    })
}

/// The message the coordinator gets: the bead, and how to put the session it starts on the card.
pub fn coordinator_message(
    bead_id: &str,
    board_project_id: &str,
    title: &str,
    description: Option<&str>,
    link: Option<&str>,
) -> String {
    let mut lines = vec![format!("Work bead {bead_id}: {title}")];
    if let Some(description) = description.map(str::trim).filter(|text| !text.is_empty()) {
        lines.push(String::new());
        lines.push(description.to_string());
    }
    if let Some(link) = link.map(str::trim).filter(|text| !text.is_empty()) {
        lines.push(String::new());
        lines.push(format!("Link: {link}"));
    }
    lines.push(String::new());
    lines.push(
        "Start a session for it, then link that session to the card so the board shows who is working it:"
            .to_string(),
    );
    lines.push(format!(
        "ghostex board associate {bead_id} --project-id {board_project_id} --session-id <session>"
    ));
    lines.join("\n")
}

/// After a session is linked to a bead: when the bead was sent to the coordinator and has not
/// started yet, it moves to In Progress now (Q500: the card moves once the coordinator's session
/// links to it, never before). Answers whether it moved.
pub(crate) fn settle_coordinator_link(
    repository: &DomainRepository<'_>,
    store_projects: &[Value],
    bead: &Value,
    bead_id: &str,
    bd_executable_path: &str,
) -> bool {
    let Some(store) = clear_pending_coordinator_send(repository, store_projects, bead, bead_id)
    else {
        return false;
    };
    run_bd_update_in_progress(bd_executable_path, &store, bead_id)
}

/// Clears the pending coordinator send marker under the start-work gate and returns the Beads
/// store path if `bd update --status in_progress` should run once the gate is released.
pub(crate) fn clear_pending_coordinator_send(
    repository: &DomainRepository<'_>,
    store_projects: &[Value],
    bead: &Value,
    bead_id: &str,
) -> Option<String> {
    let match_key = bead_link_match_key(bead_id);
    let mut was_sent = false;
    for project in store_projects {
        let Some(project_id) = project.get("projectId").and_then(Value::as_str) else {
            continue;
        };
        let holds = project
            .pointer(&format!("/projectBoardConfig/{PENDING_KEY}"))
            .and_then(Value::as_array)
            .is_some_and(|pending| {
                pending.iter().any(|entry| {
                    entry
                        .get("beadId")
                        .and_then(Value::as_str)
                        .is_some_and(|id| bead_link_match_key(id) == match_key)
                })
            });
        if !holds {
            continue;
        }
        was_sent = true;
        let _ = update_board_config(repository, project_id, |config| {
            if let Some(Value::Array(pending)) = config.get_mut(PENDING_KEY) {
                pending.retain(|entry| {
                    entry
                        .get("beadId")
                        .and_then(Value::as_str)
                        .is_some_and(|id| bead_link_match_key(id) != match_key)
                });
            }
        });
    }
    let status = read_trimmed_value(bead, "status").unwrap_or_default();
    if !was_sent || !NOT_STARTED_STATUSES.contains(&status.as_str()) {
        return None;
    }
    store_projects
        .first()
        .map(|project| link_store_key(project, &global_beads_directory()))
        .filter(|store| !store.is_empty())
}

pub(crate) fn run_bd_update_in_progress(
    bd_executable_path: &str,
    cwd: &str,
    bead_id: &str,
) -> bool {
    let mut command = crate::platform::process::background_command(bd_executable_path);
    command
        .args(["update", bead_id, "--status", "in_progress", "--json"])
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let Ok(mut child) = command.spawn() else {
        return false;
    };
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.success(),
            Ok(None) if started.elapsed() < BD_UPDATE_TIMEOUT => {
                thread::sleep(Duration::from_millis(20));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
}
