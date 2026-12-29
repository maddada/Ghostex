//! The answer, for the agents whose command no longer waits for it: an agent's shell ends a command
//! after some minutes, and a chat's own box is asked for without one. The others read it themselves.
//! Its words are `ask_words` in cloud_boxes/runs/owner_answer.rs.

use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ghostex_gx_protocol::approval::{ApprovalRequest, ApprovalStatus, SensitiveAction};

use crate::cloud_boxes::Told;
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

/// Tells every chat that asked and hasn't read the answer by itself soon.
pub(super) fn later(state: &Arc<AppState>, request: ApprovalRequest, told: Told) {
    // The agent went on without a step Autopilot held: no command of it waits, and a no changes
    // nothing for it.
    let held = request.action == SensitiveAction::AutopilotHeldStep;
    // The chat didn't ask for it: it is an app's message, which arrives or doesn't.
    if request.action == SensitiveAction::OutsideAppMessage {
        return;
    }
    if held && !matches!(told, Told::Yes) {
        return;
    }
    let state = state.clone();
    tokio::spawn(async move {
        if !held {
            tokio::time::sleep(READS_WITHIN).await;
        }
        let _ = tokio::task::spawn_blocking(move || tell(&state, &request, told)).await;
    });
}

fn tell(state: &AppState, request: &ApprovalRequest, told: Told) {
    let words = if request.action == SensitiveAction::AutopilotHeldStep {
        crate::autopilot::held::allowed_words(request)
    } else {
        crate::cloud_boxes::ask_words(&state.paths, request, told)
    };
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
