//! The card a chat shows when a safety check stopped Claude, which asks the user how to go on.
//!
//! CDXC:SessionChat 2026-12-24 DECISION:
//! User (Q2705, T3 Code comparison page, "Ask first"): "show blocked notice on this please whenever shown (red dot on session and notification about this so user doesn't forget to continue it, but i know for a fact ppl dont want to just continue with 4.8 so this is a must have)". When a safety check stops Claude, the chat waits and asks before another model carries on, and it counts as blocked until the user answers. Only the user answers it: no coordinator, agent or Autopilot picks a model for them. It is on for everyone who has not chosen in Claude Code itself: a `switchModelsOnFlag` in the account's or the folder's Claude settings wins, as CDXC:AgentProviders 2026-11-17 in server/src/agents/claude_idle_compaction.rs asks.
//!
//! CDXC:SessionChat 2026-12-24 WHY:
//! Claude Code asks only with `switchModelsOnFlag: false`, and over its stream only a client that names [`DIALOG_KIND`] in `supportedDialogKinds` when it starts; any other client gets the refusal as the end of the turn. It withdraws a question after five minutes unless `dialogExpiry` is `never`. A subagent never asks: it stops with an error and its parent goes on.
//! SEE-ALSO: take_back.rs and handover.rs beside this (what goes back into the box, and Continue in a new chat: Q2708, Q2713, Q2714, Q2724, Q2725), server/src/acp/driver_claude/ (asks and answers), server/src/session_approval.rs (the red dot), server/src/server/autopilot_answers.rs, server/src/session_chat_send/answer_http.rs, server/src/session_chat_claude_model_change.rs (the note when a switch still happened).

pub(crate) mod handover;
pub(crate) mod take_back;

use std::fs;
use std::path::{Path, PathBuf};

use ghostex_gx_chat_core::transcript::noise::shown_model_name;
use serde_json::{json, Map, Value};

use crate::acp::spec::{
    account_wrapper_width, split_leading_env_assignments, tokenize_cli_command, AcpAccountWrapper,
    AcpLaunchProfile,
};
use crate::domain::DomainStateError;
use crate::session_chat_interactive::{
    parse_stored_session_chat_prompt, SessionChatInteractivePrompt,
};
use crate::session_chat_rewind::StoppedPart;

/// Claude Code's name for the question.
pub(crate) const DIALOG_KIND: &str = "refusal_fallback_prompt";

/// What a card's `toolUseId` starts with; Claude's own request id follows.
/// SEE-ALSO: `MODEL_SWITCH_PREFIX` in packages/gx-chat-core/src/questions/model_switch.rs.
const TOOL_USE_PREFIX: &str = ghostex_gx_chat_core::questions::model_switch::TOOL_USE_PREFIX;

const SWITCH_SETTING: &str = "switchModelsOnFlag";

/// One way out the card offers. An answer names it by its place in the card shown then, and the
/// words there say which one it is ([`Choice::of_label`]), so another way out is a new variant with
/// its words here, a place in [`Stage::choices`] and what it does in `take_back::answer`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Choice {
    /// A summary of the chat waits in a new chat's box (handover.rs).
    NewChat,
    UseOther,
    /// The summary once more.
    TryAgain,
    /// A new chat without a summary.
    EmptyChat,
}

const USE: &str = "Use ";

impl Choice {
    fn label(self, to: &str) -> String {
        match self {
            Self::NewChat => "Continue in a new chat".to_string(),
            Self::UseOther => format!("{USE}{to}"),
            Self::TryAgain => "Try again".to_string(),
            Self::EmptyChat => "Open an empty chat".to_string(),
        }
    }

    fn of_label(label: &str) -> Option<Self> {
        [Self::NewChat, Self::TryAgain, Self::EmptyChat]
            .into_iter()
            .find(|choice| choice.label("") == label)
            .or_else(|| label.starts_with(USE).then_some(Self::UseOther))
    }
}

/// Where the card is after the user chose to continue in a new chat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stage {
    /// The summary is being written: nothing to answer, and the chat is not blocked.
    Writing,
    /// A safety check stopped the summary too.
    SummaryStopped,
    SummaryFailed,
}

impl Stage {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Writing => "writing",
            Self::SummaryStopped => "summaryStopped",
            Self::SummaryFailed => "summaryFailed",
        }
    }

    pub(crate) fn from_name(name: &str) -> Option<Self> {
        [Self::Writing, Self::SummaryStopped, Self::SummaryFailed]
            .into_iter()
            .find(|stage| stage.name() == name)
    }

    fn words(self) -> (&'static str, &'static str) {
        match self {
            Self::Writing => (
                "Writing the summary…",
                "A new chat opens when it is ready. This can take a few minutes.",
            ),
            Self::SummaryStopped => (
                "The summary was stopped too",
                "A safety check stopped it as well. Try again, or open a new chat with an empty box.",
            ),
            Self::SummaryFailed => (
                "The summary didn't work",
                "Try again, or open a new chat with an empty box.",
            ),
        }
    }

    /// Use another model keeps its place, so a click that crosses a new stage never picks it for
    /// another button.
    fn choices(self) -> &'static [Choice] {
        match self {
            Self::Writing => &[],
            Self::SummaryStopped | Self::SummaryFailed => {
                &[Choice::TryAgain, Choice::UseOther, Choice::EmptyChat]
            }
        }
    }
}

/// The model the card offers, kept in its input for a later stage.
const TO: &str = "carryOnWith";

fn card(header: &str, question: &str, choices: &[Choice], to: &str) -> Value {
    let mut asked = json!({
        "header": header,
        "question": question,
        "multiSelect": false,
        "allowCustom": false,
        "options": choices
            .iter()
            .map(|choice| json!({ "label": choice.label(to) }))
            .collect::<Vec<_>>(),
    });
    if !choices.is_empty() {
        // The main button.
        asked["recommended"] = json!(0);
    }
    json!({ "questions": [asked], TO: to })
}

/// Marks one writing stage, so a host's own time limit ends only the one it was set for.
const WRITING: &str = "writing";

/// The card `input` at `stage`.
pub(crate) fn at_stage(input: &Value, stage: Stage) -> Option<Value> {
    let (header, question) = stage.words();
    let mut staged = card(header, question, stage.choices(), input.get(TO)?.as_str()?);
    if stage == Stage::Writing {
        staged[WRITING] = json!(uuid::Uuid::new_v4().to_string());
    }
    Some(staged)
}

/// Which writing stage the card `input` is in, while it is in one.
pub(crate) fn writing(input: &Value) -> Option<&str> {
    input.get(WRITING)?.as_str()
}

/// The answer that picks nothing: the turn ends there.
///
/// CDXC:SessionChat 2026-12-24 WHY:
/// Tried on Claude Code 2.1.358: Claude's `edit_prompt` answer leaves the stopped message in the conversation, and the next message is stopped too. After this one Claude leaves it out by itself, but only when no tool ran before the stop, so Ghostex takes it out (take_back.rs).
pub(crate) fn cancelled() -> Value {
    json!({ "behavior": "cancelled" })
}

/// The card for Claude's question, as the `AskUserQuestion` input the driver keeps, or `None` when
/// the payload names no model to carry on with. `again` says this chat was stopped before, `part`
/// is what Ghostex takes back.
pub(crate) fn card_input(
    payload: &Value,
    again: bool,
    part: Option<&StoppedPart>,
) -> Option<Value> {
    let name = |key: &str| {
        let name = shown_model_name(payload.get(key)?.as_str()?);
        (!name.is_empty()).then_some(name)
    };
    let to = name("fallbackModel")?;
    let from = name("originalModel").unwrap_or_else(|| "Claude".to_string());
    let (header, question) = if again {
        (
            format!("{from} was stopped again"),
            "Something earlier in this chat may be the reason. A new chat starts without it.",
        )
    } else {
        (
            format!("A safety check stopped {from}"),
            match part {
                Some(StoppedPart::Message { .. }) => "Your message is back in the chat box. Change it and send it again, or choose another way.",
                Some(StoppedPart::LastStep) => "The last step was taken back. Everything before it is still there.",
                None => "This can happen with harmless work. Send a new message, or choose another way.",
            },
        )
    };
    Some(card(
        &header,
        question,
        &[Choice::NewChat, Choice::UseOther],
        &to,
    ))
}

pub(crate) fn tool_use_id(request_id: &str) -> String {
    format!("{TOOL_USE_PREFIX}{request_id}")
}

pub(crate) fn is_model_switch_id(tool_use_id: Option<&str>) -> bool {
    ghostex_gx_chat_core::questions::model_switch::is_model_switch(tool_use_id)
}

/// Whether the stored card is this question.
pub(crate) fn is_model_switch_question(prompt: &SessionChatInteractivePrompt) -> bool {
    matches!(prompt, SessionChatInteractivePrompt::Question { .. })
        && is_model_switch_id(prompt.tool_use_id())
}

/// Whether the stored card is this question and has something to answer: not while the summary is
/// being written.
pub(crate) fn waits_for_user(prompt: &SessionChatInteractivePrompt) -> bool {
    is_model_switch_question(prompt)
        && matches!(
            prompt,
            SessionChatInteractivePrompt::Question { questions, .. }
                if questions.iter().any(|question| !question.options.is_empty())
        )
}

/// Whether the card `session` shows only says that the summary is being written.
pub(crate) fn writes_summary(session: &Value) -> bool {
    stored_card(session).is_some_and(|prompt| !waits_for_user(&prompt))
}

fn stored_card(session: &Value) -> Option<SessionChatInteractivePrompt> {
    crate::agents::session_chat_prompt_setting(session)
        .and_then(|stored| parse_stored_session_chat_prompt(&stored))
        .filter(is_model_switch_question)
}

/// The card's id while it is the one `session` shows.
pub(crate) fn open_card(session: &Value) -> Option<String> {
    stored_card(session)?.tool_use_id().map(str::to_string)
}

/// The title of the card open in `session`, while it waits for the user.
pub(crate) fn open_card_title(session: &Value) -> Option<String> {
    let prompt = stored_card(session)?;
    card_title(&prompt).map(str::to_string)
}

/// The card's title, for a line that names what waits.
pub(crate) fn card_title(prompt: &SessionChatInteractivePrompt) -> Option<&str> {
    match prompt {
        SessionChatInteractivePrompt::Question { questions, .. }
            if is_model_switch_question(prompt) =>
        {
            questions.first()?.header.as_deref()
        }
        _ => None,
    }
}

/// Refuses an answer to this card that did not come from the user: one of Ghostex's own answers
/// (`caller` is `None`), an agent's, or another computer's agents'. `user_click` is the user's
/// click in a coordinator's chat on another computer, checked there and here.
pub(crate) fn refuse_unless_user(
    caller: Option<&crate::security::Principal>,
    params: &Map<String, Value>,
    session: &Value,
    answers: Option<&str>,
    user_click: bool,
) -> Option<DomainStateError> {
    let asked = is_model_switch_id(answers) || (answers.is_none() && open_card(session).is_some());
    asked
        .then(|| refused_unless_user(caller, params, user_click))
        .flatten()
}

/// What the chat's card for the menu Claude draws in a terminal says, and its notification.
pub(crate) const TERMINAL_MENU_TITLE: &str = "A safety check stopped Claude";

/// What the hook command adds to a Notification it forwards for that menu.
pub(crate) const TERMINAL_MENU_PARAM: &str = "safetyCheckMenu";

/// Claude Code's Notification about that menu, which it sends about six seconds after drawing it.
pub(crate) fn notification_tells_of_menu(payload: &Value) -> bool {
    payload.get("message").and_then(Value::as_str) == Some("Session paused")
}

/// Reads the screen of a chat whose hook just told of that menu, so its red dot and card also show
/// when nobody has the chat open: only a screen reading sets them.
pub(crate) fn terminal_menu_shown(state: &crate::server::AppState, params: &Map<String, Value>) {
    if !params.contains_key(TERMINAL_MENU_PARAM) {
        return;
    }
    let field = |key: &str| params.get(key).and_then(Value::as_str).map(str::to_string);
    let (Some(project_id), Some(session_id)) = (field("projectId"), field("sessionId")) else {
        return;
    };
    let state = state.clone();
    tokio::task::spawn_blocking(move || menu_seen(&state, &project_id, &session_id));
}

/// Looks for that menu once Claude reports an open dialog over its program status.
///
/// CDXC:Notifications 2026-12-24 WHY:
/// A terminal chat without Ghostex's hooks (a Native chat switched to its terminal) sends no Notification, only this report, which says "dialog open" for every dialog, so its notification repeated Claude's last reply. Claude reports before it draws the menu, and the end of the turn can be announced first, as finished, so the screen is read again for a moment afterwards and the notification then says what happened.
pub(crate) fn look_for_terminal_menu(
    state: &crate::server::AppState,
    session: &Value,
    record: Option<&crate::program_status::ProgramStatusRecord>,
) {
    if !record.is_some_and(|record| {
        record.state == "blocked"
            && record.app.as_deref() == Some("claude-code")
            && record.msg.as_deref() == Some("dialog open")
    }) {
        return;
    }
    let field = |key: &str| session.get(key).and_then(Value::as_str).map(str::to_string);
    let (Some(project_id), Some(session_id), Some(zmx_name)) =
        (field("projectId"), field("sessionId"), field("zmxName"))
    else {
        return;
    };
    let state = state.clone();
    tokio::task::spawn_blocking(move || {
        let shown = [300, 500, 1000, 2000].into_iter().any(|wait| {
            std::thread::sleep(std::time::Duration::from_millis(wait));
            crate::zmx::read_zmx_session_screen_capture(&zmx_name)
                .is_ok_and(|capture| shows_menu(&capture.text))
        });
        if shown {
            menu_seen(&state, &project_id, &session_id);
        }
    });
}

/// Brings the chat's red dot, card and notification in line with the menu on its screen. BLOCKING.
fn menu_seen(state: &crate::server::AppState, project_id: &str, session_id: &str) {
    crate::session_chat_options::SessionChatOptionDetector::new(state).detect_blocking(
        project_id,
        session_id,
        Some("claude"),
        true,
    );
    let named = take_back::target(state, project_id, session_id).and_then(|target| {
        crate::notification_feed::name_safety_check_menu(state, &target.session)
    });
    if let Err(error) = named {
        take_back::log_failure(
            state,
            "safetyCheckNoticeFailed",
            project_id,
            session_id,
            &error,
        );
    }
}

fn shows_menu(screen: &str) -> bool {
    use crate::session_chat_resume_prompt::{
        detect_session_chat_terminal_picker, SessionChatTerminalPickerKind,
    };
    detect_session_chat_terminal_picker(screen)
        .is_some_and(|picker| picker.kind == SessionChatTerminalPickerKind::SessionPaused)
}

/// Refuses an answer that did not come from the user, as [`refuse_unless_user`] does, to the menu
/// Claude draws in a terminal, when `screen` shows it.
pub(crate) fn refuse_menu_unless_user(
    caller: Option<&crate::security::Principal>,
    params: &Map<String, Value>,
    screen: Option<&str>,
    user_click: bool,
) -> Option<DomainStateError> {
    screen
        .filter(|screen| shows_menu(screen))
        .and_then(|_| refused_unless_user(caller, params, user_click))
}

fn refused_unless_user(
    caller: Option<&crate::security::Principal>,
    params: &Map<String, Value>,
    user_click: bool,
) -> Option<DomainStateError> {
    let users = user_click
        || (!params.contains_key("agentCaller")
            && caller.is_some_and(crate::security::Principal::is_users_own_caller));
    (!users).then(|| DomainStateError {
        code: "permissionDenied",
        message: "Only the user can answer this: a safety check stopped Claude, and its card asks them what happens next. Tell them it is there; never answer it for them.".to_string(),
    })
}

/// What Claude is told for the option of the card `input` that was picked: only Use another model
/// is an answer to its question.
pub(crate) fn picked(input: &Value, selections: &[Value]) -> Value {
    let label = picked_index(selections).and_then(|index| {
        input
            .pointer(&format!("/questions/0/options/{index}/label"))?
            .as_str()
    });
    match label.and_then(Choice::of_label) {
        Some(Choice::UseOther) => json!({ "behavior": "completed", "result": "retry_fallback" }),
        _ => cancelled(),
    }
}

/// The way out the user picked on the card `session` shows; `None` for an answer that picks none.
fn picked_choice(session: &Value, selections: &[Value]) -> Option<Choice> {
    let index = picked_index(selections)?;
    match stored_card(session)? {
        SessionChatInteractivePrompt::Question { questions, .. } => {
            Choice::of_label(&questions.first()?.options.get(index)?.label)
        }
        _ => None,
    }
}

fn picked_index(selections: &[Value]) -> Option<usize> {
    let index = selections
        .first()?
        .get("indices")?
        .as_array()?
        .first()?
        .as_u64()?;
    usize::try_from(index).ok()
}

/// Whether the user already chose in Claude Code what happens after a safety check stop.
fn user_chose(config_dir: Option<PathBuf>, cwd: Option<&str>) -> bool {
    let account = config_dir.unwrap_or_else(|| crate::resume_lookup::home_dir().join(".claude"));
    let mut files = vec![account.join("settings.json")];
    if let Some(cwd) = cwd.map(str::trim).filter(|cwd| !cwd.is_empty()) {
        let folder = Path::new(cwd).join(".claude");
        files.push(folder.join("settings.json"));
        files.push(folder.join("settings.local.json"));
    }
    files
        .iter()
        .filter_map(|path| fs::read_to_string(path).ok())
        .filter_map(|text| serde_json::from_str::<Value>(&text).ok())
        .any(|settings| settings.get(SWITCH_SETTING).is_some_and(Value::is_boolean))
}

/// Makes a Claude Ghostex starts ask first, for a user who has not chosen in Claude Code.
/// `stream` is a Native chat, whose question Claude would otherwise withdraw by itself.
pub(crate) fn write_into_settings(
    settings: &mut Map<String, Value>,
    profile: &AcpLaunchProfile,
    envs: &[(String, String)],
    cwd: Option<&str>,
    stream: bool,
) {
    if cfg!(test) {
        return;
    }
    if stream {
        settings.insert("dialogExpiry".to_string(), json!("never"));
    }
    if user_chose(
        crate::acp::claude_chrome::resolve_claude_config_dir(profile, envs),
        cwd,
    ) {
        return;
    }
    settings.insert(SWITCH_SETTING.to_string(), json!(false));
}

/// `command` with the same setting in its `--settings` JSON, for a Claude launch or resume in a
/// terminal; any other agent's command is left as it is.
pub(crate) fn with_ask_first(family: Option<&str>, command: &str, cwd: Option<&str>) -> String {
    if cfg!(test) || family != Some("claude") || command.trim().is_empty() {
        return command.to_string();
    }
    let (envs, words) = split_leading_env_assignments(tokenize_cli_command(command));
    let profile = AcpLaunchProfile {
        account_wrapper: (account_wrapper_width("claude", &words) > 0).then(|| AcpAccountWrapper {
            require_session: false,
            bin: "cswap".to_string(),
            slot: words[2].clone(),
        }),
        ..AcpLaunchProfile::default()
    };
    // A command that names its own settings file keeps it: Claude reads one `--settings`.
    crate::agents::with_claude_settings(command, |settings| {
        write_into_settings(settings, &profile, &envs, cwd, false);
        (!settings.is_empty()).then_some(())
    })
    .unwrap_or_else(|| command.to_string())
}
