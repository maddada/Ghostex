//! The card that asks before another model carries on after a safety check stopped Claude.
//!
//! CDXC:SessionChat 2026-12-24 WHY:
//! It arrives as a question card, but the message a safety check stopped waits in the chat box under it (Q2713, server/src/model_switch_question/take_back.rs), so it is drawn above the box (`safetyStop`) and never in the box's place (`questionCard.visible`). A phone or desktop from before `safetyStop` draws it as a plain question card, whose Cancel brings the box back.
//! SEE-ALSO: server/src/model_switch_question.rs (writes it, with the user's decision), apps/desktop/src/app/native_chat/safety_stop.rs, apps/mobile/app/src/chat/native/cards/SafetyStopCard.tsx.

use serde::{Deserialize, Serialize};

use crate::questions::gates;
use crate::questions::model::{InteractivePrompt, TerminalNotice};
use crate::state::ChatState;

/// What the card's `toolUseId` starts with.
pub const TOOL_USE_PREFIX: &str = "modelswitch:";

pub fn is_model_switch(tool_use_id: Option<&str>) -> bool {
    tool_use_id.is_some_and(|id| id.starts_with(TOOL_USE_PREFIX))
}

/// The card as drawn: what happened, what to do, and a button per way out. A button sends
/// `{"type":"questionOption","index":n}`, `n` being its place in `options`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SafetyStop {
    pub title: String,
    pub text: String,
    pub options: Vec<String>,
    /// An answer is on its way.
    pub busy: bool,
    pub reconnecting: bool,
}

/// The card's words while it waits for the user.
pub(crate) fn project(state: &ChatState) -> Option<SafetyStop> {
    let prompt = open_card(state)?;
    let question = prompt.questions().first()?;
    let card = gates::card_projection(state, Some(&prompt));
    Some(SafetyStop {
        title: question.header.clone().unwrap_or_default(),
        text: question.question.clone(),
        options: question
            .options
            .iter()
            .map(|option| option.label.clone())
            .collect(),
        busy: card.answering || card.transition || card.loading,
        reconnecting: state
            .questions
            .answer_request
            .as_ref()
            .is_some_and(|request| request.retry.reconnecting),
    })
}

/// Whether the card waits for the user.
pub(crate) fn is_open(state: &ChatState) -> bool {
    open_card(state).is_some()
}

fn open_card(state: &ChatState) -> Option<InteractivePrompt> {
    let prompt = InteractivePrompt::parse(state.session.prompt.as_ref())?;
    let notice = TerminalNotice::parse(state.session.terminal_notice.as_ref());
    (is_model_switch(prompt.tool_use_id())
        && gates::question_card_visible(state, Some(&prompt), notice.as_ref()))
    .then_some(prompt)
}
