//! A typed `/clear` waits for the next message, with Keep this session to take it back.
//!
//! CDXC:SessionChat 2026-12-03 DECISION:
//! User (Q5400 "/clear waits for your next message, with undo", Build now on 28 Nov and again on
//! 3 Dec: "Small, and a mistaken /clear loses the agent's context with no way back"): sending
//! `/clear` no longer clears at once. The chat box says "Your next message starts a fresh
//! session" with Keep this session to undo; the next message sends `/clear` first and goes once
//! the clear is taken, under a New session divider (the `/clear` marker, `session/markers.rs`).
//! User (Q5902, "Line on the chat box"): the waiting state is a line on top of the chat box.
//! - Only Claude Code and Codex, the agents whose `/clear` Ghostex knows (gxserver's
//!   session_clear_http.rs), and only in a chat that has a conversation to lose.
//! - Only a host that draws the waiting line arms it: the Send action carries `clearArm: true`.
//!   Any other host (an older phone) sends `/clear` at once as before, so nothing waits unseen.
//! - Typing `/clear` again while it waits changes nothing; an empty send does not set it off.
//! - A clear that fails gives the message back to the box, with the reason.

use serde_json::json;

use crate::composer::queue::DraftVersion;
use crate::composer::submission::SubmissionMode;
use crate::effect::Effect;
use crate::state::{ChatContext, ChatState, ClearThen};
use crate::wire::{ChatRpcMethod, RpcOutcome};

/// What the waiting line says.
pub const ARMED_TEXT: &str = "Your next message starts a fresh session.";
/// Its button, which takes the `/clear` back.
pub const KEEP_LABEL: &str = "Keep this session";

fn is_clear(text: &str, image_paths: &[String]) -> bool {
    image_paths.is_empty()
        && text
            .trim_matches(crate::session::text::is_js_space)
            .eq_ignore_ascii_case("/clear")
}

/// Whether a `/clear` typed in this chat waits: an agent whose `/clear` starts a fresh session,
/// and a conversation to lose.
fn armable(state: &ChatState) -> bool {
    let agent = crate::extras::agents::transcript_agent([
        state.session.agent.as_deref(),
        state.session.session_agent_id.as_deref(),
    ]);
    matches!(agent, Some("claude" | "codex"))
        && state.session.available_agents.is_none()
        && !state.messages.list.is_empty()
}

/// Whether this Enter is a `/clear` that waits here, or says so again.
pub fn would_arm(state: &ChatState, text: &str, image_paths: &[String], host_draws: bool) -> bool {
    is_clear(text, image_paths) && (state.composer.clear_armed || (host_draws && armable(state)))
}

/// The box is empty and the message taken: the host stops waiting on it.
fn taken(text: &str) -> Effect {
    Effect::HostAction {
        action: "draftSubmitted".to_string(),
        params: Box::new(json!({ "method": "send", "text": text })),
    }
}

/// A chat send, before any other rule: `Some` when the waiting `/clear` claims it.
pub fn intercept(
    state: &mut ChatState,
    context: &ChatContext,
    text: &str,
    image_paths: &[String],
    version: Option<DraftVersion>,
    interrupt: bool,
    host_draws: bool,
) -> Option<Vec<Effect>> {
    let typed_clear = is_clear(text, image_paths);
    if state.composer.clear_armed {
        if typed_clear {
            return Some(vec![taken(text)]);
        }
        if text.trim().is_empty() && image_paths.is_empty() {
            return None;
        }
        state.composer.clear_armed = false;
        state.core.request_render();
        let mut effects = crate::composer::send::begin_named(
            state,
            context,
            SubmissionMode::Send,
            "/clear",
            None,
            Vec::new(),
            false,
            None,
            None,
        );
        let clear_call = effects.iter().find_map(|effect| match effect {
            Effect::SendRpc {
                request_id,
                method: ChatRpcMethod::SendSessionChatMessage,
                ..
            } => Some(*request_id),
            _ => None,
        });
        match clear_call {
            Some(request_id) => {
                state.composer.clear_then = Some(ClearThen {
                    request_id,
                    text: text.to_string(),
                    image_paths: image_paths.to_vec(),
                    version,
                    interrupt,
                    pairing: crate::composer::send::written_under(state),
                });
                effects.push(taken(text));
            }
            // The clear was refused on the spot (its reason is on the chat): the message goes
            // back to the box.
            None => effects.push(crate::composer::send::submission_failed(
                SubmissionMode::Send,
                text,
            )),
        }
        return Some(effects);
    }
    if !typed_clear || !host_draws || !armable(state) {
        return None;
    }
    state.composer.clear_armed = true;
    state.core.request_render();
    Some(vec![taken(text)])
}

/// Keep this session: the waiting `/clear` is taken back.
pub fn keep(state: &mut ChatState) -> Vec<Effect> {
    if std::mem::take(&mut state.composer.clear_armed) {
        state.core.request_render();
    }
    Vec::new()
}

/// The `/clear` sent ahead of a message was answered: the message goes now, or back to the box.
pub fn settle(
    state: &mut ChatState,
    context: &ChatContext,
    request_id: u64,
    outcome: &RpcOutcome,
) -> Vec<Effect> {
    if state
        .composer
        .clear_then
        .as_ref()
        .is_none_or(|then| then.request_id != request_id)
    {
        return Vec::new();
    }
    let Some(then) = state.composer.clear_then.take() else {
        return Vec::new();
    };
    if !crate::session::computer::is_its_computer(state, then.pairing.as_deref()) {
        let computer = crate::session::computer::name(state);
        let reason = crate::composer::delivery_words::set_up_again(&computer);
        state.core.fail(reason, None);
        return vec![crate::composer::send::submission_failed(
            SubmissionMode::Send,
            &then.text,
        )];
    }
    match outcome {
        RpcOutcome::Ok { .. } => crate::composer::send::begin_named(
            state,
            context,
            SubmissionMode::Send,
            &then.text,
            then.version,
            then.image_paths,
            then.interrupt,
            None,
            None,
        ),
        RpcOutcome::Err { message, .. } => {
            state.core.fail(
                format!("The session was not cleared, so your message was not sent: {message}"),
                None,
            );
            vec![crate::composer::send::submission_failed(
                SubmissionMode::Send,
                &then.text,
            )]
        }
    }
}
