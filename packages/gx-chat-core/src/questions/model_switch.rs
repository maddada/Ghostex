//! The card that asks before another model carries on after a safety check stopped Claude.
//!
//! CDXC:SessionChat 2026-12-24 WHY:
//! It arrives as a question card, but the message a safety check stopped waits in the chat box under it (Q2713, server/src/model_switch_question/take_back.rs), so it is drawn above the box (`safetyStop`) and never in the box's place (`questionCard.visible`). A phone or desktop from before `safetyStop` draws it as a plain question card, whose Cancel brings the box back.
//! SEE-ALSO: server/src/model_switch_question.rs (writes it, with the user's decision), apps/desktop/src/app/native_chat/safety_stop.rs, apps/mobile/app/src/chat/native/cards/SafetyStopCard.tsx.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::effect::Effect;
use crate::event::Event;
use crate::questions::gates;
use crate::questions::model::{InteractivePrompt, TerminalNotice};
use crate::state::{ChatContext, ChatState};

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
    /// None while the summary for a new chat is being written.
    pub options: Vec<SafetyStopOption>,
    /// An answer is on its way.
    pub busy: bool,
    pub reconnecting: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SafetyStopOption {
    pub label: String,
    /// The main way out.
    pub primary: bool,
}

/// The card's words while it shows.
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
            .enumerate()
            .map(|(index, option)| SafetyStopOption {
                label: option.label.clone(),
                primary: question.recommended == Some(index as u64),
            })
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

/// Remembers the card answered here, so only this device opens the new chat it may lead to.
pub(crate) fn note_answer(state: &mut ChatState) {
    let card = InteractivePrompt::parse(state.session.prompt.as_ref())
        .and_then(|prompt| prompt.tool_use_id().map(str::to_string))
        .filter(|id| is_model_switch(Some(id)));
    if card.is_some() {
        state.questions.answered_safety_stop = card;
    }
}

/// Opens the new chat gxserver started for the card answered on this device, once it is there
/// (`openedChat`, server/src/model_switch_question/handover.rs).
pub(crate) fn open_new_chat(
    state: &mut ChatState,
    _event: &Event,
    _context: &ChatContext,
) -> Vec<Effect> {
    let Some(card) = state.questions.answered_safety_stop.as_deref() else {
        return Vec::new();
    };
    let field = |name: &str| {
        state
            .session
            .opened_chat
            .as_ref()?
            .get(name)
            .and_then(Value::as_str)
    };
    if field("card") != Some(card) {
        return Vec::new();
    }
    let (Some(project_id), Some(session_id)) = (field("projectId"), field("sessionId")) else {
        return Vec::new();
    };
    let effect = crate::transcript::actions::open_session_effect(state, project_id, session_id, "");
    state.questions.answered_safety_stop = None;
    vec![effect]
}

fn open_card(state: &ChatState) -> Option<InteractivePrompt> {
    let prompt = InteractivePrompt::parse(state.session.prompt.as_ref())?;
    let notice = TerminalNotice::parse(state.session.terminal_notice.as_ref());
    (is_model_switch(prompt.tool_use_id())
        && gates::question_card_visible(state, Some(&prompt), notice.as_ref()))
    .then_some(prompt)
}
