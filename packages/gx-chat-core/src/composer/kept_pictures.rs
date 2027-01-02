//! The phone keeps the bytes and the chat keeps their places, including the original Send id.
//! Both the open chat and the one opened in the background resume through the same held rows.

use serde_json::{json, Value};

use crate::action::{ActionKind, UserAction};
use crate::composer::submission::SubmissionMode;
use crate::composer::upload_tokens::{find_upload_tokens, land_upload, UPLOAD_SCHEME};
use crate::composer::{delivery, send, unsend};
use crate::effect::Effect;
use crate::session::computer;
use crate::state::{ChatContext, ChatState, UnsentSend};

fn field<'a>(action: &'a UserAction, name: &str) -> Option<&'a str> {
    action
        .param(name)?
        .as_str()
        .filter(|value| !value.trim().is_empty())
}

fn addressed(action: &UserAction) -> Option<(&str, &str, &str)> {
    Some((
        field(action, "sendRequestId")?,
        field(action, "pairing")?,
        field(action, "text")?,
    ))
}

/// CDXC:SessionChat 2027-01-02 DECISION:
/// The user chose to keep pictures on the phone when Send is pressed offline or before the upload finishes, including a message with pictures alone. This supersedes the November 11 exception for unsaved pictures on the phone. Keep the whole message in order until every picture is there. Never send the words alone.
pub(super) fn keep(
    state: &mut ChatState,
    action: &UserAction,
    context: &ChatContext,
) -> Vec<Effect> {
    let Some((id, pairing, typed)) = addressed(action) else {
        return Vec::new();
    };
    if computer::goes_under(state, id)
        || state
            .composer
            .taken_send_ids
            .iter()
            .any(|taken| taken == id)
    {
        return Vec::new();
    }
    let flag = |key| action.param(key) == Some(&Value::Bool(true));
    let paused = flag("paused");
    let interrupt = flag("interrupt");
    let queue = paused
        || flag("queue")
        || send::answers_queue(state, typed)
        || (!interrupt && !flag("sendNow") && send::ordinary_send_queues(state, typed, true));
    let text = unsend::as_sent(state, typed).0;
    let unsupported = crate::composer::page_box::is_page_box(state)
        || crate::composer::side_chat::side_chat_question(typed).is_some()
        || state.composer.clear_armed
        || crate::menus::draft_worktree::moves_on_send(state)
        || crate::composer::document::send_refused(state).is_some()
        || (paused && !state.session.queue_paused)
        || (queue
            && !crate::composer::document::queue(state)
                .capabilities
                .can_queue)
        || crate::composer::secret_like::has_key_fragment(typed)
        || crate::composer::secret_like::has_key_fragment(&text);
    if unsupported {
        return vec![Effect::HostAction {
            action: "pictureQueueRefused".to_string(),
            params: Box::new(json!({ "sendRequestId": id, "text": typed })),
        }];
    }
    delivery::take(state, Some(id));
    let mode = if queue {
        SubmissionMode::Queue
    } else {
        SubmissionMode::Send
    };
    let now = context.now_millis();
    let sent = action
        .param("sentAtMs")
        .and_then(Value::as_i64)
        .unwrap_or(now)
        .min(now);
    let delay = if paused || flag("sendNow") {
        0
    } else {
        unsend::wait_ms(action).unwrap_or(0)
    };
    let unsent = UnsentSend {
        echo: delivery::queued_echo(id, typed, &[], sent),
        typed: typed.to_string(),
        text,
        mode,
        image_paths: Vec::new(),
        send_request_id: Some(id.to_string()),
        interrupt: interrupt && !queue,
        away: true,
        uncertain: false,
        interrupted: None,
        paused,
        waits: true,
        pictures_at_ms: Some(sent.saturating_add(delay)),
        pairing: Some(pairing.to_string()),
    };
    state.composer.submissions_received += 1;
    let reason = crate::composer::delivery_words::cant_reach(&computer::name(state));
    delivery::keep_here(state, unsent, &reason);
    let mut draft = action.clone();
    draft.kind = if queue {
        ActionKind::Queue
    } else {
        ActionKind::Send
    };
    let effects = unsend::submit_draft(state, &draft, unsend::version_of(&draft), now);
    state.composer.unsend.picture_checkpoint = true;
    effects
}

/// An upload may complete after Cancel, or after the entry was paired again. An answer can
/// only replace the original stand-ins, in place. A partial upload never changes this row.
pub(super) fn uploaded(state: &mut ChatState, action: &UserAction) -> Vec<Effect> {
    let Some((id, pairing, text)) = addressed(action) else {
        return Vec::new();
    };
    if computer::pairing(state).as_deref() != Some(pairing) || text.contains(UPLOAD_SCHEME) {
        return Vec::new();
    }
    let Some(at) = state.composer.unsent.iter().position(|row| {
        row.waits
            && row.pictures_at_ms.is_some()
            && row.send_request_id.as_deref() == Some(id)
            && row.pairing.as_deref() == Some(pairing)
    }) else {
        return Vec::new();
    };
    if !complete(&state.composer.unsent[at].typed, text) {
        return Vec::new();
    }
    let sent = unsend::as_sent(state, text).0;
    let row = &mut state.composer.unsent[at];
    row.typed = text.to_string();
    row.echo.text = row.typed.clone();
    row.text = sent;
    state.messages.new_composition_identity();
    state.core.request_publish();
    state.composer.unsend.picture_checkpoint = true;
    Vec::new()
}

fn complete(original: &str, resolved: &str) -> bool {
    let tokens = find_upload_tokens(original);
    if tokens.is_empty() {
        return false;
    }
    let references = crate::composer::reference_pills::composer_references(resolved);
    let mut text = original.to_string();
    for token in tokens {
        let Some(stand_in) = find_upload_tokens(&text).into_iter().next() else {
            return false;
        };
        let Some(landed) = references
            .iter()
            .find(|item| item.start == stand_in.start && !item.path.is_empty())
        else {
            return false;
        };
        let Some(change) = land_upload(&text, token.token, &[&landed.path]) else {
            return false;
        };
        text = change.text;
    }
    text == resolved
}

pub(crate) fn local_draft(state: &ChatState, text: &str) -> bool {
    computer::keeps_here(state) && has_uploads(text)
}

fn has_uploads(text: &str) -> bool {
    text.contains(UPLOAD_SCHEME) && !find_upload_tokens(text).is_empty()
}

pub(crate) fn waiting(state: &ChatState) -> bool {
    state
        .composer
        .unsent
        .iter()
        .any(|row| row.waits && row.pictures_at_ms.is_some())
}

pub(crate) fn missing(row: &UnsentSend) -> bool {
    has_uploads(&row.typed) || has_uploads(&row.text)
}

/// Keep the batch together. Releasing a later row would overtake one awaiting an upload.
pub(crate) fn upload(state: &ChatState) -> Option<Effect> {
    let row = state
        .composer
        .unsent
        .iter()
        .find(|row| row.waits && missing(row))?;
    Some(Effect::HostAction {
        action: "uploadKeptPictures".to_string(),
        params: Box::new(json!({
            "sendRequestId": row.send_request_id,
            "text": row.typed,
            "pairing": row.pairing,
        })),
    })
}
