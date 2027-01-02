//! What becomes of a message between Enter and the agent: it is taken once, it goes again by
//! itself when time can fix what stopped it, and it stays in the chat saying why when time cannot.
//!
//! CDXC:SessionChat 2026-11-11 DECISION:
//! User: "sending messages is the most important part of this app and it's broken now", after a
//! night of messages that arrived late, a notification that one "was not sent, so it is back in
//! the chat box", and the same message delivered twice. Of that notification: "you should self
//! heal, don't show me this message, why do i need to press enter again when you can press it for
//! me". His standing rule: a failure time can fix is never handed back to the user. The rules
//! every send, queue and Retry from the chat box follows:
//!
//! - **Once.** The chat box names a message at Enter with the `sendRequestId` it goes under
//!   (`take`). The same action arriving again is the same message, so the box may send it again
//!   while it cannot see it taken, and every attempt of a message carries that one id, which
//!   gxserver delivers at most once (server/src/session_chat_send_requests.rs).
//! - **Time can fix it** (Ghostex's service not answering, starting, or still sending the first
//!   attempt; an account still coming back): the send stays the message it is and goes again on
//!   the reads' ladder, with no limit while the chat is open (`retry_later`). Its row says it is
//!   waiting and why, and it is never given back to the chat box.
//! - **Time cannot fix it** (the session is gone, the text was refused): the message stays in the
//!   chat as a row that says so, with Retry, Edit and Remove (`keep_unsent`). No error line, no
//!   notification, and its words move back to the chat box only when Edit asks.
//! - A message whose call has been out for a moment says it is still sending (`call_left`).
//! - **At once, in the chat.** User, of a row the desktop drew above the chat box for a message
//!   the core had not taken yet, with "Sending…" under it: "seeing my sent message appear below
//!   the working bar. this should never happen", "we already have a ux for when i send a message
//!   and the agent didnt pick it up yet: it should show spinner next to the message or show the
//!   play / undo buttons next to it", "show it bottom of the chat transcript like we always did
//!   before". A sent message is only ever a row of the transcript. So that it is there on the
//!   Enter itself, even while this core's thread is busy, the host draws the row the core is
//!   about to draw, from the core's own projection (`sent_row`), as the transcript's last row
//!   until the core's row replaces it: the same bubble, pictures, pills and quotes, the play
//!   button of a message sent to a working agent, and the spinner once it has waited a moment.
//!
//! What still gives its text back to the chat box: Escape (the user's own cancel), a compact, a
//! handoff to the terminal, a picture that could not be saved, and a message held for another
//! computer that was returned. Supersedes the 2026-10-07 rule on `start_or_wait` that one failed
//! send takes the sends behind it back to the composer: they are their own messages and go on.
//! SEE-ALSO: `tests/send_delivery.rs` (each rule, driven as a host drives the core),
//! apps/desktop/src/app/native_chat/send_watch.rs (the box's half), startup_delivery.rs and
//! apps/mobile/app/src/chat/native/transcript/SystemRows.tsx (the row's note).

use std::sync::Arc;

use ghostex_gx_protocol::StartupDelivery;
use serde::{Deserialize, Serialize};

use crate::composer::send::SendPhase;
use crate::composer::submission::SubmissionMode;
use crate::effect::Effect;
use crate::session::constants::{unreachable_retry_delay_ms, SEND_RETRY_MAX_DELAY_MS};
use crate::session::persistence::KeptSend;
use crate::state::{
    ChatContext, ChatState, PendingSend, SendRetry, Submission, UnsentSend, TAKEN_SEND_IDS,
};
use crate::{KnownSession, TranscriptItem};

/// Fires when a send that met a failure time can fix goes again.
pub const SEND_RETRY_TIMER: &str = "composer.sendRetry";
/// Fires when a delivery call has been out long enough for its row to say so.
pub const SEND_SLOW_TIMER: &str = "composer.sendSlow";
/// How long a delivery call is out before its row says it is still sending. gxserver answers a
/// send once it has typed it, 0.7 to 1.6 seconds.
pub const SEND_SLOW_AFTER_MS: f64 = 2_500.0;
/// The `promptId` a row that was not sent carries in its `startupDelivery`, before its echo's id:
/// Retry (`retryQueue`), Remove (`removeQueue`) and Edit (`editUnsent`) name the row by it.
pub const UNSENT_PROMPT_PREFIX: &str = "unsent:";
/// The `promptId` of a row whose send waits to go again or is still out.
pub const SENDING_PROMPT_PREFIX: &str = "sending:";

/// Takes in a send the chat box named, and says whether it is new: `false` for one this core has
/// already taken under that id, which is the same message arriving again.
pub fn take(state: &mut ChatState, named: Option<&str>) -> bool {
    let Some(named) = named.filter(|named| !named.is_empty()) else {
        return true;
    };
    let taken = &mut state.composer.taken_send_ids;
    if taken.iter().any(|id| id == named) {
        return false;
    }
    taken.push(named.to_string());
    if taken.len() > TAKEN_SEND_IDS {
        let excess = taken.len() - TAKEN_SEND_IDS;
        taken.drain(..excess);
    }
    true
}

/// What a send says while it waits out a failure time can fix, or `None` for one time cannot.
///
/// `unreachable` (and no code at all, the desktop's transport failures) is Ghostex's service not
/// answering; `serverStarting` is it starting; `sendInProgress` is the first attempt still being
/// typed, which the same id asks about again; `accountRecoveryNotReady` is the session's account
/// still coming back. Every other refusal is gxserver's own answer about this message.
fn waits_for(code: Option<&str>) -> Option<String> {
    match code {
        None | Some("unreachable") => {
            Some("Ghostex may be restarting. This sends when it’s back.".to_string())
        }
        Some("serverStarting") => {
            Some("Ghostex is starting. This sends when it’s ready.".to_string())
        }
        Some("sendInProgress") => {
            Some("Ghostex is still sending this message. It’s checking again.".to_string())
        }
        Some("accountRecoveryNotReady") => Some("Sends when the account is ready.".to_string()),
        Some(_) => None,
    }
}

fn delivering(submission: &Submission) -> bool {
    !submission.handoff
        && matches!(
            submission.phases.first(),
            Some(
                SendPhase::PushDraft
                    | SendPhase::SendCompact
                    | SendPhase::SendText
                    | SendPhase::QueueText
            )
        )
}

/// The head submission's call failed in a way time can fix: it keeps its place and goes again when
/// its timer fires. Answers whether it did.
pub fn retry_later(state: &mut ChatState, context: &ChatContext, code: Option<&str>) -> bool {
    let Some(words) = waits_for(code) else {
        return false;
    };
    let Some(submission) = state.composer.submitting.as_mut() else {
        return false;
    };
    // An Escape that arrived while the call was out ends it instead.
    if submission.cancelled || !delivering(submission) {
        return false;
    }
    let attempts = submission.retry.as_ref().map_or(0, |retry| retry.attempts) + 1;
    submission.request = None;
    submission.slow = false;
    submission.retry = Some(SendRetry { attempts, words });
    state.core.timers.arm(
        SEND_RETRY_TIMER,
        context.now_ms,
        unreachable_retry_delay_ms(attempts - 1).min(SEND_RETRY_MAX_DELAY_MS) as f64,
    );
    state.core.timers.cancel(SEND_SLOW_TIMER);
    // The row says it; the error line and its Retry are for what the row cannot say.
    state.core.refusal_claimed = true;
    state.core.clear_error();
    state.core.request_publish();
    true
}

/// Whether the head submission's wait is over: its timer fired with nothing in flight.
pub fn retry_due(state: &ChatState) -> bool {
    state.core.timer_fired(SEND_RETRY_TIMER)
        && state
            .composer
            .submitting
            .as_ref()
            .is_some_and(|submission| {
                submission.retry.is_some()
                    && submission.request.is_none()
                    && !submission.awaiting_gate
            })
}

/// The head submission's delivery call just left.
pub fn call_left(state: &mut ChatState, context: &ChatContext) {
    state
        .core
        .timers
        .arm(SEND_SLOW_TIMER, context.now_ms, SEND_SLOW_AFTER_MS);
}

/// The clock half: a call out for [`SEND_SLOW_AFTER_MS`] says so on its row.
pub fn settle(state: &mut ChatState, _context: &ChatContext) {
    if !state.core.timer_fired(SEND_SLOW_TIMER) {
        return;
    }
    let Some(submission) = state.composer.submitting.as_mut() else {
        return;
    };
    if submission.request.is_some() && delivering(submission) && !submission.slow {
        submission.slow = true;
        state.core.request_publish();
    }
}

/// The head submission's call was refused for good: the message stays in the chat as a row that
/// says why, and the submission is over. Answers whether it did; `false` leaves the refusal to the
/// caller (a compact, a handoff and a Side chat have no row of their own to keep).
pub fn keep_unsent(
    state: &mut ChatState,
    context: &ChatContext,
    message: &str,
    code: Option<&str>,
) -> bool {
    let keeps = state
        .composer
        .submitting
        .as_ref()
        .is_some_and(|submission| {
            delivering(submission)
                && !submission.cancelled
                && matches!(
                    submission.mode,
                    SubmissionMode::Send | SubmissionMode::Queue
                )
                && submission.phases.first() != Some(&SendPhase::SendCompact)
                && !submission.typed_text().trim().is_empty()
                && crate::composer::side_chat::side_chat_question(&submission.text).is_none()
        });
    if !keeps {
        return false;
    }
    let Some(submission) = state.composer.submitting.take() else {
        return false;
    };
    crate::composer::attaching::release(state, submission.attaching.as_ref());
    // The echo drawn at Enter becomes the row, under its own id; a queue had none.
    let drawn = submission.pending_id.as_deref().and_then(|pending_id| {
        let at = state
            .pending
            .sends
            .iter()
            .position(|entry| entry.id == pending_id)?;
        Some(state.pending.sends.remove(at))
    });
    let echo = match drawn {
        Some(echo) => echo,
        // Drawn as a send made now would be, so it sits after the chat it was typed under.
        None => {
            let id = crate::session::sends::begin_send(
                state,
                context,
                submission.typed_text(),
                &submission.image_paths,
            );
            let at = state
                .pending
                .sends
                .iter()
                .position(|entry| entry.id == id)
                .unwrap_or(0);
            state.pending.sends.remove(at)
        }
    };
    let paused = crate::composer::queue_early::paused(state, submission.send_request_id.as_deref())
        || (submission.start_paused && submission.send_request_id.is_none());
    push_failed_unsent_row(
        state,
        UnsentSend {
            echo,
            paused,
            uncertain: None,
            typed: submission.typed_text().to_string(),
            text: submission.text.clone(),
            mode: submission.mode,
            image_paths: submission.image_paths.clone(),
            send_request_id: submission.send_request_id.clone(),
            interrupt: submission.interrupt,
        },
        message,
        code,
    );
    state.core.timers.cancel(SEND_SLOW_TIMER);
    state.core.refusal_claimed = true;
    state.core.clear_error();
    true
}

/// Moves a permanently refused combined answer resend into `state.composer.unsent` so its sibling
/// envelopes and prose remain visible, retryable, editable, and removable.
pub(crate) fn keep_failed_combined_send(
    state: &mut ChatState,
    echo: PendingSend,
    text: String,
    queue_until_idle: bool,
    send_request_id: Option<String>,
    message: &str,
    code: Option<&str>,
) {
    let mode = if queue_until_idle {
        SubmissionMode::Queue
    } else {
        SubmissionMode::Send
    };
    push_failed_unsent_row(
        state,
        UnsentSend {
            echo,
            typed: text.clone(),
            text,
            mode,
            image_paths: Vec::new(),
            send_request_id,
            interrupt: false,
            paused: false,
            uncertain: None,
        },
        message,
        code,
    );
}

/// The agent may already have the message. A masked record cannot be retried verbatim.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Uncertain {
    Whole,
    Masked,
}

impl Uncertain {
    pub(super) fn sentence(self) -> &'static str {
        match self {
            Self::Whole => "The agent may already have this message. Check the chat before sending it again.",
            Self::Masked => "Check the chat before sending this again. Some text was hidden when the message was saved.",
        }
    }
}

pub(super) fn uncertain(state: &ChatState, prompt_id: &str) -> Option<Uncertain> {
    let id = prompt_id.strip_prefix(UNSENT_PROMPT_PREFIX)?;
    state
        .composer
        .unsent
        .iter()
        .find(|row| row.echo.id == id)?
        .uncertain
}

/// A safety copy was being delivered when its server stopped. Leave a visible
/// choice, never a draft the next Enter could send again.
pub(super) fn keep_uncertain(
    state: &mut ChatState,
    context: &ChatContext,
    text: &str,
    queued: bool,
    paused: bool,
) {
    let id = crate::session::sends::begin_send(state, context, text, &[]);
    let Some(at) = state.pending.sends.iter().position(|entry| entry.id == id) else {
        return;
    };
    let echo = state.pending.sends.remove(at);
    let status = if text.contains(crate::composer::secret_like::MASK) {
        Uncertain::Masked
    } else {
        Uncertain::Whole
    };
    push_failed_unsent_row(
        state,
        UnsentSend {
            echo,
            typed: text.to_string(),
            text: text.to_string(),
            mode: if queued || paused {
                SubmissionMode::Queue
            } else {
                SubmissionMode::Send
            },
            image_paths: Vec::new(),
            send_request_id: None,
            interrupt: false,
            paused,
            uncertain: Some(status),
        },
        status.sentence(),
        Some("sendOutcomeUnknown"),
    );
}

fn push_failed_unsent_row(
    state: &mut ChatState,
    mut unsent: UnsentSend,
    message: &str,
    code: Option<&str>,
) {
    let reason = message.trim();
    unsent.echo.queued_prompt_id = None;
    unsent.echo.sent_while_working = false;
    unsent.echo.awaiting_attachments = false;
    unsent.echo.startup_delivery = Some(StartupDelivery {
        prompt_id: format!("{UNSENT_PROMPT_PREFIX}{}", unsent.echo.id),
        state: "failed".to_string(),
        error_message: Some(
            if code == Some("sendOutcomeUnknown") && !reason.is_empty() {
                reason.to_string()
            } else if reason.is_empty() {
                "Not sent.".to_string()
            } else {
                format!("Not sent. {reason}")
            },
        ),
        wait_reason: None,
        slow_start: None,
    });
    // gxserver could not say what became of that attempt, so the id can never be sent again.
    if code == Some("sendOutcomeUnknown") {
        unsent.send_request_id = None;
        unsent.uncertain.get_or_insert(Uncertain::Whole);
    }
    state.composer.unsent.push(unsent);
    state.messages.new_composition_identity();
    state.core.request_publish();
}

/// A row that was not sent, as this device's record keeps it (`composer/unsend.rs`).
///
/// CDXC:SessionChat 2026-12-24 WHY: a message that failed for good left the chat box, and gxserver keeps a failed row only for the refusals it makes a card of. For the others (gxserver restarted in the middle of the send, a question waiting for an answer, a closed session, a message too long) the row lived in this core alone, so quitting the app, or leaving a chat on the phone, took the message and its Retry with it and nothing said so. The row is now on the record until Retry, Edit or Remove.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct KeptUnsent {
    row: KeptSend,
    /// What a Retry sends, when it is not the typed words themselves.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    text: Option<String>,
    mode: SubmissionMode,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    image_paths: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    send_request_id: Option<String>,
    #[serde(default)]
    interrupt: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    paused: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    uncertain: Option<Uncertain>,
    /// The row's own words for why.
    error: String,
}

impl KeptUnsent {
    pub(super) fn of(unsent: &UnsentSend, masked: Option<&str>) -> Self {
        if let Some(text) = masked {
            // Keep the warning and the row's position. No original words, paths or
            // server error are needed to render this non-retryable copy.
            let mut row = KeptSend::of(&unsent.echo);
            row.text = text.to_string();
            row.image_paths.clear();
            return Self {
                row,
                text: None,
                mode: unsent.mode,
                image_paths: Vec::new(),
                send_request_id: None,
                interrupt: false,
                paused: unsent.paused,
                uncertain: Some(Uncertain::Masked),
                error: Uncertain::Masked.sentence().to_string(),
            };
        }
        Self {
            row: KeptSend::of(&unsent.echo),
            text: (unsent.text != unsent.typed).then(|| unsent.text.clone()),
            mode: unsent.mode,
            image_paths: unsent.image_paths.clone(),
            send_request_id: unsent.send_request_id.clone(),
            interrupt: unsent.interrupt,
            paused: unsent.paused,
            uncertain: unsent.uncertain,
            error: unsent
                .echo
                .startup_delivery
                .as_ref()
                .and_then(|delivery| delivery.error_message.clone())
                .unwrap_or_else(|| "Not sent.".to_string()),
        }
    }
}

/// Puts a row an earlier run of this chat kept back where it stood, with its Retry, Edit and
/// Remove. `typed` is what the reader wrote.
pub(crate) fn restore_unsent(state: &mut ChatState, kept: KeptUnsent, typed: String) {
    let mut echo = kept.row.echo();
    if state
        .composer
        .unsent
        .iter()
        .any(|unsent| unsent.echo.id == echo.id)
    {
        return;
    }
    echo.startup_delivery = Some(StartupDelivery {
        prompt_id: format!("{UNSENT_PROMPT_PREFIX}{}", echo.id),
        state: "failed".to_string(),
        error_message: Some(kept.error),
        wait_reason: None,
        slow_start: None,
    });
    // The chat's own copy of the echo, read back beside this record, is this same message.
    state.pending.sends.retain(|send| send.id != echo.id);
    state.composer.unsent.push(UnsentSend {
        echo,
        text: kept.text.unwrap_or_else(|| typed.clone()),
        typed,
        mode: kept.mode,
        image_paths: kept.image_paths,
        send_request_id: kept.send_request_id,
        interrupt: kept.interrupt,
        paused: kept.paused,
        uncertain: kept.uncertain,
    });
    state.messages.new_composition_identity();
    state.core.request_publish();
}

/// Whether `prompt_id` names a row that was not sent (`UNSENT_PROMPT_PREFIX`).
pub fn is_unsent(prompt_id: &str) -> bool {
    prompt_id.starts_with(UNSENT_PROMPT_PREFIX)
}

fn take_unsent(state: &mut ChatState, prompt_id: &str) -> Option<UnsentSend> {
    let id = prompt_id.strip_prefix(UNSENT_PROMPT_PREFIX)?;
    let at = state
        .composer
        .unsent
        .iter()
        .position(|unsent| unsent.echo.id == id);
    let unsent = match at {
        Some(at) => state.composer.unsent.remove(at),
        None => {
            // One the agent took and never recorded (`session/unrecorded.rs`). gxserver delivered
            // its id, and answers it as sent, so a Retry goes under a new one.
            let at =
                state.pending.sends.iter().position(|send| {
                    send.id == id && crate::session::unrecorded::is_marked(send)
                })?;
            let echo = state.pending.sends.remove(at);
            UnsentSend {
                typed: echo.text.clone(),
                text: echo.text.clone(),
                mode: SubmissionMode::Send,
                image_paths: echo.image_paths.clone(),
                send_request_id: None,
                interrupt: false,
                paused: false,
                uncertain: None,
                echo,
            }
        }
    };
    state.messages.new_composition_identity();
    state.core.request_publish();
    Some(unsent)
}

/// Retry on a row that was not sent: the same message goes again, under its first id when
/// gxserver can still take that once, as the row it is.
pub fn retry_unsent(state: &mut ChatState, context: &ChatContext, prompt_id: &str) -> Vec<Effect> {
    if uncertain(state, prompt_id) == Some(Uncertain::Masked) {
        return Vec::new();
    }
    let Some(unsent) = take_unsent(state, prompt_id) else {
        return Vec::new();
    };
    let send_request_id = unsent
        .send_request_id
        .clone()
        .or_else(|| (context.random_ids[0] != 0).then(|| context.random_id(0)));
    // Retry can get a new delivery id. Put the press on that id before the queue call is built.
    if unsent.paused {
        if let Some(name) = send_request_id.as_deref() {
            crate::composer::queue_early::pause_waiting(state, name);
        }
    }
    let (phase, pending_id) = match unsent.mode {
        SubmissionMode::Queue => (SendPhase::QueueText, None),
        _ => {
            // Its echo is back as a send on its way, where it stood.
            let mut echo = unsent.echo.clone();
            echo.startup_delivery = None;
            let pending_id = echo.id.clone();
            state.pending.sends.push(echo);
            (SendPhase::SendText, Some(pending_id))
        }
    };
    let submission = Submission {
        text: unsent.text.clone(),
        // The draft this message left the chat box as is long gone; it goes as the text it is.
        version: None,
        mode: unsent.mode,
        cancelled: false,
        image_paths: unsent.image_paths.clone(),
        phases: vec![phase],
        request: None,
        storage: None,
        pending_id,
        marker: None,
        refresh_after_send: false,
        handoff: false,
        awaiting_gate: false,
        drawn: true,
        send_request_id,
        interrupt: unsent.interrupt,
        draft_unsaved: false,
        auto_compact: false,
        typed: (unsent.typed != unsent.text).then(|| unsent.typed.clone()),
        attaching: None,
        retry: None,
        slow: false,
        resend: true,
        unsend: None,
        start_paused: unsent.paused,
    };
    let effects = crate::composer::send::start_or_wait(state, context, submission);
    state.core.publish_after(&effects);
    effects
}

/// Edit on a row that was not sent: the row goes and its words are the chat box's again.
pub fn edit_unsent(state: &mut ChatState, prompt_id: &str) -> Vec<Effect> {
    match take_unsent(state, prompt_id) {
        Some(unsent) => vec![crate::composer::send::submission_failed(
            unsent.mode,
            &crate::extras::reply_cards::for_editing(state, unsent.typed),
        )],
        None => Vec::new(),
    }
}

/// Remove on a row that was not sent.
pub fn remove_unsent(state: &mut ChatState, prompt_id: &str) -> Vec<Effect> {
    take_unsent(state, prompt_id);
    Vec::new()
}

/// The rows of the messages that were not sent, oldest first, for the composition.
pub fn unsent_rows(state: &ChatState) -> Vec<PendingSend> {
    state
        .composer
        .unsent
        .iter()
        .map(|unsent| unsent.echo.clone())
        .collect()
}

/// What the echo of the head submission says under its bubble, as the `startupDelivery` its drawn
/// row carries: held by the gate (`send::held_echo`), waiting to go again, or still out. `None`
/// for a send on its ordinary way.
pub fn echo_note(state: &ChatState) -> Option<(String, StartupDelivery)> {
    if let Some((pending_id, words)) = crate::composer::send::held_echo(state) {
        let delivery = StartupDelivery {
            prompt_id: format!(
                "{}{pending_id}",
                crate::session::composition::HELD_BY_GATE_PREFIX
            ),
            state: "waiting".to_string(),
            error_message: None,
            wait_reason: Some(words),
            slow_start: None,
        };
        return Some((pending_id, delivery));
    }
    let submission = state.composer.submitting.as_ref()?;
    let pending_id = submission.pending_id.clone()?;
    let (state_name, wait_reason) = match (&submission.retry, submission.slow) {
        (Some(retry), _) => ("waiting", Some(retry.words.clone())),
        (None, true) => ("sending", None),
        (None, false) => return None,
    };
    let delivery = StartupDelivery {
        prompt_id: format!("{SENDING_PROMPT_PREFIX}{pending_id}"),
        state: state_name.to_string(),
        error_message: None,
        wait_reason,
        slow_start: None,
    };
    Some((pending_id, delivery))
}

/// What the document's `sendHeld` says: why the head message has not gone yet, for the host's
/// send log. The gate's words, or a retry's.
pub fn held_words(state: &ChatState) -> Option<String> {
    crate::composer::send::held_echo(state)
        .map(|(_, words)| words)
        .or_else(|| {
            state
                .composer
                .submitting
                .as_ref()
                .and_then(|submission| submission.retry.as_ref())
                .map(|retry| retry.words.clone())
        })
}

/// A message the chat box just sent, for the row the host draws before the core has it.
pub struct SentRow<'a> {
    /// The send's `sendRequestId`, which names the row.
    pub id: &'a str,
    pub text: &'a str,
    /// The session's agent (the document's `agent`).
    pub agent: Option<&'a str>,
    /// The agent is working (the document's `working`): the message waits behind its turn.
    pub working: bool,
    /// It has waited a moment: the row carries the spinner of a message on its way.
    pub on_its_way: bool,
    /// The host's session list, which names the sessions a message mentions.
    pub sessions: Arc<Vec<KnownSession>>,
}

/// A chat holding only `row`'s message as the echo the core draws at Enter, for [`sent_row`].
/// The host makes its own context from it (the clock, the timezone, how it writes a time).
pub fn sent_row_state(row: &SentRow, now_ms: i64) -> ChatState {
    let mut state = ChatState::default();
    state.session.agent = row.agent.map(str::to_string);
    state.transcript_view.session_directory = Arc::clone(&row.sessions);
    state.transcript_view.session_directory_revision = 1;
    let echo = PendingSend {
        id: row.id.to_string(),
        // The text the transcript will record (`run_head` draws the echo the same way).
        text: crate::composer::quote_pills::expand_quote_pills(
            &crate::composer::review_comments::expand_held_pills(row.text),
        ),
        sent_at_ms: now_ms,
        sent_while_working: row.working && !crate::session::sends::steers_into_running_turn(&state),
        startup_delivery: row.on_its_way.then(|| StartupDelivery {
            prompt_id: format!("{SENDING_PROMPT_PREFIX}{}", row.id),
            state: "sending".to_string(),
            error_message: None,
            wait_reason: None,
            slow_start: None,
        }),
        ..Default::default()
    };
    state.messages.composed = crate::session::pending::pending_sends_as_messages(&[echo]);
    state
}

/// What the transcript's user rows must read as to be the message the chat box sent as `text`: the
/// content key the echo is matched by (`session::pending::content_key`), of the text as the echo
/// draws it.
pub fn sent_text_key(text: &str) -> String {
    let drawn = crate::composer::quote_pills::expand_quote_pills(
        &crate::composer::review_comments::expand_held_pills(text),
    );
    crate::session::pending::content_key(&drawn, &[])
}

/// How many user rows of a built transcript read as `key` ([`sent_text_key`]): the core's own
/// echoes and the rows the agent recorded.
///
/// CDXC:SessionChat 2026-12-03 WHY: GitHub #1049. The chat box's row for a message it just sent
/// (apps/desktop/src/app/native_chat/send_watch.rs) gave way only when the core listed the send
/// in `sendsTaken`, with no other end. A core that never lists it (a chat the host let go and
/// started again, so the box sends it to a core that holds no record of it) left that row
/// spinning forever beside the core's own copy. The host counts the rows reading as the message
/// at Enter and lets its row go once there are more.
pub fn rows_reading_as(items: &[TranscriptItem], key: &str) -> usize {
    items
        .iter()
        .filter(|item| match item {
            TranscriptItem::Message { message } => user_model_reads_as(message, key),
            _ => false,
        })
        .count()
}

fn user_model_reads_as(model: &serde_json::Value, key: &str) -> bool {
    crate::session::pending::user_model_content_key(model).is_some_and(|model_key| model_key == key)
}

/// The transcript row of the one message in a [`sent_row_state`], projected as every row is.
pub fn sent_row(state: &ChatState, context: &ChatContext) -> Option<TranscriptItem> {
    crate::transcript::rows::rows(state, context)
        .into_iter()
        .next()
}

/// Produces the `on_its_way = true` ("sending" spinner) variant from a single projected
/// [`sent_row`] by patching the projected JSON in place instead of running projection twice.
pub fn sent_row_on_its_way(plain: &TranscriptItem, id: &str) -> TranscriptItem {
    let mut waiting = plain.clone();
    if let TranscriptItem::Message { message } = &mut waiting {
        let model = Arc::make_mut(message);
        if let Some(map) = model.as_object_mut() {
            // Mirrors `pending_sends_as_messages`: `queued` is false once `startup_delivery` is
            // set, and `ChatMessage::queued` is omitted when false.
            map.remove("queued");
            map.insert(
                "startupDelivery".to_string(),
                serde_json::json!({
                    "promptId": format!("{SENDING_PROMPT_PREFIX}{id}"),
                    "state": "sending",
                }),
            );
        }
        if model["interAgentMessage"].is_object() {
            crate::transcript::agent_message_card::dress_received(model);
        }
    }
    waiting
}
