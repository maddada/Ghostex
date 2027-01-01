//! Antigravity's ask_question panel answered from a chat card (`answerSessionChatPrompt`): when
//! its digits may be typed, checked as the answer arrives and again as they are written. The
//! answer route itself is answer_http.rs, the keys are ask_answer_keys.rs.

use super::*;

/// What the next keys of an answer to Antigravity's ask_question are for: the question they
/// answer, and whether they go into its Write-in field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AntigravityQuestionCheck {
    /// The question, from 0, and how many the card has.
    pub at: usize,
    pub of: usize,
    /// The question's text on the card.
    pub question: String,
    /// The keys are typed into the Write-in field the keys before them opened. How agy draws
    /// that field was not measured, so the panel's own lines are not asked for then.
    pub typing_write_in: bool,
}

/// Why the next keys of an answer to Antigravity's ask_question must not be typed into `screen`,
/// or `None` when its question panel is up at the question they are for and no permission panel
/// is.
///
/// CDXC:SessionChat 2026-11-29 WHY: Asked when the answer arrives and again in the send queue (`VerifyAntigravityQuestion`), because the digits are written from the queue: a permission panel that came up in between took the first digit as "Yes, run command" (the security review of #869, finding B). A screen that cannot be read is refused every time.
/// CDXC:SessionChat 2026-11-30 WHY: The queue asked once, before the first key, and typed the others a second apart whatever the screen showed by then: a panel that closed on its first digit left the next digit to a command's approval that came up meanwhile, and the Enter after it to "Yes, run command" (the security review of #879, finding 3). It is asked before every group of keys, for the question those keys belong to and its text.
pub fn antigravity_question_key_refusal(
    check: &AntigravityQuestionCheck,
    screen: Option<&str>,
) -> Option<&'static str> {
    let unseen = if check.at == 0 && !check.typing_write_in {
        ANTIGRAVITY_QUESTION_NOT_ON_SCREEN
    } else {
        ANTIGRAVITY_QUESTION_MOVED
    };
    let Some(screen) = screen else {
        return Some(unseen);
    };
    if crate::session_chat_antigravity_permission::detect_antigravity_permission_picker(screen)
        .is_some()
    {
        return Some(ANTIGRAVITY_QUESTION_BEHIND_PERMISSION);
    }
    (!check.typing_write_in
        && !antigravity_question_panel_shows(check.at, check.of, &check.question, screen))
    .then_some(unseen)
}

/// Whether `message` is one of [`antigravity_question_key_refusal`]'s reasons.
fn is_antigravity_question_refusal(message: &str) -> bool {
    [
        ANTIGRAVITY_QUESTION_BEHIND_PERMISSION,
        ANTIGRAVITY_QUESTION_NOT_ON_SCREEN,
        ANTIGRAVITY_QUESTION_MOVED,
    ]
    .contains(&message)
}

const ANTIGRAVITY_QUESTION_BEHIND_PERMISSION: &str = "Antigravity is asking for permission on its screen, so the answer to its question was not sent. Answer both in the terminal.";
const ANTIGRAVITY_QUESTION_NOT_ON_SCREEN: &str = "Antigravity's question is not on screen at its first question, so the answer was not sent. Answer it in the terminal.";
const ANTIGRAVITY_QUESTION_MOVED: &str = "Antigravity's screen changed while your answer was being typed, so the rest was not sent. Finish it in the terminal.";

/// Types the answer to Antigravity's ask_question into its panel, or says why it was not typed.
///
/// CDXC:SessionChat 2026-11-29 WHY: The answer is digits typed into the question panel, and Antigravity's permission panel reads the same digits ("1" is "Yes, run command"). A command line holding `Question 1/1:` and `esc Skip` passed the first check, which looked for both anywhere on the screen, so the question's first option approved the command (the security review of #866). An answer is refused while a permission panel is on screen, and the question panel must be the live one at the bottom. The keys are waited for, not left on the queue: the queue's own check can stop them, and the card must then say "answer it in the terminal" instead of taking an answer that was never typed.
#[crate::one_copy]
pub(crate) async fn answer_antigravity_question(
    target: &SessionChatSendTarget,
    questions: &[SessionChatQuestion],
    selections: &[SessionChatQuestionSelection],
) -> Result<(), DomainStateError> {
    let check = |at: usize, typing_write_in: bool| AntigravityQuestionCheck {
        at,
        of: questions.len(),
        question: questions[at].question.clone(),
        typing_write_in,
    };
    let screen = capture_session_terminal_text(&target.zmx_name).await;
    if questions.is_empty() {
        return Ok(());
    }
    if let Some(reason) = antigravity_question_key_refusal(&check(0, false), screen.as_deref()) {
        return Err(DomainStateError {
            code: ANSWER_IN_TERMINAL,
            message: reason.to_string(),
        });
    }
    // Every group of keys behind a check of its own, after the wait that lets the panel draw
    // what the keys before it did.
    let mut steps = Vec::new();
    for (at, keys) in antigravity_ask_answer_keys_by_question(questions, selections)
        .into_iter()
        .enumerate()
    {
        for (index, group) in keys.groups.iter().enumerate() {
            if !steps.is_empty() {
                steps.push(SessionChatSendStep::SleepMs(SESSION_CHAT_QUESTION_STEP_MS));
            }
            let typing_write_in = keys.write_in_from.is_some_and(|from| index >= from);
            steps.push(SessionChatSendStep::VerifyAntigravityQuestion(check(
                at,
                typing_write_in,
            )));
            steps.extend(build_ask_answer_steps(std::slice::from_ref(group)));
        }
    }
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
