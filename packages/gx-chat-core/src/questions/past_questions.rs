//! Codex's questions that are not open any more, because its run ended or another agent has the
//! chat now (`ChatState::session::async_questions_since`): an answer the user was still giving to
//! one is never lost.

use crate::composer::review_comments::append_to_draft;
use crate::effect::Effect;
use crate::questions::async_answers::pending_async_questions;
use crate::state::{ChatRow, ChatState};

/// What the chat box says when a question went away under a typed answer.
pub const WORDS_KEPT: &str = "Codex isn't waiting for this answer any more, so it was not sent. Your words are in the message box.";
/// The same when an option was picked and nothing was typed.
pub const NOT_SENT: &str = "Codex isn't waiting for this answer any more, so it was not sent.";

fn is_past(message: &ChatRow, since: i64) -> bool {
    message.async_questions.is_some() && message.timestamp.is_some_and(|stamp| stamp < since)
}

/// Gives back the answers the user was giving in this view to questions that are past now: the
/// words go to the message box, and the chat says that nothing was sent. An old saved answer
/// nobody touched here stays where it is, so opening a chat never fills its message box.
pub fn give_back(state: &mut ChatState) -> Vec<Effect> {
    let answers = &state.questions.async_questions;
    // An answer on its way is settled first: it may still have arrived.
    if answers.answering_here.is_empty() || answers.submitting || answers.saving_images {
        return Vec::new();
    }
    let Some(since) = state.session.async_questions_since else {
        return Vec::new();
    };
    let past: Vec<String> = pending_async_questions(&state.messages.list)
        .into_iter()
        .map(|question| question.key)
        .filter(|key| {
            answers.answering_here.contains(key)
                && !answers.retired.contains(key)
                && !state.session.retired_async_question_ids.contains(key)
                && state.messages.list.iter().any(|message| {
                    is_past(message, since)
                        && key.rsplit_once(':').is_some_and(|(id, _)| id == message.id)
                })
        })
        .collect();
    if past.is_empty() {
        return Vec::new();
    }
    let session_key = state.identity.session_key.clone();
    let mut words = String::new();
    let mut effects = Vec::new();
    for key in &past {
        let (typed, saved) = crate::questions::async_controller::take_words(
            &mut state.questions.async_questions,
            &session_key,
            key,
        );
        if !typed.is_empty() {
            words = append_to_draft(&words, &typed);
        }
        effects.extend(saved);
    }
    if words.is_empty() {
        state.core.fail(NOT_SENT, None);
    } else {
        let content = append_to_draft(&state.composer.text, &words);
        let caret = content.encode_utf16().count();
        // The box answers with its own edit and save, which must not clear the sentence below.
        state.composer.restored_text = Some(content.clone());
        effects.push(Effect::SetComposerText {
            content,
            caret: Some(caret),
            from_history: false,
        });
        state.core.fail(WORDS_KEPT, None);
    }
    state.core.request_publish();
    effects
}
