//! Reading the pictures that live on the session's machine (`readSessionChatImage`), and reading
//! again by itself what could not be read.
//!
//! CDXC:SessionChat 2026-12-23 WHY: every renderer keeps the answer to its `loadImage`, so one read
//! that met a restarting gxserver, or a picture still being written, left "Image not found" in the
//! chat until it was opened again. A read that failed for a reason that can pass goes again after
//! growing waits, here rather than in each renderer, and its picture reaches them as the same
//! `chatImage` answer. A file the machine says is not there is tried [`RETRY_DELAYS_MS`] times and
//! then left alone (Try again on the preview's card starts over); a machine that does not answer
//! is tried for as long as the chat is open. SEE-ALSO:
//! apps/desktop/src/app/native_chat/images.rs (`receive_chat_image`),
//! apps/mobile/app/src/chat/rust/host.ts (`chatImage`).

use serde_json::{json, Value};

use crate::effect::Effect;
use crate::session::reads::is_unreachable;
use crate::state::{ChatContext, ChatState};
use crate::transcript::images::{image_read_failure_reason, image_read_failure_words};
use crate::wire::{ChatRpcMethod, RpcOutcome};

/// The clock of the reads that wait to go again. Held while the chat is hidden
/// (`session::timers::held_while_hidden`): showing it runs what is due.
pub const RETRY_TIMER: &str = "b:picture-retry";

/// The waits before a failed read goes again, one after the other.
pub const RETRY_DELAYS_MS: [f64; 5] = [1_000.0, 3_000.0, 10_000.0, 30_000.0, 60_000.0];

/// One `readSessionChatImage` in flight.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PictureRead {
    pub path: String,
    /// Sent by the retry clock rather than asked for by a renderer, so an unchanged failure is
    /// not reported again.
    pub automatic: bool,
}

/// A picture whose last read failed for a reason that can pass.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PictureRetry {
    /// Automatic reads already sent since a renderer last asked.
    sent: usize,
    /// When the next one goes; none until the settle hook has read the clock, or while one is out.
    due_at_ms: Option<f64>,
    waiting: bool,
    /// What the renderers were told last.
    reason: &'static str,
}

/// A renderer asks for the picture at `path`: read now, and the waits start over.
pub fn load(state: &mut ChatState, path: String) -> Vec<Effect> {
    state.transcript_view.picture_retries.remove(&path);
    vec![read(state, path, false)]
}

fn read(state: &mut ChatState, path: String, automatic: bool) -> Effect {
    let request_id = state.core.allocate_request_id();
    let params = json!({ "path": path });
    state
        .transcript_view
        .image_requests
        .insert(request_id, PictureRead { path, automatic });
    Effect::SendRpc {
        request_id,
        method: ChatRpcMethod::ReadSessionChatImage,
        params: Box::new(params),
    }
}

/// The answer to a picture's read, or `None` when the request was not one.
pub fn settle_rpc(
    state: &mut ChatState,
    request_id: u64,
    outcome: &RpcOutcome,
) -> Option<Vec<Effect>> {
    let PictureRead { path, automatic } =
        state.transcript_view.image_requests.remove(&request_id)?;
    // The renderers show a failure on the picture itself, never on the composer's error bar.
    state.core.claim_refusal();
    let params = match outcome {
        RpcOutcome::Ok { result } => {
            state.transcript_view.picture_retries.remove(&path);
            if let Some(bytes) = result.get("base64Data").and_then(Value::as_str) {
                crate::transcript::read_images::note_picture_bytes(state, &path, bytes);
            }
            json!({ "path": path, "image": result })
        }
        RpcOutcome::Err { code, message, .. } => {
            let reason = image_read_failure_reason(code.as_deref(), message);
            let retries = &mut state.transcript_view.picture_retries;
            let told = retries.get(&path).map(|retry| retry.reason);
            let sent = retries.get(&path).map_or(0, |retry| retry.sent);
            if can_pass(code.as_deref(), reason)
                && (reason == "unreachable" || sent < RETRY_DELAYS_MS.len())
            {
                retries.insert(
                    path.clone(),
                    PictureRetry {
                        sent,
                        due_at_ms: None,
                        waiting: true,
                        reason,
                    },
                );
            } else {
                retries.remove(&path);
            }
            if automatic && told == Some(reason) {
                return Some(Vec::new());
            }
            json!({
                "path": path,
                "reason": reason,
                "error": image_read_failure_words(reason, message),
            })
        }
    };
    Some(vec![Effect::HostAction {
        action: "chatImage".to_string(),
        params: Box::new(params),
    }])
}

/// Whether reading again can end differently: the file may still be on its way, or its machine out
/// of reach. A file that is no picture, is too big, or was asked for wrongly stays so.
fn can_pass(code: Option<&str>, reason: &str) -> bool {
    match reason {
        "missing" | "unreachable" => true,
        "unreadable" => is_unreachable(code) || code == Some("internalError"),
        _ => false,
    }
}

/// The retry clock: sends the reads that are due, and stays armed for the next one.
pub fn settle(state: &mut ChatState, context: &ChatContext) -> Vec<Effect> {
    if state.transcript_view.picture_retries.is_empty() {
        state.core.timers.cancel(RETRY_TIMER);
        return Vec::new();
    }
    let fired = state.core.timer_fired(RETRY_TIMER);
    let mut due = Vec::new();
    let mut next: Option<f64> = None;
    for (path, retry) in &mut state.transcript_view.picture_retries {
        if !retry.waiting {
            continue;
        }
        let at = *retry.due_at_ms.get_or_insert_with(|| {
            let step = retry.sent.min(RETRY_DELAYS_MS.len() - 1);
            context.now_ms + RETRY_DELAYS_MS[step]
        });
        if fired && at <= context.now_ms {
            retry.waiting = false;
            retry.due_at_ms = None;
            retry.sent += 1;
            due.push(path.clone());
        } else {
            next = Some(next.map_or(at, |next| next.min(at)));
        }
    }
    match next {
        Some(at) => {
            let delay = (at - context.now_ms).max(0.0);
            state.core.timers.arm(RETRY_TIMER, context.now_ms, delay);
        }
        None => {
            state.core.timers.cancel(RETRY_TIMER);
        }
    }
    due.into_iter()
        .map(|path| read(state, path, true))
        .collect()
}
