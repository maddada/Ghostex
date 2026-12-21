//! Chat extensions: what script extensions add to the chat box (gx-protocol `chat_extension.rs`).
//!
//! The host hands the core the `chatExtensions` of the session's computer and that computer's
//! gxserver origin ([`crate::Event::ChatExtensionsChanged`]). From them the document gets:
//!
//! - one **Extensions pill** in `chatPills` (id [`EXTENSIONS_PILL`]), labelled "Extensions", or the
//!   extension's own title while only one adds actions, whose `menu` rows are the actions. A row
//!   is `{label, icon?, key?, iconPath, command}` (`heading: true` rows name each extension while
//!   several add actions); rows marked `needsDraft` are left out while the chat box is empty, and
//!   the pill goes while no row is left. While an action runs the pill reads "<action title>…".
//! - `chatExtensionSlots`: `[{extension, id, title, height, revision, url}]`, the HTML slots above
//!   the chat box for this session; `url` is the origin joined to the slot's page path.
//! - `chatExtensionBusy`: `{extension, action, title}` while an action waits for its answer.
//! - `chatExtensionUndo`: `{id, text, remainingMs, command}` while an answer's Undo toast is due;
//!   a renderer raises it once per `id` and its Undo sends `command`.
//!
//! A row's command is `runChatExtensionAction {extension, action}`: the core posts
//! `/api/ext/v1/chat/action` with the draft, its caret and the core's draft revision, then applies
//! the answer's effects: `replaceDraft` replaces the draft (the chat box's own undo takes it back)
//! unless the draft changed since the click, when the "Replace your draft?" card asks first
//! (`composerCards`, Replace or Keep mine); `insertDraft` inserts at the caret; `toast` shows a
//! toast, with Undo (putting back the draft as it was before the answer) when it asks for one. A
//! refusal shows a toast with its sentence. A slot's answer (`ghostex.send` on its page) goes
//! through `applyChatExtensionEffects {extension, effects, draftText?, error?}`, which applies the same
//! way; `draftText` is the draft the slot's request carried, which tells whether it moved since.
//!
//! SEE-ALSO: packages/gx-protocol/src/chat_extension.rs (the wire types),
//! apps/desktop/src/app/native_chat/chat_extensions.rs (desktop and web: the pill's menu, the
//! keys, the Undo toast), apps/mobile/app/src/chat/native/extensions/ (the phone).

use serde_json::{json, Value};

use crate::action::UserAction;
use crate::document::ChatPill;
use crate::effect::Effect;
use crate::protocol::chat_extension::{
    ChatExtensionActionRequest, ChatExtensionDraft, ChatExtensionEffect, ChatExtensionResponse,
    ChatExtensions,
};
use crate::state::{ChatContext, ChatState};
use crate::wire::ChatRpcMethod;

/// The pill's id in `chatPills`.
pub const EXTENSIONS_PILL: &str = "chatExtensions";
/// A menu row's command: run one extension's action.
pub const RUN_COMMAND: &str = "runChatExtensionAction";
/// The composer card that asks before an answer replaces a draft that changed since the click.
pub const REPLACE_CARD: &str = "chatExtensionReplace";
/// How long an answer's Undo toast stays.
pub const UNDO_TOAST_MS: f64 = 8_000.0;

const PILL_LABEL: &str = "Extensions";
const PILL_ICON: &str = "titlebar/puzzle.svg";
const ROW_ICON: &str = "titlebar/sparkles.svg";

/// What the chat remembers about chat extensions.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChatExtensionsState {
    /// Every enabled script extension's chat contributions, from the host.
    pub extensions: ChatExtensions,
    /// The session's computer's gxserver origin, which slot paths are joined to.
    pub origin: String,
    /// The draft revision: bumped whenever the chat box's text was seen to change.
    pub revision: u64,
    /// The text the revision was last counted against.
    pub revision_text: String,
    /// The action click waiting for its answer.
    pub pending: Option<PendingAction>,
    /// An answer's replacement waiting on "Replace your draft?".
    pub confirm: Option<PendingReplace>,
    /// The Undo toast of the last answer that changed the draft.
    pub undo: Option<ExtensionUndo>,
    /// The last Undo toast's id.
    pub undo_counter: u64,
}

/// One action click in flight.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PendingAction {
    pub request_id: u64,
    pub extension: String,
    pub action: String,
    pub title: String,
    /// The draft the request carried.
    pub text: String,
}

/// An answer's replacement held until the user picks Replace or Keep mine.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PendingReplace {
    /// Who answered (the action's or the extension's title), for the card's words.
    pub title: String,
    pub text: String,
    /// The answer's toasts, shown once the replacement is applied.
    pub toasts: Vec<(String, bool)>,
}

/// An Undo toast: its words and the draft its Undo puts back.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ExtensionUndo {
    pub id: u64,
    pub text: String,
    pub draft: String,
    pub at_ms: f64,
}

/// The host's `chatExtensionsChanged`.
pub fn changed(state: &mut ChatState, extensions: &ChatExtensions, origin: &str) {
    let chat = &mut state.extras.chat_extensions;
    if chat.extensions != *extensions || chat.origin != origin {
        chat.extensions = extensions.clone();
        chat.origin = origin.trim_end_matches('/').to_string();
        state.core.request_publish();
    }
}

/// The draft's revision, moved on when its text changed since it was last counted.
fn draft_revision(state: &mut ChatState) -> u64 {
    let chat = &mut state.extras.chat_extensions;
    if chat.revision_text != state.composer.text {
        chat.revision += 1;
        chat.revision_text = state.composer.text.clone();
    }
    chat.revision
}

fn session_ref(state: &ChatState) -> String {
    format!(
        "{}:{}",
        state.identity.project_id, state.identity.session_id
    )
}

/// The Extensions pill's rows: each extension's actions, `needsDraft` ones only with a draft.
fn menu_rows(state: &ChatState) -> (Vec<Value>, Vec<String>) {
    let has_draft = !state.composer.text.trim().is_empty();
    let busy = state.extras.chat_extensions.pending.is_some();
    let mut groups: Vec<(String, Vec<Value>)> = Vec::new();
    for (id, entry) in &state.extras.chat_extensions.extensions.0 {
        let rows: Vec<Value> = entry
            .actions
            .iter()
            .filter(|action| has_draft || !action.needs_draft)
            .map(|action| {
                let mut row = json!({
                    "label": action.title,
                    "iconPath": ROW_ICON,
                    "command": { "type": RUN_COMMAND, "extension": id, "action": action.id },
                });
                if let Some(icon) = action.icon.as_ref().or(entry.icon.as_ref()) {
                    row["icon"] = json!(icon);
                }
                if let Some(key) = &action.key {
                    row["key"] = json!(key);
                }
                if busy {
                    row["disabled"] = json!(true);
                }
                row
            })
            .collect();
        if !rows.is_empty() {
            groups.push((entry.title.clone(), rows));
        }
    }
    let titles = groups.iter().map(|(title, _)| title.clone()).collect();
    let several = groups.len() > 1;
    let mut rows = Vec::new();
    for (title, group) in groups {
        if several {
            rows.push(json!({ "label": title, "heading": true }));
        }
        rows.extend(group);
    }
    (rows, titles)
}

/// The Extensions pill, while any extension offers an action here.
pub fn pill(state: &ChatState) -> Option<ChatPill> {
    let (menu, titles) = menu_rows(state);
    if menu.is_empty() {
        return None;
    }
    let name = match titles.as_slice() {
        [one] => one.clone(),
        _ => PILL_LABEL.to_string(),
    };
    let (label, aria_label) = match &state.extras.chat_extensions.pending {
        Some(pending) => (
            format!("{}\u{2026}", pending.title),
            format!("{} is running", pending.title),
        ),
        None => (name.clone(), name.clone()),
    };
    Some(ChatPill {
        id: EXTENSIONS_PILL.to_string(),
        label,
        aria_label,
        running: state.extras.chat_extensions.pending.is_some(),
        hint: "Actions your chat extensions add to the chat box.".to_string(),
        menu,
        ..ChatPill::default()
    })
}

/// The pill's icon, for renderers that draw one per pill id.
pub fn pill_icon() -> &'static str {
    PILL_ICON
}

/// The document's `chatExtensionSlots` for this session.
pub fn slots(state: &ChatState) -> Vec<Value> {
    let chat = &state.extras.chat_extensions;
    let session = session_ref(state);
    let mut out = Vec::new();
    for (id, entry) in &chat.extensions.0 {
        for slot in entry.slots.get(&session).into_iter().flatten() {
            out.push(json!({
                "extension": id,
                "id": slot.id,
                "title": slot.title,
                "height": slot.height.clamp(24, 320),
                "revision": slot.revision,
                "url": format!("{}{}", chat.origin, slot.path),
            }));
        }
    }
    out
}

/// The document's `chatExtensionBusy`.
pub fn busy(state: &ChatState) -> Value {
    match &state.extras.chat_extensions.pending {
        Some(pending) => json!({
            "extension": pending.extension,
            "action": pending.action,
            "title": pending.title,
        }),
        None => Value::Null,
    }
}

/// The document's `chatExtensionUndo`, while its toast is due.
pub fn undo(state: &ChatState, context: &ChatContext) -> Value {
    let Some(undo) = &state.extras.chat_extensions.undo else {
        return Value::Null;
    };
    let remaining = (UNDO_TOAST_MS - (context.now_ms - undo.at_ms)).max(0.0);
    if remaining <= 0.0 {
        return Value::Null;
    }
    json!({
        "id": undo.id,
        "text": undo.text,
        "remainingMs": remaining as u64,
        "command": { "type": "undoChatExtension", "id": undo.id },
    })
}

fn param<'a>(action: &'a UserAction, name: &str) -> &'a str {
    action
        .param(name)
        .and_then(Value::as_str)
        .unwrap_or_default()
}

/// `runChatExtensionAction {extension, action}`: posts the click with the draft. One at a time.
pub fn run(state: &mut ChatState, action: &UserAction, request_id: u64) -> Vec<Effect> {
    if state.extras.chat_extensions.pending.is_some() {
        return Vec::new();
    }
    let extension = param(action, "extension").to_string();
    let action_id = param(action, "action").to_string();
    let Some(found) = state
        .extras
        .chat_extensions
        .extensions
        .0
        .get(&extension)
        .and_then(|entry| entry.actions.iter().find(|row| row.id == action_id))
        .cloned()
    else {
        return Vec::new();
    };
    let text = state.composer.text.clone();
    if found.needs_draft && text.trim().is_empty() {
        return Vec::new();
    }
    let revision = draft_revision(state);
    let request = ChatExtensionActionRequest {
        extension: extension.clone(),
        action: action_id.clone(),
        session: session_ref(state),
        draft: ChatExtensionDraft {
            text: text.clone(),
            caret: state.composer.caret as u64,
            revision,
        },
    };
    state.extras.chat_extensions.pending = Some(PendingAction {
        request_id,
        extension,
        action: action_id,
        title: found.title,
        text,
    });
    state.core.request_publish();
    vec![Effect::SendRpc {
        request_id,
        method: ChatRpcMethod::ChatExtensionAction,
        params: Box::new(serde_json::to_value(request).unwrap_or(Value::Null)),
    }]
}

/// Reads an answer: the bare `ChatExtensionResponse`, or one inside a `result` envelope.
fn response(answer: &Value) -> Option<ChatExtensionResponse> {
    let body = if answer.get("effects").is_some() || answer.get("ok").is_some() {
        answer
    } else {
        answer.get("result")?
    };
    serde_json::from_value(body.clone()).ok()
}

fn failed(title: &str, message: &str) -> Effect {
    Effect::Toast {
        level: "error".to_string(),
        message: crate::session::error_card::failure_toast_message(
            &format!("{title} didn't finish"),
            message,
        ),
    }
}

/// Takes the answer to [`run`]; `None` when `request_id` is not that call.
pub fn settle_rpc(
    state: &mut ChatState,
    request_id: u64,
    answer: Result<&Value, String>,
    context: &ChatContext,
) -> Option<Vec<Effect>> {
    let pending = state.extras.chat_extensions.pending.as_ref()?;
    if pending.request_id != request_id {
        return None;
    }
    let pending = state.extras.chat_extensions.pending.take()?;
    state.core.request_publish();
    let answer = match answer {
        Err(message) => return Some(vec![failed(&pending.title, &message)]),
        Ok(answer) => answer,
    };
    let Some(response) = response(answer) else {
        return Some(vec![failed(&pending.title, "Its answer couldn't be read.")]);
    };
    if !response.ok {
        return Some(vec![failed(
            &pending.title,
            response.message.as_deref().unwrap_or_default(),
        )]);
    }
    Some(apply(
        state,
        &pending.title,
        response.effects,
        Some(&pending.text),
        context,
    ))
}

/// Applies an answer's effects to the chat box. `sent_text` is the draft the request carried:
/// a replacement waits on "Replace your draft?" when the draft is no longer that text (without
/// it, when the draft's revision moved past the one the effect carries).
pub fn apply(
    state: &mut ChatState,
    title: &str,
    effects: Vec<ChatExtensionEffect>,
    sent_text: Option<&str>,
    context: &ChatContext,
) -> Vec<Effect> {
    let before = state.composer.text.clone();
    let current_revision = draft_revision(state);
    let mut text = before.clone();
    let mut caret = state.composer.caret.min(utf16_len(&text));
    let mut changed = false;
    let mut held: Option<String> = None;
    let mut toasts = Vec::new();
    for effect in effects {
        match effect {
            ChatExtensionEffect::ReplaceDraft {
                text: next,
                revision,
            } => {
                let unchanged = match sent_text {
                    Some(sent) => sent == before,
                    None => revision == current_revision,
                };
                if unchanged || before.trim().is_empty() {
                    caret = utf16_len(&next);
                    text = next;
                    changed = true;
                } else {
                    held = Some(next);
                }
            }
            ChatExtensionEffect::InsertDraft { text: insert } => {
                let at = byte_at_utf16(&text, caret);
                text.insert_str(at, &insert);
                caret += utf16_len(&insert);
                changed = true;
            }
            ChatExtensionEffect::Toast { text, undo } => toasts.push((text, undo)),
            ChatExtensionEffect::Unknown => {}
        }
    }
    if let Some(next) = held {
        state.extras.chat_extensions.confirm = Some(PendingReplace {
            title: title.to_string(),
            text: next,
            toasts,
        });
        state.core.request_publish();
        return Vec::new();
    }
    let mut out = Vec::new();
    if changed {
        out.push(set_draft(state, text, caret));
    }
    out.extend(show_toasts(
        state,
        toasts,
        changed.then_some(before),
        context,
    ));
    out
}

fn set_draft(state: &mut ChatState, text: String, caret: usize) -> Effect {
    state.composer.text = text.clone();
    state.composer.caret = caret;
    draft_revision(state);
    Effect::SetComposerText {
        content: text,
        caret: Some(caret),
        from_history: false,
    }
}

/// The answer's toasts: one asking for Undo becomes the Undo toast while the draft changed (its
/// Undo puts `before` back); the rest are plain toasts.
fn show_toasts(
    state: &mut ChatState,
    toasts: Vec<(String, bool)>,
    before: Option<String>,
    context: &ChatContext,
) -> Vec<Effect> {
    let mut out = Vec::new();
    for (text, undo) in toasts {
        if text.trim().is_empty() {
            continue;
        }
        match (&before, undo) {
            (Some(draft), true) => {
                let chat = &mut state.extras.chat_extensions;
                chat.undo_counter += 1;
                chat.undo = Some(ExtensionUndo {
                    id: chat.undo_counter,
                    text,
                    draft: draft.clone(),
                    at_ms: context.now_ms,
                });
                state.core.request_publish();
            }
            _ => out.push(Effect::Toast {
                level: "info".to_string(),
                message: text,
            }),
        }
    }
    out
}

/// `applyChatExtensionEffects {extension, effects, draftText?, error?}`: a slot's answer, applied
/// as an action's is; `error` (a failed call's message) shows as the same error toast instead.
pub fn apply_action(
    state: &mut ChatState,
    action: &UserAction,
    context: &ChatContext,
) -> Vec<Effect> {
    let extension = param(action, "extension");
    let title = state
        .extras
        .chat_extensions
        .extensions
        .0
        .get(extension)
        .map(|entry| entry.title.clone())
        .unwrap_or_else(|| "The extension".to_string());
    if let Some(error) = action.param("error").and_then(Value::as_str) {
        return vec![failed(&title, error)];
    }
    let effects: Vec<ChatExtensionEffect> = action
        .param("effects")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|effect| serde_json::from_value(effect.clone()).ok())
        .collect();
    let sent_text = action.param("draftText").and_then(Value::as_str);
    apply(state, &title, effects, sent_text, context)
}

/// `undoChatExtension {id}`: puts back the draft as it was before that answer.
pub fn undo_action(state: &mut ChatState, action: &UserAction) -> Vec<Effect> {
    let id = action.param("id").and_then(Value::as_u64);
    let chat = &mut state.extras.chat_extensions;
    let Some(undo) = chat.undo.take_if(|undo| Some(undo.id) == id) else {
        return Vec::new();
    };
    state.core.request_publish();
    let caret = utf16_len(&undo.draft);
    vec![set_draft(state, undo.draft, caret)]
}

/// "Replace your draft?", while an answer's replacement waits on it.
pub fn replace_card(state: &ChatState) -> Option<Value> {
    let confirm = state.extras.chat_extensions.confirm.as_ref()?;
    let command = |step: &str| json!({ "type": "composerCard", "card": REPLACE_CARD, "do": step });
    Some(json!({
        "id": REPLACE_CARD,
        "tone": "info",
        "title": "Replace your draft?",
        "body": format!(
            "{} finished after you changed the draft. Replace it with the new text, or keep yours.",
            confirm.title
        ),
        "busy": false,
        "actions": [
            { "id": "keep", "label": "Keep mine", "command": command("keep") },
            { "id": "replace", "label": "Replace", "primary": true, "command": command("replace") },
        ],
    }))
}

/// The card's buttons: Replace applies the held text (and the answer's toasts), Keep mine drops it.
pub fn card_action(
    state: &mut ChatState,
    action: &UserAction,
    context: &ChatContext,
) -> Vec<Effect> {
    let Some(confirm) = state.extras.chat_extensions.confirm.take() else {
        return Vec::new();
    };
    state.core.request_publish();
    if param(action, "do") != "replace" {
        return Vec::new();
    }
    let before = state.composer.text.clone();
    let caret = utf16_len(&confirm.text);
    let mut out = vec![set_draft(state, confirm.text, caret)];
    out.extend(show_toasts(state, confirm.toasts, Some(before), context));
    out
}

fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

fn byte_at_utf16(text: &str, utf16: usize) -> usize {
    let mut units = 0;
    for (at, ch) in text.char_indices() {
        if units >= utf16 {
            return at;
        }
        units += ch.len_utf16();
    }
    text.len()
}
