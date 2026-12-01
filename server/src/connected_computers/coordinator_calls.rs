//! The coordinator calls the relay answers on this computer instead of passing them on: a
//! coordinator here asking about one of its own threads on another computer (the title reminder
//! and the reopen check `ghostex agents send` makes, and a read of the thread's coordinator).

use rusqlite::Connection;
use serde_json::{json, Map, Value};

use crate::coordinators::{read_remote_thread, RemoteThreadRecord};
use crate::domain::DomainRepository;
use crate::security::{Capability, Principal};

/// The endpoints [`answer`] answers here; the relay passes none of them on.
pub(crate) const ANSWERED_HERE: &[&str] = &[
    "/api/coordinatorThreadTitleReminder",
    "/api/linkCoordinatorThread",
    "/api/readCoordinator",
];

/// What the relay tells the caller: an answer as the endpoint gives it, or a refusal.
pub(crate) enum Answer {
    Result(Value),
    Refused(&'static str),
}

/*
CDXC:Coordinators 2026-12-01 FIX:
GitHub #965: a coordinator here with threads on a connected computer had every `computerRelay` call for `linkCoordinatorThread`, `coordinatorThreadTitleReminder` and `readCoordinator` refused (403 before anything left this computer), so its messages to those threads never carried the "Your title is ..." reminder, a `--queue` message never reopened a thread marked done, and `coordinator` reads of such a thread failed. These calls are about the coordinator's own record of the thread, which only this computer keeps (`coordinator_remote_threads`, the other computer keeps no record of the link), so passing them on could only ever answer "not a thread". They are answered here, from that record, and never leave: a session gets an answer only for a thread whose record names it as the coordinator (the user's own doors, as in thread_scope.rs, for any), and the reopen goes through `reopen_messaged_remote_thread`, the same rule the relay already applies after a message (#554). Every other session gets the answer an ordinary session gets ("no reminder", "not linked") or the refusal it got before, so no session here learns or changes anything about another coordinator's threads, and no new request reaches the other computer.
SEE-ALSO: thread_scope.rs (the same ownership rule for the calls that are passed on), coordinators/remote_threads.rs, coordinators/rename.rs (`thread_title_reminder`), coordinators/endpoint.rs (the answers for a thread on this computer).
*/
/// The answer to `endpoint` (one of [`ANSWERED_HERE`]) from `caller`, about the session `body`
/// names on computer `server_id`.
pub(crate) fn answer(
    db: Option<&Connection>,
    server_id_here: &str,
    caller: &Principal,
    server_id: &str,
    endpoint: &str,
    body: &[u8],
) -> Answer {
    let params = request_params(body);
    // The thread, when it is one of the caller's own (by its record here, not by the token's role:
    // a coordinator made with Make Coordinator keeps its old role until it restarts, #554).
    let thread = db.and_then(|db| {
        let (project_id, session_id) = super::thread_scope::session_ids(body)?;
        read_remote_thread(db, &(server_id.to_string(), project_id, session_id))
            .ok()
            .flatten()
            .filter(|thread| may_manage(caller, thread))
    });
    match endpoint {
        "/api/coordinatorThreadTitleReminder" => {
            // Only for a message its own coordinator is about to send it.
            let sender = (
                text(&params, "senderProjectId"),
                text(&params, "senderSessionId"),
            );
            let reminder = thread
                .filter(|thread| {
                    let (project_id, session_id) = thread.coordinator_key();
                    sender == (Some(project_id), Some(session_id))
                })
                .map(|thread| crate::coordinators::thread_title_reminder(&thread.title));
            Answer::Result(json!({ "reminder": reminder }))
        }
        "/api/linkCoordinatorThread" => link_answer(db, caller, thread, &params),
        _ => read_coordinator_answer(db, server_id_here, thread),
    }
}

/// A session may ask only about its own threads; the user's own doors (the owner session, a paired
/// phone, the token file) about any coordinator's.
fn may_manage(caller: &Principal, thread: &RemoteThreadRecord) -> bool {
    match caller {
        Principal::Session {
            project_id,
            session_id,
            ..
        } => thread.coordinator_key() == (project_id.clone(), session_id.clone()),
        other => other.has(Capability::ManageAnyThreads),
    }
}

/// `linkCoordinatorThread` for a session on another computer: `agents send`'s reopen check
/// (`reopenOnly`) and delivery confirmation (`messageDelivered`). A thread there is linked here
/// with `/api/linkRemoteCoordinatorThread` (`coordinator link <its ref>`), never through this call.
fn link_answer(
    db: Option<&Connection>,
    caller: &Principal,
    thread: Option<RemoteThreadRecord>,
    params: &Map<String, Value>,
) -> Answer {
    let flag = |key: &str| params.get(key).and_then(Value::as_bool) == Some(true);
    let not_linked = json!({ "linked": false, "reopened": false, "heldReport": null, "watchingDelivery": false });
    if !flag("reopenOnly") {
        return if flag("onlyIfCoordinator") {
            // What the endpoint answers a sender that is no coordinator: nothing to link.
            Answer::Result(json!({ "linked": false }))
        } else {
            Answer::Refused(
                "A thread on another computer is linked on this computer: run ghostex coordinator link <its global ref> (S…:P…:G…).",
            )
        };
    }
    let coordinator = (
        text(params, "coordinatorProjectId"),
        text(params, "coordinatorSessionId"),
    );
    let thread = thread.filter(|thread| {
        let (project_id, session_id) = thread.coordinator_key();
        coordinator == (Some(project_id), Some(session_id))
    });
    let (Some(db), Some(thread)) = (db, thread) else {
        return Answer::Result(not_linked);
    };
    if flag("messageDelivered") {
        return Answer::Result(not_linked);
    }
    // The time the send began, as the CLI took it before sending: a Mark Done given after it wins.
    let Some(sent_at) = params
        .get("sentAtMs")
        .and_then(Value::as_i64)
        .filter(|sent| *sent <= chrono::Utc::now().timestamp_millis())
        .and_then(chrono::DateTime::from_timestamp_millis)
        .map(|sent| sent.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
    else {
        return Answer::Result(not_linked);
    };
    let reopened =
        crate::coordinators::reopen_messaged_remote_thread(db, &thread.key(), caller, &sent_at)
            .unwrap_or(false);
    Answer::Result(
        json!({ "linked": false, "reopened": reopened, "heldReport": null, "watchingDelivery": false }),
    )
}

/// `readCoordinator` on a thread answers its coordinator's record (endpoint.rs
/// `resolve_coordinator`); for a thread on another computer that record is here.
fn read_coordinator_answer(
    db: Option<&Connection>,
    server_id_here: &str,
    thread: Option<RemoteThreadRecord>,
) -> Answer {
    const NOT_OURS: &str = "Only a thread's own coordinator on this computer can read it this way.";
    let (Some(db), Some(thread)) = (db, thread) else {
        return Answer::Refused(NOT_OURS);
    };
    let (project_id, session_id) = thread.coordinator_key();
    let repository = DomainRepository::new(db, server_id_here);
    match crate::coordinators::read_coordinator(db, &project_id, &session_id) {
        Ok(Some(record)) => crate::coordinators::coordinator_view(db, &repository, &record)
            .map(Answer::Result)
            .unwrap_or(Answer::Refused(NOT_OURS)),
        _ => Answer::Refused(NOT_OURS),
    }
}

fn request_params(body: &[u8]) -> Map<String, Value> {
    serde_json::from_slice::<Value>(body)
        .ok()
        .and_then(|body| body.get("params").and_then(Value::as_object).cloned())
        .unwrap_or_default()
}

fn text(params: &Map<String, Value>, key: &str) -> Option<String> {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}
