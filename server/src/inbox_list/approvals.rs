//! What an agent asks gxserver itself for (a higher daily limit of the cloud boxes) as rows of its
//! project.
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

use ghostex_gx_protocol::approval::ApprovalRequest;
use serde_json::{json, Value};

use crate::server::AppState;

/// By project, newest last. One a terminal asked for has no project and stays a card.
pub(super) fn rows(state: &AppState) -> HashMap<String, Vec<Value>> {
    let mut rows = HashMap::<String, Vec<Value>>::new();
    for request in state
        .security
        .approvals
        .list_pending(crate::security::now_ms())
    {
        if !request.action.is_made_on_approval() {
            continue;
        }
        if let Some(project_id) = request.requested_by.project_id.clone() {
            rows.entry(project_id).or_default().push(row(&request));
        }
    }
    rows
}

fn row(request: &ApprovalRequest) -> Value {
    let command =
        |approve: bool| json!({ "type": "approvalRequest", "id": request.id, "approve": approve });
    let mut answers = vec![json!({
        "label": request.approve_label.as_deref().unwrap_or("Approve"),
        "tone": "primary",
        "command": command(true),
    })];
    for choice in &request.choices {
        let mut command = command(true);
        command["choice"] = json!(choice.id);
        answers.push(json!({ "label": choice.label, "command": command }));
    }
    answers.push(json!({ "label": "Deny", "command": command(false) }));
    json!({
        "id": format!("approval-request:{}", request.id),
        "sessionId": request.requested_by.session_id,
        "kind": "approval",
        "title": request.summary,
        "from": format!("Approval from {}", request.requested_by.label),
        "chat": request.requested_by.label,
        "at": request.created_at_ms,
        "unread": true,
        "urgent": true,
        "detail": request.detail,
        "ownerAnswers": answers,
        "approvalRequest": request,
    })
}
