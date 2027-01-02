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
//! handoff to the terminal, a picture that could not be saved, and a message another computer held
//! for its day and returned. One whose computer can't be reached and that nothing could hold is a
//! row like the others (`keep_away`). Supersedes the 2026-10-07 rule on `start_or_wait` that one failed
//! send takes the sends behind it back to the composer: they are their own messages and go on.
//! SEE-ALSO: `tests/send_delivery.rs` (each rule, driven as a host drives the core),
//! apps/desktop/src/app/native_chat/send_watch.rs (the box's half), startup_delivery.rs and
//! apps/mobile/app/src/chat/native/transcript/SystemRows.tsx (the row's note).

use std::sync::Arc;

use ghostex_gx_protocol::StartupDelivery;
use serde::{Deserialize, Serialize};

use crate::composer::arrived::Wish;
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
    let words = crate::session::computer::waiting_words(state, code).unwrap_or(words);
    let away = crate::session::computer::holds_refusal(state, code);
    let at_once = crate::session::computer::broke_off(state) && away;
    let Some(submission) = state.composer.submitting.as_mut() else {
        return false;
    };
    // An Escape that arrived while the call was out ends it instead.
    if submission.cancelled || !delivering(submission) {
        return false;
    }
    // A Side chat's question has no id: asked again after a lost answer, it starts a second one.
    if away
        && submission.phases.first() == Some(&SendPhase::SendText)
        && crate::composer::side_chat::side_chat_question(&submission.text).is_some()
    {
        return false;
    }
    let (attempts, delay) = if at_once {
        (0, 0)
    } else {
        let attempts = submission.retry.as_ref().map_or(0, |retry| retry.attempts) + 1;
        let delay = unreachable_retry_delay_ms(attempts - 1).min(SEND_RETRY_MAX_DELAY_MS);
        (attempts, delay)
    };
    submission.request = None;
    submission.slow = false;
    submission.retry = Some(SendRetry { attempts, words });
    state
        .core
        .timers
        .arm(SEND_RETRY_TIMER, context.now_ms, delay as f64);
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
    let mut unsent = unsent_of(state, context, &submission);
    // This refusal is the computer's answer about it.
    unsent.uncertain = false;
    push_failed_unsent_row(state, unsent, message, code);
    state.core.timers.cancel(SEND_SLOW_TIMER);
    state.core.refusal_claimed = true;
    state.core.clear_error();
    true
}

/// The message of a submission that is over without being sent, as the row it becomes.
pub(super) fn unsent_of(
    state: &mut ChatState,
    context: &ChatContext,
    submission: &Submission,
) -> UnsentSend {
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
            let echo = state.pending.sends.remove(at);
            // One that goes again keeps its time, which its place and its day count from.
            PendingSend {
                sent_at_ms: submission.sent_at_ms,
                ..echo
            }
        }
    };
    as_unsent(state, submission, echo)
}

fn as_unsent(state: &ChatState, submission: &Submission, echo: PendingSend) -> UnsentSend {
    UnsentSend {
        echo,
        typed: submission.typed_text().to_string(),
        text: submission.text.clone(),
        mode: submission.mode,
        image_paths: submission.image_paths.clone(),
        send_request_id: submission.send_request_id.clone(),
        interrupt: submission.interrupt,
        away: false,
        uncertain: submission.tried,
        interrupted: None,
        paused: crate::composer::queue_early::is_paused(state, submission),
        waits: false,
        pictures_at_ms: None,
        pairing: submission.pairing.clone(),
    }
}

/// The session's computer could not be reached in time and nothing could hold the message for it:
/// it stays in the chat, in the order it was sent.
///
/// CDXC:SessionChat 2026-12-31 WHY:
/// The row waits for its Retry also once the computer is back, and a new message goes past it: the
/// person saw "Not sent", so nothing goes out that nobody pressed. One the phone keeps is no such
/// row ([`keep_here`]).
pub(crate) fn keep_away(state: &mut ChatState, mut unsent: UnsentSend, reason: &str) {
    unsent.away = true;
    push_failed_unsent_row(state, unsent, reason, None);
    let unsent = &mut state.composer.unsent;
    unsent.sort_by_key(|unsent| unsent.echo.sent_at_ms);
}

/// The session's computer can't be reached, no other computer holds the message, and this device
/// keeps it: it goes by itself once the computer is there (`session/computer.rs`, `settle_kept`).
/// Its row is drawn as a held one; the record says "Not sent" beside it for an app from before.
pub(crate) fn keep_here(state: &mut ChatState, mut unsent: UnsentSend, reason: &str) {
    unsent.waits = true;
    keep_away(state, unsent, reason);
}

/// The messages this device keeps go, in the order they were sent, each under its first id like a
/// Retry. What another computer still holds was waited for (`session/computer.rs`, `settle_kept`).
pub(crate) fn send_kept(state: &mut ChatState, context: &ChatContext) -> Vec<Effect> {
    let kept = state.composer.unsent.iter().filter(|unsent| unsent.waits);
    let rows: Vec<String> = kept
        .map(|unsent| format!("{UNSENT_PROMPT_PREFIX}{}", unsent.echo.id))
        .collect();
    // All are off the shelf before the first one goes: none waits behind another there.
    let kept: Vec<UnsentSend> = rows
        .iter()
        .filter_map(|row| take_unsent(state, row))
        .collect();
    let mut effects = Vec::new();
    for unsent in kept {
        effects.extend(resend(state, context, unsent, true));
    }
    effects
}

/// A message still trying to reach a computer that is away, or going there again, as the record
/// keeps it: the app may be closed before it is given to anybody ([`keep_here`]), and then it is one
/// this device keeps.
pub(super) fn waiting_as_kept(
    state: &ChatState,
    context: &ChatContext,
    submission: &Submission,
) -> Option<UnsentSend> {
    // The ones behind the first wait for the same connection.
    let head = state.composer.submitting.as_ref();
    let waits = submission.resend
        || head.is_some_and(|head| head.retry.is_some())
        || crate::session::computer::holds_sends(state);
    (waits && delivering(submission))
        .then(|| as_kept(state, context, submission))
        .flatten()
}

/// A message that has not been delivered yet, as one this device keeps ([`keep_here`]). `None` for
/// one it can't send by itself later: one whose pictures are still on their way, or that was
/// pressed away.
pub(super) fn as_kept(
    state: &ChatState,
    context: &ChatContext,
    submission: &Submission,
) -> Option<UnsentSend> {
    let sends = !submission.handoff
        && !submission.cancelled
        && matches!(
            submission.mode,
            SubmissionMode::Send | SubmissionMode::Queue
        )
        && (submission.phases.iter())
            .any(|phase| matches!(phase, SendPhase::SendText | SendPhase::QueueText))
        && submission.attaching.is_none()
        && !submission.typed_text().trim().is_empty()
        && crate::composer::side_chat::side_chat_question(&submission.text).is_none();
    let id = submission.send_request_id.as_deref().filter(|_| sends)?;
    if crate::composer::queue_early::holds(state, Some(id))
        && !crate::composer::queue_early::is_paused(state, submission)
    {
        return None;
    }
    let echo = match submission.pending_id.as_deref() {
        Some(pending_id) => {
            let mut sends = state.pending.sends.iter();
            sends.find(|entry| entry.id == pending_id)?.clone()
        }
        // One that queues has no bubble until it waits here.
        None => queued_echo(
            id,
            submission.typed_text(),
            &submission.image_paths,
            submission.sent_at_ms,
        ),
    };
    let mut unsent = as_unsent(state, submission, echo);
    unsent.away = true;
    unsent.waits = crate::session::computer::keeps(state, &unsent);
    unsent.waits.then_some(unsent)
}

/// The bubble of a message that queues, for when it waits on this device.
pub(super) fn queued_echo(
    id: &str,
    typed: &str,
    image_paths: &[String],
    sent_at_ms: i64,
) -> PendingSend {
    PendingSend {
        id: format!("queue:{id}"),
        text: typed.to_string(),
        image_paths: image_paths.to_vec(),
        sent_at_ms,
        after_message_timestamp: Some(sent_at_ms),
        ..PendingSend::default()
    }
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
            away: false,
            uncertain: false,
            interrupted: None,
            paused: false,
            waits: false,
            pictures_at_ms: None,
            pairing: None,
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
        .interrupted
}

/// A safety copy was being delivered when its server stopped. Leave a visible
/// choice, never a draft the next Enter could send again.
pub(super) fn keep_uncertain(
    state: &mut ChatState,
    context: &ChatContext,
    text: &str,
    queued: bool,
    paused: bool,
    status: Uncertain,
) {
    let id = crate::session::sends::begin_send(state, context, text, &[]);
    let Some(at) = state.pending.sends.iter().position(|entry| entry.id == id) else {
        return;
    };
    let echo = state.pending.sends.remove(at);
    let pairing = crate::session::computer::pairing(state);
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
            away: false,
            uncertain: false,
            interrupted: Some(status),
            waits: false,
            pictures_at_ms: None,
            pairing,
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
        unsent.interrupted.get_or_insert(Uncertain::Whole);
        unsent.waits = false;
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
    away: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    uncertain: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    interrupted: Option<Uncertain>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    paused: bool,
    /// It goes by itself once its computer is there.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    waits: bool,
    /// An older core must not automatically send a row before its uploads have finished.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pictures_at_ms: Option<i64>,
    /// Another computer was being asked to hold it, and may do so.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    asked: bool,
    /// The pairing it was written for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pairing: Option<String>,
    /// The row's own words for why.
    error: String,
}

/// What tells one state of a row on the record from the next ([`KeptUnsent::mark`]).
pub(crate) type RowMark = ([bool; 4], Option<String>, Option<Uncertain>, Option<i64>);

impl KeptUnsent {
    /// What may change of it while it is on the record: whether it goes by itself, whether the agent
    /// may have it, whether it is paused there, whether another computer may hold it, and the
    /// pairing it is for.
    pub(crate) fn mark(&self) -> RowMark {
        let flags = [self.waits, self.uncertain, self.paused, self.asked];
        (
            flags,
            self.pairing.clone(),
            self.interrupted,
            self.pictures_at_ms,
        )
    }

    pub(crate) fn sent_at_ms(&self) -> i64 {
        self.row.sent_at_ms
    }

    /// Another computer is being asked to hold it.
    pub(crate) fn asked(self) -> Self {
        Self {
            asked: true,
            ..self
        }
    }

    /// A message of an earlier run that this device sends again. A call with it may have left.
    pub(crate) fn may_have_arrived(self) -> Self {
        Self {
            uncertain: true,
            ..self
        }
    }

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
                away: false,
                uncertain: false,
                interrupted: Some(Uncertain::Masked),
                waits: false,
                pictures_at_ms: None,
                asked: false,
                pairing: unsent.pairing.clone(),
                error: Uncertain::Masked.sentence().to_string(),
            };
        }
        Self {
            row: KeptSend::of(&unsent.echo),
            // Clients predating picture uploads retry this field verbatim. They can still
            // show the whole draft, but an empty payload cannot deliver just the words.
            text: if crate::composer::kept_pictures::missing(unsent) {
                Some(String::new())
            } else {
                (unsent.text != unsent.typed).then(|| unsent.text.clone())
            },
            mode: unsent.mode,
            image_paths: unsent.image_paths.clone(),
            send_request_id: unsent.send_request_id.clone(),
            interrupt: unsent.interrupt,
            away: unsent.away,
            uncertain: unsent.uncertain,
            interrupted: unsent.interrupted,
            paused: unsent.paused,
            waits: unsent.waits && unsent.pictures_at_ms.is_none(),
            pictures_at_ms: unsent.pictures_at_ms.filter(|_| unsent.waits),
            asked: false,
            pairing: unsent.pairing.clone(),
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
pub(crate) fn restore_unsent(
    state: &mut ChatState,
    context: &ChatContext,
    kept: KeptUnsent,
    typed: String,
) {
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
    if kept.asked {
        crate::session::computer::may_be_held(state, context, kept.send_request_id.as_deref());
    }
    if kept.pictures_at_ms.is_some() {
        take(state, kept.send_request_id.as_deref());
    }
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
        away: kept.away,
        // Another computer that was asked for it may have given it to the agent since.
        uncertain: kept.uncertain || kept.asked,
        interrupted: kept.interrupted,
        paused: kept.paused,
        waits: (kept.waits || kept.pictures_at_ms.is_some()) && kept.interrupted.is_none(),
        pictures_at_ms: kept.pictures_at_ms,
        pairing: kept.pairing,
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
                away: false,
                uncertain: false,
                interrupted: None,
                paused: false,
                waits: false,
                pictures_at_ms: None,
                pairing: None,
                echo,
            }
        }
    };
    crate::composer::arrived::forget(state, unsent.send_request_id.as_deref());
    state.messages.new_composition_identity();
    state.core.request_publish();
    Some(unsent)
}

/// Retry on a row that was not sent: the same message goes again, under its first id when
/// gxserver can still take that once, as the row it is. Where only the connection was missing, the
/// ones sent before it that miss it too go first, so no message overtakes an earlier one.
pub fn retry_unsent(state: &mut ChatState, context: &ChatContext, prompt_id: &str) -> Vec<Effect> {
    if uncertain(state, prompt_id) == Some(Uncertain::Masked) {
        return Vec::new();
    }
    let id = prompt_id.strip_prefix(UNSENT_PROMPT_PREFIX);
    let unsent = &state.composer.unsent;
    let pressed = unsent
        .iter()
        .position(|unsent| Some(unsent.echo.id.as_str()) == id);
    // An upload belongs to its original pairing. Retry must neither adopt that row under
    // another pairing nor take later rows past a picture the phone still owes.
    if let Some(at) = pressed {
        if unsent[..=at]
            .iter()
            .any(|row| row.waits && row.pictures_at_ms.is_some())
        {
            return crate::session::computer::reconnect(state)
                .into_iter()
                .collect();
        }
        if crate::composer::kept_pictures::missing(&unsent[at]) {
            return give_to_box(state, context, prompt_id);
        }
    }
    let pressed = pressed.filter(|at| unsent[*at].away);
    let mut rows: Vec<String> = unsent[..pressed.unwrap_or(0)]
        .iter()
        .filter(|unsent| unsent.away && unsent.send_request_id.is_some())
        .filter(|unsent| !crate::composer::kept_pictures::missing(unsent))
        // One for the computer before goes only by its own Retry.
        .filter(|unsent| {
            crate::session::computer::is_its_computer(state, unsent.pairing.as_deref())
        })
        .map(|unsent| format!("{UNSENT_PROMPT_PREFIX}{}", unsent.echo.id))
        .collect();
    rows.push(prompt_id.to_string());
    let mut effects = Vec::new();
    if pressed.is_some() {
        effects.extend(crate::session::computer::reconnect(state));
    }
    for row in rows {
        if let Some(mut unsent) = take_unsent(state, &row) {
            unsent.pairing = crate::session::computer::pairing(state);
            effects.extend(resend(state, context, unsent, false));
        }
    }
    effects
}

/// The message of a row goes again.
pub(crate) fn resend(
    state: &mut ChatState,
    context: &ChatContext,
    unsent: UnsentSend,
    past_held: bool,
) -> Vec<Effect> {
    let send_request_id = unsent
        .send_request_id
        .clone()
        .or_else(|| (context.random_ids[0] != 0).then(|| context.random_id(0)));
    if let (true, Some(id)) = (unsent.paused, send_request_id.as_deref()) {
        crate::composer::queue_early::pause_waiting(state, id);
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
        unanswered_since: crate::session::computer::count_from_now(state, context),
        sent_at_ms: unsent.echo.sent_at_ms,
        tried: unsent.uncertain,
        past_held,
        resend: true,
        unsend: None,
        start_paused: unsent.paused,
        pairing: unsent.pairing,
    };
    let effects = crate::composer::send::start_or_wait(state, context, submission);
    state.core.publish_after(&effects);
    effects
}

/// Edit on a row that was not sent: the row goes and its words are the chat box's again. One that
/// may have arrived is asked about first (`composer/arrived.rs`).
pub fn edit_unsent(state: &mut ChatState, context: &ChatContext, prompt_id: &str) -> Vec<Effect> {
    crate::composer::arrived::ask_first(state, context, prompt_id, Wish::Edit)
        .unwrap_or_else(|| give_to_box(state, context, prompt_id))
}

pub(super) fn give_to_box(
    state: &mut ChatState,
    context: &ChatContext,
    prompt_id: &str,
) -> Vec<Effect> {
    let Some(unsent) = take_unsent(state, prompt_id) else {
        return Vec::new();
    };
    let mut effects =
        crate::session::computer::revoke_hold(state, unsent.send_request_id.as_deref());
    let typed = crate::extras::reply_cards::for_editing(state, unsent.typed);
    let id = unsent.send_request_id.as_ref().unwrap_or(&unsent.echo.id);
    crate::composer::unsend::hand_to_box(state, id, &typed);
    if unsent.away {
        // Sent again unchanged, it is the same message to the computer.
        state.composer.failed_send =
            unsent
                .send_request_id
                .map(|send_request_id| crate::state::FailedSend {
                    text: unsent.text,
                    mode: unsent.mode,
                    send_request_id,
                });
    }
    effects.push(crate::composer::send::submission_failed(
        unsent.mode,
        &typed,
    ));
    effects
}

/// Remove on a row that was not sent.
pub fn remove_unsent(state: &mut ChatState, context: &ChatContext, prompt_id: &str) -> Vec<Effect> {
    crate::composer::arrived::ask_first(state, context, prompt_id, Wish::Remove)
        .unwrap_or_else(|| drop_unsent(state, prompt_id))
}

pub(super) fn drop_unsent(state: &mut ChatState, prompt_id: &str) -> Vec<Effect> {
    let id = take_unsent(state, prompt_id).and_then(|unsent| unsent.send_request_id);
    crate::session::computer::revoke_hold(state, id.as_deref())
}

/// The rows of the messages that were not sent, oldest first, for the composition.
pub fn unsent_rows(state: &ChatState) -> Vec<PendingSend> {
    state
        .composer
        .unsent
        .iter()
        .map(|unsent| {
            let mut echo = unsent.echo.clone();
            if unsent.waits {
                echo.startup_delivery =
                    Some(crate::session::computer::kept_delivery(state, &echo.id));
            }
            echo
        })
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
