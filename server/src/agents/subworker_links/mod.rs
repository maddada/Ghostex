//! Subworkers: the sessions an agent opened (`ghostex agents create`, `create-agent`), folded under
//! the session that opened them so they never sit in the sidebar's own list.
//!
//! CDXC:SubworkerSessions 2026-12-24 DECISION:
//! User: "how to NOT see these sessions in my sidebar ever. i don't want to see them then close them later. why not fold them as workers under the worker thread that spawned them for example? I think we never need more than 3 levels (coordinator -> worker -> sub-worker)". They then picked, on the subworkers page (Q2582, Q2583, Q2584):
//! - A subworker folds under the session that opened it (`fold`), on the desktop, the web build and the phone. A coordinator's own sessions stay its threads, and `--standalone` keeps a session the user asked for an ordinary chat.
//! - It closes by itself once its worker is done (`worker`), never while it works, waits on the user or holds changes that are not merged. Closed subworkers stay out of History and search, and reopen from the worker's chat.
//! - On another computer it still folds under its worker, and that computer's own list leaves it out. A subworker's own subworker sits beside it, so there is never a fourth level. One that needs the user turns the coordinator's dot red and puts a card in its chat; a question goes to the worker. When its worker closes first, one still working moves up to the coordinator. Without a coordinator it folds under the chat that opened it.
//! CDXC:SubworkerSessions 2026-12-24 DECISION:
//! User (Q2620): "we have worker and a subworker never call it "helper" anywhere it's coordinator worker subworker". Every name follows it: what the user reads, the CLI, the docs, fields and code.
//! CDXC:SubworkerSessions 2026-12-24 WHY:
//! Only a subworker under a coordinator follows the workers' alert rules (`under_coordinator`): Q3246 in server/src/worker_alerts.rs, a session an ordinary agent started notifies like the user's own, stands for the rest.
//! SEE-ALSO: records.rs (the links), presentation.rs (what clients read), server/src/server/subworker_runtime.rs (the watcher), packages/gx-core/src/sidebar_view/threads.rs and apps/mobile/app/src/contract/coordinatorTree.ts (the nesting).

mod backfill;
mod opened_by_agent;
mod presentation;
mod records;
mod remote;
mod seen;

pub(crate) use backfill::*;
pub(crate) use opened_by_agent::*;
pub(crate) use presentation::*;
pub(crate) use records::*;
pub(crate) use remote::*;
pub(crate) use seen::*;

use rusqlite::Connection;
use serde_json::{Map, Value};

use crate::coordinators::SessionKey;
use crate::domain::DomainRepository;
use crate::security::Principal;

/// `false` on a create whose session must stay an ordinary one (`--standalone`, or `--lead`,
/// which links it another way).
pub const SUBWORKER_PARAM: &str = "subworker";

/// Whether the create may make a subworker: not one that says no, restores a closed session, or
/// starts something with a place of its own.
pub(crate) fn create_makes_subworker(params: &Map<String, Value>) -> bool {
    params.get(SUBWORKER_PARAM).and_then(Value::as_bool) != Some(false)
        && ["restoredFromSessionId", "coordinator", "flowChat"]
            .iter()
            .all(|key| params.get(*key).is_none_or(Value::is_null))
        && params
            .get("runtimeSettings")
            .and_then(|settings| settings.get(crate::worker_alerts::HELP_ASK_SESSION_KEY))
            .is_none()
}

/// The session a subworker opened by `caller` folds under: the caller, or the caller's own opener
/// when it is a subworker itself. `None` when `caller` opens no subworkers: the user, a coordinator
/// (its sessions are its threads), a GBot, or a plain terminal.
pub(crate) fn opener_for(
    db: &Connection,
    repository: &DomainRepository<'_>,
    caller: &Principal,
) -> Option<SessionKey> {
    let Principal::Session {
        project_id,
        session_id,
        ..
    } = caller
    else {
        return None;
    };
    let caller = (project_id.clone(), session_id.clone());
    opens_subworkers(db, repository, &caller).then(|| top_opener(db, caller))
}

/// See [`opener_for`].
pub(super) fn opens_subworkers(
    db: &Connection,
    repository: &DomainRepository<'_>,
    key: &SessionKey,
) -> bool {
    let Ok(Some(session)) = repository.get_session(&key.0, &key.1) else {
        return false;
    };
    if session
        .get("agentId")
        .and_then(Value::as_str)
        .is_none_or(|agent| agent.trim().is_empty())
        || crate::flow_agent::is_flow_chat(&session)
        || crate::worker_alerts::is_background_session(repository, &session)
    {
        return false;
    }
    let bots = repository
        .get_project(&key.0)
        .ok()
        .flatten()
        .is_some_and(|project| crate::gbots::gbots_project_bot_id(&project).is_some());
    !bots
        && crate::coordinators::read_coordinator(db, &key.0, &key.1)
            .ok()
            .flatten()
            .is_none()
}

/// A subworker's own subworker sits beside it, under the same worker.
fn top_opener(db: &Connection, key: SessionKey) -> SessionKey {
    match read_subworker_link(db, "", &key.0, &key.1) {
        Some(link) => link.opener_key(),
        None => key,
    }
}

/// The open coordinator above `opener`: itself, or the one it is a thread of.
pub(crate) fn coordinator_above(db: &Connection, opener: &SessionKey) -> Option<SessionKey> {
    if crate::coordinators::read_coordinator(db, &opener.0, &opener.1)
        .ok()
        .flatten()
        .is_some()
    {
        return Some(opener.clone());
    }
    crate::coordinators::read_thread(db, &opener.0, &opener.1)
        .ok()
        .flatten()
        .map(|thread| thread.coordinator_key())
}

/// Whether the subworker's opener is a coordinator, or a coordinator's thread (one on another
/// computer included): the subworker is a worker of that coordinator then.
pub(crate) fn under_coordinator(
    db: &Connection,
    repository: &DomainRepository<'_>,
    opener: &SessionKey,
) -> bool {
    coordinator_above(db, opener).is_some()
        || repository
            .get_session(&opener.0, &opener.1)
            .ok()
            .flatten()
            .is_some_and(|session| crate::coordinators::started_as_thread(&session))
}

/// Whether `coordinator`'s chat may show and answer this subworker's card.
pub(crate) fn is_subworker_under(
    db: &Connection,
    server_id: &str,
    project_id: &str,
    session_id: &str,
    coordinator: &SessionKey,
) -> bool {
    read_subworker_link(db, server_id, project_id, session_id).is_some_and(|link| {
        let opener = link.opener_key();
        opener == *coordinator || coordinator_above(db, &opener).as_ref() == Some(coordinator)
    })
}
