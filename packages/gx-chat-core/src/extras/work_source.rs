//! Where a chat's work items come from: a coordinator's thread list (`coordinatorThreads.work`),
//! or an ordinary session's own (`sessionWork`, while the Work items extension is on). Every reader
//! of the Work panel, its dock rows and the chat's item cards goes through here, so an ordinary
//! session gets them exactly as a coordinator does; `coordinator_threads::is_coordinator` still
//! reads only the thread list, so nothing else of a coordinator's reaches an ordinary session.
//!
//! CDXC:Coordinators 2026-11-18 SEE-ALSO: server/src/coordinators/session_work.rs (the user's
//! decision and the field), packages/gx-chat-core/src/extras/coordinator_board.rs (the panel).

use serde_json::Value;

use crate::state::ChatState;

/// An ordinary session's own work, while the extension is on.
pub fn own_work(state: &ChatState) -> Option<&Value> {
    state
        .session
        .session_work
        .as_ref()
        .filter(|work| work["enabled"] == true)
}

/// The value holding `work`: the coordinator's thread list, else the session's own.
pub fn work_holder(state: &ChatState) -> Option<&Value> {
    state
        .session
        .coordinator_threads
        .as_deref()
        .filter(|threads| crate::extras::coordinator_threads::is_coordinator(Some(threads)))
        .or_else(|| own_work(state))
}

/// The chat's work items value (`{items, asks, counts, topic?}`), if it keeps any.
pub fn work_of(state: &ChatState) -> Option<&Value> {
    work_holder(state).and_then(|holder| holder.get("work"))
}

/// The line at the top of the Work panel (`{text, byUser}`), `Value::Null` for none. A Topic the
/// user just saved here shows at once (`PendingTopic`).
pub fn topic(state: &ChatState) -> Value {
    let wire = work_of(state)
        .and_then(|work| work.get("topic"))
        .filter(|topic| topic["text"].as_str().is_some_and(|text| !text.is_empty()))
        .cloned()
        .unwrap_or(Value::Null);
    match &state.extras.panels.work_topic_pending {
        Some(pending) if pending.shows_over(wire["text"].as_str().unwrap_or_default()) => {
            if pending.text.is_empty() {
                Value::Null
            } else {
                serde_json::json!({ "text": pending.text, "byUser": true })
            }
        }
        _ => wire,
    }
}

/// A Topic saved from this chat, before gxserver's frame says so.
///
/// CDXC:Coordinators 2026-12-08 DECISION:
/// User: "i wrote a topic here then hit enter and it didn't optimistically update to show the saved text instead it kept showing the button so i wrote again thinking it didn't save it". The saved words show the moment Enter is pressed, while the save is on its way and until a frame carries them; a refused save puts the old Topic back with a toast.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingTopic {
    /// The save's RPC id while it is unanswered.
    pub request_id: Option<u64>,
    /// The words saved (empty: the Topic cleared).
    pub text: String,
    /// The Topic the frames showed when it was saved: a frame still showing it is older than the
    /// save. Once the frames move on (to these words, or to someone else's rewrite) they win.
    pub before: String,
}

impl PendingTopic {
    fn shows_over(&self, wire: &str) -> bool {
        wire != self.text && (self.request_id.is_some() || wire == self.before)
    }
}

/// Saves the user's Topic (`setWorkTopic`): it shows at once, and the call goes to gxserver
/// (server/src/coordinators/session_work.rs `write_topic`).
pub fn save_topic(state: &mut ChatState, words: &str, request_id: u64) -> crate::effect::Effect {
    let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
    let before = topic(state)["text"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    // An earlier save still on its way is answered as any board change (a refusal toasted).
    if let Some(earlier) = state
        .extras
        .panels
        .work_topic_pending
        .as_ref()
        .and_then(|pending| pending.request_id)
    {
        state
            .extras
            .panels
            .board_change_requests
            .insert(earlier, crate::state::PendingBoardChange::Generic);
    }
    state.extras.panels.work_topic_pending = Some(PendingTopic {
        request_id: Some(request_id),
        text: words.clone(),
        before,
    });
    state.core.request_publish();
    crate::effect::Effect::SendRpc {
        request_id,
        method: crate::wire::ChatRpcMethod::CoordinatorBoard,
        params: Box::new(serde_json::json!({
            "projectId": state.identity.project_id,
            "sessionId": state.identity.session_id,
            "op": "topic",
            "text": words,
        })),
    }
}

/// Takes gxserver's answer to [`save_topic`]: kept on screen when it worked, the old Topic back
/// and a toast when it was refused. `None` when `request_id` is not that save.
pub fn settle_topic(
    state: &mut ChatState,
    request_id: u64,
    answer: Result<&Value, String>,
) -> Option<Vec<crate::effect::Effect>> {
    let pending = state.extras.panels.work_topic_pending.as_mut()?;
    if pending.request_id != Some(request_id) {
        return None;
    }
    match answer {
        Ok(_) => {
            pending.request_id = None;
            Some(Vec::new())
        }
        Err(message) => {
            state.extras.panels.work_topic_pending = None;
            state.core.request_publish();
            let why = if message.trim().is_empty() {
                "Try again.".to_string()
            } else {
                message
            };
            Some(vec![crate::effect::Effect::Toast {
                level: "error".to_string(),
                message: format!("Topic not saved. {why}"),
            }])
        }
    }
}
