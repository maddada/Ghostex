//! A message a Native chat accepted that never shows in the transcript, once the agent has gone
//! idle: it stops reading as work and becomes a row that was not sent.
//!
//! CDXC:SessionChat 2026-12-26 WHY:
//! GitHub #2286: an echo with no queue row counted as working until the transcript showed it, and a
//! message lost with the agent's process never shows, so the chat said Thinking for good, with
//! nothing to press. gxserver finds such messages itself for Claude Code and OpenCode and sends their
//! Not sent row after about twenty seconds (server/src/session_chat_native_watch.rs), which takes the
//! echo over by its text. This is for the other agents and for an older gxserver, so it waits
//! [`UNRECORDED_AFTER_MS`], well past that row. The echo stays in `pending.sends` until its Retry,
//! Edit or Remove: a transcript row that shows up late still retires it, and gxserver's row still
//! finds it, so one message never has two rows.
//! Terminal-based chats are left out: gxserver's watchdog has a card for those.

use ghostex_gx_protocol::{ChatStatus, StartupDelivery};

use crate::composer::delivery::{is_unsent, UNSENT_PROMPT_PREFIX};
use crate::session::working::{agent_reports_work, waits_on_user};
use crate::state::{ChatContext, ChatState, PendingSend};

/// How long the agent must have been idle with the message still not shown.
pub const UNRECORDED_AFTER_MS: i64 = 45_000;
const TIMER_UNRECORDED: &str = "a:unrecorded";
const WORDS: &str = "Not sent. The agent finished without getting this message.";

/// Whether `send` is an echo this rule marked: its `startupDelivery` names the echo itself.
pub fn is_marked(send: &PendingSend) -> bool {
    send.queued_prompt_id.is_none()
        && send
            .startup_delivery
            .as_ref()
            .is_some_and(|delivery| is_unsent(&delivery.prompt_id))
}

/// Whether the agent has `send` as far as anyone knows, and only the transcript doesn't show it.
fn is_with_the_agent(state: &ChatState, send: &PendingSend) -> bool {
    let composer = &state.composer;
    let leaving = composer
        .submitting
        .iter()
        .chain(&composer.waiting)
        .filter_map(|submission| submission.pending_id.as_deref())
        .chain(
            composer
                .unsend
                .leaving
                .iter()
                .filter_map(|leaving| leaving.pending_id.as_deref()),
        )
        .chain(state.menus.draft_worktree.moving_echo())
        .any(|id| id == send.id);
    // Commands the agent runs itself leave no row to wait for, and a form's answers have their own
    // ending (answer_echoes.rs).
    let words = send.text.trim_start();
    !leaving
        && send.queued_prompt_id.is_none()
        && send.startup_delivery.is_none()
        && !send.awaiting_attachments
        && !send.shell_command
        && !words.starts_with(['/', '!'])
        && !composer.unsend.holds_echo(&send.id)
        && crate::transcript::page_answers::answers_page_ids(words).is_empty()
}

/// Marks the messages an idle agent never recorded. Run once per pass, after the echoes were
/// matched with the transcript.
pub fn settle(state: &mut ChatState, context: &ChatContext) {
    let idle = state.session.is_native()
        && !matches!(
            state.session.server_status,
            ChatStatus::Loading | ChatStatus::Error
        )
        && !crate::session::computer::holds_sends(state)
        && state.core.unreachable_run.is_none()
        && !agent_reports_work(state)
        && !waits_on_user(state)
        // Its row may be among those still to come.
        && !crate::session::older_rows::hides_a_send(state);
    let waiting: Vec<usize> = if idle {
        (0..state.pending.sends.len())
            .filter(|at| is_with_the_agent(state, &state.pending.sends[*at]))
            .collect()
    } else {
        Vec::new()
    };
    if waiting.is_empty() {
        state.pending.unrecorded_idle_since_ms = None;
        return;
    }
    let now = context.now_millis();
    let since = *state.pending.unrecorded_idle_since_ms.get_or_insert(now);
    let mut wait: Option<i64> = None;
    for at in waiting {
        let send = &mut state.pending.sends[at];
        // A message sent later into the same idle spell has its own wait.
        let remaining = since.max(send.sent_at_ms) + UNRECORDED_AFTER_MS - now;
        if remaining > 0 {
            wait = Some(wait.map_or(remaining, |wait| wait.min(remaining)));
            continue;
        }
        send.sent_while_working = false;
        send.startup_delivery = Some(StartupDelivery {
            prompt_id: format!("{UNSENT_PROMPT_PREFIX}{}", send.id),
            state: "failed".to_string(),
            error_message: Some(WORDS.to_string()),
            wait_reason: None,
            slow_start: None,
        });
        state.messages.new_composition_identity();
    }
    if let Some(wait) = wait {
        state
            .core
            .timers
            .arm_once(TIMER_UNRECORDED, context.now_ms, wait as f64);
    }
}
