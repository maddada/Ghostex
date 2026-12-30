//! Before anything stops: what a move would do, on both computers.

use std::collections::BTreeMap;
use std::sync::Arc;

use rusqlite::Connection;
use serde_json::{json, Value};

use super::workers::Worker;
use super::{arriving, internal, leaving, parcel, workers, Key, Result};
use crate::connected_computers::ConnectedComputer;
use crate::coordinators::{self, Allowed};
use crate::domain::DomainRepository;
use crate::joined_chat::computer::Pack;
use crate::joined_chat::switch;
use crate::server::{read_session_text, AppState};

/// On the computer it leaves. The answer goes to [`there`] on the other one. `stops` is what its
/// agent is in the middle of, which the move ends.
pub(super) async fn here(state: &Arc<AppState>, key: Key) -> Result<Value> {
    let worker = state.clone();
    let (mut look, session) = switch::blocking(move || {
        let db = switch::open(&worker)?;
        about(&worker, &db, &key)
    })
    .await?;
    look["stops"] = json!(switch::work_a_move_ends(state, &session).await);
    Ok(look)
}

/// What it is, whether it can go, and its session's row.
pub(super) fn about(state: &AppState, db: &Connection, key: &Key) -> Result<(Value, Value)> {
    let server_id = state.metadata.server_id.as_str();
    let (project, session) = parcel::row(db, server_id, key)?;
    let refused = leaving::not_movable(db, &session, key).err();
    let mut open = workers::read(db, server_id, key, &Default::default())?;
    open.retain(Worker::is_open);
    let repository = DomainRepository::new(db, server_id);
    for worker in open.iter_mut().filter(|worker| worker.title.is_empty()) {
        let row = match worker.server_id == server_id {
            true => repository.get_session(&worker.project_id, &worker.session_id)?,
            false => None,
        };
        let title = row.and_then(|row| read_session_text(&row, "title"));
        worker.title = title.unwrap_or_else(|| worker.task.clone());
    }
    let main = coordinators::main_coordinator_of(db, &repository, &key.0);
    let look = json!({
        "refused": refused.map(|error| error.message),
        "chat": Pack::about(db, &project, &session)?,
        "approval": Allowed::of_chat(db, &project, &session)?,
        "isMain": main.as_ref() == Some(key),
        "workers": open.iter().map(worker).collect::<Vec<_>>(),
    });
    Ok((look, session))
}

pub(super) fn worker(worker: &Worker) -> Value {
    json!({
        "serverId": worker.server_id,
        "projectId": worker.project_id,
        "sessionId": worker.session_id,
        "title": worker.title,
    })
}

/// On the computer it goes to, which the user sees as `called`: whether its agent starts there in
/// that project, and whether that computer reaches every worker it would lead.
pub(super) fn there(
    state: &AppState,
    db: &Connection,
    project_id: &str,
    called: &str,
    look: &Value,
) -> Result<Value> {
    let server_id = state.metadata.server_id.as_str();
    let mut chat: Pack = serde_json::from_value(look["chat"].clone()).map_err(internal)?;
    chat.to_name = called.to_string();
    // Not said is Ask.
    let allowed = serde_json::from_value(look["approval"].clone()).unwrap_or_default();
    let started = arriving::can_start(state, db, project_id, &chat, allowed);
    let refused = started.as_ref().err().map(|error| error.message.clone());
    let repository = DomainRepository::new(db, server_id);
    let main = match coordinators::main_coordinator_of(db, &repository, project_id) {
        Some((project, session)) => repository.get_session(&project, &session)?,
        None => None,
    };
    let workers = look["workers"].as_array().cloned().unwrap_or_default();
    Ok(json!({
        "refused": refused,
        "approval": started.as_ref().ok(),
        "main": main.and_then(|session| read_session_text(&session, "title")),
        "notReached": not_reached(&repository, &workers),
    }))
}

/// The workers this computer can't read now, by the computer they run on: it couldn't lead them.
fn not_reached(repository: &DomainRepository<'_>, workers: &[Value]) -> Vec<Value> {
    let mut by_computer: BTreeMap<&str, Vec<&Value>> = BTreeMap::new();
    for worker in workers {
        let server_id = worker["serverId"].as_str().unwrap_or_default();
        by_computer.entry(server_id).or_default().push(worker);
    }
    let here = by_computer.remove(repository.server_id.as_str());
    let gone = here.into_iter().flatten().filter(|worker| {
        let ids = (worker["projectId"].as_str(), worker["sessionId"].as_str());
        let (Some(project), Some(session)) = ids else {
            return true;
        };
        !matches!(repository.get_session(project, session), Ok(Some(_)))
    });
    let mut missing: Vec<Value> = gone
        .map(|worker| json!({ "why": "gone", "worker": worker }))
        .collect();
    std::thread::scope(|scope| {
        let computers: Vec<_> = by_computer
            .iter()
            .map(|(server_id, workers)| scope.spawn(move || on_another(server_id, workers)))
            .collect();
        for computer in computers {
            missing.extend(computer.join().unwrap_or_default());
        }
    });
    missing
}

fn on_another(server_id: &str, workers: &[&Value]) -> Vec<Value> {
    let computer = crate::connected_computers::find(server_id);
    let why = match &computer {
        None => Some("notConnected"),
        Some(computer) if computer.waiting.is_some() || !computer.agent_access => Some("noAccess"),
        Some(_) => None,
    };
    let name = computer.as_ref().map(|computer| computer.name.clone());
    if let Some(why) = why {
        return vec![json!({ "why": why, "serverId": server_id, "computer": name })];
    }
    let reads = |computer: &ConnectedComputer, worker: &Value| {
        let params = json!({
            "projectId": worker["projectId"],
            "sessionId": worker["sessionId"],
            "limit": 1,
        });
        crate::server::remote_rpc(computer, "/api/readSessionChat", params).is_some()
    };
    let unread = workers
        .iter()
        .filter(|worker| computer.as_ref().is_none_or(|it| !reads(it, worker)));
    unread
        .map(|worker| json!({ "why": "noAnswer", "computer": name, "worker": worker }))
        .collect()
}
