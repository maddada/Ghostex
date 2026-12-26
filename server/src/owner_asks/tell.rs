//! The answer, for the agents whose command no longer waits for it: an agent's shell ends a command
//! after some minutes, and a chat's own box is asked for without one. The others read it themselves.
//! SEE-ALSO: packages/gx-chat-core/src/transcript/internal_wake.rs, which knows these messages.

use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ghostex_gx_protocol::approval::{ApprovalRequest, ApprovalStatus};

use crate::security::Principal;
use crate::server::AppState;

/// A command that waits reads its request every 2 seconds.
const READS_WITHIN: Duration = Duration::from_secs(8);

/// Who read the answer of which request: `(request, project, session)`.
static READ: Mutex<Option<HashSet<(String, String, String)>>> = Mutex::new(None);

fn with_read<T>(act: impl FnOnce(&mut HashSet<(String, String, String)>) -> T) -> T {
    let mut read = READ.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    act(read.get_or_insert_default())
}

/// `caller` was just given `request` to read.
pub(crate) fn note_read(caller: &Principal, request: &ApprovalRequest) {
    let Principal::Session {
        project_id,
        session_id,
        ..
    } = caller
    else {
        return;
    };
    if request.action.is_made_on_approval() && request.status != ApprovalStatus::Pending {
        with_read(|read| read.insert((request.id.clone(), project_id.clone(), session_id.clone())));
    }
}

#[derive(Clone, Copy)]
pub(super) enum Answer {
    Yes,
    No,
    /// Allowed another way meanwhile.
    NotNeeded,
}

/// Tells every chat that asked and hasn't read the answer by itself soon.
pub(super) fn later(state: &Arc<AppState>, request: ApprovalRequest, answer: Answer) {
    let state = state.clone();
    tokio::spawn(async move {
        tokio::time::sleep(READS_WITHIN).await;
        let _ = tokio::task::spawn_blocking(move || tell(&state, &request, answer)).await;
    });
}

fn tell(state: &AppState, request: &ApprovalRequest, answer: Answer) {
    let words = words(state, request, answer);
    for asker in request.askers() {
        let Some((project_id, session_id)) = asker.chat() else {
            continue;
        };
        let key = (
            request.id.clone(),
            project_id.to_string(),
            session_id.to_string(),
        );
        if with_read(|read| read.contains(&key)) {
            continue;
        }
        if let Err(error) =
            crate::server::queue_session_chat_prompt(state, project_id, session_id, &words, false)
        {
            eprintln!(
                "[owner asks] {session_id} wasn't told the answer: {}",
                error.message
            );
        }
    }
    with_read(|read| read.retain(|(id, _, _)| *id != request.id));
}

fn words(state: &AppState, request: &ApprovalRequest, answer: Answer) -> String {
    let asked = &request.summary;
    let today = crate::cloud_boxes::limit_today(&state.paths);
    match answer {
        Answer::Yes => format!("Ghostex: the user said yes to \"{asked}\". {today}"),
        Answer::No => {
            format!("Ghostex: the user said no to \"{asked}\". {today} It can be asked again in an hour.")
        }
        Answer::NotNeeded => {
            format!("Ghostex: the user raised the cloud box limit, so \"{asked}\" no longer waits. {today}")
        }
    }
}
