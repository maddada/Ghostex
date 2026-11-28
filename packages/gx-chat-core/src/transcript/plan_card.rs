//! The plan card: the plan Claude proposes (its `ExitPlanMode` call, which Claude records with the
//! whole plan as `input.plan`) kept in the conversation as a one-line card that opens to the plan.
//!
//! The transcript marks the call's tool row (`plan`), the message that made it (`plans`) and a
//! finished turn's fold (`plans`, hoisted like answered questions), so the card is drawn once,
//! outside any fold, and stays there after the plan is approved or turned down.
//!
//! CDXC:SessionChat 2026-11-28 DECISION: User, picking Q5376 "One-line card" and Q5377 "Plan card at once, approval card shows only the choices" on the conversation features page (chat-features-swarm/pages/conversation-wave2-arch.html, Q126 and Q127): the plan stays in the chat as a 44px one-line card, the plan icon in the tile, "Plan: <its title>", Copy and Save to Markdown as icon buttons at its right end and a chevron; clicking the line opens the whole plan under it. The card shows as soon as the plan does, and while Claude waits for an answer "Ready to code?" keeps only its question and choices (`questions::document`). The desktop (`apps/desktop/src/app/native_chat/plan_card.rs`) and the phone (`apps/mobile/app/src/chat/native/transcript/PlanCard.tsx`) draw the same card. Quiet View keeps it in view too, after the quiet line that holds its turn (`quiet_view.rs` `reads` and `QuietTurnTail::plans`): folded into the line, the plan the user picked to keep in the chat would not be seen in the default view.

use ghostex_gx_protocol::{ChatBlock, ChatMessage};
use serde_json::{json, Value};

use crate::transcript::tool_fold::ToolPair;

/// The tool Claude proposes a plan with.
pub const PLAN_TOOL_NAME: &str = "ExitPlanMode";

/// The plan a call proposes, when it is a plan call that carries one.
fn proposed_plan<'a>(name: &str, input: &'a Value) -> Option<&'a str> {
    (name == PLAN_TOOL_NAME)
        .then(|| input.get("plan").and_then(Value::as_str))
        .flatten()
        .map(str::trim)
        .filter(|plan| !plan.is_empty())
}

/// Whether a call proposes a plan the chat draws as its card. gxserver keeps such a call in view
/// when it folds a finished turn (`session_chat_history.rs`), so the card shows before the fold
/// loads.
pub fn proposes_plan(name: &str, input: &Value) -> bool {
    proposed_plan(name, input).is_some()
}

/// Whether a tool pair is a plan call drawn as its card.
pub fn is_plan_call(pair: &ToolPair<'_>) -> bool {
    match pair.call {
        Some(ChatBlock::ToolCall { name, input, .. }) => proposed_plan(name, input).is_some(),
        _ => false,
    }
}

/// The plan's title: its first line without Markdown marks or a leading "Plan:", which the card
/// says itself. Empty when the first line says nothing more.
pub fn plan_title(plan: &str) -> String {
    let first = plan
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default();
    let line = first.trim_start_matches('#').trim();
    let line = line.trim_matches(|c| c == '*' || c == '_').trim();
    let lower = line.to_lowercase();
    let line = if lower.starts_with("plan:") || lower.starts_with("plan -") {
        line[5..].trim_start_matches(['-', ' ', ':'])
    } else if lower == "plan" {
        ""
    } else {
        line
    };
    line.trim_matches(|c| c == '*' || c == '_')
        .trim()
        .to_string()
}

/// `{id, label, text, markdown, references}` for a plan call: `label` is the card's title line,
/// `text` the raw plan Copy and Save to Markdown take, `markdown` what the opened card renders.
/// `key` names the card when the call has no id.
pub fn plan_card(pair: &ToolPair<'_>, key: &str) -> Option<Value> {
    let Some(ChatBlock::ToolCall {
        name,
        input,
        call_id,
    }) = pair.call
    else {
        return None;
    };
    let plan = proposed_plan(name, input)?;
    let title = plan_title(plan);
    let markdown = crate::transcript::native_markdown::native_markdown(
        &crate::transcript::line_breaks::agent_line_breaks(
            plan,
            crate::transcript::line_breaks::AgentLineBreaks::Every,
        ),
        false,
    );
    Some(json!({
        "id": call_id.clone().filter(|id| !id.is_empty()).unwrap_or_else(|| key.to_string()),
        "label": if title.is_empty() { "Plan".to_string() } else { format!("Plan: {title}") },
        "text": plan,
        "references": crate::transcript::markdown_links::markdown_references(&markdown),
        "markdown": markdown,
    }))
}

/// Whether the newest plan call in `messages` has no answer yet: the plan "Ready to code?" asks
/// about is the one its card already shows.
pub fn plan_card_waits(messages: &[crate::state::ChatRow]) -> bool {
    let mut answered: Vec<&str> = Vec::new();
    for message in messages.iter().rev().take(200) {
        for block in message.blocks.iter().rev() {
            match block {
                ChatBlock::ToolResult {
                    call_id: Some(id), ..
                } => answered.push(id),
                ChatBlock::ToolCall {
                    name,
                    input,
                    call_id,
                } if proposed_plan(name, input).is_some() => {
                    return call_id.as_deref().is_none_or(|id| !answered.contains(&id));
                }
                _ => {}
            }
        }
        if is_user_prompt(message) {
            return false;
        }
    }
    false
}

/// A prompt the user sent, past which no plan call can still be waiting.
fn is_user_prompt(message: &ChatMessage) -> bool {
    message.role == ghostex_gx_protocol::ChatRole::User
        && message
            .blocks
            .iter()
            .any(|block| matches!(block, ChatBlock::Text { text } if !text.trim().is_empty()))
}
