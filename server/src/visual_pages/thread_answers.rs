//! Where the answers on a Live page a coordinator v2 thread posted go, wherever the user opens it.
//!
//! CDXC:Coordinators 2026-12-08 DECISION:
//! User (Q4, picked "Send straight to the thread"): a Live page a worker thread posted takes answers wherever it is opened (the coordinator's chat, its Resources list, the Inbox). The answers go to the thread that asked, which is woken if it sleeps and reopened if it was marked done, the way a message from `ghostex agents send` reopens it; the coordinator is not woken and only gets a quiet line in its passive digest. Coordinators v1 keep the read-only page (`with_read_only` in serve.rs). gxserver decides this, not a client, so every computer, the web build and phones already installed (which still ask for `?gx-readonly=1`) get it.
//! SEE-ALSO: server/src/visual_pages/serve.rs (`serve`), server/src/visual_pages/delivery.rs (`attempt`), server/src/session_chat_send/send_reopen.rs (`plan_page_answer_reopen`), packages/gx-chat-core/src/questions/open_questions/jumps.rs (`READ_ONLY_QUERY`).

use rusqlite::Connection;
use serde_json::Value;

use crate::coordinators::SessionKey;

/// The thread and its coordinator, for `session_ref` (a global session ref) naming a thread on this
/// computer whose coordinator is on v2.
pub(super) fn v2_thread(
    db: &Connection,
    server_id: &str,
    session_ref: &str,
) -> Option<(SessionKey, SessionKey)> {
    let reference = session_ref.trim();
    if !reference.starts_with(&format!("{server_id}:")) {
        return None;
    }
    let (Some(project_id), Some(session_id)) =
        crate::agent_hooks::probing::parse_global_session_ref(reference)
    else {
        return None;
    };
    let thread = crate::coordinators::read_thread(db, &project_id, &session_id).ok()??;
    let coordinator = thread.coordinator_key();
    crate::coordinators::is_coordinator_v2(db, &coordinator)
        .then_some(((project_id, session_id), coordinator))
}

/// The worker and its lead, for `session_ref` (a global session ref) naming a local lead-linked
/// worker on this computer.
pub(super) fn lead_linked_worker(
    db: &Connection,
    server_id: &str,
    session_ref: &str,
) -> Option<(SessionKey, SessionKey)> {
    let reference = session_ref.trim();
    if !reference.starts_with(&format!("{server_id}:")) {
        return None;
    }
    let (Some(project_id), Some(session_id)) =
        crate::agent_hooks::probing::parse_global_session_ref(reference)
    else {
        return None;
    };
    let link = crate::agents::lead_links::read_lead_link(db, &project_id, &session_id).ok()??;
    Some(((project_id, session_id), link.lead_key()))
}

/// Whether the page `record` answers to a v2 coordinator's thread or a linked lead worker, so it
/// takes answers even when a reader opened it with `?gx-readonly=1`.
///
/// Direct-published v2 worker pages (publish.rs) and their cover-linked sections (file_page.rs)
/// store the coordinator or lead in `sessionRef` and the worker in `replyToSessionRef` /
/// `fromThread`, so those fields are checked alongside `sessionRef`.
pub(super) fn answers_to_v2_thread(
    paths: &crate::paths::GxserverPaths,
    server_id: &str,
    record: &Value,
) -> bool {
    let Ok(db) = crate::storage::open_gxserver_database(paths) else {
        return false;
    };
    [
        record["replyToSessionRef"].as_str(),
        record["fromThread"]["globalRef"].as_str(),
        record["sessionRef"].as_str(),
    ]
    .into_iter()
    .flatten()
    .any(|reference| {
        v2_thread(&db, server_id, reference).is_some()
            || lead_linked_worker(&db, server_id, reference).is_some()
            || leads_remote_workers(&db, server_id, reference)
    })
}

/// Whether `session_ref` is a Lead on this computer with workers on other computers: their pages
/// are copied here as the Lead's own (`sessionRef` only, lead_runtime/remote.rs `deliver_remote`), so the
/// Lead itself is what marks the copy as a worker's page.
fn leads_remote_workers(db: &Connection, server_id: &str, session_ref: &str) -> bool {
    let reference = session_ref.trim();
    if !reference.starts_with(&format!("{server_id}:")) {
        return false;
    }
    let (Some(project_id), Some(session_id)) =
        crate::agent_hooks::probing::parse_global_session_ref(reference)
    else {
        return false;
    };
    crate::agents::lead_links::has_remote_links_of_lead(db, &project_id, &session_id)
}

/// The title of thread `key` when answers can be typed into it: its session still exists and its
/// worktree was not cleaned up (a cleaned-up thread cannot run, `cleaned_thread_wake_refusal`).
/// Done and sleeping threads count: the send wakes them and the delivery reopens them.
pub(super) fn deliverable_thread_title(
    db: &Connection,
    server_id: &str,
    key: &SessionKey,
) -> Option<String> {
    let session = crate::domain::DomainRepository::new(db, server_id)
        .get_session(&key.0, &key.1)
        .ok()??;
    if crate::work_mode::cleaned_thread_wake_refusal(&session).is_some() {
        return None;
    }
    Some(
        session
            .get("title")
            .and_then(Value::as_str)
            .filter(|title| !title.trim().is_empty())
            .unwrap_or("thread")
            .to_string(),
    )
}
