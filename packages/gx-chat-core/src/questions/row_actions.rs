//! What a row of the Inbox does to this chat's own questions, approvals and notices: the answers,
//! and Seen, Snooze, Dismiss and Reply on a question or a page.
//!
//! CDXC:Inbox 2026-12-27 WHY:
//! gxserver runs these for the Inbox of every project on a chat with no window
//! (`crate::headless::inbox_turn`), and nothing else of a chat: see
//! [`crate::extras::inbox_actions`].

use ghostex_gx_protocol::snooze::SnoozeFor;
use serde_json::Value;

use crate::action::{ActionKind, UserAction};
use crate::composer::delivery_card;
use crate::effect::Effect;
use crate::extras::row_snooze;
use crate::questions::actions::{answer_prompt, close, dismiss_notice};
use crate::questions::model::TerminalNotice;
use crate::questions::sync::{settle_cards, sync};
use crate::questions::{inline_answers, later};
use crate::state::{ChatContext, ChatState};
use crate::wire::RpcOutcome;

/// Runs `action` when it is one of these.
pub(super) fn press(
    state: &mut ChatState,
    action: &UserAction,
    context: &ChatContext,
) -> Vec<Effect> {
    let field = |name: &str| action.param(name).and_then(Value::as_str);
    let id = || field("id").unwrap_or_default();
    match action.kind {
        ActionKind::DismissNotice => {
            let notice = TerminalNotice::parse(state.session.terminal_notice.as_ref());
            dismiss_notice(state, notice.as_ref(), context)
        }
        ActionKind::InlineAnswer => {
            let choice = action
                .param("choice")
                .and_then(Value::as_u64)
                .unwrap_or(u64::MAX) as usize;
            let form = field("form").unwrap_or_default();
            let note = field("note").unwrap_or_default();
            inline_answers::pick(state, context, form, choice, note)
        }
        ActionKind::InlineAnswerText => inline_answers::answer_text(
            state,
            context,
            field("form"),
            field("tag"),
            field("text").unwrap_or_default(),
        ),
        ActionKind::QuestionForLater => {
            let later = action
                .param("later")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            if later {
                later::set(state, id(), true)
            } else {
                row_snooze::unsnooze(state, action, context.now_millis())
            }
        }
        ActionKind::SnoozeQuestion => {
            let length = SnoozeFor::from_params(&action.params).unwrap_or(SnoozeFor::Hours(1));
            row_snooze::snooze(
                state,
                &Value::Object(action.params.clone()),
                length,
                context.now_millis(),
            )
        }
        ActionKind::CancelQuestion => later::cancel(state, id()),
        ActionKind::MarkQuestionAnswered => later::mark_answered(state, context, id()),
        ActionKind::QuestionsReply => later::reply(
            state,
            context,
            id(),
            field("text").unwrap_or_default(),
            field("reply"),
        ),
        ActionKind::Answer => {
            let Some(answer) = action.param("answer").filter(|value| value.is_object()) else {
                return Vec::new();
            };
            // Retry on a failed message's card goes through its notice: remembered, so a
            // second failure leads with Fix it (`composer/delivery_card.rs`).
            if answer.get("actionId").and_then(Value::as_str) == Some("retrySend") {
                let notice = TerminalNotice::parse(state.session.terminal_notice.as_ref());
                if let Some(prompt_id) = notice
                    .as_ref()
                    .and_then(delivery_card::send_failure_prompt_id)
                {
                    delivery_card::note_retry(state, prompt_id);
                }
            }
            answer_prompt(state, answer)
        }
        _ => Vec::new(),
    }
}

/// [`crate::questions::handle`] for these alone. What the cards would read next only a window needs.
pub(crate) fn handle(
    state: &mut ChatState,
    action: &UserAction,
    context: &ChatContext,
) -> Vec<Effect> {
    sync(state);
    let mut effects = press(state, action, context);
    close(state, context, &mut effects);
    effects
}

/// [`crate::questions::settle`] for these alone: the answer to their call, if this turn brought one,
/// then what every turn puts in line. The retry of an unanswered call is a timer's, and a chat with
/// no window has none.
pub(crate) fn settle(
    state: &mut ChatState,
    answered: Option<(u64, &RpcOutcome)>,
    context: &ChatContext,
) -> Vec<Effect> {
    let mut effects = answered
        .and_then(|(request_id, outcome)| {
            inline_answers::rpc_settled(state, context, request_id, outcome)
                .or_else(|| super::events::row_settled(state, request_id, outcome))
        })
        .unwrap_or_default();
    settle_cards(state, context, &mut effects);
    effects
}
