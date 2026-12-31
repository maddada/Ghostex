//! Codex's questions that are not open any more, because its run ended or another agent has the
//! chat now (`ChatState::session::async_questions_since`): the chat keeps them readable, and an
//! answer the user was still giving to one is never lost.

use crate::composer::review_comments::append_to_draft;
use crate::effect::Effect;
use crate::questions::async_answers::{async_answer_prefix, pending_async_questions};
use crate::state::{ChatRow, ChatState};
use ghostex_gx_protocol::{AsyncQuestion, ChatBlock, ChatRole};

/// What the chat box says when a question went away under a typed answer.
pub const WORDS_KEPT: &str = "Codex isn't waiting for this answer any more, so it was not sent. Your words are in the message box.";
/// The same when an option was picked and nothing was typed.
pub const NOT_SENT: &str = "Codex isn't waiting for this answer any more, so it was not sent.";

fn is_past(message: &ChatRow, since: i64) -> bool {
    message.async_questions.is_some() && message.timestamp.is_some_and(|stamp| stamp < since)
}

/// Takes the open card away from every question older than `since`. One nobody answered stays in
/// its message as text: Codex's own words there need not name it, and only the card showed it.
pub fn retire(messages: &mut [ChatRow], since: i64) {
    for at in 0..messages.len() {
        if !is_past(&messages[at], since) {
            continue;
        }
        let later = &messages[at + 1..];
        let unanswered: Vec<AsyncQuestion> = messages[at]
            .async_questions
            .iter()
            .flatten()
            .filter(|question| {
                let prefix = async_answer_prefix(&question.title);
                !holds(&messages[at], |text| text.contains(question.title.trim()))
                    && !later.iter().any(|message| {
                        message.role == ChatRole::User
                            && holds(message, |text| text.starts_with(&prefix))
                    })
            })
            .cloned()
            .collect();
        let message = std::sync::Arc::make_mut(&mut messages[at]);
        message.async_questions = None;
        if !unanswered.is_empty() {
            message.blocks.push(ChatBlock::Text {
                text: as_text(&unanswered),
            });
        }
    }
}

fn holds(message: &ChatRow, wanted: impl Fn(&str) -> bool) -> bool {
    message
        .blocks
        .iter()
        .any(|block| matches!(block, ChatBlock::Text { text } if wanted(text)))
}

fn as_text(questions: &[AsyncQuestion]) -> String {
    questions
        .iter()
        .map(|question| {
            let mut text = format!("Question from Codex: {}", question.title.trim());
            for (at, option) in question.options.iter().flatten().enumerate() {
                text.push_str(if at == 0 { "\n\n- " } else { "\n- " });
                text.push_str(option.trim());
            }
            text
        })
        .collect::<Vec<_>>()
        .join("\n\n")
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
