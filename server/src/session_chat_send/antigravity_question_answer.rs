//! Antigravity's ask_question panel answered from a chat card (`answerSessionChatPrompt`): when
//! its digits may be typed, checked as the answer arrives and again as they are written. The
//! answer route itself is answer_http.rs, the keys are ask_answer_keys.rs.

use super::*;

/// Why the keys of an answer to Antigravity's ask_question must not be typed into `screen`, or
/// `None` when its question panel is up at its first question and no permission panel is.
///
/// CDXC:SessionChat 2026-11-29 WHY: Asked twice, when the answer arrives and again at the front of the send queue (`VerifyAntigravityQuestion`), because the digits are written from the queue: a permission panel that came up in between took the first digit as "Yes, run command" (the security review of #869, finding B). A screen that cannot be read is refused both times.
pub fn antigravity_question_answer_refusal(
    question_count: usize,
    screen: Option<&str>,
) -> Option<&'static str> {
    let Some(screen) = screen else {
        return Some(ANTIGRAVITY_QUESTION_NOT_ON_SCREEN);
    };
    if crate::session_chat_antigravity_permission::detect_antigravity_permission_picker(screen)
        .is_some()
    {
        return Some(ANTIGRAVITY_QUESTION_BEHIND_PERMISSION);
    }
    (!antigravity_question_panel_shows_first(question_count, screen))
        .then_some(ANTIGRAVITY_QUESTION_NOT_ON_SCREEN)
}

/// Whether `message` is one of [`antigravity_question_answer_refusal`]'s reasons.
fn is_antigravity_question_refusal(message: &str) -> bool {
    message == ANTIGRAVITY_QUESTION_BEHIND_PERMISSION
        || message == ANTIGRAVITY_QUESTION_NOT_ON_SCREEN
}

const ANTIGRAVITY_QUESTION_BEHIND_PERMISSION: &str = "Antigravity is asking for permission on its screen, so the answer to its question was not sent. Answer both in the terminal.";
const ANTIGRAVITY_QUESTION_NOT_ON_SCREEN: &str = "Antigravity's question is not on screen at its first question, so the answer was not sent. Answer it in the terminal.";

/// Types the answer to Antigravity's ask_question into its panel, or says why it was not typed.
///
/// CDXC:SessionChat 2026-11-29 WHY: The answer is digits typed into the question panel, and Antigravity's permission panel reads the same digits ("1" is "Yes, run command"). A command line holding `Question 1/1:` and `esc Skip` passed the first check, which looked for both anywhere on the screen, so the question's first option approved the command (the security review of #866). An answer is refused while a permission panel is on screen, and the question panel must be the live one at the bottom. The keys are waited for, not left on the queue: the queue's own check can stop them, and the card must then say "answer it in the terminal" instead of taking an answer that was never typed.
pub(crate) async fn answer_antigravity_question(
    target: &SessionChatSendTarget,
    questions: &[SessionChatQuestion],
    selections: &[SessionChatQuestionSelection],
) -> Result<(), DomainStateError> {
    let screen = capture_session_terminal_text(&target.zmx_name).await;
    if let Some(reason) = antigravity_question_answer_refusal(questions.len(), screen.as_deref()) {
        return Err(DomainStateError {
            code: ANSWER_IN_TERMINAL,
            message: reason.to_string(),
        });
    }
    let mut steps = vec![SessionChatSendStep::VerifyAntigravityQuestion {
        question_count: questions.len(),
    }];
    steps.extend(build_ask_answer_steps(&build_antigravity_ask_answer_keys(
        questions, selections,
    )));
    let error = match execute_session_chat_send(
        &target.project_id,
        &target.session_id,
        &target.zmx_name,
        "session-chat-answer",
        steps,
    )
    .await
    {
        Ok(_) => return Ok(()),
        Err(error) => error,
    };
    let code = if is_antigravity_question_refusal(&error.message) {
        ANSWER_IN_TERMINAL
    } else if error.failure == SessionChatSendFailure::Write {
        "internalError"
    } else {
        "invalidState"
    };
    Err(DomainStateError {
        code,
        message: error.message,
    })
}
