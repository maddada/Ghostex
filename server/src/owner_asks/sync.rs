//! Keeps the lines in the Inboxes true to the requests that wait: after each change of one, and
//! every 15 seconds for what no event says (a thread that was closed, a limit raised in Settings).

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use ghostex_gx_protocol::approval::{ApprovalRequest, SensitiveAction};

use super::homes::Chats;
use super::{replace, tell, waiting, OwnerAsk};
use crate::cloud_boxes::Told;
use crate::coordinators::SessionKey;
use crate::domain::DomainRepository;
use crate::notification_feed::worker_ask::{notify_owner_ask, read_owner_ask};
use crate::server::AppState;
use crate::storage::open_gxserver_database;

/// Why a request ended without an answer, as in "This request was withdrawn: …".
const CHAT_ENDED: &str = "the chat that asked has ended";

/// One at a time, so an older look never replaces a newer one.
static ONE: Mutex<()> = Mutex::new(());

/// Blocking.
pub(crate) fn sync(state: &Arc<AppState>) {
    let _one = ONE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let security = &state.security;
    let now = crate::security::now_ms();
    let pending = || {
        let mut requests = security.approvals.list_pending(now);
        requests.retain(|request| request.action.is_made_on_approval());
        requests
    };
    let open = pending();
    if open.is_empty() && waiting().is_empty() {
        return;
    }
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return;
    };
    let chats = Chats {
        db: &db,
        repository: DomainRepository::new(&db, state.metadata.server_id.as_str()),
    };
    for request in &open {
        if request.action == SensitiveAction::OutsideAppMessage {
            if crate::outside_apps::is_moot(state, request) {
                security.withdraw(&request.id, "the app's message is gone", now);
                continue;
            }
        } else if let Some(why) = crate::cloud_boxes::ask_is_moot(state, request) {
            if security.withdraw(&request.id, why, now) {
                tell::later(state, request.clone(), Told::NotNeeded);
            }
            continue;
        }
        for asker in request.askers().filter(|one| chats.is_gone(request, one)) {
            if let Some((project_id, session_id)) = asker.chat() {
                security.drop_asker(Some(&request.id), project_id, session_id, CHAT_ENDED, now);
            }
        }
    }
    let next: Vec<OwnerAsk> = pending()
        .into_iter()
        .map(|request| OwnerAsk {
            homes: chats.homes(&request),
            request,
        })
        .collect();
    let changed = changed_chats(&waiting(), &next);
    replace(next.clone());
    for chat in &changed {
        crate::server::republish_session_chat(state, &chat.0, &chat.1);
        let _ = crate::server::presentation_delta::schedule_presentation_session_delta(
            state,
            &db,
            &chats.repository,
            &chat.0,
            &chat.1,
        );
    }
    if !changed.is_empty() {
        crate::coordinators::mark_coordinator_panels_dirty();
    }
    for ask in &next {
        let Some(home) = ask.homes.first() else {
            continue;
        };
        if security.approvals.note_announced(&ask.request.id) {
            notify_owner_ask(
                state,
                &db,
                &chats.repository,
                &home.chat,
                &ask.request.id,
                &ask.request.summary,
            );
        }
    }
}

/// The chats whose Inbox shows something else now.
fn changed_chats(before: &[OwnerAsk], after: &[OwnerAsk]) -> BTreeSet<SessionKey> {
    let lines = |asks: &[OwnerAsk]| -> BTreeSet<(SessionKey, String, Vec<String>)> {
        asks.iter()
            .flat_map(|ask| {
                ask.homes.iter().map(|home| {
                    (
                        home.chat.clone(),
                        ask.request.id.clone(),
                        home.threads.clone(),
                    )
                })
            })
            .collect()
    };
    lines(before)
        .symmetric_difference(&lines(after))
        .map(|line| line.0.clone())
        .collect()
}

/// `request` was answered (`answer`) or ended: its alert is read, and those who asked hear the
/// answer. Blocking.
pub(crate) fn ended(state: &Arc<AppState>, request: &ApprovalRequest, answer: Option<bool>) {
    if let Ok(db) = open_gxserver_database(&state.paths) {
        read_owner_ask(state, &db, &request.id);
    }
    if let Some(yes) = answer {
        let told = if yes { Told::Yes } else { Told::No };
        tell::later(state, request.clone(), told);
    }
}
