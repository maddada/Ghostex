//! The card a chat shows when a safety check stopped Claude, which asks the user how to go on.
//!
//! CDXC:SessionChat 2026-12-24 DECISION:
//! User (Q2705, T3 Code comparison page, "Ask first"): "show blocked notice on this please whenever shown (red dot on session and notification about this so user doesn't forget to continue it, but i know for a fact ppl dont want to just continue with 4.8 so this is a must have)". When a safety check stops Claude, the chat waits and asks before another model carries on, and it counts as blocked until the user answers. Only the user answers it: no coordinator, agent or Autopilot picks a model for them. It is on for everyone who has not chosen in Claude Code itself: a `switchModelsOnFlag` in the account's or the folder's Claude settings wins, as CDXC:AgentProviders 2026-11-17 in server/src/agents/claude_idle_compaction.rs asks.
//!
//! CDXC:SessionChat 2026-12-24 WHY:
//! Claude Code asks only with `switchModelsOnFlag: false`, and over its stream only a client that names [`DIALOG_KIND`] in `supportedDialogKinds` when it starts; any other client gets the refusal as the end of the turn. It withdraws a question after five minutes unless `dialogExpiry` is `never`. A subagent never asks: it stops with an error and its parent goes on.
//! SEE-ALSO: server/src/acp/driver_claude.rs (asks and answers), server/src/session_approval.rs (the red dot), server/src/server/autopilot_answers.rs, server/src/session_chat_send/answer_http.rs, server/src/session_chat_claude_model_change.rs (the note when a switch still happened).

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

/// One way out the card offers. The card shows [`CHOICES`] in order and an answer names one by its
/// place, so another way out is a new variant with its words here and what it does in
/// `take_back::answer`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Choice {
    UseOther,
}

const CHOICES: [Choice; 1] = [Choice::UseOther];

impl Choice {
    fn option(self, to: &str) -> Value {
        match self {
            Self::UseOther => json!({ "label": format!("Use {to}") }),
        }
    }

    /// What Claude Code is told.
    fn answer(self) -> Value {
        match self {
            Self::UseOther => json!({ "behavior": "completed", "result": "retry_fallback" }),
        }
    }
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
    Some(json!({
        "questions": [{
            "header": header,
            "question": question,
            "multiSelect": false,
            "allowCustom": false,
            "options": CHOICES.map(|choice| choice.option(&to)),
        }],
    }))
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

/// The card's id while it is the one `session` shows.
pub(crate) fn open_card(session: &Value) -> Option<String> {
    let prompt = crate::agents::session_chat_prompt_setting(session)
        .and_then(|stored| parse_stored_session_chat_prompt(&stored))?;
    is_model_switch_question(&prompt)
        .then(|| prompt.tool_use_id().map(str::to_string))
        .flatten()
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
    let users = user_click
        || (!params.contains_key("agentCaller")
            && caller.is_some_and(crate::security::Principal::is_users_own_caller));
    (asked && !users).then(|| DomainStateError {
        code: "permissionDenied",
        message: "Only the user can answer this: a safety check stopped Claude, and its card asks them what happens next. Tell them it is there; never answer it for them.".to_string(),
    })
}

/// What Claude is told for the option the user picked; `None` for an answer that picks none.
pub(crate) fn picked(selections: &[Value]) -> Option<Value> {
    picked_choice(selections).map(Choice::answer)
}

fn picked_choice(selections: &[Value]) -> Option<Choice> {
    let index = selections
        .first()?
        .get("indices")?
        .as_array()?
        .first()?
        .as_u64()?;
    CHOICES.get(usize::try_from(index).ok()?).copied()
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
