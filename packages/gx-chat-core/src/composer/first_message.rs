//! The `firstMessageCard` document key: a new coordinator's first message (its skill line, then
//! the user's first request), typed into the agent's input box and not sent yet, drawn as a card
//! at the top of the chat box with Show all, Edit and Start.
//!
//! gxserver keeps the message and decides everything about the agent's box
//! (server/src/session_chat_first_message.rs, where the user's decision is recorded as
//! CDXC:Coordinators 2026-11-18): Start hands it to the agent, Edit takes it out of the box and
//! answers its text, and Enter with typed text in the chat box starts it first on its own, so the
//! typed message goes behind it. The core draws the card from `firstMessage`, sends the two calls,
//! and puts an edited message into the chat box.
//!
//! SEE-ALSO: apps/desktop/src/app/native_chat/first_message_card.rs and
//! apps/mobile/app/src/chat/native/composer/FirstMessageCard.tsx draw the card from this key.

use ghostex_gx_protocol::Tri;
use serde_json::{json, Value};

use crate::action::{ActionKind, UserAction};
use crate::composer::transcript_menu::append_draft_text;
use crate::effect::Effect;
use crate::extras::coordinator_threads::plain_preview;
use crate::state::ChatState;
use crate::wire::{ChatRpcMethod, RpcOutcome};

/// The card's words.
pub const TITLE: &str = "First message";
pub const START_LABEL: &str = "Start";
pub const EDIT_LABEL: &str = "Edit";
pub const SHOW_ALL_LABEL: &str = "Show all";
pub const SHOW_LESS_LABEL: &str = "Show less";
/// The line beside the title while the message sits in the agent's input box.
pub const NOTE_IN_BOX: &str = "In the agent's input box, not sent";
/// The line beside the title while it is not (the agent is still starting, or its box can't
/// take it): Start still sends it.
pub const NOTE_NOT_SENT: &str = "Not sent yet";
/// The chat box's placeholder while the card shows.
pub const PLACEHOLDER: &str = "Change the model and effort below if you like, then Start.";
/// The lines the card shows before Show all.
pub const COLLAPSED_LINES: u64 = 2;
/// The line the card shows while the model and effort it would start on may give a degraded
/// experience, until the user confirms them.
///
/// CDXC:Coordinators 2026-11-18 DECISION:
/// User (follow-up to GitHub #658): the first-message card shows "This model might give a degraded experience." with a confirm control while the chosen model is one the model picker flags as low-end (gx-protocol `coordinator_model_may_degrade`). Start stays disabled until the user confirms, and Enter with a request typed must not start it either; a model that is not flagged hides the line and enables Start. A confirm holds for the model and effort it was given on only, so switching to another flagged pick asks again.
/// CDXC:Coordinators 2026-12-07 DECISION:
/// User: the coordinator warning "must show only when Low effort is actually selected" (gx-protocol `coordinator_effort_may_degrade`), so the line names Low effort rather than the model.
/// SEE-ALSO: apps/desktop/src/app/native_chat/first_message_card.rs and apps/mobile/app/src/chat/native/composer/FirstMessageCard.tsx (the line and its Confirm), packages/gx-chat-core/src/extras/coordinator_quality.rs (`degraded_choice`, the rule's reading of the chat's model and effort).
pub const DEGRADED_TEXT: &str = "Low effort might give a degraded experience.";
pub const CONFIRM_LABEL: &str = "Confirm";
pub const CONFIRMED_LABEL: &str = "Confirmed";
/// Why Start and Enter wait (the send gate's reason, shown when Enter is pressed).
pub const CONFIRM_FIRST: &str = "Confirm the effort on the First message card before you start.";

/// The card's own state in the chat.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FirstMessageUi {
    /// Show all is open.
    pub expanded: bool,
    /// Start or Edit in flight.
    pub pending: Option<Pending>,
    /// The flagged model and effort (`model|effort`, coordinator_quality `degraded_choice`) the
    /// user confirmed starting on.
    pub confirmed: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pending {
    pub request_id: u64,
    pub step: Step,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    Starting,
    /// Edit: gxserver is taking the message out of the agent's box.
    Editing,
    /// Edit: the chat box's text is being read, so the message is added to it.
    Reading(String),
}

/// Takes gxserver's `firstMessage` when the frame or read carries one. When it goes, Show all closes.
pub fn apply(state: &mut ChatState, incoming: &Tri<Value>) {
    if matches!(incoming, Tri::Absent) || &state.session.first_message == incoming {
        return;
    }
    state.session.first_message = incoming.clone();
    if !waiting(state) {
        state.composer.first_message.expanded = false;
    }
    state.core.request_publish();
}

fn message(state: &ChatState) -> Option<&Value> {
    match &state.session.first_message {
        Tri::Value(value) if value.get("text").and_then(Value::as_str).is_some() => Some(value),
        _ => None,
    }
}

/// Whether a first message waits for Start.
pub fn waiting(state: &ChatState) -> bool {
    message(state).is_some()
}

/// The flagged model and effort the card would start on, while the user has not confirmed them.
fn unconfirmed_degraded(state: &ChatState) -> Option<String> {
    let choice = crate::extras::coordinator_quality::degraded_choice(state)?;
    (state.composer.first_message.confirmed.as_deref() != Some(choice.as_str())).then_some(choice)
}

/// Why the coordinator may not start yet: a waiting first message on a flagged model the user has
/// not confirmed. The chat box's send gate (`send_refused`) reads it, so Enter with a request
/// typed waits as Start does.
pub fn start_blocked(state: &ChatState) -> Option<&'static str> {
    (waiting(state) && unconfirmed_degraded(state).is_some()).then_some(CONFIRM_FIRST)
}

/// What the card shows of the message: the user's own request, without the coordinator's skill
/// line it starts with (still sent; Start hands gxserver's whole message to the agent).
///
/// CDXC:Coordinators 2026-12-08 DECISION:
/// User (Coordinator start card options, Q3 "Yes"): the First message card after New Coordinator… hides the hidden bootstrap line ("Read and adhere to this skill: run `ghostex coordinator guide`…") as the new-chat card does, and shows only the user's own request with Edit and Start: "the user doesn't need to know about the 1st message we're attaching". A message that is only that line shows no text.
/// SEE-ALSO: apps/desktop/src/app/native_chat/first_message_card.rs and apps/mobile/app/src/chat/native/composer/FirstMessageCard.tsx draw `text`/`preview` as given.
fn shown_text(text: &str) -> &str {
    let Some(rest) = text.strip_prefix(crate::composer::skill_invocation::SKILL_LINE_PREFIX) else {
        return text;
    };
    rest.split_once('\n')
        .map_or("", |(_, request)| request)
        .trim_start_matches(['\n', '\r'])
}

/// The card, or `None` while no first message waits (or once Start has gone out).
pub fn card(state: &ChatState) -> Option<Value> {
    let message = message(state)?;
    let ui = &state.composer.first_message;
    if ui
        .pending
        .as_ref()
        .is_some_and(|pending| pending.step == Step::Starting)
    {
        return None;
    }
    let text = shown_text(
        message
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or_default(),
    );
    let in_box = matches!(
        message.get("state").and_then(Value::as_str),
        Some("typed" | "lifted")
    );
    // The collapsed card shows the message's words: no blank lines, no code fences and no
    // Markdown signs, which Show all draws rendered.
    let preview = text
        .lines()
        .filter(|line| !line.trim_start().starts_with("```"))
        .map(|line| plain_preview(line.trim_start().trim_start_matches('#')))
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    let lines = preview.lines().count() as u64;
    let degraded = crate::extras::coordinator_quality::degraded_choice(state);
    let confirmed = degraded.is_some() && ui.confirmed == degraded;
    // gxserver names a GBot chat's message it handed back to the user, which is not the chat's
    // first, and why it waits (server/src/gbots/user_start.rs).
    let given = |key: &str| {
        message
            .get(key)
            .and_then(Value::as_str)
            .filter(|words| !words.is_empty())
    };
    Some(json!({
        "title": given("title").unwrap_or(TITLE),
        "note": if in_box { NOTE_IN_BOX } else { given("note").unwrap_or(NOTE_NOT_SENT) },
        "text": text,
        "preview": preview,
        "inBox": in_box,
        "expanded": ui.expanded,
        "collapsedLines": COLLAPSED_LINES,
        "lines": lines,
        "busy": ui.pending.is_some(),
        "startLabel": START_LABEL,
        "editLabel": EDIT_LABEL,
        "showAllLabel": SHOW_ALL_LABEL,
        "showLessLabel": SHOW_LESS_LABEL,
        "placeholder": PLACEHOLDER,
        "degradedText": degraded.is_some().then_some(DEGRADED_TEXT),
        "degradedConfirmed": confirmed,
        "confirmLabel": CONFIRM_LABEL,
        "confirmedLabel": CONFIRMED_LABEL,
        "startBlocked": degraded.is_some() && !confirmed,
    }))
}

/// `firstMessageStart`, `firstMessageEdit`, `firstMessageToggle` and `firstMessageConfirmModel`.
pub fn act(state: &mut ChatState, action: &UserAction) -> Vec<Effect> {
    if !waiting(state) {
        return Vec::new();
    }
    let (method, step) = match action.kind {
        ActionKind::FirstMessageToggle => {
            state.composer.first_message.expanded = !state.composer.first_message.expanded;
            state.core.request_publish();
            return Vec::new();
        }
        ActionKind::FirstMessageConfirmModel => {
            // A second press takes the confirm back.
            state.composer.first_message.confirmed = unconfirmed_degraded(state);
            state.core.request_publish();
            return Vec::new();
        }
        ActionKind::FirstMessageStart if start_blocked(state).is_some() => return Vec::new(),
        ActionKind::FirstMessageStart => {
            (ChatRpcMethod::StartSessionChatFirstMessage, Step::Starting)
        }
        ActionKind::FirstMessageEdit => (ChatRpcMethod::EditSessionChatFirstMessage, Step::Editing),
        _ => return Vec::new(),
    };
    if state.composer.first_message.pending.is_some() {
        return Vec::new();
    }
    let request_id = state.core.allocate_request_id();
    state.composer.first_message.pending = Some(Pending { request_id, step });
    state.core.request_publish();
    vec![Effect::SendRpc {
        request_id,
        method,
        params: Box::new(json!({})),
    }]
}

/// Moves Start or Edit on when `request_id` is the answer it waits on.
pub fn advance(state: &mut ChatState, request_id: u64, outcome: &RpcOutcome) -> Vec<Effect> {
    let Some(pending) = state.composer.first_message.pending.take() else {
        return Vec::new();
    };
    if pending.request_id != request_id {
        state.composer.first_message.pending = Some(pending);
        return Vec::new();
    }
    state.core.request_publish();
    let result = match outcome {
        RpcOutcome::Ok { result } => result,
        RpcOutcome::Err { message, .. } => {
            state.core.fail(message, None);
            return Vec::new();
        }
    };
    match pending.step {
        Step::Starting => Vec::new(),
        Step::Editing => {
            let text = result
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            if text.trim().is_empty() {
                return Vec::new();
            }
            let request_id = state.core.allocate_request_id();
            state.composer.first_message.pending = Some(Pending {
                request_id,
                step: Step::Reading(text),
            });
            vec![Effect::SendRpc {
                request_id,
                method: ChatRpcMethod::ReadNativeComposer,
                params: Box::new(json!({})),
            }]
        }
        Step::Reading(text) => {
            let current = result.as_str().unwrap_or_default();
            let content = append_draft_text(current, &text);
            let caret = content.encode_utf16().count();
            vec![Effect::SetComposerText {
                content,
                caret: Some(caret),
                from_history: false,
            }]
        }
    }
}
