//! The send path: `send`, `queue`, `compact`, `handoff`, `receiveHandoff`, `interrupt`, `sendKey`.
//!
//! Port of the `send`/`queue`/`compact`, `handoff`, `receiveHandoff`, `interrupt` and `sendKey`
//! arms of `packages/shared/session-chat-controller/native-host.ts`, of
//! `deliverChatSubmission` (`submission.ts`), `sendSessionChatOptionAware` (`option-command.ts`)
//! and of the `send`, `sendKey`, `queuePrompt`, `pushDraft` and `interrupt` callbacks in
//! `controller.ts`.
//!
//! **The shape.** The TypeScript arm awaits five or six things in a row and its closing
//! `publish(controller.current())` runs after the last of them. The core cannot await, so the
//! same order is a list of [`SendPhase`]s on [`Submission`], one answer at a time: the head phase
//! is in flight, its answer runs the next one, and the arm's publish lands when the list empties
//! (`CoreState::publish_awaits`).
//!
//! **What stays with family a.** The optimistic echo, the "Ran /x" marker, the keystroke marker
//! and the Stop suppression are the pending matcher's rules, so this file calls
//! `crate::session::sends` for every one of them and never writes `state.pending` itself.
//!
//! **What stays with the host.** `draftSubmitted`, `submissionFailed` and `draftReceived` are the
//! composer field's own bookkeeping (`docs/2026-09-21/rust-chat/HOST-TODO.md` section 2), and the
//! handoff id is a `crypto.randomUUID()` the core has no source for. All three ride out as
//! [`Effect::HostAction`].

mod terminal;
pub use terminal::*;

use serde_json::{json, Value};

use crate::composer::queue_press::{self, QueueMutation};
use crate::composer::storage::{
    encode_stored_draft, StoredDraftRecord, DRAFTS_STORE, DRAFT_PARK_STORE, DRAFT_RECEIVE_STORE,
    DRAFT_SUBMITTED_STORE,
};
use crate::composer::submission::{
    classify_draft_handoff, submission_steps, HandoffDisposition, StoredDraft, SubmissionMode,
    SubmissionStep,
};
use crate::effect::Effect;
use crate::event::StorageKey;
use crate::jsnum::js_number_of;
use crate::session::sends;
use crate::session::streaming::{classify_send, SendClassification};
use crate::state::Submission;
use crate::state::{ChatContext, ChatState};
use crate::wire::ChatRpcMethod;

/// One step of a submission, in the order the TypeScript runs it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SendPhase {
    /// A page box's text goes to the app instead of the agent (`crate::composer::page_box`).
    HandOver,
    /// The pictures still on their way into the chat box when Enter was pressed land first, and
    /// their references join the text (`crate::composer::attaching`).
    AwaitAttachments,
    /// `composer('write', {text, version, submitted: true})`: the submitted revision is durable
    /// before anything is delivered.
    WriteDraft,
    /// `composer('flush')`: the save outbox is on disk.
    FlushDraft,
    /// `chat.draft.push(text, version)`, which is `setSessionChatDraft`.
    PushDraft,
    /// `send('/compact')`, the first half of a compact.
    SendCompact,
    /// `send(text, version)` through `sendSessionChatOptionAware`.
    SendText,
    /// `queue(text, version)`, which is `queueSessionChatPrompt`.
    QueueText,
    /// `composer('submitted', {text, version})`: clear the stored draft, record the send, flush.
    MarkSubmitted,
    /// `composer('park', {text, version})`: the draft is the terminal's now.
    ParkDraft,
}

/// CDXC:SessionChat 2026-12-21 DECISION: Q2195, only the ordinary Send button and
/// shortcut wait for a busy agent. Use the same decision for the preview and submission.
/// Do not gate on can_queue here: submission_steps must refuse an unavailable queue.
pub(super) fn ordinary_send_queues(state: &ChatState, text: &str, has_images: bool) -> bool {
    state.core.queue_while_working
        && crate::session::working::is_working(state)
        // The message is the answer to a safety check's card: queued, it would wait for a turn
        // that waits for it.
        && !crate::questions::model_switch::is_open(state)
        && !state.composer.clear_armed
        && !state.composer.compact_prompt_open
        && !crate::questions::page_import::is_exported_answers(text)
        // Line-leading commands (including /side and /btw) keep their agent-specific handling.
        && matches!(classify_send(text, &[], None), SendClassification::Chat)
        // Answers collected in the chat box go as a tapped one does (`questions/box_answers.rs`).
        && !(state.core.answer_tap_in_chat && crate::questions::box_answers::is_answers(text))
        && (has_images || state.composer.attachment_slots.iter().any(|slot| slot.hold.is_none())
            || crate::questions::inline_answers::typed_answers(state, text).is_none())
}

/// Whether answers collected in the chat box wait for the agent to finish its turn, when the
/// Advanced setting says so, as a click's do (`forms::dispatch_answers`).
pub(super) fn answers_queue(state: &ChatState, text: &str) -> bool {
    use crate::questions::{answer_pills::expand_cards, box_answers::is_answers};
    state.core.answers_wait_for_idle
        && crate::composer::document::queue(state)
            .capabilities
            .can_queue
        && (state.core.answer_tap_in_chat && is_answers(text) || expand_cards(text).is_some())
}

/// `send`, `queue` and `compact`, which are one arm in the TypeScript.
///
/// `interrupt` is interrupt and send (Ctrl+Enter, the Send menu, the phone's More actions); see
/// [`interrupts_turn`].
pub fn begin(
    state: &mut ChatState,
    context: &ChatContext,
    mode: SubmissionMode,
    text: &str,
    version: Option<crate::composer::queue::DraftVersion>,
    image_paths: Vec<String>,
    interrupt: bool,
    caret: Option<usize>,
) -> Vec<Effect> {
    begin_named(
        state,
        context,
        mode,
        text,
        version,
        image_paths,
        interrupt,
        caret,
        None,
    )
}

/// [`begin`], for a send the chat box named itself: `named` is the `sendRequestId` it chose at
/// Enter (`composer/delivery.rs`), which every attempt of this message goes under.
#[allow(clippy::too_many_arguments)]
pub fn begin_named(
    state: &mut ChatState,
    context: &ChatContext,
    mode: SubmissionMode,
    text: &str,
    version: Option<crate::composer::queue::DraftVersion>,
    image_paths: Vec<String>,
    interrupt: bool,
    caret: Option<usize>,
    named: Option<String>,
) -> Vec<Effect> {
    begin_with_pause(
        state,
        context,
        mode,
        text,
        version,
        image_paths,
        interrupt,
        caret,
        named,
        false,
    )
}

/// [`begin_named`], with `start_paused` for Stash (Q3826): queues the message already paused,
/// even when the agent is idle.
#[allow(clippy::too_many_arguments)]
pub fn begin_with_pause(
    state: &mut ChatState,
    context: &ChatContext,
    mode: SubmissionMode,
    text: &str,
    version: Option<crate::composer::queue::DraftVersion>,
    image_paths: Vec<String>,
    interrupt: bool,
    caret: Option<usize>,
    named: Option<String>,
    start_paused: bool,
) -> Vec<Effect> {
    // The answers an exported page gave, pasted into the chat box, go to gxserver's import, which
    // sends the agent the page's own answers message (`questions/page_import.rs`).
    if !start_paused
        && mode != SubmissionMode::Compact
        && image_paths.is_empty()
        && crate::questions::page_import::is_exported_answers(text)
    {
        return crate::questions::page_import::import(state, text, true);
    }
    // A block that clears on its own does not refuse: the delivery phase waits for it instead.
    if let Some(refused) = crate::composer::document::send_refused(state) {
        state.core.fail(refused, None);
        return vec![submission_failed(mode, text)];
    }
    // A message that waited out its Unsend took its identity at Enter, and the pictures and the
    // draft in the chat box now are the next message's.
    let waited = state.composer.unsend.leaving.is_some();
    let version = version.map(|version| {
        if waited {
            version
        } else {
            unconsumed_version(state, context, version)
        }
    });
    // The stand-ins of uploads still on their way never leave: their landed references go where
    // the first one stood (`upload_tokens.rs`, `attaching.rs`). The text without them goes as the
    // draft's next revision, since the draft may have been saved with them under this one.
    let (stripped, first_stand_in) = crate::composer::upload_tokens::strip_upload_tokens(text);
    let text = if first_stand_in.is_some() {
        stripped.as_str()
    } else {
        text
    };
    let caret = first_stand_in.or(caret);
    let version = match version {
        Some(version) if first_stand_in.is_some() => Some(crate::composer::queue::DraftVersion {
            revision: version.revision + 1,
            ..version
        }),
        version => version,
    };
    // A question card's pill in the chat box goes as the answers message it holds, as the card's
    // own Send answers sends it (`questions/box_answers.rs`): the draft's next revision, for the
    // reason given at the envelope below.
    let written = text;
    let collected = mode != SubmissionMode::Compact && answers_queue(state, written);
    let cards = crate::questions::answer_pills::expand_cards(written);
    let text = cards.as_deref().unwrap_or(text);
    let version = match (&cards, version) {
        (Some(_), Some(version)) => Some(crate::composer::queue::DraftVersion {
            revision: version.revision + 1,
            ..version
        }),
        (_, version) => version,
    };
    // A message that only answers one-click questions goes as the answers their pills send (the
    // SessionChat 2026-11-06 DECISION on `typed_answers`): this send carries the first, and each
    // other goes as its own answers message, as a click on its pill would send it.
    // Pictures still on their way into the chat box when Enter was pressed go with this message.
    let attaching_waits = !waited
        && state
            .composer
            .attachment_slots
            .iter()
            .any(|slot| slot.hold.is_none());
    let mut answers = match mode {
        SubmissionMode::Compact => None,
        _ if start_paused || !image_paths.is_empty() || attaching_waits => None,
        _ => crate::questions::inline_answers::typed_answers(state, text),
    }
    .unwrap_or_default();
    let typed = (!answers.is_empty() || cards.is_some()).then(|| written.to_string());
    let envelope = (!answers.is_empty()).then(|| {
        let (form, first) = answers.remove(0);
        crate::transcript::question_forms::answers_message(&form, &first)
    });
    let text = envelope.as_deref().unwrap_or(text);
    // gxserver keeps each revision's text and refuses a send whose text differs from it, and the
    // typed words may have been saved under this revision already while the reader paused: the
    // envelope goes as the draft's next revision.
    let version = match (&envelope, version) {
        (Some(_), Some(version)) => Some(crate::composer::queue::DraftVersion {
            revision: version.revision + 1,
            ..version
        }),
        (_, version) => version,
    };
    // A skill typed by hand goes as the pill a pick writes (CDXC:AgentSkills 2026-11-08 on
    // `pill_typed_skills`), as the draft's next revision for the same reason as the envelope above.
    let pilled = match (mode, &envelope) {
        (SubmissionMode::Compact, _) | (_, Some(_)) => None,
        _ => crate::composer::skill_invocation::pill_typed_skills(
            text,
            state.composer.sources.skills.as_deref().unwrap_or_default(),
            state.session.agent.as_deref(),
        ),
    };
    let text = pilled.as_deref().unwrap_or(text);
    let version = match (&pilled, version) {
        (Some(_), Some(version)) => Some(crate::composer::queue::DraftVersion {
            revision: version.revision + 1,
            ..version
        }),
        (_, version) => version,
    };
    // A side chat starts now whatever the main agent is doing: it is never queued behind it, and
    // Stash refuses it (`actions::submit_now`).
    let side_chat = crate::composer::side_chat::starts_side_chat(state, text);
    let mode = if side_chat && mode == SubmissionMode::Queue {
        SubmissionMode::Send
    } else if collected
        || (envelope.is_some()
            && state.core.answers_wait_for_idle
            && crate::composer::document::queue(state)
                .capabilities
                .can_queue)
    {
        // Answers typed as "Q12: words" wait for the agent as well (`answers_queue`).
        SubmissionMode::Queue
    } else {
        mode
    };
    let failed = state.composer.failed_send.clone();
    let send_request_id = submission_send_request_id(state, context, mode, text, named);
    // The same message as before, whose first copy may have arrived.
    let tried = failed.is_some_and(|failed| Some(failed.send_request_id) == send_request_id);
    if start_paused {
        if let Some(id) = send_request_id.as_deref() {
            crate::composer::queue_early::pause_waiting(state, id);
        }
    }
    let capabilities = crate::composer::document::queue(state).capabilities;
    let steps = match submission_steps(
        text,
        version.as_ref(),
        mode,
        capabilities.can_sync_draft,
        capabilities.can_queue,
    ) {
        Ok(steps) => steps,
        Err(message) => {
            state.core.fail(message, None);
            return vec![submission_failed(mode, text)];
        }
    };
    // The draft leaves with its pictures; a refusal re-inserts the text and counts them again.
    // (One that waited out its Unsend left at Enter; the draft there now is another one.)
    if !waited {
        state.composer.draft_attachment_count = 0;
        // The send pushes its own final revision, so a push still waiting for a pause would only race it.
        crate::composer::draft_sync::cancel_pending_push(state);
    }
    let attaching = (!waited)
        .then(|| crate::composer::attaching::claim(state, context, text, caret))
        .flatten();
    // One that waited out its Unsend was written at its Enter.
    let pairing = written_under(state);
    let unsend = crate::composer::unsend::take_ticket(state);
    let mut phases = vec![SendPhase::WriteDraft, SendPhase::FlushDraft];
    // Already saved while it waited: pushing it again would put it over what was typed since.
    let pushed = unsend.as_ref().is_some_and(|ticket| ticket.pushed) && envelope.is_none();
    for step in &steps {
        if pushed && matches!(step, SubmissionStep::PushDraft { .. }) {
            continue;
        }
        phases.push(match step {
            SubmissionStep::PushDraft { .. } => SendPhase::PushDraft,
            // CDXC:Drafts 2026-11-24 WHY: only Compact & Send's own `/compact` goes out without the
            // draft's revision. A `/compact` the user typed is that draft and is sent with it, as
            // the TypeScript controller did: taking it for Compact & Send's step left the draft
            // unconsumed on gxserver, so every other device offered "/compact" back as a Saved
            // draft (found testing Native Antigravity on Linux).
            SubmissionStep::Send { .. } if mode == SubmissionMode::Compact => {
                SendPhase::SendCompact
            }
            SubmissionStep::Send { .. } => SendPhase::SendText,
            SubmissionStep::Queue { .. } => SendPhase::QueueText,
        });
    }
    phases.push(SendPhase::MarkSubmitted);
    if attaching.is_some() {
        phases.insert(0, SendPhase::AwaitAttachments);
    }
    let interrupt = interrupt && !side_chat && interrupts_turn(state, mode);
    if interrupt {
        raise_interrupted_toast(state, context);
    }
    let mut submission = Submission {
        text: text.to_string(),
        version,
        mode,
        cancelled: false,
        image_paths,
        phases,
        request: None,
        storage: None,
        pending_id: None,
        marker: None,
        refresh_after_send: state.session.available_agents.is_some(),
        handoff: false,
        awaiting_gate: false,
        drawn: false,
        send_request_id,
        interrupt,
        // A transport without draft sync still keeps the local recovery record.
        // The receiving computer has no revision to consume with the send.
        draft_unsaved: !capabilities.can_sync_draft,
        typed,
        auto_compact: mode == SubmissionMode::Compact
            && state.composer.compact_prompt_auto_run.is_some(),
        attaching,
        retry: None,
        slow: false,
        unanswered_since: None,
        sent_at_ms: context.now_millis(),
        tried,
        past_held: false,
        resend: false,
        unsend,
        start_paused,
        pairing,
    };
    let mut effects = crate::session::computer::kept_go_first(state, context);
    draw_at_enter(state, context, &mut submission);
    effects.extend(start_or_wait(state, context, submission));
    for (form, more) in answers {
        effects.extend(crate::questions::forms::dispatch_answers(
            state, context, &form, more,
        ));
    }
    effects
}

/// The pairing the message being sent now was written under.
pub(super) fn written_under(state: &ChatState) -> Option<String> {
    match &state.composer.unsend.leaving {
        Some(leaving) => leaving.pairing.clone(),
        None => crate::session::computer::pairing(state),
    }
}

/// Whether an interrupt and send stops a turn: only a plain send to a working agent does. An idle
/// agent just receives the message, and Compact & Send and the queue wait for the turn anyway.
///
/// CDXC:SessionChat 2026-10-11 DECISION:
/// User: "I'm having to switch to terminal to press ctrl + return in order to interrupt and send a prompt. should be able to send this from the chat view without switching to terminal view." Ctrl+Enter in the chat box (and Interrupt & Send in the Send button's menu, and in More actions on the phone) stops the agent's running turn and sends the message at once, the way Claude Code's Ctrl+Enter does in the terminal. gxserver types the agent's own keys for it (session_chat_queue_runtime/send.rs).
pub fn interrupts_turn(state: &ChatState, mode: SubmissionMode) -> bool {
    mode == SubmissionMode::Send && crate::session::working::is_working(state)
}

/// The red "Agent was interrupted" toast, for 2 seconds.
fn raise_interrupted_toast(state: &mut ChatState, context: &ChatContext) {
    state.composer.interrupted_toast = true;
    state.core.timers.arm(
        INTERRUPTED_TOAST_TIMER,
        context.now_ms,
        crate::composer::policy::INTERRUPTED_TOAST_MS as f64,
    );
    state.core.request_publish();
}

/// CDXC:SessionChat 2026-10-07 DECISION:
/// User: "When I press Enter to send a message and there's an image (or maybe even without an image), the text I wrote doesn't instantly disappear from the chat box and appear in the chat transcript. Please fix this, I want this to be INSTANT." The echo (or the "Ran /x" marker, or the queued row) is drawn and published on the Enter itself, before the draft save, the gxserver draft push and the send that follow it; the closing publish of the send's chain (`CoreState::publish_awaits`) had held it until gxserver finished typing the message, about 1.2 seconds. A failed or refused send drops it again and the composer gets the text back with the error, as before.
fn draw_at_enter(state: &mut ChatState, context: &ChatContext, submission: &mut Submission) {
    // A side chat's question shows in the side chat, not in this transcript.
    if crate::composer::side_chat::starts_side_chat(state, &submission.text) {
        submission.drawn = true;
        return;
    }
    // Nobody typed the countdown's `/compact`: the working strip shows it running, and its own row
    // says why once it is done (`transcript/compaction.rs`).
    if submission.auto_compact {
        submission.drawn = true;
        return;
    }
    let body = match submission.mode {
        // gxserver turns each review comment, terminal and quote pill into its block before the agent
        // reads it, so the echo draws the block the transcript will record; drawn with the pill,
        // the echo never matched that row and stayed as a second bubble.
        SubmissionMode::Send => Some(crate::composer::quote_pills::expand_quote_pills(
            &crate::composer::review_comments::expand_held_pills(&submission.text),
        )),
        SubmissionMode::Compact => Some("/compact".to_string()),
        // The queued row is drawn from the submission itself (`composer::document::queue`).
        SubmissionMode::Queue => None,
    };
    if let Some(body) = body {
        let images = match submission.mode {
            SubmissionMode::Send => submission.image_paths.clone(),
            _ => Vec::new(),
        };
        let drawn = draw_agent_send(state, context, &body, &images);
        submission.pending_id = drawn.pending_id;
        submission.marker = drawn.marker;
        // The bubble shows at once, even for pictures alone with no words yet; it is no transcript
        // row's echo until its pictures are in (composer/attaching.rs).
        let attaching = submission.attaching.is_some() && submission.mode == SubmissionMode::Send;
        if attaching && submission.pending_id.is_none() && body.trim().is_empty() {
            submission.pending_id = Some(sends::begin_send(state, context, "", &[]));
        }
        if let (Some(pending_id), true) = (submission.pending_id.as_deref(), attaching) {
            sends::update_attaching_send(state, pending_id, &body, false);
        }
    }
    submission.drawn = true;
    state.core.request_publish();
}

/// Starts a submission, or holds it behind the one in flight.
///
/// CDXC:SessionChat 2026-10-07 WHY:
/// The composer used to ignore Enter until the previous send settled (gxserver answers a send only after it has typed it, 1.1 to 1.6 seconds), so a quick follow-up stayed in the box. Sends now line up here in order, each with its own `sendRequestId`, and one that fails or is cancelled takes every send behind it back to the composer with it, so nothing is delivered out of order and nothing typed is lost.
pub(crate) fn start_or_wait(
    state: &mut ChatState,
    context: &ChatContext,
    submission: Submission,
) -> Vec<Effect> {
    // A new message is what the Agent not responding card waits on next.
    if submission.mode == SubmissionMode::Send {
        crate::extras::composer_cards::end_stop_watch(state);
    }
    if state.composer.submitting.is_some() {
        state.composer.waiting.push(submission);
        return Vec::new();
    }
    state.composer.submitting = Some(submission);
    run_head(state, context)
}

/// The submission ahead ended: the next one waiting starts.
///
/// The ones an Escape cancelled while they waited go back to the composer instead, together; a
/// send typed after that Escape still goes out.
fn start_next(state: &mut ChatState, context: &ChatContext) -> Vec<Effect> {
    if state.composer.submitting.is_some() {
        return Vec::new();
    }
    let mut effects = Vec::new();
    let mut returned: Option<(SubmissionMode, String)> = None;
    while !state.composer.waiting.is_empty() {
        let next = state.composer.waiting.remove(0);
        if !next.cancelled {
            state.composer.submitting = Some(next);
            break;
        }
        if may_have_arrived(&next) && crate::session::computer::remote(state).is_some() {
            effects.extend(keep_as_row(state, context, next, STOPPED));
            continue;
        }
        undo_drawn(state, next.pending_id.as_deref(), next.marker.as_ref());
        crate::composer::attaching::release(state, next.attaching.as_ref());
        effects.extend(crate::composer::unsend::drop_copy(
            state,
            next.unsend.clone(),
        ));
        if next.handoff {
            effects.push(Effect::HostAction {
                action: "draftHandoffToTerminalFailed".to_string(),
                params: Box::new(json!({ "error": "The session chat send was cancelled." })),
            });
        } else {
            let typed = next.typed_text().to_string();
            returned = Some(match returned {
                Some((mode, text)) => (mode, format!("{text}\n{typed}")),
                None => (next.mode, typed),
            });
        }
    }
    if let Some((mode, text)) = returned {
        state
            .core
            .fail("The session chat send was cancelled.".to_string(), None);
        effects.push(submission_failed(mode, &text));
    }
    effects.extend(run_head(state, context));
    effects
}

/// CDXC:SessionChat 2026-10-05 WHY:
/// gxserver delivers one `sendRequestId` at most once (server session_chat_send_requests.rs). Each Enter names its submission with a fresh id, except Enter on the same text right after that submission's call failed: a timed-out call may still have been delivered (a phone's SSH call gives up after 75 seconds while gxserver keeps typing), so the retry reuses the id and gxserver answers from the first attempt instead of typing the message twice. A refusal gxserver could not settle (`sendOutcomeUnknown`) is not reused, or the same text could never be sent again. Without host entropy the id is left to gxserver: a constant id would make every later send a duplicate.
fn submission_send_request_id(
    state: &mut ChatState,
    context: &ChatContext,
    mode: SubmissionMode,
    text: &str,
    named: Option<String>,
) -> Option<String> {
    // One that waited out its Unsend got its id at Enter (`unsend.rs`, `name_as_before`), and so did
    // gxserver's own copy of it: under two ids it would be two messages. What came back to the chat
    // box since is for the next Enter.
    let waited = crate::composer::unsend::waited(state);
    let retried = id_from_before(state, mode, text).filter(|_| !waited);
    let failed = state.composer.failed_send.as_ref();
    if !waited || failed.map(|failed| &failed.send_request_id) == named.as_ref() {
        state.composer.failed_send = None;
    }
    // The id the chat box chose at Enter comes before one made here: the box sends its action
    // again under it when it cannot see the action taken (`composer/delivery.rs`).
    retried
        .or(named)
        .or_else(|| (context.random_ids[0] != 0).then(|| context.random_id(0)))
}

/// The id these words went under before, when that call failed or they came back to the chat box. A
/// message that waits out its Unsend may have taken it already.
pub(super) fn id_from_before(
    state: &ChatState,
    mode: SubmissionMode,
    text: &str,
) -> Option<String> {
    let failed = state.composer.failed_send.as_ref()?;
    // Sent or queued: gxserver knows the id from either. The first copy may be what the agent works
    // on by now, which makes the same Enter a queued one.
    let plain = |mode| matches!(mode, SubmissionMode::Send | SubmissionMode::Queue);
    let same = failed.mode == mode || (plain(failed.mode) && plain(mode));
    let mut waiting = state.composer.unsend.waiting.iter();
    (same && failed.text == text && !waiting.any(|waiting| waiting.id == failed.send_request_id))
        .then(|| failed.send_request_id.clone())
}

/// Remembers a submission whose send or queue call failed, for [`submission_send_request_id`].
fn remember_failed_send(state: &mut ChatState, code: Option<&str>) {
    let Some(submission) = state.composer.submitting.as_ref() else {
        return;
    };
    state.composer.failed_send = failed_send_of(submission, code);
}

fn failed_send_of(
    submission: &crate::state::Submission,
    code: Option<&str>,
) -> Option<crate::state::FailedSend> {
    let delivering = matches!(
        submission.phases.first(),
        Some(SendPhase::SendCompact | SendPhase::SendText | SendPhase::QueueText)
    );
    submission
        .send_request_id
        .clone()
        .filter(|_| delivering && code != Some("sendOutcomeUnknown"))
        .map(|send_request_id| crate::state::FailedSend {
            text: submission.text.clone(),
            mode: submission.mode,
            send_request_id,
        })
}

/// Whether gxserver's receipts say this revision (or a later one of the same draft) was already sent.
pub(super) fn is_consumed(
    state: &ChatState,
    version: &crate::composer::queue::DraftVersion,
) -> bool {
    state
        .session
        .synced_draft
        .as_ref()
        .and_then(|draft| draft.get("consumedDrafts"))
        .and_then(Value::as_array)
        .is_some_and(|receipts| {
            receipts.iter().any(|receipt| {
                receipt.get("draftId").and_then(Value::as_str) == Some(&version.draft_id)
                    && js_number_of(receipt.get("revision"))
                        .is_some_and(|revision| revision >= version.revision as f64)
            })
        })
}

/// The identity a send goes out under: a fresh one when the composer's is already sent.
///
/// CDXC:Drafts 2026-09-27 WHY:
/// gxserver refuses a send whose draft revision it already consumed ("The submitted draft revision is no longer available"), which is right for a retried copy of one submission. But the composer can still hold a consumed identity when the user presses Enter: on 2026-09-27 a "continue" typed under revision 11 of one draft went out at 09:40, and at 18:16 Enter sent "continue" again under that same revision. The save before the send was silently ignored as obsolete, the send bounced, and the text only went on the second Enter because the restored text had a new identity. A user's Enter is a new submission, so it gets a new identity here; a retry of one submission keeps its own and is still refused.
pub(super) fn unconsumed_version(
    state: &ChatState,
    context: &ChatContext,
    version: crate::composer::queue::DraftVersion,
) -> crate::composer::queue::DraftVersion {
    if !is_consumed(state, &version) {
        return version;
    }
    crate::composer::queue::DraftVersion {
        draft_id: context.random_id(1),
        revision: 1,
    }
}

/// Runs the head phase, or finishes the submission when the list has run out.
fn run_head(state: &mut ChatState, context: &ChatContext) -> Vec<Effect> {
    let Some(submission) = state.composer.submitting.as_ref() else {
        return Vec::new();
    };
    let Some(phase) = submission.phases.first().copied() else {
        let sent = (!submission.handoff).then(|| {
            (
                submission.typed_text().to_string(),
                submission.version.clone(),
            )
        });
        let mut effects = finish(state);
        if let Some((text, version)) = sent {
            effects.extend(crate::questions::box_answers::sent(
                state,
                context,
                &text,
                version.as_ref(),
            ));
        }
        effects.extend(start_next(state, context));
        return effects;
    };
    let sent_at_ms = submission.sent_at_ms;
    // CDXC:SessionChat 2026-09-17 WHY:
    // Escape can arrive while a draft save is pending, before the daemon has a send to cancel.
    // Both renderers must cancel here as well so the recovered draft is not delivered after the
    // interrupt.
    if submission.cancelled
        && matches!(
            phase,
            SendPhase::AwaitAttachments
                | SendPhase::SendCompact
                | SendPhase::SendText
                | SendPhase::QueueText
        )
    {
        return stop_head(state, context);
    }
    if earlier_goes_first(state, phase) {
        return run_head(state, context);
    }
    // Behind the messages still held for the computer, also once it is back: they go first. So do
    // the ones this device keeps, and one that failed again just now and is about to be kept.
    let waits_its_turn = crate::session::computer::keeps_earlier(state)
        || crate::session::computer::hands_over_earlier(state, sent_at_ms)
        || crate::session::computer::held_ahead(state, context)
            && state
                .composer
                .submitting
                .as_ref()
                .is_some_and(|submission| !submission.past_held);
    let away = crate::session::computer::holds_sends(state)
        && !crate::session::computer::may_try(state, context);
    let written_for = (state.composer.submitting.as_ref()).and_then(|head| head.pairing.as_deref());
    let goes = crate::session::computer::is_its_computer(state, written_for);
    if holds_head(state, phase) && (away || waits_its_turn || !goes || too_old(state, context)) {
        return hold_head(state, context);
    }
    let leaves = matches!(
        phase,
        SendPhase::PushDraft | SendPhase::SendCompact | SendPhase::SendText | SendPhase::QueueText
    );
    if leaves && !goes {
        return leave_head(state, context);
    }
    if matches!(
        phase,
        SendPhase::PushDraft | SendPhase::SendText | SendPhase::QueueText
    ) {
        crate::session::computer::arm_check(state, context);
    }
    if phase == SendPhase::AwaitAttachments {
        // Still waiting for a picture: its landing (or failure) runs the head again.
        if state
            .composer
            .submitting
            .as_ref()
            .is_some_and(|submission| submission.attaching.is_some())
        {
            return Vec::new();
        }
        if let Some(submission) = state.composer.submitting.as_mut() {
            submission.phases.remove(0);
        }
        return run_head(state, context);
    }
    let Some(submission) = state.composer.submitting.as_ref() else {
        return Vec::new();
    };
    let text = submission.text.clone();
    let version = submission.version.clone();
    let handoff = submission.handoff;
    let interrupt = submission.interrupt && phase == SendPhase::SendText;
    let queued_text = match submission.mode {
        SubmissionMode::Queue => text.trim().to_string(),
        _ => text.clone(),
    };
    match phase {
        // Answered above.
        SendPhase::AwaitAttachments => Vec::new(),
        SendPhase::HandOver => {
            let mut effects = vec![crate::composer::page_box::hand_over(state, submission)];
            if let Some(submission) = state.composer.submitting.as_mut() {
                submission.phases.remove(0);
            }
            effects.extend(run_head(state, context));
            effects
        }
        SendPhase::WriteDraft => {
            // A send that waited behind another can start after the user has typed the next
            // message under a new identity; the stored draft is that message now, not this one.
            if !handoff && holds_newer_typing(state, &text, version.as_ref()) {
                if let Some(submission) = state.composer.submitting.as_mut() {
                    submission.phases.remove(0);
                }
                return run_head(state, context);
            }
            let key = draft_key(state);
            let record = StoredDraftRecord {
                text: text.clone(),
                updated_at: Some(context.now_millis() as f64),
                version: version.clone(),
                submitted: !handoff,
                parked: false,
            };
            state.composer.stored_draft = Some(record.clone());
            wait_storage(state, key.clone());
            vec![Effect::WriteStorage {
                key,
                value: Some(encode_stored_draft(&record)),
                durable: false,
            }]
        }
        SendPhase::FlushDraft => {
            wait_storage(state, flush_key());
            vec![Effect::FlushStorage {
                store: DRAFTS_STORE.to_string(),
            }]
        }
        SendPhase::PushDraft => {
            let request_id = state.core.allocate_request_id();
            wait_request(state, request_id);
            owe_answer(state, context, phase);
            vec![Effect::SendRpc {
                request_id,
                method: ChatRpcMethod::SetSessionChatDraft,
                params: Box::new(json!({
                    "clientId": state.identity.client_id,
                    "content": text,
                    "draftVersion": version,
                })),
            }]
        }
        SendPhase::SendCompact | SendPhase::SendText => {
            let automatic = phase == SendPhase::SendCompact && submission.auto_compact;
            let (body, version, images, send_request_id) = match phase {
                SendPhase::SendCompact => (
                    "/compact".to_string(),
                    None,
                    Vec::new(),
                    submission
                        .send_request_id
                        .as_ref()
                        .map(|id| format!("{id}-compact")),
                ),
                _ => (
                    text,
                    version.filter(|_| !submission.draft_unsaved),
                    submission.image_paths.clone(),
                    submission.send_request_id.clone(),
                ),
            };
            if !submission.drawn {
                // gxserver turns each review comment, terminal and quote pill into its block before the agent reads
                // it (send_session_chat_message_with_draft), so the echo shows the same text the
                // transcript will record.
                let echoed = crate::composer::quote_pills::expand_quote_pills(
                    &crate::composer::review_comments::expand_held_pills(&body),
                );
                let drawn = draw_agent_send(state, context, &echoed, &images);
                adopt_send(state, drawn);
            }
            if let Some(question) = (phase == SendPhase::SendText)
                .then(|| crate::composer::side_chat::side_chat_question(&body))
                .flatten()
                .filter(|_| crate::composer::side_chat::side_chat_available(state))
            {
                let request_id = state.core.allocate_request_id();
                wait_request(state, request_id);
                return vec![Effect::SendRpc {
                    request_id,
                    method: ChatRpcMethod::StartSideChat,
                    params: Box::new(json!({ "question": question, "draftVersion": version })),
                }];
            }
            if hold_for_gate(state, context) {
                return Vec::new();
            }
            let request_id = state.core.allocate_request_id();
            wait_request(state, request_id);
            owe_answer(state, context, phase);
            crate::composer::delivery::call_left(state, context);
            let mut effect = agent_send_rpc(
                request_id,
                &body,
                version,
                &images,
                send_request_id.as_deref(),
            );
            if let Effect::SendRpc { params, .. } = &mut effect {
                if interrupt {
                    params["interrupt"] = json!(true);
                }
                if phase == SendPhase::SendText {
                    crate::composer::unsend::name_copy(state, context, params);
                }
            }
            if let (true, Effect::SendRpc { params, .. }) = (automatic, &mut effect) {
                params["compactReason"] = json!(crate::transcript::compaction::BEFORE_SENDING);
            }
            vec![effect]
        }
        SendPhase::QueueText => {
            let start_paused = submission.start_paused;
            let send_request_id = submission.send_request_id.clone();
            let version = version.filter(|_| !submission.draft_unsaved);
            let mut params = json!({ "text": queued_text, "draftVersion": version });
            if !submission.image_paths.is_empty() {
                params["imagePaths"] = json!(submission.image_paths);
            }
            if !start_paused && hold_for_gate(state, context) {
                return Vec::new();
            }
            let request_id = state.core.allocate_request_id();
            wait_request(state, request_id);
            owe_answer(state, context, phase);
            crate::composer::delivery::call_left(state, context);
            if let Some(id) = send_request_id {
                params["sendRequestId"] = json!(id);
                crate::composer::queue_early::mark(state, Some(&id), &mut params);
            } else if start_paused {
                params["paused"] = json!(true);
            }
            crate::composer::unsend::name_copy(state, context, &mut params);
            vec![Effect::SendRpc {
                request_id,
                method: ChatRpcMethod::QueueSessionChatPrompt,
                params: Box::new(params),
            }]
        }
        SendPhase::MarkSubmitted => {
            let key = operation_key(state, DRAFT_SUBMITTED_STORE);
            wait_storage(state, key.clone());
            vec![Effect::WriteStorage {
                key,
                value: Some(json!({ "text": text, "version": version }).to_string()),
                durable: true,
            }]
        }
        SendPhase::ParkDraft => {
            let key = operation_key(state, DRAFT_PARK_STORE);
            if let Some(record) = state.composer.stored_draft.as_mut() {
                record.parked = true;
            }
            wait_storage(state, key.clone());
            vec![Effect::WriteStorage {
                key,
                value: Some(json!({ "text": text, "version": version }).to_string()),
                durable: true,
            }]
        }
    }
}

/// The head is about to leave, and one this device kept, sent before it, got back in line behind it:
/// they change places. The head stepped forward in the moment in which nobody had that one.
fn earlier_goes_first(state: &mut ChatState, phase: SendPhase) -> bool {
    let composer = &mut state.composer;
    let Some(head) = composer.submitting.as_ref().filter(|head| !head.handoff) else {
        return false;
    };
    let leaves = match phase {
        SendPhase::PushDraft | SendPhase::SendCompact | SendPhase::SendText => true,
        // Nothing goes between a compact and its message.
        SendPhase::QueueText => head.mode != SubmissionMode::Compact,
        _ => false,
    };
    let waiting = composer.waiting.iter().enumerate();
    let earlier = waiting
        .filter(|(_, next)| next.past_held && !next.cancelled && next.sent_at_ms < head.sent_at_ms)
        .min_by_key(|(_, next)| next.sent_at_ms);
    let Some((at, _)) = earlier.filter(|_| leaves) else {
        return false;
    };
    let earlier = composer.waiting.remove(at);
    if let Some(mut head) = composer.submitting.replace(earlier) {
        head.request = None;
        head.storage = None;
        composer.waiting.insert(0, head);
    }
    true
}

/// Whether the head phase is one a held message can stand for: a plain send or queue of text the
/// user typed, not a compact, a handoff to the terminal or a Side chat.
fn holds_head(state: &ChatState, phase: SendPhase) -> bool {
    let Some(submission) = state.composer.submitting.as_ref() else {
        return false;
    };
    matches!(
        phase,
        SendPhase::PushDraft | SendPhase::SendText | SendPhase::QueueText
    ) && matches!(
        submission.mode,
        SubmissionMode::Send | SubmissionMode::Queue
    ) && !submission.handoff
        && !submission.text.trim().is_empty()
        && crate::composer::side_chat::side_chat_question(&submission.text).is_none()
}

/// The head submission becomes a held message: its echo gives way to the held row, the chat box
/// stays clear, and the sends waiting behind it go on (and are held too while the computer is
/// offline).
fn hold_head(state: &mut ChatState, context: &ChatContext) -> Vec<Effect> {
    if let Some(mut effects) = crate::composer::queue_early::keep_from_agent(state, context) {
        effects.extend(start_next(state, context));
        state.core.publish_after(&effects);
        return effects;
    }
    let Some(submission) = state.composer.submitting.clone() else {
        return Vec::new();
    };
    if submission.cancelled {
        return stop_head(state, context);
    }
    let unsent = crate::composer::delivery::unsent_of(state, context, &submission);
    crate::composer::arrived::given_up(state, &submission);
    undo_optimistic(state);
    if let Some(submission) = state.composer.submitting.as_mut() {
        submission.request = None;
        submission.storage = None;
    }
    state.core.clear_error();
    let mut effects = crate::session::computer::hold(state, context, unsent, submission.past_held);
    effects.extend(finish(state));
    effects.extend(start_next(state, context));
    state.core.publish_after(&effects);
    effects
}

/// The head was written under another pairing of its computer's entry, and nothing can hold it (a
/// compact, a Side chat's question, pictures alone): it goes no further. Pictures stay in the chat
/// as "Not sent", and words are the chat box's again.
fn leave_head(state: &mut ChatState, context: &ChatContext) -> Vec<Effect> {
    let reason =
        crate::composer::delivery_words::set_up_again(&crate::session::computer::name(state));
    let pictures = |submission: &mut Submission| {
        matches!(
            submission.mode,
            SubmissionMode::Send | SubmissionMode::Queue
        ) && !submission.handoff
            && submission.typed_text().trim().is_empty()
            && !submission.image_paths.is_empty()
    };
    let mut effects = Vec::new();
    if let Some(submission) = state.composer.submitting.take_if(pictures) {
        effects.extend(keep_as_row(state, context, submission, &reason));
        effects.extend(start_next(state, context));
    } else {
        remember_failed_send(state, None);
        undo_optimistic(state);
        effects.extend(fail(state, context, &reason, None));
    }
    state.core.publish_after(&effects);
    effects
}

/// Stop reached a message that was not delivered yet: it goes nowhere else, and its words are the
/// chat box's again. Sent again unchanged it keeps its id, since this copy may have arrived.
fn stop_head(state: &mut ChatState, context: &ChatContext) -> Vec<Effect> {
    let mut effects = keep_those_that_left(state, context);
    remember_failed_send(state, None);
    undo_optimistic(state);
    effects.extend(fail(
        state,
        context,
        "The session chat send was cancelled.",
        None,
    ));
    state.core.publish_after(&effects);
    effects
}

/// CDXC:SessionChat 2026-12-31 WHY:
/// Stop gives all that waits back to the chat box as one text, which can only go out under an id
/// of its own. A message to another computer whose call had left already, and did arrive, would
/// then reach the agent twice. With others beside it, it stays in the chat as "Not sent" under its
/// own id, where `composer/arrived.rs` finds out; the ones that never left go to the box.
fn keep_those_that_left(state: &mut ChatState, context: &ChatContext) -> Vec<Effect> {
    let mut effects = Vec::new();
    let all = || {
        state
            .composer
            .submitting
            .iter()
            .chain(&state.composer.waiting)
    };
    let texts = all()
        .filter(|submission| !submission.handoff && !submission.typed_text().trim().is_empty())
        .count();
    if texts < 2
        || !all().any(may_have_arrived)
        || crate::session::computer::remote(state).is_none()
    {
        return effects;
    }
    let mut back = Vec::new();
    let waiting = std::mem::take(&mut state.composer.waiting);
    for submission in state.composer.submitting.take().into_iter().chain(waiting) {
        if !may_have_arrived(&submission) {
            back.push(submission);
            continue;
        }
        effects.extend(keep_as_row(state, context, submission, STOPPED));
    }
    // A handoff's text never left the box, so a text to give back leads (`fail`).
    back.sort_by_key(|submission| submission.handoff);
    let mut back = back.into_iter();
    state.composer.submitting = back.next();
    state.composer.waiting = back.collect();
    effects
}

const STOPPED: &str = "You stopped it.";

/// A message that does not go on now, and that its computer may have already: it stays in the chat
/// as "Not sent" under its own id.
pub(crate) fn keep_as_row(
    state: &mut ChatState,
    context: &ChatContext,
    submission: Submission,
    reason: &str,
) -> Vec<Effect> {
    let unsent = crate::composer::delivery::unsent_of(state, context, &submission);
    crate::composer::arrived::given_up(state, &submission);
    undo_drawn(
        state,
        submission.pending_id.as_deref(),
        submission.marker.as_ref(),
    );
    crate::composer::attaching::release(state, submission.attaching.as_ref());
    let effects = crate::composer::unsend::drop_copy(state, submission.unsend.clone());
    crate::composer::delivery::keep_away(state, unsent, reason);
    effects.into_iter().collect()
}

/// Whether a call with the message left without an answer, and its computer can be asked by its id.
fn may_have_arrived(submission: &Submission) -> bool {
    submission.tried
        && !submission.handoff
        && submission.send_request_id.is_some()
        && matches!(
            submission.mode,
            SubmissionMode::Send | SubmissionMode::Queue
        )
        && !submission.typed_text().trim().is_empty()
        && crate::composer::side_chat::side_chat_question(&submission.text).is_none()
}

/// The computer turned out to be offline while a message to it was still waiting for an answer
/// (Q1838 "check fast"): it is held now. Its late answer, if any, finds no submission to settle.
pub fn hold_in_flight(state: &mut ChatState, context: &ChatContext) -> Vec<Effect> {
    let in_flight = state
        .composer
        .submitting
        .as_ref()
        .is_some_and(|submission| {
            submission.request.is_some()
                && submission
                    .phases
                    .first()
                    .is_some_and(|phase| holds_head(state, *phase))
        });
    if !in_flight {
        return Vec::new();
    }
    hold_head(state, context)
}

/// The time a message kept going to its computer is over (`session/computer.rs`, `may_try`), its
/// call still out or waiting to go again: it is held now.
pub fn end_wait(state: &mut ChatState, context: &ChatContext) -> Vec<Effect> {
    let waits = state
        .composer
        .submitting
        .as_ref()
        .is_some_and(|submission| {
            (submission.request.is_some() || submission.retry.is_some())
                && !submission.awaiting_gate
                && submission
                    .phases
                    .first()
                    .is_some_and(|phase| holds_head(state, *phase))
        });
    if !waits {
        return Vec::new();
    }
    state
        .core
        .timers
        .cancel(crate::composer::delivery::SEND_RETRY_TIMER);
    hold_head(state, context)
}

/// The computer is back: a message waiting to go again goes now, not when its timer fires. Should
/// this try fail as well, the steps begin anew.
pub fn go_again(state: &mut ChatState, context: &ChatContext) -> Vec<Effect> {
    let waits = state
        .composer
        .submitting
        .as_ref()
        .is_some_and(|submission| {
            submission.retry.is_some() && submission.request.is_none() && !submission.awaiting_gate
        });
    if !waits {
        return Vec::new();
    }
    let submission = state.composer.submitting.as_mut();
    if let Some(retry) = submission.and_then(|submission| submission.retry.as_mut()) {
        retry.attempts = 0;
    }
    state
        .core
        .timers
        .cancel(crate::composer::delivery::SEND_RETRY_TIMER);
    let effects = run_head(state, context);
    state.core.publish_after(&effects);
    effects
}

/// A message to the agent is waiting for its call to answer.
pub fn delivering(state: &ChatState) -> bool {
    state
        .composer
        .submitting
        .as_ref()
        .is_some_and(|submission| {
            submission.request.is_some()
                && matches!(
                    submission.phases.first(),
                    Some(SendPhase::PushDraft | SendPhase::SendText | SendPhase::QueueText)
                )
        })
}

/// Whether the stored draft is text typed after this submission, under another identity.
pub(super) fn holds_newer_typing(
    state: &ChatState,
    text: &str,
    version: Option<&crate::composer::queue::DraftVersion>,
) -> bool {
    state.composer.stored_draft.as_ref().is_some_and(|stored| {
        !stored.text.is_empty()
            && stored.text != text
            && !stored.submitted
            && !stored.parked
            && stored.version.as_ref().map(|stored| &stored.draft_id)
                != version.map(|version| &version.draft_id)
    })
}

/// What one call to [`send_to_agent`] left behind, so the caller can undo it if the call fails.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AgentSend {
    pub request_id: u64,
    /// Family a's optimistic echo, for a chat send.
    pub pending_id: Option<String>,
    /// The "Ran /x" marker's command and stamp, for a catalog slash command.
    pub marker: Option<(String, i64)>,
}

/// `sendSessionChatOptionAware` plus `chat.send`: the pills move, the echo or the marker is
/// recorded, and the call goes out.
///
/// The echo and the marker are recorded BEFORE the call and undone when it fails, which is what
/// makes a send read as a new row the instant the user presses Enter. Public because family e's
/// option dispatch types a command into the agent through the same seam
/// (`onDispatchCommand` in `native-host.ts`, which was `option-command.ts`).
pub fn send_to_agent(
    state: &mut ChatState,
    context: &ChatContext,
    text: &str,
    version: Option<crate::composer::queue::DraftVersion>,
    image_paths: &[String],
) -> (AgentSend, Vec<Effect>) {
    let mut sent = draw_agent_send(state, context, text, image_paths);
    sent.request_id = state.core.allocate_request_id();
    let effect = agent_send_rpc(sent.request_id, text, version, image_paths, None);
    (sent, vec![effect])
}

/// The half of [`send_to_agent`] the user sees at once: the pills move and the echo or the marker
/// is recorded. `request_id` is left 0 for the caller to fill when the call leaves.
fn draw_agent_send(
    state: &mut ChatState,
    context: &ChatContext,
    text: &str,
    image_paths: &[String],
) -> AgentSend {
    // What the agent records, which is what the echo has to match: gxserver types a Claude skill
    // pill as its bare `/name`, so a draft that opens with one is a slash command to Claude.
    let agent_text =
        crate::composer::skill_invocation::agent_skill_text(text, state.session.agent.as_deref());
    let text = agent_text.as_ref();
    let catalog = crate::menus::option_catalog::session_option_catalog(
        &state.menus.model_catalog,
        state.session.agent.as_deref(),
    );
    state
        .menus
        .options
        .reconcile_typed_command(catalog.as_ref(), text, context.now_millis());
    // `classifySessionChatSend(text, commandCatalog)`: the controller passes no skill prefix, so a
    // `$token` is prose here even under Codex.
    let classification = classify_send(text, &command_catalog(), None);
    let mut pending_id = None;
    let mut marker = None;
    match classification {
        SendClassification::Chat if !text.trim().is_empty() || !image_paths.is_empty() => {
            // The bubble a message waited out its Unsend as becomes the send's echo.
            pending_id = Some(match crate::composer::unsend::take_echo(state) {
                Some(waited) => {
                    sends::update_attaching_send(state, &waited, text, true);
                    waited
                }
                None => sends::begin_send(state, context, text, image_paths),
            });
        }
        SendClassification::LocalCommand if image_paths.is_empty() => {
            pending_id = Some(sends::begin_shell_command_send(state, context, text));
        }
        SendClassification::Command => {
            let sent_at = sends::begin_command_marker(state, context, text);
            marker = Some((
                text.trim_matches(crate::session::text::is_js_space)
                    .to_string(),
                sent_at,
            ));
        }
        _ => {}
    }
    AgentSend {
        request_id: 0,
        pending_id,
        marker,
    }
}

/// Draws the first message of a new chat that moves into a worktree, in the chat it leaves: the
/// bubble it waited out its Unsend as, or a new one, in the words the agent will record. Taken back
/// with [`undo_agent_send`].
pub(crate) fn draw_moving_message(
    state: &mut ChatState,
    context: &ChatContext,
    text: &str,
    image_paths: &[String],
) -> AgentSend {
    let body = crate::composer::quote_pills::expand_quote_pills(
        &crate::composer::review_comments::expand_held_pills(text),
    );
    let drawn = draw_agent_send(state, context, &body, image_paths);
    state.core.request_publish();
    drawn
}

/// `chat.send`'s gxserver call.
fn agent_send_rpc(
    request_id: u64,
    text: &str,
    version: Option<crate::composer::queue::DraftVersion>,
    image_paths: &[String],
    send_request_id: Option<&str>,
) -> Effect {
    let mut params = json!({
        "text": text,
        "imagePaths": if image_paths.is_empty() { Value::Null } else { json!(image_paths) },
        "draftVersion": version,
    });
    if let Some(id) = send_request_id {
        params["sendRequestId"] = json!(id);
    }
    Effect::SendRpc {
        request_id,
        method: ChatRpcMethod::SendSessionChatMessage,
        params: Box::new(params),
    }
}

/// The submission's echo or marker, so a refusal can take it back.
fn adopt_send(state: &mut ChatState, sent: AgentSend) {
    if let Some(submission) = state.composer.submitting.as_mut() {
        submission.pending_id = sent.pending_id;
        submission.marker = sent.marker;
        submission.drawn = true;
    }
}

/// Parks the head delivery phase while the send gate is shut, answering whether it did.
///
/// The TypeScript's `holdUntilSendable`: [`release_held`] runs the phase again once the gate
/// clears, and an interrupt fails it at once.
fn hold_for_gate(state: &mut ChatState, context: &ChatContext) -> bool {
    let blocked = crate::composer::document::send_blocked(state, context).is_some();
    if let Some(submission) = state.composer.submitting.as_mut() {
        submission.awaiting_gate = blocked;
        if blocked {
            submission.request = None;
            submission.storage = None;
        }
    }
    if blocked {
        // Its echo now says why it waits (`held_echo`, part of the composition's key).
        state.core.request_publish();
    }
    blocked
}

/// Whether the send gate is known to be shut, so a copy of a message must not be made: it could go
/// out while the message itself is held.
pub(super) fn gate_shut(state: &ChatState) -> bool {
    state.composer.send_blocked_reason.is_some()
}

/// The echo of the message the gate holds, and the words it shows while it waits: its id in
/// `state.pending.sends` and `hold_words` (CDXC:SessionChat 2026-11-11 in composer/policy.rs).
pub fn held_echo(state: &ChatState) -> Option<(String, String)> {
    let submission = state.composer.submitting.as_ref()?;
    if !submission.awaiting_gate {
        return None;
    }
    let pending_id = submission.pending_id.clone()?;
    let words = crate::composer::document::send_hold(state)
        .unwrap_or_else(|| "Sends when the agent is ready.".to_string());
    Some((pending_id, words))
}

/// Settle hook: a delivery phase parked by [`hold_for_gate`] resumes once the gate is clear.
///
/// Runs after family e's settle, because the option dispatch that clears `optionSwitching` answers
/// there.
pub fn release_held(
    state: &mut ChatState,
    _event: &crate::event::Event,
    context: &ChatContext,
) -> Vec<Effect> {
    crate::composer::delivery::settle(state, context);
    let parked = state
        .composer
        .submitting
        .as_ref()
        .is_some_and(|submission| submission.awaiting_gate);
    // A send waiting to go again after a failure time can fix goes when its timer fires.
    let again = crate::composer::delivery::retry_due(state);
    // The retry runs whatever the gate says: its delivery phase parks itself behind a shut gate
    // (`hold_for_gate`), which this hook then resumes like any other held send.
    if !again && (!parked || crate::composer::document::send_blocked(state, context).is_some()) {
        return Vec::new();
    }
    let effects = if again && too_old(state, context) {
        hold_head(state, context)
    } else {
        run_head(state, context)
    };
    state.core.publish_after(&effects);
    effects
}

/// Whether the head message is from so long ago that its computer may have forgotten its id: an app
/// that slept for a day with the call out must not send it a second time. What becomes of it then
/// is what becomes of a message kept for a day (`session/computer.rs`, `settle_kept`).
fn too_old(state: &ChatState, context: &ChatContext) -> bool {
    let head = state.composer.submitting.as_ref();
    crate::session::computer::keeps_here(state)
        && head.is_some_and(|head| {
            let sent_at_ms = head.sent_at_ms;
            head.tried && !crate::session::computer::still_keeps(sent_at_ms, context.now_millis())
        })
}

/// Undoes one [`AgentSend`] whose call never reached the agent.
pub fn undo_agent_send(state: &mut ChatState, sent: &AgentSend) {
    if let Some(pending_id) = sent.pending_id.as_deref() {
        sends::drop_send(state, pending_id);
    }
    if let Some((command, sent_at)) = sent.marker.as_ref() {
        sends::drop_command_marker(state, command, *sent_at);
    }
}

/// The answer to the head phase arrived.
///
/// Answers `None` when the id or the key is not the submission's, so the caller can offer it to
/// whatever else is in flight.
pub fn settle_request(
    state: &mut ChatState,
    context: &ChatContext,
    request_id: u64,
    outcome: &crate::wire::RpcOutcome,
) -> Option<Vec<Effect>> {
    if state.composer.submitting.as_ref()?.request != Some(request_id) {
        return None;
    }
    let mut effects = Vec::new();
    match outcome {
        crate::wire::RpcOutcome::Ok { result } => {
            // A receipt that names a queue row makes the echo that row's optimistic twin.
            if let (Some(pending_id), Some(queued)) = (
                state
                    .composer
                    .submitting
                    .as_ref()
                    .and_then(|submission| submission.pending_id.clone()),
                result
                    .get("queuedPromptId")
                    .and_then(Value::as_str)
                    .map(str::to_string),
            ) {
                sends::adopt_queued_prompt_id(state, &pending_id, &queued);
            }
            let queued_as = (state.composer.submitting.as_ref())
                .filter(|submission| submission.phases.first() == Some(&SendPhase::QueueText))
                .and_then(|submission| submission.send_request_id.clone());
            crate::composer::queue_early::queued(state, queued_as.as_deref(), result);
            // Every queue mutation answers with the whole authoritative queue, so an optimistic
            // step that lost a race self-corrects on the next line instead of rolling back.
            if let Some(queue) = result.get("queue").and_then(Value::as_array) {
                // `setQueuePrompts(result.queue)`: the answer's own array, equal or not.
                let queue_version = result.get("queueVersion").and_then(Value::as_u64);
                crate::session::apply::apply_server_queue_versioned(
                    state,
                    queue,
                    queue_version,
                    true,
                );
            }
            // `setSyncedDraft((current) => mergeSessionChatDraftState(current, result.draft))`:
            // the receipts union, and a newer local revision wins over the answer's body.
            if let Some(draft) = result.get("draft") {
                state.session.synced_draft = Some(crate::document::SharedValue::from(
                    crate::session::fold::merge_draft_state(
                        state.session.synced_draft.as_deref(),
                        draft,
                    ),
                ));
                state.session.synced_draft_revision += 1;
            }
            // A Side chat send lists and opens the side chat it started.
            let started_side_chat = state
                .composer
                .submitting
                .as_ref()
                .is_some_and(|submission| {
                    submission.phases.first() == Some(&SendPhase::SendText)
                        && crate::composer::side_chat::side_chat_question(&submission.text)
                            .is_some()
                });
            if started_side_chat {
                crate::extras::side_chats::note_started(state, result);
            }
            if let Some(opened) = state
                .composer
                .submitting
                .as_ref()
                .filter(|submission| submission.phases.first() == Some(&SendPhase::SendText))
                .filter(|submission| {
                    crate::composer::side_chat::side_chat_question(&submission.text).is_some()
                })
                .and_then(|_| crate::extras::side_chats::opened_by_start(result))
            {
                effects.push(opened);
            }
            // A Ghostex Collab guest's message reaches the agent labelled with their name, or
            // waits for the owner as its own row, so the echo drawn at Enter never matches it.
            if crate::extras::collab::is_guest(state)
                && state
                    .composer
                    .submitting
                    .as_ref()
                    .is_some_and(|submission| {
                        submission.phases.first() == Some(&SendPhase::SendText)
                    })
            {
                if let Some(pending_id) = state
                    .composer
                    .submitting
                    .as_ref()
                    .and_then(|submission| submission.pending_id.clone())
                {
                    sends::drop_send(state, &pending_id);
                }
            }
            // It is there: a copy another computer may hold for it is not needed.
            let there = (state.composer.submitting.as_ref())
                .filter(|submission| {
                    let phase = submission.phases.first();
                    matches!(phase, Some(SendPhase::SendText | SendPhase::QueueText))
                })
                .and_then(|submission| submission.send_request_id.clone());
            crate::session::computer::unwanted(state, there.as_deref());
            if let Some(submission) = state.composer.submitting.as_mut() {
                let sent = submission.phases.first().copied();
                submission.request = None;
                // It went: whatever its row said about waiting or still sending is over.
                submission.retry = None;
                submission.slow = false;
                submission.unanswered_since = None;
                // The echo was drawn at Enter, so it stays undoable until its own delivery
                // answered; the draft push ahead of it can still be followed by a refused send.
                if matches!(sent, Some(SendPhase::SendCompact | SendPhase::SendText)) {
                    submission.pending_id = None;
                    submission.marker = None;
                }
                if !submission.phases.is_empty() {
                    submission.phases.remove(0);
                }
                // `if (chat.availableAgents) chat.refresh()`: a draft session's identity only
                // settles once the daemon has seen the first send.
                if sent == Some(SendPhase::SendText) && submission.refresh_after_send {
                    effects.extend(crate::session::reads::request_resync(state, context));
                }
            }
            effects.extend(run_head(state, context));
        }
        // A sleeping Cloud Box refuses the draft push ahead of a send; the send itself is what
        // wakes it (`session/cloud_box.rs`), so the submission goes on to it, without the draft
        // revision the box never saved (the woken box refused it: "The submitted draft revision is
        // no longer available").
        crate::wire::RpcOutcome::Err { code, .. }
            if crate::session::cloud_box::is_asleep(code.as_deref())
                && state
                    .composer
                    .submitting
                    .as_ref()
                    .is_some_and(|submission| {
                        submission.phases.first() == Some(&SendPhase::PushDraft)
                    }) =>
        {
            state.core.refusal_claimed = true;
            if let Some(submission) = state.composer.submitting.as_mut() {
                submission.request = None;
                submission.draft_unsaved = true;
                submission.phases.remove(0);
            }
            effects.extend(run_head(state, context));
        }
        // Its first copy was taken back (`composer/arrived.rs`), and that answer never came: no copy
        // under this id arrived or will, so the same words go as a new message.
        crate::wire::RpcOutcome::Err { code, .. } if code.as_deref() == Some("sendTakenBack") => {
            state.core.refusal_claimed = true;
            // A copy another computer still holds under the old id comes back refused as well.
            let old = (state.composer.submitting.as_ref())
                .and_then(|submission| submission.send_request_id.clone());
            crate::session::computer::unwanted(state, old.as_deref());
            let id = (context.random_ids[0] != 0).then(|| context.random_id(0));
            if let (Some(old), Some(id)) = (old.as_deref(), id.as_deref()) {
                crate::composer::queue_early::rename(state, old, id);
            }
            if let Some(submission) = state.composer.submitting.as_mut() {
                submission.request = None;
                submission.send_request_id = id;
                submission.tried = false;
            }
            effects.extend(run_head(state, context));
        }
        // A session on another computer that did not answer: the message is held on this
        // computer until it is back (`session/computer.rs`).
        crate::wire::RpcOutcome::Err { code, .. }
            if crate::session::computer::holds_refusal(state, code.as_deref())
                && state
                    .composer
                    .submitting
                    .as_ref()
                    .and_then(|submission| submission.phases.first().copied())
                    .is_some_and(|phase| holds_head(state, phase)) =>
        {
            // A phone changing networks is back in a moment: the same send goes again until the
            // host's time for it is over.
            if too_old(state, context)
                || !crate::session::computer::may_try(state, context)
                || !crate::composer::delivery::retry_later(state, context, code.as_deref())
            {
                // Answered now, so nothing is listened for any more.
                if let Some(submission) = state.composer.submitting.as_mut() {
                    submission.request = None;
                }
                effects.extend(hold_head(state, context));
            }
        }
        crate::wire::RpcOutcome::Err { message, code, .. } => {
            // A failure time can fix goes again by itself, and one it cannot fix leaves the
            // message in the chat saying so (`composer/delivery.rs`). Only what neither covers (a
            // compact, a handoff, a Side chat) still gives its text back to the chat box.
            if crate::composer::delivery::retry_later(state, context, code.as_deref()) {
                // Nothing to do until its timer fires.
            } else if crate::composer::delivery::keep_unsent(
                state,
                context,
                message,
                code.as_deref(),
            ) {
                effects.extend(start_next(state, context));
            } else {
                remember_failed_send(state, code.as_deref());
                undo_optimistic(state);
                // Only `unreachable` rides along (it draws Retry); every other refusal keeps the
                // plain line it always had.
                let code = code.clone().filter(|code| code == "unreachable");
                effects.extend(fail(state, context, message, code));
            }
        }
    }
    state.core.publish_after(&effects);
    Some(effects)
}

/// A queue mutation answered.
///
/// `queueMutation` in `controller.ts`: every endpoint hands back the whole authoritative queue, so
/// the strip is replaced rather than patched and an optimistic step that lost a race self-corrects
/// here instead of needing a rollback path. A remove also drops the echo that had become that row.
pub fn settle_queue_mutation(
    state: &mut ChatState,
    request_id: u64,
    outcome: &crate::wire::RpcOutcome,
) -> Option<Vec<Effect>> {
    let at = state
        .composer
        .queue_mutations
        .iter()
        .position(|mutation| mutation.request_id == request_id)?;
    let QueueMutation { removed, press, .. } = state.composer.queue_mutations.remove(at);
    if let Some(press) = &press {
        queue_press::answered(state, press);
    }
    match outcome {
        crate::wire::RpcOutcome::Ok { result } => {
            if let Some(queue) = result.get("queue").and_then(Value::as_array) {
                // `setQueuePrompts(result.queue)`: the answer's own array, equal or not.
                let queue_version = result.get("queueVersion").and_then(Value::as_u64);
                // Without a version only the order of the calls says which queue is newer.
                let late = queue_version.is_none() && request_id < state.composer.queue_answered;
                let adopted = !late
                    && crate::session::apply::apply_server_queue_versioned(
                        state,
                        queue,
                        queue_version,
                        true,
                    );
                if !adopted {
                    queue_press::redraw(state, removed.as_deref());
                }
            }
            state.composer.queue_answered = state.composer.queue_answered.max(request_id);
            if let Some(removed) = removed.as_deref() {
                crate::questions::forms::reopen_after_removed_answers(state, removed);
                sends::drop_queued_send(state, removed);
            }
        }
        // The row or its session is gone by the time Remove arrived, so the card is all there is.
        crate::wire::RpcOutcome::Err { code, .. }
            if removed.is_some() && code.as_deref() == Some("notFound") =>
        {
            if let Some(removed) = removed.as_deref() {
                sends::drop_queued_send(state, removed);
            }
        }
        crate::wire::RpcOutcome::Err { message, code, .. } => {
            if let Some(server_queue) = state.session.server_queue_prompts.clone() {
                crate::session::apply::apply_server_queue_versioned(
                    state,
                    &server_queue,
                    state.session.server_queue_version,
                    true,
                );
            }
            state.core.fail(message.clone(), code.clone());
        }
    }
    if let Some(press) = &press {
        queue_press::settled(state, press);
    }
    Some(Vec::new())
}

/// The stored write or flush the head phase was waiting for answered.
pub fn settle_storage(
    state: &mut ChatState,
    context: &ChatContext,
    key: &StorageKey,
    error: Option<&str>,
) -> Option<Vec<Effect>> {
    if state.composer.submitting.as_ref()?.storage.as_ref() != Some(key) {
        return None;
    }
    let mut effects = Vec::new();
    match error {
        None => {
            if let Some(submission) = state.composer.submitting.as_mut() {
                submission.storage = None;
                if !submission.phases.is_empty() {
                    submission.phases.remove(0);
                }
            }
            effects.extend(run_head(state, context));
        }
        // The chat box's own draft record could not be written. That record is bookkeeping
        // about a message, not the message: a send goes on without it, and one already delivered
        // is finished, so a full disk never hands a sent message back to be sent twice. A handoff
        // is the record itself and still fails.
        Some(_)
            if state
                .composer
                .submitting
                .as_ref()
                .is_some_and(|submission| !submission.handoff) =>
        {
            if let Some(submission) = state.composer.submitting.as_mut() {
                submission.storage = None;
                if !submission.phases.is_empty() {
                    submission.phases.remove(0);
                }
            }
            effects.extend(run_head(state, context));
        }
        Some(message) => {
            undo_optimistic(state);
            effects.extend(fail(state, context, message, None));
        }
    }
    state.core.publish_after(&effects);
    Some(effects)
}

/// The last phase answered: the host adopts the new revision and clears the field.
///
/// A handoff also tells the app shell the transfer is ready; the handoff id itself is the host's,
/// because `composer('park')` mints it with `crypto.randomUUID()` and the core has no random
/// source (`docs/2026-09-21/rust-chat/SEAM.md` section 7.3).
fn finish(state: &mut ChatState) -> Vec<Effect> {
    let Some(submission) = state.composer.submitting.take() else {
        return Vec::new();
    };
    // A send waiting behind this one continues the same chain, which would otherwise hold this
    // one's closing publish until the last of them answered.
    state.core.request_publish();
    if submission.resend || submission.unsend.is_some() {
        return Vec::new();
    }
    let method = if submission.handoff {
        "handoff"
    } else {
        mode_name(submission.mode)
    };
    let mut effects = vec![Effect::HostAction {
        action: "draftSubmitted".to_string(),
        params: Box::new(json!({
            "method": method,
            "text": submission.text,
            "version": submission.version,
        })),
    }];
    if submission.handoff {
        effects.push(Effect::HostAction {
            action: "draftHandoffToTerminalComplete".to_string(),
            params: Box::new(json!({
                "content": submission.text,
                "draftVersion": submission.version,
            })),
        });
    }
    effects
}

/// A phase refused: the text goes back to the composer and the submission is over.
///
/// CDXC:Drafts 2026-09-22 WHY:
/// A refused handoff also has to tell the app shell, because the terminal side is already waiting
/// for a draft that is never coming (`native-host.ts:1642`, the `catch` around the whole arm).
/// Without it the terminal composer sits on a transfer that silently died.
/// `code` is set for an unreachable gxserver alone, which keeps the error line's Retry.
fn fail(
    state: &mut ChatState,
    context: &ChatContext,
    message: &str,
    code: Option<String>,
) -> Vec<Effect> {
    let Some(submission) = state.composer.submitting.take() else {
        return Vec::new();
    };
    crate::composer::attaching::release(state, submission.attaching.as_ref());
    state.core.fail(message.to_string(), code);
    let mut effects = Vec::new();
    effects.extend(crate::composer::unsend::drop_copy(
        state,
        submission.unsend.clone(),
    ));
    // The sends waiting behind this one go back to the composer with it, in the order they were
    // typed, as one restore: the host answers each restore with the field it holds, so two in a
    // row would both merge into the same stale text.
    let mut text = submission.typed_text().to_string();
    let mut handoffs = usize::from(submission.handoff);
    for waiting in std::mem::take(&mut state.composer.waiting) {
        if may_have_arrived(&waiting) && crate::session::computer::remote(state).is_some() {
            let reason = "The message before it couldn’t be sent.";
            effects.extend(keep_as_row(state, context, waiting, reason));
            continue;
        }
        undo_drawn(
            state,
            waiting.pending_id.as_deref(),
            waiting.marker.as_ref(),
        );
        crate::composer::attaching::release(state, waiting.attaching.as_ref());
        effects.extend(crate::composer::unsend::drop_copy(
            state,
            waiting.unsend.clone(),
        ));
        if waiting.handoff {
            // A handoff never left the field, so its text is still there.
            handoffs += 1;
        } else if !waiting.text.is_empty() {
            text = format!("{text}\n{}", waiting.typed_text());
        }
    }
    for _ in 0..handoffs {
        effects.push(Effect::HostAction {
            action: "draftHandoffToTerminalFailed".to_string(),
            // `params: { error: operationError }`, which is the message the bar now carries.
            params: Box::new(json!({ "error": message })),
        });
    }
    effects.push(submission_failed(submission.mode, &text));
    effects
}

/// The echo and the marker go with a call that never reached the agent.
fn undo_optimistic(state: &mut ChatState) {
    let (pending_id, marker) = match state.composer.submitting.as_ref() {
        Some(submission) => (submission.pending_id.clone(), submission.marker.clone()),
        None => return,
    };
    undo_drawn(state, pending_id.as_deref(), marker.as_ref());
}

/// The last picture a send waited for landed, or the send was taken back: the head runs on.
pub(crate) fn resume_after_attachments(
    state: &mut ChatState,
    context: &ChatContext,
) -> Vec<Effect> {
    let head_waits = state
        .composer
        .submitting
        .as_ref()
        .is_some_and(|submission| submission.phases.first() == Some(&SendPhase::AwaitAttachments));
    if state.composer.submitting.is_none() {
        return start_next(state, context);
    }
    if head_waits {
        return run_head(state, context);
    }
    Vec::new()
}

/// A picture the send `hold_id` waited for could not be saved: that send, and every send typed
/// after it, goes back to the chat box with the error, as a refused send does.
pub(crate) fn fail_attaching(
    state: &mut ChatState,
    context: &ChatContext,
    hold_id: u64,
    message: &str,
) -> Vec<Effect> {
    let holds = |submission: &Submission| {
        submission
            .attaching
            .as_ref()
            .is_some_and(|hold| hold.id == hold_id)
    };
    if state.composer.submitting.as_ref().is_some_and(holds) {
        undo_optimistic(state);
        let mut effects = fail(state, context, message, None);
        effects.extend(start_next(state, context));
        return effects;
    }
    let Some(at) = state.composer.waiting.iter().position(holds) else {
        return Vec::new();
    };
    let returned: Vec<Submission> = state.composer.waiting.split_off(at);
    state.core.fail(message.to_string(), None);
    let mut text = String::new();
    let mut effects = Vec::new();
    let mut mode = SubmissionMode::Send;
    for (index, submission) in returned.iter().enumerate() {
        undo_drawn(
            state,
            submission.pending_id.as_deref(),
            submission.marker.as_ref(),
        );
        crate::composer::attaching::release(state, submission.attaching.as_ref());
        effects.extend(crate::composer::unsend::drop_copy(
            state,
            submission.unsend.clone(),
        ));
        if index == 0 {
            mode = submission.mode;
        }
        if !submission.handoff && !submission.typed_text().is_empty() {
            text = if text.is_empty() {
                submission.typed_text().to_string()
            } else {
                format!("{text}\n{}", submission.typed_text())
            };
        }
    }
    effects.push(submission_failed(mode, &text));
    effects
}

fn undo_drawn(state: &mut ChatState, pending_id: Option<&str>, marker: Option<&(String, i64)>) {
    if let Some(pending_id) = pending_id {
        sends::drop_send(state, pending_id);
    }
    if let Some((command, sent_at)) = marker {
        sends::drop_command_marker(state, command, *sent_at);
    }
}

/// The composer's text goes back when a submission did not leave.
pub(crate) fn submission_failed(mode: SubmissionMode, text: &str) -> Effect {
    Effect::HostAction {
        action: "submissionFailed".to_string(),
        params: Box::new(json!({ "method": mode_name(mode), "text": text })),
    }
}

fn mode_name(mode: SubmissionMode) -> &'static str {
    match mode {
        SubmissionMode::Send => "send",
        SubmissionMode::Queue => "queue",
        SubmissionMode::Compact => "compact",
    }
}

fn wait_storage(state: &mut ChatState, key: StorageKey) {
    if let Some(submission) = state.composer.submitting.as_mut() {
        submission.storage = Some(key);
        submission.request = None;
    }
}

/// A delivery call left for the session's computer.
fn owe_answer(state: &mut ChatState, context: &ChatContext, phase: SendPhase) {
    if let (SendPhase::SendText | SendPhase::QueueText, Some(submission)) =
        (phase, state.composer.submitting.as_mut())
    {
        submission.tried = true;
    }
    if holds_head(state, phase) {
        crate::session::computer::call_left(state, context);
    }
}

fn wait_request(state: &mut ChatState, request_id: u64) {
    crate::session::computer::new_call(state);
    if let Some(submission) = state.composer.submitting.as_mut() {
        submission.request = Some(request_id);
        submission.storage = None;
    }
}

/// `SESSION_CHAT_DEFAULT_COMMAND_CATALOG`, which is what the controller is constructed with.
fn command_catalog() -> Vec<String> {
    crate::session::constants::DEFAULT_COMMAND_CATALOG
        .iter()
        .map(|name| (*name).to_string())
        .collect()
}

fn draft_key(state: &ChatState) -> StorageKey {
    crate::composer::storage::draft_key(&state.identity.session_key)
}

/// The flush's own answer key: a store with no suffix, which is what [`Effect::FlushStorage`]
/// answers on.
fn flush_key() -> StorageKey {
    StorageKey {
        store: DRAFTS_STORE.to_string(),
        suffix: String::new(),
    }
}

/// One of the host's own draft operations, keyed by the session it belongs to.
fn operation_key(state: &ChatState, store: &str) -> StorageKey {
    StorageKey {
        store: store.to_string(),
        suffix: state.identity.session_key.clone(),
    }
}
