//! "Use another agent" on the card of an agent that did not start (`offersOtherAgent`,
//! server/src/session_chat_notice/types.rs): the other agents a new chat can go on with.
//!
//! CDXC:SessionChat 2026-12-28 DECISION:
//! User, on the page "When a chat can't start" (Q3257 B, "Try again, or use another agent"): the
//! second button lists the installed agents and takes the message along. "For a new chat only. A
//! chat that already has replies keeps Try again."
//! SEE-ALSO: apps/desktop/src/app/native_chat/notice.rs (`notice_other_agents`),
//! apps/mobile/app/src/chat/native/cards/NoticeCard.tsx (the phone's list).

use serde_json::{json, Map, Value};

use crate::menus::option_menus::DraftAgent;
use crate::state::ChatState;

/// Adds `otherAgents`: `{ label, items }`, one item per agent with its `label`, `icon` and the
/// `command` that switches this chat to it. gxserver lists `availableAgents` only while a chat has
/// no conversation, and only installed agents.
pub(super) fn decorate(object: &mut Map<String, Value>, state: &ChatState) {
    if object.get("offersOtherAgent") != Some(&Value::Bool(true)) {
        return;
    }
    let current = state.session.session_agent_id.as_deref();
    let items: Vec<Value> = DraftAgent::list(state.session.available_agents.as_ref())
        .unwrap_or_default()
        .into_iter()
        .filter(|agent| Some(agent.agent_id.as_str()) != current)
        .map(|agent| {
            json!({
                "label": agent.name,
                "icon": agent.icon,
                "command": { "type": "switchDraftAgent", "agentId": agent.agent_id },
            })
        })
        .collect();
    if !items.is_empty() {
        object.insert(
            "otherAgents".to_string(),
            json!({ "label": "Use another agent", "items": items }),
        );
    }
}
