//! Presses that would answer a card their reader has not seen yet.
//!
//! CDXC:SessionChat 2026-12-24 WHY: answers go out on one press, and the next question or row slides into the same place at once. The second click of a double click therefore answered the next question of a set (and sent the set on its last one), the next row above the chat box, or a card that had only just come up under the pointer. Catch up has the same guard for its own cards (`extras/inbox_catch_up/held.rs`). The desktop marks a number key with `"keyed": true`: 1, 2, 3 typed quickly through a set are three answers, not one double click.

use serde_json::Value;

use crate::action::{ActionKind, UserAction};
use crate::questions::gates::question_card_visible;
use crate::questions::model::{InteractivePrompt, TerminalNotice};
use crate::state::{ChatContext, ChatState};

/// Well over a double click, well under the time it takes to read a card.
const GUARD_MS: i64 = 400;

/// What the guard remembers between presses.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PressGuard {
    /// The card on screen, and when it came up.
    card: Option<(String, i64)>,
    /// What the last answering press was for, and when.
    answered: Option<(String, i64)>,
}

impl PressGuard {
    /// CDXC:Inbox 2026-12-26 WHY: gxserver reads a chat anew for each answer given in the Inbox
    /// (headless.rs), so its card had always just come up and every Allow and Deny was dropped as a
    /// second click ("Your answer didn't go through"). What the reader saw there is checked against
    /// the item instead (server/src/server/inbox_http.rs, `offer_of`).
    pub(crate) fn card_was_read(&mut self) {
        if let Some((_, at)) = &mut self.card {
            *at -= GUARD_MS;
        }
    }
}

/// Notes when the card on screen came up. Runs once per event, after the card is in line with the
/// session.
pub(super) fn settle(state: &mut ChatState, context: &ChatContext) {
    let card = card_on_screen(state);
    let guard = &mut state.questions.press_guard;
    if guard.card.as_ref().map(|(id, _)| id) != card.as_ref() {
        guard.card = card.map(|id| (id, context.now_millis()));
    }
}

/// Whether this press must do nothing. Only presses from a renderer come through here
/// (`dispatch::events`), never an answer the core sends itself.
pub(crate) fn ignores(state: &mut ChatState, action: &UserAction, context: &ChatContext) -> bool {
    let Some((target, on_card)) = target(state, action) else {
        return false;
    };
    let now = context.now_millis();
    let recent = |at: i64| (0..GUARD_MS).contains(&(now - at));
    let guard = &mut state.questions.press_guard;
    let just_came_up = on_card && guard.card.as_ref().is_some_and(|(_, at)| recent(*at));
    let keyed = action.param("keyed").and_then(Value::as_bool) == Some(true);
    let second_click = !keyed
        && guard
            .answered
            .as_ref()
            .is_some_and(|(last, at)| *last != target && recent(*at));
    if just_came_up || second_click {
        state.core.request_publish();
        return true;
    }
    guard.answered = Some((target, now));
    false
}

/// The card that holds the chat box's place: a question or approval, else a notice.
fn card_on_screen(state: &ChatState) -> Option<String> {
    let prompt = InteractivePrompt::parse(state.session.prompt.as_ref());
    let notice = TerminalNotice::parse(state.session.terminal_notice.as_ref());
    if question_card_visible(state, prompt.as_ref(), notice.as_ref()) {
        return state.questions.question_content_key.clone();
    }
    state
        .questions
        .notice_visible
        .then(|| state.questions.active_notice_key.clone())
        .flatten()
}

/// What an answering press answers, and whether that is the card on screen. `None` for every
/// action that answers nothing for good.
fn target(state: &ChatState, action: &UserAction) -> Option<(String, bool)> {
    let questions = &state.questions;
    let card = || card_on_screen(state).unwrap_or_default();
    match action.kind {
        ActionKind::QuestionOption | ActionKind::QuestionNext => {
            Some((format!("{} {}", card(), questions.question_index), true))
        }
        ActionKind::NoticePrimary | ActionKind::NoticeSecondary => Some((card(), true)),
        ActionKind::Answer => {
            let answer = action.param("answer")?;
            let picks = match answer.get("kind").and_then(Value::as_str)? {
                "approval" | "terminalChoice" => true,
                "terminalDialog" => answer.get("choiceIndex").is_some_and(Value::is_number),
                _ => false,
            };
            picks.then(|| (card(), true))
        }
        ActionKind::AsyncQuestionSend | ActionKind::AsyncQuestionSkip => {
            let shown = crate::questions::async_controller::shown_key(
                &questions.async_questions,
                &state.messages.composed,
                &state.session.retired_async_question_ids,
            )?;
            Some((shown, false))
        }
        // Words typed into Reply were meant for the row they were typed on.
        ActionKind::CoordinatorBoardAnswer
            if action.param("op").and_then(Value::as_str) != Some("reply") =>
        {
            let key = action.param("key").and_then(Value::as_str)?;
            Some((key.to_string(), false))
        }
        _ => None,
    }
}
