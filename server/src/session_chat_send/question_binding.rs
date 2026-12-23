//! A question answer bound to the card it was given for (`questionBind` on
//! `answerSessionChatPrompt`): which card an answer is checked against and when it is refused.
//! The answer route itself is answer_http.rs.

use super::*;
use crate::session_chat::{SessionChatInteractivePrompt, SessionChatQuestion};
use sha2::{Digest, Sha256};

/// The optional field that names the card an answer was given for.
pub(crate) const QUESTION_BIND_PARAM: &str = "questionBind";

/*
CDXC:SessionChat 2026-12-07 WHY:
An answer can come from a phone's notification, where the card may be minutes old: by then the question can be answered in the terminal or the app, or the agent can ask another one, even one with the same words. An answer sent with `questionBind` names the card it was picked on: the agent's id for the call that asked (`toolUseId`) and a hash of what the card showed (`contentHash`, [`question_content_hash`]). It is applied only while that card is the one gxserver finds waiting, and refused (`invalidState`) when another card, no card, or a card without the agent's call id is there: two questions with the same words are told apart only by that id, so a card without one is never bound. What the agent shows right before the answer is typed is compared only as far as that agent's own answer path does it. Questions read off the screen and OMP's questions are not bound either. An answer without `questionBind` (the app's cards, the desktop, the voice agent, the CLI) is checked as before.
SEE-ALSO: server/src/cli.rs (`questionAnswerBinding`, the capability that tells a phone it may send it).
*/
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct QuestionBind {
    tool_use_id: Option<String>,
    content_hash: String,
}

fn bind_error(code: &'static str, message: &str) -> DomainStateError {
    DomainStateError {
        code,
        message: message.to_string(),
    }
}

fn only_in_ghostex() -> DomainStateError {
    bind_error(
        "invalidState",
        "This question can only be answered in Ghostex.",
    )
}

/// The answer's `questionBind`; `Ok(None)` when it names none.
pub(crate) fn read_question_bind(
    params: &serde_json::Map<String, Value>,
) -> Result<Option<QuestionBind>, DomainStateError> {
    let Some(bind) = params.get(QUESTION_BIND_PARAM) else {
        return Ok(None);
    };
    let malformed = || bind_error("invalidParams", "questionBind is malformed.");
    let bind = bind.as_object().ok_or_else(malformed)?;
    let content_hash = bind
        .get("contentHash")
        .and_then(Value::as_str)
        .filter(|hash| {
            hash.len() == 64
                && hash
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        })
        .ok_or_else(malformed)?;
    let tool_use_id = match bind.get("toolUseId") {
        None | Some(Value::Null) => None,
        Some(Value::String(id)) if !id.trim().is_empty() => Some(id.trim().to_string()),
        Some(_) => return Err(malformed()),
    };
    Ok(Some(QuestionBind {
        tool_use_id,
        content_hash: content_hash.to_string(),
    }))
}

/// Refuses a `questionBind` that cannot be checked where the answer is applied: an unreadable one,
/// one on another kind of answer, and one on a relayed answer, which may be forwarded to a computer
/// that would apply it unbound.
pub(crate) fn refuse_unusable_question_bind(
    params: &serde_json::Map<String, Value>,
) -> Option<DomainStateError> {
    if let Err(error) = read_question_bind(params) {
        return Some(error);
    }
    if !params.contains_key(QUESTION_BIND_PARAM) {
        return None;
    }
    if params.get("kind").and_then(Value::as_str) != Some("question") {
        return Some(bind_error(
            "invalidParams",
            "questionBind belongs to a question answer.",
        ));
    }
    if params.contains_key("relayedFrom")
        || params.contains_key(crate::coordinators::PEER_RELAY_PARAM)
    {
        return Some(bind_error(
            "invalidParams",
            "A relayed answer cannot carry questionBind.",
        ));
    }
    None
}

/// True when the answer names the card it was given for.
pub(crate) fn is_bound(params: &serde_json::Map<String, Value>) -> bool {
    params.contains_key(QUESTION_BIND_PARAM)
}

/// SHA-256 (lowercase hex) of what a question card shows and the call that asked it: per question
/// its text, header, single or multiple choice, whether typed text is taken (absent reads as
/// taken, as the card draws it), the preview layout and the option labels, in order. Option
/// descriptions and previews are left out, so a notification may drop them to fit.
pub(crate) fn question_content_hash(
    questions: &[SessionChatQuestion],
    tool_use_id: Option<&str>,
) -> String {
    let shown: Vec<Value> = questions
        .iter()
        .map(|question| {
            json!([
                question.question,
                question.header,
                question.multi_select,
                question.allow_custom.unwrap_or(true),
                question.preview_layout,
                question
                    .options
                    .iter()
                    .map(|option| option.label.as_str())
                    .collect::<Vec<_>>(),
            ])
        })
        .collect();
    let canonical = json!([tool_use_id, shown]).to_string();
    hex::encode(Sha256::digest(canonical.as_bytes()))
}

fn is_omp_session(session: &Value) -> bool {
    session_chat_agent_for_session(session).is_some_and(|agent| {
        crate::session_chat_follower::omp_agent_for_pi_transcript(session, agent) == "omp"
    })
}

/// Checks a bound answer against `card`, the card it would be applied to; `read_off_screen` when
/// that card was read off the terminal. Returns the card's call id for a bound answer.
fn check_bind(
    bind: &QuestionBind,
    session: &Value,
    card: Option<&SessionChatInteractivePrompt>,
    read_off_screen: bool,
) -> Result<String, DomainStateError> {
    if is_omp_session(session) || read_off_screen {
        return Err(only_in_ghostex());
    }
    let Some(SessionChatInteractivePrompt::Question {
        questions,
        tool_use_id,
    }) = card
    else {
        return Err(prompt_changed());
    };
    let Some(card_id) = tool_use_id.as_deref() else {
        return Err(only_in_ghostex());
    };
    if bind
        .tool_use_id
        .as_deref()
        .is_some_and(|named| named != card_id)
        || question_content_hash(questions, Some(card_id)) != bind.content_hash
    {
        return Err(prompt_changed());
    }
    Ok(card_id.to_string())
}

fn stored_card(session: &Value) -> Option<SessionChatInteractivePrompt> {
    crate::agents::session_chat_prompt_setting(session)
        .as_deref()
        .and_then(crate::session_chat::parse_stored_session_chat_prompt)
}

/// Whether the answer may settle a card gxserver answers itself (a connector's or Media Gen's),
/// which is the session's stored card. Such a card replaces the agent's question on the session
/// and its first button can be Approve, so a bound answer settles it only when it was given for
/// it; any other bound answer goes on to the checks of the agent's own question.
pub(crate) fn may_settle_stored_card(
    params: &serde_json::Map<String, Value>,
    session: &Value,
) -> bool {
    match read_question_bind(params) {
        Ok(None) => true,
        Ok(Some(bind)) => check_bind(&bind, session, stored_card(session).as_ref(), false).is_ok(),
        Err(_) => false,
    }
}

/// BLOCKING. Answers what an OpenCode conversation waits on. A bound answer is checked against the
/// question OpenCode holds now and goes with that question's id, which
/// `session_chat_opencode::answer` compares again with the one it replies to.
pub(crate) fn answer_opencode_prompt(
    id: &str,
    session: &Value,
    params: &serde_json::Map<String, Value>,
) -> Result<(), DomainStateError> {
    let Some(bind) = read_question_bind(params)? else {
        return crate::session_chat_opencode::answer(id, params);
    };
    crate::session_chat_opencode::invalidate(id);
    let waiting = crate::session_chat_opencode::snapshot(id)?;
    let card = crate::session_chat_opencode::interactive_prompt(&waiting);
    let card_id = check_bind(&bind, session, card.as_ref(), false)?;
    let mut params = params.clone();
    params.insert("toolUseId".to_string(), Value::String(card_id));
    crate::session_chat_opencode::answer(id, &params)
}

/// The question card an answer to this session is applied to: the card its hooks stored, else
/// the one its transcript shows, else `screen_card` (an agent whose questions are only on its
/// screen). A bound answer is refused unless this card is the one it was given for.
pub(crate) fn bound_card(
    params: &serde_json::Map<String, Value>,
    session: &Value,
    screen_card: Option<SessionChatInteractivePrompt>,
) -> Result<Option<SessionChatInteractivePrompt>, DomainStateError> {
    let card = stored_card(session)
        // A card the transcript produced (hooks that never forwarded toolInput) must be
        // answerable too, or the user gets a card that rejects every answer.
        .or_else(|| transcript_pending_question_prompt(session));
    let read_off_screen = card.is_none() && screen_card.is_some();
    let card = card.or(screen_card);
    if let Some(bind) = read_question_bind(params)? {
        check_bind(&bind, session, card.as_ref(), read_off_screen)?;
    }
    Ok(card)
}

/// The call id a Native chat's question answer goes to its host with. A bound answer is checked
/// against the question the host waits on first, or, when the host waits on another kind of
/// request or none, against the stored card (a question some agents ask at the end of their turn,
/// with nothing left waiting in the host); it goes with that card's id, so the host takes it only
/// for that question. Any other answer goes with the id it names.
pub(crate) async fn native_question_answer_id(
    target: &SessionChatSendTarget,
    params: &serde_json::Map<String, Value>,
) -> Result<Option<String>, DomainStateError> {
    let Some(bind) = read_question_bind(params)? else {
        return Ok(params
            .get("toolUseId")
            .and_then(Value::as_str)
            .map(str::to_string));
    };
    let (project_id, session_id) = (target.project_id.clone(), target.session_id.clone());
    let front = tokio::task::spawn_blocking(move || {
        crate::acp::waiting_request::host_front_prompt(&project_id, &session_id)
    })
    .await
    .ok()
    .flatten()
    .filter(|front| matches!(front, SessionChatInteractivePrompt::Question { .. }));
    let card = match front {
        Some(front) => Some(front),
        None => bound_card(&serde_json::Map::new(), &target.session, None)?,
    };
    check_bind(&bind, &target.session, card.as_ref(), false).map(Some)
}
