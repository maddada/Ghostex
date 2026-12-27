//! Family c's user actions: answering, moving between questions, the async question strip, and
//! the notices.
//!
//! Port of the question, notice and async-strip arms of the `action` switch in
//! `packages/shared/session-chat-controller/native-host.ts`. The TypeScript awaited each call; here
//! an action leaves a request behind and `crate::questions::events` finishes the work when the
//! answer arrives.

use ghostex_gx_protocol::snooze::SnoozeFor;
use serde_json::{json, Map, Value};

use crate::action::{ActionKind, UserAction};
use crate::effect::Effect;
use crate::questions::async_controller;
use crate::questions::drafts::{
    drafts_key, encode_drafts, notice_key, remaining_drafts, AnswerDrafts,
};
use crate::questions::gates;
use crate::questions::interactive::{is_answered, select_question_option};
use crate::questions::model::{InteractivePrompt, TerminalNotice};
use crate::questions::notice_state::{dismissed_notice_state, notice_dismiss_key};
use crate::questions::sync::sync;
use crate::questions::terminal_prompts::{
    terminal_notice_action_answer, terminal_notice_action_shortcut_eligible,
    terminal_notice_choice_answer,
};
use crate::state::{AnswerRequest, AsyncSubmit, ChatContext, ChatState};
use crate::wire::ChatRpcMethod;

/// Handles one action family c owns.
pub fn handle(state: &mut ChatState, action: &UserAction, context: &ChatContext) -> Vec<Effect> {
    let mut effects = sync(state);
    let prompt = InteractivePrompt::parse(state.session.prompt.as_ref());
    let notice = TerminalNotice::parse(state.session.terminal_notice.as_ref());
    match action.kind {
        ActionKind::DismissNotice => {
            effects.extend(dismiss_notice(state, notice.as_ref(), context));
        }
        ActionKind::SignInCode => {
            effects.extend(crate::questions::sign_in::send_code(state, action));
        }
        ActionKind::NoticePrimary | ActionKind::NoticeSecondary => {
            let primary = action.kind == ActionKind::NoticePrimary;
            if let Some(answer) = notice_answer(state, notice.as_ref(), primary) {
                effects.extend(answer_prompt(state, &answer));
            }
        }
        ActionKind::FormChoice | ActionKind::FormText | ActionKind::FormSend => {
            let id = action
                .param("form")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let question = action
                .param("question")
                .and_then(Value::as_u64)
                .unwrap_or(0) as usize;
            effects.extend(match action.kind {
                ActionKind::FormChoice => crate::questions::forms::pick(
                    state,
                    context,
                    &id,
                    question,
                    action
                        .param("choice")
                        .and_then(Value::as_u64)
                        .unwrap_or(u64::MAX) as usize,
                ),
                ActionKind::FormText => crate::questions::dictation::edited(
                    state,
                    &id,
                    crate::questions::forms::FormBox::Question(question),
                    action,
                ),
                _ => crate::questions::forms::send(state, context, &id),
            });
        }
        ActionKind::InlineAnswer => {
            let id = action
                .param("form")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let choice = action
                .param("choice")
                .and_then(Value::as_u64)
                .unwrap_or(u64::MAX) as usize;
            effects.extend(crate::questions::inline_answers::pick(
                state, context, &id, choice,
            ));
        }
        ActionKind::InlineAnswerChange => {
            let id = action
                .param("form")
                .and_then(Value::as_str)
                .unwrap_or_default();
            crate::questions::inline_answers::toggle_change(state, id);
        }
        ActionKind::InlineAnswerText => {
            let text = |key: &str| action.param(key).and_then(Value::as_str);
            effects.extend(crate::questions::inline_answers::answer_text(
                state,
                context,
                text("form"),
                text("tag"),
                text("text").unwrap_or_default(),
            ));
        }
        ActionKind::PreviousQuestion => {
            effects.extend(crate::questions::open_questions::previous(state, context));
        }
        ActionKind::JumpToQuestion => {
            let id = action
                .param("id")
                .and_then(Value::as_str)
                .unwrap_or_default();
            effects.extend(crate::questions::open_questions::jump_to_id(
                state, context, id,
            ));
        }
        ActionKind::QuestionListFilter => {
            let filter = action
                .param("filter")
                .and_then(Value::as_str)
                .unwrap_or_default();
            crate::questions::open_questions::pick_filter(state, filter);
        }
        ActionKind::QuestionListSearch => {
            let text = action
                .param("text")
                .and_then(Value::as_str)
                .unwrap_or_default();
            crate::questions::open_questions::search(state, text);
        }
        ActionKind::OpenResource => {
            let id = action
                .param("id")
                .and_then(Value::as_str)
                .unwrap_or_default();
            effects.extend(crate::questions::open_questions::open_resource(
                state, context, id,
            ));
        }
        ActionKind::CloseResource => crate::questions::resource_modal::close(state),
        ActionKind::GoToResource => {
            let id = action
                .param("id")
                .and_then(Value::as_str)
                .unwrap_or_default();
            effects.extend(crate::questions::resource_modal::go_to(state, context, id));
        }
        ActionKind::QuestionListMore => crate::questions::open_questions::more(state),
        ActionKind::QuestionListReset => crate::questions::open_questions::reset_pages(state),
        ActionKind::ExportPage => {
            let page_id = action
                .param("pageId")
                .and_then(Value::as_str)
                .unwrap_or_default();
            effects.extend(crate::questions::page_export::export(state, page_id));
        }
        ActionKind::ImportPageAnswers => {
            let text = action
                .param("text")
                .and_then(Value::as_str)
                .unwrap_or_default();
            effects.extend(crate::questions::page_import::import(state, text, false));
        }
        ActionKind::QuestionForLater => {
            let id = action
                .param("id")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let later = action
                .param("later")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            effects.extend(if later {
                crate::questions::later::set(state, id, true)
            } else {
                crate::extras::row_snooze::unsnooze(state, action, context.now_millis())
            });
        }
        ActionKind::SnoozeQuestion => {
            let length = SnoozeFor::from_params(&action.params).unwrap_or(SnoozeFor::Hours(1));
            effects.extend(crate::extras::row_snooze::snooze(
                state,
                &Value::Object(action.params.clone()),
                length,
                context.now_millis(),
            ));
        }
        ActionKind::CancelQuestion => {
            let id = action
                .param("id")
                .and_then(Value::as_str)
                .unwrap_or_default();
            effects.extend(crate::questions::later::cancel(state, id));
        }
        ActionKind::MarkQuestionAnswered => {
            let id = action
                .param("id")
                .and_then(Value::as_str)
                .unwrap_or_default();
            effects.extend(crate::questions::later::mark_answered(state, id));
        }
        ActionKind::QuestionsReply => {
            let field = |name: &str| {
                action
                    .param(name)
                    .and_then(Value::as_str)
                    .unwrap_or_default()
            };
            let raw_reply = action.param("reply").and_then(Value::as_str);
            effects.extend(crate::questions::later::reply(
                state,
                context,
                field("id"),
                field("text"),
                raw_reply,
            ));
        }
        // A page the desktop floated itself (page_card.rs): the core never saw it open.
        ActionKind::PageOpened => {
            let id = action
                .param("pageId")
                .and_then(Value::as_str)
                .unwrap_or_default();
            effects.extend(crate::questions::later::seen_on_open(state, id));
        }
        ActionKind::MarkPagesSeen => {
            let ids: Vec<&str> = action
                .param("ids")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            effects.extend(crate::questions::later::mark_seen(state, &ids).0);
        }
        ActionKind::PageStar => {
            let id = action
                .param("id")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let starred = action
                .param("starred")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            effects.extend(crate::questions::later::star(state, id, starred));
        }
        ActionKind::QuestionRemove => {
            let id = action
                .param("id")
                .and_then(Value::as_str)
                .unwrap_or_default();
            effects.extend(crate::questions::later::remove(state, id));
        }
        ActionKind::QuestionRestore => {
            let id = action
                .param("id")
                .and_then(Value::as_str)
                .unwrap_or_default();
            effects.extend(crate::questions::later::restore(state, id, None));
        }
        ActionKind::FormNotes => {
            let id = action
                .param("form")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let slot = crate::questions::forms::FormBox::Notes;
            effects.extend(crate::questions::dictation::edited(state, id, slot, action));
        }
        ActionKind::InsertDictation => {
            effects.extend(crate::questions::dictation::insert(state, action));
        }
        ActionKind::FormToggle => {
            let id = action
                .param("form")
                .and_then(Value::as_str)
                .unwrap_or_default();
            crate::questions::forms::toggle(state, id);
        }
        ActionKind::Answer => {
            if let Some(answer) = action.param("answer").filter(|value| value.is_object()) {
                let answer = answer.clone();
                // Retry on a failed message's card goes through its notice: remembered, so a
                // second failure leads with Fix it (`composer/delivery_card.rs`).
                if answer.get("actionId").and_then(Value::as_str) == Some("retrySend") {
                    if let Some(prompt_id) = notice
                        .as_ref()
                        .and_then(crate::composer::delivery_card::send_failure_prompt_id)
                        .map(str::to_string)
                    {
                        crate::composer::delivery_card::note_retry(state, &prompt_id);
                    }
                }
                effects.extend(answer_prompt(state, &answer));
            }
        }
        ActionKind::QuestionText => {
            effects.extend(question_text(
                state,
                action.param("text").and_then(Value::as_str).unwrap_or(""),
            ));
        }
        ActionKind::QuestionBack => question_back(state),
        ActionKind::QuestionOption | ActionKind::QuestionNext => {
            let index = action.param("index").and_then(Value::as_u64);
            effects.extend(question_step(
                state,
                prompt.as_ref(),
                if action.kind == ActionKind::QuestionOption {
                    index
                } else {
                    None
                },
                action.kind == ActionKind::QuestionOption,
            ));
        }
        ActionKind::QuestionCancel => effects.extend(question_cancel(state)),
        ActionKind::AsyncQuestionToggle => {
            async_controller::toggle(&mut state.questions.async_questions);
        }
        ActionKind::AsyncQuestionNavigate => {
            let projection = async_projection(state, prompt.as_ref(), notice.as_ref());
            let previous = action.param("direction").and_then(Value::as_str) == Some("previous");
            let key = if previous {
                projection.previous_key
            } else {
                projection.next_key
            };
            async_controller::navigate(&mut state.questions.async_questions, key.as_deref());
        }
        ActionKind::AsyncQuestionText => {
            if let Some(key) = action.param("key").and_then(Value::as_str) {
                let text = action.param("text").and_then(Value::as_str).unwrap_or("");
                let session_key = state.identity.session_key.clone();
                effects.extend(async_controller::edit(
                    &mut state.questions.async_questions,
                    &session_key,
                    key,
                    text,
                ));
                // `save()` publishes at once and chains its write without awaiting it.
                state.core.effects_not_awaited = true;
            }
        }
        // The host is still saving pasted pictures, so Send waits instead of leaving them out.
        ActionKind::AsyncQuestionImagesPending => async_controller::images_pending(
            &mut state.questions.async_questions,
            action.param("pending") == Some(&Value::Bool(true)),
        ),
        ActionKind::AsyncQuestionOption => {
            let projection = async_projection(state, prompt.as_ref(), notice.as_ref());
            let key = action.param("key").and_then(Value::as_str).unwrap_or("");
            // `options[command.index]`: an index that is absent, negative or past the end reads
            // `undefined` in the TypeScript and the arm does nothing.
            //
            // CDXC:SessionChat 2026-09-22 WHY:
            // The narrowing used to be `as u32` with a `0` default, so an index of 4294967296
            // WRAPPED to 0, passed the length test below and answered the question with the first
            // option on the user's behalf. The bound is checked before the cast now.
            let index = action
                .param("index")
                .and_then(Value::as_u64)
                .and_then(|value| u32::try_from(value).ok());
            let offered = index.is_some_and(|index| {
                projection.question.as_ref().is_some_and(|question| {
                    question.key == key
                        && question
                            .options
                            .as_ref()
                            .is_some_and(|options| (index as usize) < options.len())
                })
            });
            if let (false, true, Some(index)) = (projection.disabled, offered, index) {
                let session_key = state.identity.session_key.clone();
                effects.extend(async_controller::select(
                    &mut state.questions.async_questions,
                    &session_key,
                    key,
                    index,
                ));
                state.core.effects_not_awaited = true;
                // The Send when you pick an answer setting (see `forms::pick`): a strip holding
                // one question sends the option on the click that picked it.
                if state.core.send_on_pick_enabled && projection.count == 1 {
                    let before_send = effects.len();
                    effects.extend(async_submit(state, prompt.as_ref(), notice.as_ref(), false));
                    if effects.len() > before_send {
                        state.core.request_publish();
                    }
                }
            }
        }
        ActionKind::AsyncQuestionSend | ActionKind::AsyncQuestionSkip => {
            let skip = action.kind == ActionKind::AsyncQuestionSkip;
            let before = effects.len();
            effects.extend(async_submit(state, prompt.as_ref(), notice.as_ref(), skip));
            // `submit()` sets `submitting` and calls `changed()` BEFORE it awaits the delivery, so
            // the controls lock on the gesture's own turn and the arm publishes again when the
            // retire write lands.
            if effects.len() > before {
                state.core.request_publish();
            }
        }
        _ => {}
    }
    crate::questions::sync::refresh_gates(state);
    crate::questions::unreachable_retry::stamp_answer_send(state, context, &mut effects);
    effects
}

/// The strip as it stands right now, which is what the navigate and option arms read.
fn async_projection(
    state: &ChatState,
    prompt: Option<&InteractivePrompt>,
    notice: Option<&TerminalNotice>,
) -> crate::document::AsyncQuestions {
    async_controller::project(
        &state.questions.async_questions,
        &state.messages.composed,
        gates::async_questions_can_send(state, prompt, notice),
        gates::working(state),
        &state.session.retired_async_question_ids,
    )
}

/// Closes the session's notice when it stands for the failed message `prompt_id`, which its card
/// under the message replaced (`composer/delivery_card.rs`).
pub fn dismiss_send_failure(
    state: &mut ChatState,
    context: &ChatContext,
    prompt_id: &str,
) -> Vec<Effect> {
    let notice = TerminalNotice::parse(state.session.terminal_notice.as_ref());
    let stands_for = notice
        .as_ref()
        .and_then(crate::composer::delivery_card::send_failure_prompt_id)
        .is_some_and(|id| !id.is_empty() && id == prompt_id);
    if !stands_for {
        return Vec::new();
    }
    dismiss_notice(state, notice.as_ref(), context)
}

fn is_unacknowledged_pool_wait(notice: &TerminalNotice) -> bool {
    notice.kind == "usageLimit"
        && notice.account_wait.as_ref().is_some_and(|wait| {
            wait.get("provider").and_then(Value::as_str).is_some()
                && wait.get("mode").and_then(Value::as_str).is_none()
                && wait.get("acknowledgedAt").and_then(Value::as_str).is_none()
        })
}

/// Closing a notice that only describes a state. A notice with a picker or a dialog has to be
/// answered instead, so the button does nothing there, unless an answer on it was refused or it is
/// an unacknowledged every-account-full usage-limit wait (Q4472).
fn dismiss_notice(
    state: &mut ChatState,
    notice: Option<&TerminalNotice>,
    context: &ChatContext,
) -> Vec<Effect> {
    let Some(notice) = notice else {
        return Vec::new();
    };
    let answerable =
        notice.choices.as_ref().is_some_and(|rows| !rows.is_empty()) || notice.dialog.is_some();
    let pool_wait = is_unacknowledged_pool_wait(notice);
    // CDXC:SessionChat 2026-11-07 WHY: a card whose answer gxserver refused ("Codex's dialog changed", GitHub #458) could be neither answered nor closed, and it covered the chat until the agent's screen moved on. Once a pick on it was refused (the card shows why), its Dismiss closes it like any notice and it stops holding the composer, as a refused plain picker already does in `answer_settled`; gxserver still refuses a message the agent's screen cannot take.
    let refused = state.questions.notice_error.is_some();
    if answerable && !refused && !pool_wait {
        return Vec::new();
    }
    if answerable {
        state.questions.retired_notice_key = notice_dismiss_key(Some(notice));
    }
    // Giving the keyboard back from a pass-through card hides that one detection only: the
    // dismissal cooldown would hide the agent's next picker with the same title too.
    if notice.passthrough {
        state.questions.released_notice_key = notice_dismiss_key(Some(notice));
        return Vec::new();
    }
    let dismissed = dismissed_notice_state(notice, context.now_millis());
    let value = serde_json::to_string(&dismissed).ok();
    state.questions.dismissed_notice = Some(dismissed);
    let mut effects = vec![Effect::WriteStorage {
        key: notice_key(&state.identity.session_key),
        value,
        durable: true,
    }];
    // Closing a failed send's card deals with it, on every client, so gxserver hears of it: the
    // sidebar's dot and the notification go too (server/src/session_chat_send_failure.rs).
    if notice.send_failure.is_some() {
        effects.extend(answer_prompt(
            state,
            &serde_json::json!({ "kind": "restartAgent", "actionId": "dismissSendFailure" }),
        ));
    }
    // "Custom flags ignored" stays dismissed for the agent, in every chat and on every client
    // (server/src/acp/ignored_flags.rs).
    if notice.kind == "nonCliIgnoredCommand" {
        effects.extend(answer_prompt(
            state,
            &serde_json::json!({ "kind": "restartAgent", "actionId": "dismissIgnoredFlags" }),
        ));
    }
    // One of a Native agent's own notices (an MCP server that did not start, a chat that started
    // read-only): gxserver hears of it so the next one behind it shows
    // (server/src/acp/driver_codex_notices.rs).
    if notice.kind == "agentNote" {
        effects.extend(answer_prompt(
            state,
            &serde_json::json!({
                "kind": "restartAgent",
                "actionId": "dismissAgentNote",
                "noticeDetectedAt": notice.detected_at,
            }),
        ));
    }
    // Dismissing a quota-blocked card (Q4461) dismisses the sidebar red dot on gxserver without
    // arming auto-resume. While already in `quotaWaiting`, Dismiss only hides the card locally
    // (Stop cancels the wait).
    if notice.kind == "usageLimit"
        && notice
            .quota_wait
            .as_ref()
            .and_then(|w| w.get("mode"))
            .and_then(Value::as_str)
            == Some("quotaBlocked")
    {
        effects.extend(answer_prompt(
            state,
            &serde_json::json!({ "kind": "restartAgent", "actionId": "dismissUsageLimit" }),
        ));
    }
    // Dismissing an unacknowledged pool-exhausted limit card (Q4472) clears the red sidebar dot
    // into the calm amber waiting clock on gxserver while keeping automatic resume at reset active.
    if pool_wait {
        effects.extend(answer_prompt(
            state,
            &serde_json::json!({ "kind": "acknowledgeLimitWait" }),
        ));
    }
    effects
}

/// What the notice card's primary or secondary button sends.
fn notice_answer(
    state: &ChatState,
    notice: Option<&TerminalNotice>,
    primary: bool,
) -> Option<Value> {
    if !gates::notice_visible(state) {
        return None;
    }
    let notice = notice?;
    let choices = notice.visible_choices();
    let position = if primary {
        notice.primary_choice_position()
    } else {
        notice.secondary_choice_position(state.session.agent.as_deref())
    };
    match position.and_then(|position| choices.get(position)) {
        Some(choice) => Some(terminal_notice_choice_answer(Some(notice), choice.index)),
        None if primary => notice
            .actions
            .iter()
            .flatten()
            .filter(|action| terminal_notice_action_shortcut_eligible(action))
            .find_map(|action| terminal_notice_action_answer(notice, action)),
        None => None,
    }
}

/// Sends a key or search text to an open picker or pass-through screen without holding the card.
/// gxserver types the difference between the search the agent shows and the one asked for, so
/// search text goes one request at a time and only the newest waiting text follows.
pub(crate) fn send_navigation(state: &mut ChatState, answer: &Value) -> Vec<Effect> {
    let query = answer.get("pickerQuery").is_some();
    if query && state.questions.picker_query_request.is_some() {
        state.questions.pending_picker_query = Some(answer.clone());
        return Vec::new();
    }
    let request_id = allocate(state);
    if query {
        state.questions.picker_query_request = Some(request_id);
    } else {
        state.questions.picker_requests.push(request_id);
    }
    state.questions.notice_error = None;
    vec![Effect::SendRpc {
        request_id,
        method: ChatRpcMethod::AnswerSessionChatPrompt,
        params: Box::new(with_identity(state, answer.clone())),
    }]
}

/// Sends one answer, whatever asked for it.
fn answer_prompt(state: &mut ChatState, answer: &Value) -> Vec<Effect> {
    if crate::questions::terminal_picker::is_navigation_answer(answer) {
        return send_navigation(state, answer);
    }
    if let Some(command) = crate::questions::sign_in::terminal_command(state, answer) {
        return vec![Effect::HostAction {
            action: "runInTerminal".to_string(),
            params: Box::new(serde_json::json!({ "command": command })),
        }];
    }
    if state.questions.answering
        || crate::questions::pending_approval::holds_notice(state)
        || crate::questions::pending_approval::holds_prompt(state)
    {
        return Vec::new();
    }
    let kind = answer
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    state.questions.answering = true;
    state.questions.notice_error = None;
    state.questions.settled_approval = None;
    state.questions.pending_approval =
        crate::questions::pending_approval::begin(state, &kind, answer);
    // CDXC:SessionChat 2026-09-16 DECISION: User: picking an option is optimistic: the card disappears at once while the answer is sent in the background; it only comes back, with its failure line, when the daemon proves the answer did not land.
    // A picker answer hides the card at once: gxserver keeps reporting the detection until the
    // agent's screen catches up, and the user has already chosen.
    if kind == "terminalChoice"
        || (kind == "terminalDialog"
            && (answer.get("choiceIndex").is_some_and(Value::is_number)
                || answer.get("pickerRow").is_some()
                || closes_dialog(answer)))
        || (kind == "restartAgent"
            && matches!(
                answer.get("actionId").and_then(Value::as_str),
                // "I've verified, continue" on Antigravity's verify card: the message is on its
                // way, and gxserver keeps the card until Antigravity's next step lands.
                Some("dismissUsageLimit" | "neverShowIgnoredFlags" | "continueAfterVerification")
            ))
    {
        state.questions.answered_notice_key = state.questions.active_notice_key.clone();
    }
    if kind == "question" {
        crate::questions::model_switch::note_answer(state);
    }
    let restore_dismissed =
        matches!(kind.as_str(), "question" | "approval").then(|| dismiss_answered_prompt(state));
    let answer = with_shown_approval(state, &kind, answer);
    let request_id = allocate(state);
    state.questions.answer_request = Some(AnswerRequest {
        request_id,
        prompt_key: state.questions.prompt_key.clone(),
        notice_key: state.questions.active_notice_key.clone(),
        answer_kind: kind,
        submitted: AnswerDrafts::new(),
        content_key: None,
        restore_dismissed,
        params: Value::Null,
        retry: Default::default(),
    });
    vec![Effect::SendRpc {
        request_id,
        method: ChatRpcMethod::AnswerSessionChatPrompt,
        params: Box::new(with_identity(state, answer.clone())),
    }]
}

/// CDXC:SessionChat 2026-10-06 DECISION: User: "I don't want to see the question asking component which I already answered appear again after I sent the answer needlessly. It looks wrong." The question or approval card hides the moment its answer goes out, not when gxserver's reply lands (on Windows it reads the terminal first, so the busy card stayed up for half a second), and the answered prompt stays hidden while gxserver keeps reporting it or a stale read re-reports it. Only a different prompt, or the same question from a new asking call (another `toolUseId`), shows the card again; a refused answer brings this card back with its error.
///
/// Returns the dismissal it replaced, for the refusal to put back.
fn dismiss_answered_prompt(state: &mut ChatState) -> (Option<String>, Option<String>) {
    let tool_use_id = InteractivePrompt::parse(state.session.prompt.as_ref())
        .and_then(|prompt| prompt.tool_use_id().map(str::to_string));
    let questions = &mut state.questions;
    let previous = (
        questions.dismissed_prompt.take(),
        questions.dismissed_tool_use_id.take(),
    );
    questions.dismissed_prompt = questions.prompt_key.clone();
    questions.dismissed_tool_use_id = tool_use_id;
    previous
}

/// CDXC:SessionChat 2026-09-30 DECISION: User: clicking Close on a card like the side question card closes it instantly (optimistic), for every similar card in the chat. A dialog's Close and the side question's Fork both shut the dialog on the agent's screen, so they hide the card at once like a picked row; keys that only move inside a dialog keep it up.
pub(crate) fn closes_dialog(answer: &Value) -> bool {
    matches!(
        answer.get("dialogAction").and_then(Value::as_str),
        Some("cancel" | "fork")
    )
}

/// Typing into the card's free-text row.
fn question_text(state: &mut ChatState, text: &str) -> Vec<Effect> {
    let questions = &mut state.questions;
    if questions.answering
        || questions.question_transition
        || questions.question_drafts_loading
        || questions
            .question_drafts
            .get(questions.question_index)
            .is_none()
    {
        return Vec::new();
    }
    let index = questions.question_index;
    questions.question_drafts[index].other = text.to_string();
    // `publish(chat)` before the write: the card is module state, so the typed character shows on
    // this turn and the arm publishes again when the write answers.
    state.core.request_publish();
    write_card_drafts(state, false)
}

/// Stepping back through the set. The saved answers stay, so stepping forward again shows them.
fn question_back(state: &mut ChatState) {
    let questions = &mut state.questions;
    if questions.answering || questions.question_transition || questions.question_drafts_loading {
        return;
    }
    questions.question_index = questions.question_index.saturating_sub(1);
}

/// Picking an option, or pressing Next or Send answer.
fn question_step(
    state: &mut ChatState,
    prompt: Option<&InteractivePrompt>,
    option_index: Option<u64>,
    is_option: bool,
) -> Vec<Effect> {
    let Some(prompt) = prompt.filter(|prompt| prompt.is_question()) else {
        return Vec::new();
    };
    {
        let questions = &state.questions;
        if questions.answering || questions.question_transition || questions.question_drafts_loading
        {
            return Vec::new();
        }
    }
    let index = state.questions.question_index;
    let Some(question) = prompt.questions().get(index).cloned() else {
        return Vec::new();
    };
    if is_option {
        let Some(option_index) = option_index else {
            return Vec::new();
        };
        if question.options.get(option_index as usize).is_none() {
            return Vec::new();
        }
        state.questions.question_drafts = select_question_option(
            &state.questions.question_drafts,
            index,
            question.multi_select,
            option_index as u32,
        );
        state.questions.question_transition = true;
        // `questionTransition = true; publish(chat)` before the write locks the card at once.
        state.core.request_publish();
        // A multi-select question stays put: the write lands and the card waits for more picks.
        return write_card_drafts(state, !question.multi_select);
    }
    advance(state, prompt)
}

/// Moves to the next question, or sends the whole set when this was the last one.
pub(crate) fn advance(state: &mut ChatState, prompt: &InteractivePrompt) -> Vec<Effect> {
    let count = prompt.questions().len();
    if state.questions.question_index + 1 < count {
        state.questions.question_index += 1;
        return Vec::new();
    }
    if !state
        .questions
        .question_drafts
        .iter()
        .any(|draft| is_answered(Some(draft)))
    {
        return Vec::new();
    }
    let drafts = state.questions.question_drafts.clone();
    let selections: Vec<Value> = drafts
        .iter()
        .map(|draft| {
            let mut selection = Map::new();
            selection.insert("indices".to_string(), json!(draft.indices));
            let other = draft.other.trim();
            if !other.is_empty() {
                selection.insert("other".to_string(), json!(other));
            }
            Value::Object(selection)
        })
        .collect();
    crate::questions::model_switch::note_answer(state);
    state.questions.answering = true;
    // `answering = true; publish(chat)` before the answer goes out.
    state.core.request_publish();
    let restore_dismissed = Some(dismiss_answered_prompt(state));
    let request_id = allocate(state);
    state.questions.answer_request = Some(AnswerRequest {
        request_id,
        prompt_key: state.questions.prompt_key.clone(),
        notice_key: None,
        answer_kind: "question".to_string(),
        submitted: indexed_drafts(&drafts),
        content_key: state.questions.question_content_key.clone(),
        restore_dismissed,
        params: Value::Null,
        retry: Default::default(),
    });
    vec![Effect::SendRpc {
        request_id,
        method: ChatRpcMethod::AnswerSessionChatPrompt,
        params: Box::new(with_identity(
            state,
            json!({ "kind": "question", "selections": selections }),
        )),
    }]
}

/// Closing the card without answering, which also stops the agent waiting for it.
fn question_cancel(state: &mut ChatState) -> Vec<Effect> {
    {
        let questions = &state.questions;
        if questions.answering || questions.question_transition || questions.question_drafts_loading
        {
            return Vec::new();
        }
    }
    dismiss_answered_prompt(state);
    let mut effects = Vec::new();
    if let Some(content_key) = state.questions.question_content_key.clone() {
        effects.push(clear_card_drafts(state, &content_key));
    }
    let request_id = allocate(state);
    state.questions.cancel_request = Some(request_id);
    effects.push(Effect::SendRpc {
        request_id,
        method: ChatRpcMethod::InterruptSessionChat,
        params: Box::new(with_identity(state, Value::Object(Map::new()))),
    });
    effects
}

/// Writes every draft of the open card, keyed by question index the way `questionWrite` does.
fn write_card_drafts(state: &mut ChatState, advance_after: bool) -> Vec<Effect> {
    let Some(content_key) = state.questions.question_content_key.clone() else {
        return Vec::new();
    };
    let drafts = indexed_drafts(&state.questions.question_drafts);
    state.questions.draft_write_content_key = Some(content_key.clone());
    state.questions.advance_after_write = advance_after;
    vec![Effect::WriteStorage {
        key: drafts_key(&state.identity.session_key, &content_key),
        value: encode_drafts(&drafts),
        durable: true,
    }]
}

/// Drops the saved answers this card no longer needs, which is what `questionClear` does.
pub(crate) fn clear_card_drafts(state: &ChatState, content_key: &str) -> Effect {
    let submitted = indexed_drafts(&state.questions.question_drafts);
    let remaining = remaining_drafts(&submitted, &submitted);
    Effect::WriteStorage {
        key: drafts_key(&state.identity.session_key, content_key),
        value: encode_drafts(&remaining),
        durable: true,
    }
}

/// `Object.fromEntries(drafts.map((draft, index) => [index, draft]))`.
pub(crate) fn indexed_drafts(drafts: &[crate::document::QuestionDraft]) -> AnswerDrafts {
    drafts
        .iter()
        .enumerate()
        .map(|(index, draft)| (index.to_string(), draft.clone()))
        .collect()
}

/// Sending or skipping the async question on screen.
fn async_submit(
    state: &mut ChatState,
    prompt: Option<&InteractivePrompt>,
    notice: Option<&TerminalNotice>,
    skip: bool,
) -> Vec<Effect> {
    let can_send = gates::async_questions_can_send(state, prompt, notice);
    let retired = state.session.retired_async_question_ids.clone();
    let Some((key, answer)) = async_controller::submission(
        &state.questions.async_questions,
        &state.messages.composed,
        can_send,
        skip,
        &retired,
    ) else {
        return Vec::new();
    };
    let mut submitted = AnswerDrafts::new();
    if let Some(draft) = state.questions.async_questions.drafts.get(&key) {
        submitted.insert(key.clone(), draft.clone());
    }
    async_controller::begin_submit(&mut state.questions.async_questions);
    let request_id = allocate(state);
    state.questions.async_questions.submit = Some(AsyncSubmit {
        request_id,
        key: key.clone(),
        skip,
        submitted,
    });
    let params = if skip {
        json!({ "kind": "dismissAsyncQuestion", "questionId": key })
    } else {
        json!({ "kind": "asyncQuestion", "questionId": key, "text": answer })
    };
    vec![Effect::SendRpc {
        request_id,
        method: ChatRpcMethod::AnswerSessionChatPrompt,
        params: Box::new(with_identity(state, params)),
    }]
}

/// The approval card's Allow and Deny, naming the approval it showed (its tool and summary), so
/// gxserver refuses it when the session asks for something else by then (CDXC:SessionChat
/// 2026-11-05 and, for OMP's Deny, 2026-11-25 in server/src/session_chat_send/answer_http.rs). A
/// notice's key action (which names its notice) goes as it is.
fn with_shown_approval(state: &ChatState, kind: &str, answer: &Value) -> Value {
    let mut answer = answer.clone();
    if kind != "approval" || answer.get("noticeDetectedAt").is_some() {
        return answer;
    }
    let Some(prompt) = state
        .session
        .prompt
        .as_ref()
        .filter(|prompt| prompt.get("kind").and_then(Value::as_str) == Some("approval"))
    else {
        return answer;
    };
    answer["promptTool"] = prompt.get("tool").cloned().unwrap_or(Value::Null);
    if let Some(summary) = prompt.get("summary").filter(|summary| summary.is_string()) {
        answer["promptSummary"] = summary.clone();
    }
    answer
}

/// Every gxserver call carries the session it is about.
fn with_identity(state: &ChatState, params: Value) -> Value {
    let mut object = match params {
        Value::Object(object) => object,
        _ => Map::new(),
    };
    // The asking call the card showed, so gxserver refuses an answer meant for a prompt that has
    // since been replaced (OpenCode's prompts, Connectors cards; CDXC:SessionChat 2026-11-05 in
    // server/src/session_chat_send/answer_http.rs). It used to ride only OpenCode's answers, so a late
    // answer to one Connectors card approved the card that replaced it.
    if let Some(id) = state
        .session
        .prompt
        .as_ref()
        .and_then(|p| p.get("toolUseId"))
        .and_then(Value::as_str)
    {
        object.entry("toolUseId").or_insert_with(|| json!(id));
    }
    object.insert(
        "projectId".to_string(),
        json!(state.identity.project_id.clone()),
    );
    object.insert(
        "sessionId".to_string(),
        json!(state.identity.session_id.clone()),
    );
    Value::Object(object)
}

/// The next request id, from the core's one allocator.
fn allocate(state: &mut ChatState) -> u64 {
    state.core.allocate_request_id()
}
