//! What an agent asks gxserver itself for (a higher daily limit of the cloud boxes) as rows of the
//! project whose chat has it in its Inbox (owner_asks/).
//!
//! CDXC:Inbox 2026-12-25 DECISION:
//! User, on the daily limit of the cloud boxes: "allow agent to show me a ping to change it if needed
//! if i accept it raises". The row's answers stand in `ownerAnswers`, apart from `answers`, which
//! goes through `/api/updateInbox` with the token file: only the app's owner session or a paired
//! phone may give these, through `/api/approveApprovalRequest`. A client from before them offers to
//! open the chat.
//! SEE-ALSO: apps/desktop/src/app/gx_store/inbox/approvals.rs, apps/mobile/app/src/inbox/approvals.ts,
//! server/src/cloud_boxes/runs/raise.rs.

use std::collections::HashMap;

use ghostex_gx_protocol::approval::SensitiveAction;
use serde_json::{json, Value};

use crate::owner_asks::{self, Home, OwnerAsk};
use crate::server::AppState;

/// By project. One a terminal asked for has no chat and stays a card.
pub(super) fn rows(state: &AppState) -> HashMap<String, Vec<Value>> {
    let mut rows = HashMap::<String, Vec<Value>>::new();
    for ask in owner_asks::waiting() {
        // Threads of two coordinators may wait for the same: it is one question, listed once.
        if let Some(home) = ask.homes.first() {
            rows.entry(home.chat.0.clone())
                .or_default()
                .push(row(state, &ask, home));
        }
    }
    rows
}

/// How such a row is called in the list and in the alert about it.
pub(crate) fn row_id(request_id: &str) -> String {
    format!("approval-request:{request_id}")
}

fn row(state: &AppState, ask: &OwnerAsk, home: &Home) -> Value {
    let request = &ask.request;
    let held = request.action == SensitiveAction::AutopilotHeldStep;
    let chat = crate::switch_requests::lookup_session(state, &home.chat.0, &home.chat.1)
        .map(|session| crate::coordinators::session_title_of(&session))
        .unwrap_or_default();
    let mut threads: Vec<&str> = (ask.homes.iter())
        .flat_map(|home| home.threads.iter().map(String::as_str))
        .collect();
    if threads.is_empty() {
        threads.push(&chat);
    }
    json!({
        "id": row_id(&request.id),
        "sessionId": home.chat.1,
        "kind": "approval",
        "title": request.summary,
        "from": format!("{} in {}", if held { "Held" } else { "Blocked" }, threads.join(", ")),
        "chat": chat,
        "at": request.created_at_ms,
        "unread": true,
        "urgent": true,
        // Its agent went on without the step, so no "An agent waits for this" beside it.
        "nobodyWaits": held || request.action == SensitiveAction::OutsideAppMessage,
        "detail": request.detail,
        // Drawn in place of `detail` by an app that knows it.
        "step": request.step.as_deref().map(|step| {
            ghostex_gx_chat_core::questions::plain_step::block(step, &step.command, &[], "")
        }),
        "ownerAnswers": owner_asks::answers(request),
        "approvalRequest": request,
    })
}
