//! Unsend: a message from the chat box waits a few seconds before the agent gets it, and can be
//! taken back into the chat box until then.
//!
//! CDXC:SessionChat 2026-12-23 DECISION:
//! User: "call the undo send feature "unsend" so you can unsend a message please everywhere 1
//! name. "unsend"". Picked on the Live page (Q2385 to Q2388) and in its notes: the arrow and the
//! countdown stand beside the message ("beside"); "Esc and Ctrl+Z" take it back and leave the
//! agent running; answers to an agent's question never wait ("Messages only"); the time is "off or
//! let them pick the time by inputting in a text box. let's please add it [...] enabled by
//! default. with button like 3 dots next to it to "disable undo""; and "even interrupt and send
//! should have this undo thing please", so the agent is stopped only when the wait is over. The
//! default is 5 seconds since 2026-12-24 ("looks great make it 5s by default"), 3 before that.
//! It is on for everybody, new or not, and after a few messages a card asks once whether to keep it
//! (2026-12-30, packages/settings-catalog/src/unsend.rs).
//!
//! CDXC:SessionChat 2026-12-24 DECISION:
//! User: "clicking on the timer itself, like hovering on it, should show an up arrow, and if you
//! click on it, it just sends", and "make the hotkey for it: Command-Enter. While the chat box is
//! empty, I'm in the chat box. If I Command-Enter, then it sends it." So the key (Ctrl+Enter on
//! Windows and Linux) sends everything that waits only from an empty, focused chat box; anywhere
//! else it stays what it was.
//!
//! CDXC:SessionChat 2026-12-28 DECISION:
//! User: "The num, how I have it, should apply for both. If I have 5 seconds' undo, I should see a toast for 5 seconds so I can undo what I just did". The same setting holds every answer given outside the open chat (the Inbox, Catch up, Live pages, notices), behind a toast with Undo. Supersedes "Messages only" there; a question answered in its own chat still goes right away.
//! SEE-ALSO: extras/inbox_undo.rs, apps/desktop/src/app/pending_actions.rs, apps/mobile/app/src/chat/native/cards/pageAnswers.ts.
//!
//! CDXC:SessionChat 2026-12-31 DECISION:
//! User: "In the unsent buttons, I want a button I can click to queue it instead of sending it now
//! [...] It just waits for the coordinator to settle, and then it sends it." Picked on the Live page
//! (Q4063): "Only an icon", a clock between Unsend and the countdown, on the computer and the phone.
//! It is there only while the agent works, and the message goes to the queue that already exists
//! ([`queue`]). Since 2027-01-02 it is the first row of the three dots' menu, no icon of its own.
//!
//! CDXC:SessionChat 2027-01-02 DECISION:
//! User: "if i hover over the message that has unsend next to it or i'm in the 3 dots menu or any of
//! the icons next to it then let's please pause the timer on it" ([`hold`]), and "move the queue
//! button to be inside the 3 dots instead of outside of it so less icons shown (queue button top of
//! the menu with separator below it / also i want queue & pause there under queue"
//! ([`queue_paused`]).
//!
//! How it works:
//! - The Send action carries `unsendMs` from a host that draws the countdown. A host that does not
//!   (an older phone) sends at once as before, so nothing ever waits unseen.
//! - A waiting message is the Enter action itself, kept in order ahead of the send path. When its
//!   time is up the action runs as if Enter were pressed then ([`leave`]), so the send, queue,
//!   interrupt, `/clear` and worktree rules all stay where they are.
//! - Its bubble is drawn at Enter and is no transcript row's echo until it leaves (the same
//!   `awaiting_attachments` echo `attaching.rs` uses, then adopted by `send::draw_at_enter`).
//! - A message that queues for a busy agent waits as its row in the queue strip.
//!
//! CDXC:SessionChat 2026-12-23 WHY:
//! A wait kept only here would lose the message when the app closes inside it. Two things stand
//! behind it. gxserver keeps a copy of the call for a little longer than the wait
//! (`holdSessionChatAnswer`, server/src/server/held_answers.rs) and sends it if this chat never
//! does, under the same `sendRequestId`, so gxserver's send ledger delivers one of the two. And
//! this device keeps a record until the message is delivered: the next chat to open asks gxserver
//! what became of it (`op: "check"`), and one that never went out (gxserver was restarted too, or
//! could not be reached) comes back into the chat box.
//!
//! CDXC:SessionChat 2026-12-24 WHY:
//! The record held only messages that had waited out an Unsend. One sent with Unsend off or with
//! Send now, still waiting for a gxserver that was away, was lost when the app closed: its draft
//! was already spent and the chat even showed it as sent. Every message on its way is on the
//! record now, and so is every row that was not sent (`delivery::KeptUnsent`).
//!
//! CDXC:RemoteMachines 2027-01-01 WHY:
//! A phone keeps a message its computer could not take (the 2026-12-31 DECISION in
//! `session/computer.rs`), but only one that had failed once was on the record as such. With the app
//! closed during the first try, or during the Unsend, nothing in the chat showed the message, and
//! its words came back into the chat box once the computer could be asked. The record now says for
//! every message how it goes ([`Kept::goes`]), and what the computer does not have, or can't be
//! asked about, is a message the phone keeps ([`keep_left_over`]). One that did arrive is still only
//! asked about, so a chat that was closed right after Enter never shows it as waiting.

mod recall;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::action::{ActionKind, UserAction};
use crate::composer::attaching::{AttachingHold, AttachmentSlot};
use crate::composer::delivery::{KeptUnsent, RowMark, Uncertain};
use crate::composer::queue::DraftVersion;
use crate::composer::queue_take_back::{QueueTakeBack, QueueTakeBackStage};
use crate::composer::send::SendPhase;
use crate::composer::storage::{encode_stored_draft, StoredDraftRecord, UNSEND_STORE};
use crate::composer::submission::SubmissionMode;
use crate::effect::Effect;
use crate::event::{Event, StorageKey};
use crate::session::constants::PENDING_ID_PREFIX;
use crate::session::persistence::{KeptSend, KEPT_SEND_MAX_AGE_MS};
use crate::session::sends;
use crate::state::{ChatContext, ChatState, UnsentSend};
use crate::wire::{ChatRpcMethod, RpcOutcome};

/// Settings > Chat > Unsend, and the seconds under it.
pub const SETTING: &str = "chatUnsend";
pub const SECONDS_SETTING: &str = "chatUnsendSeconds";
const DEFAULT_SECONDS: f64 = 5.0;

/// The `unsendMs` a send from the chat box carries, from the saved settings: 0 while Unsend is off.
/// A missing or unreadable number is the default and one out of range is the nearest that fits, so
/// no hand-edited settings file can hold a message for hours or send it unannounced.
pub fn wait_from_settings(settings: &serde_json::Map<String, Value>) -> u64 {
    if settings.get(SETTING).and_then(Value::as_bool) == Some(false) {
        return 0;
    }
    let seconds = settings
        .get(SECONDS_SETTING)
        .and_then(Value::as_f64)
        .filter(|seconds| seconds.is_finite())
        .unwrap_or(DEFAULT_SECONDS);
    (seconds * 1_000.0).clamp(MIN_WAIT_MS, MAX_WAIT_MS) as u64
}

/// How long an answer from the Inbox, Catch up or a Live page can be taken back: as long as Unsend,
/// and 5 seconds while Unsend is off.
///
/// CDXC:Inbox 2026-12-28 DECISION:
/// User, on the page about Unsend being off for new users, picked "Merge it, and keep a 5 second Undo in the Inbox", so a new user can still take back a wrong answer. Supersedes "with Unsend off it goes out at once" for these answers; a message from a chat box still goes at once then.
/// SEE-ALSO: apps/mobile/app/src/settingsSync/unsend.ts (`answerUndoMs`).
pub fn answer_wait_from_settings(settings: &serde_json::Map<String, Value>) -> u64 {
    match wait_from_settings(settings) {
        0 => (DEFAULT_SECONDS * 1_000.0) as u64,
        wait => wait,
    }
}

/// The shortest and longest wait, whatever the setting says.
pub const MIN_WAIT_MS: f64 = 1_000.0;
pub const MAX_WAIT_MS: f64 = 60_000.0;
/// How much longer gxserver keeps its copy, for a slow link.
const COPY_GRACE_MS: i64 = 4_000;
/// A held message goes this much after its time unless the host says again that it is held, so one
/// whose window is gone never waits for good. Hosts say it every second.
const HOLD_LEASE_MS: i64 = 3_000;
const TIMER: &str = "composer.unsend";
const RETRY_RECORD: &str = "composer.retryRecord";
/// A copy gxserver did not say it dropped is dropped again this often, while it could still go out.
const CANCEL_TIMER: &str = "composer.unsendCancel";
const CANCEL_RETRY_MS: f64 = 1_000.0;
/// When to ask what became of the messages an earlier run left waiting.
const CHECK_TIMER: &str = "composer.unsendCheck";
const CHECK_RETRY_MS: f64 = 5_000.0;
/// The id prefix of a waiting message's row in the queue strip.
pub const UNSENDING_PROMPT_ID_PREFIX: &str = "unsending:";

/// A message waiting out its Unsend.
#[derive(Clone, Debug, PartialEq)]
pub struct WaitingMessage {
    /// Its `sendRequestId`.
    pub id: String,
    /// That is the id of a message with the same words that came back ([`name_as_before`]).
    again: bool,
    /// The Enter as it will run. Its text gains the references of pictures that land meanwhile.
    action: UserAction,
    /// Its bubble in `state.pending.sends`; `None` while it waits as a row of the queue strip.
    pub pending_id: Option<String>,
    pub attaching: Option<AttachingHold>,
    pub wait_ms: i64,
    /// The time of Enter, independent of how long the menu stays open.
    sent_at_ms: i64,
    pub due_ms: i64,
    /// What was left of its wait when it was held ([`hold`]); `due_ms` moves along meanwhile.
    left_ms: Option<i64>,
    copy: Copy,
    recall: Option<recall::Recall>,
    /// How many copies a hold dropped. gxserver refuses a dropped one's name from then on.
    copies_dropped: u32,
    /// The agent worked at some moment of the wait, so Queue stands beside it. It stays once it is
    /// there: buttons that move in these few seconds make a press land on the wrong one.
    can_queue: bool,
    /// It was queued while gxserver kept its copy as a plain send ([`queue`]).
    copy_sends: bool,
    /// The draft push ahead of the copy: its call, and whether gxserver has the revision.
    push: Option<u64>,
    pushed: bool,
    /// The pairing it was written for (`session/computer.rs`, `is_its_computer`).
    pairing: Option<String>,
}

/// gxserver's copy of a waiting message.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum Copy {
    #[default]
    None,
    /// To be asked for once the uploads of the messages ahead are in, or the message is let go
    /// ([`keep_owed_copies`]).
    Owed,
    /// Asked for, or kept (`confirmed`): when it goes out unless it was dropped.
    Kept {
        request: u64,
        until_ms: i64,
        confirmed: bool,
    },
}

/// A message whose wait just ended, for the send path to pick up while its action runs.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Leaving {
    pub pending_id: Option<String>,
    ticket: Option<Ticket>,
    /// The pairing the message was written for.
    pub pairing: Option<String>,
}

/// What a submission that waited carries on to its delivery.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ticket {
    pub id: String,
    /// What gxserver calls the copy.
    copy_name: String,
    /// When gxserver's copy goes out, while there may be one.
    copy_until_ms: Option<i64>,
    /// The delivery call that takes the copy's place has left ([`name_copy`]).
    named: bool,
    /// gxserver already has the draft revision it goes under.
    pub pushed: bool,
}

/// A copy being dropped.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Cancel {
    /// What gxserver calls it.
    name: String,
    request: Option<u64>,
    until_ms: i64,
    /// The reader's Unsend, who hears about it when it came too late.
    unsend: bool,
}

/// A message on this device's record: waiting, or on its way.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Kept {
    id: String,
    text: String,
    /// A reader can type the literal placeholder too. Only older records lack this flag.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    text_masked: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    version: Option<DraftVersion>,
    /// Its bubble in `state.pending.sends`. One that was leaving when the app closed is kept with
    /// the chat as sent (session/persistence.rs), and goes when the words come back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    echo: Option<String>,
    until_ms: i64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    paused: bool,
    /// What gxserver calls its active copy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    copy: Option<String>,
    /// It failed for good: it comes back as its row, not into the chat box.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    unsent: Option<KeptUnsent>,
    /// It had not failed yet, and this device sends it again itself if it never got there
    /// ([`keep_left_over`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    goes: Option<KeptUnsent>,
    /// Its words went back to the chat box, whose draft does not have them yet ([`hand_to_box`]).
    /// Without words the draft has them, and the computer is still to hear of it ([`to_refuse`]).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    boxed: bool,
    /// It came with its chat from another session ([`hand_over`]): it is delivered, and this is its
    /// bubble.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    moved: Option<KeptSend>,
}

#[derive(Clone, Debug, PartialEq)]
struct LeftOver {
    kept: Kept,
    request: Option<u64>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct UnsendState {
    /// Oldest first.
    pub waiting: Vec<WaitingMessage>,
    pub leaving: Option<Leaving>,
    cancels: Vec<Cancel>,
    /// What an earlier run left waiting.
    left_over: Vec<LeftOver>,
    /// The questions about messages that need no answer any more ([`keep_left_over`]).
    unasked: Vec<u64>,
    /// Words on their way back into the chat box.
    handed: Vec<Handed>,
    /// The record was asked for, and it is here. In between it is not written: what an earlier run
    /// left would be gone.
    record_read: bool,
    record_here: bool,
    /// A phone in the background cannot renew its open menu.
    sleeping: bool,
    picture_queue_ready: bool,
    /// More than one write of this record can be outstanding in a batch of Enter presses.
    writing: usize,
    write_failed: bool,
    pub(crate) picture_checkpoint: bool,
    /// What tells the record as it was last written from the next.
    recorded: Vec<Mark>,
}

impl UnsendState {
    /// The host still has to reconcile the picture journal with the record it read.
    pub(crate) fn recovering_pictures(&self) -> bool {
        self.record_here && !self.picture_queue_ready
    }

    /// Whether the echo `pending_id` is a message that has not left yet.
    pub fn holds_echo(&self, pending_id: &str) -> bool {
        self.waiting
            .iter()
            .any(|waiting| waiting.pending_id.as_deref() == Some(pending_id))
    }
}

/// One waiting message, as the document draws it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UnsendingMessage {
    /// The transcript message's id, or the queue row's.
    pub id: String,
    /// When it goes, in the host's epoch milliseconds, and how long the whole wait is.
    pub due_ms: i64,
    pub wait_ms: i64,
    /// Its time is up and it still waits for a picture or file on its way.
    pub attaching: bool,
    /// Whether its menu offers Queue.
    #[serde(default)]
    pub can_queue: bool,
    /// Whether its menu offers Queue & Pause.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub can_queue_paused: bool,
    /// Its countdown stands still with this much left; `due_ms` says nothing meanwhile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held_ms: Option<i64>,
}

fn text_of(action: &UserAction) -> &str {
    action
        .param("text")
        .and_then(Value::as_str)
        .unwrap_or_default()
}

fn images_of(action: &UserAction) -> Vec<String> {
    action
        .param("imagePaths")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

/// The words of the messages that wait, as they were typed.
pub(crate) fn waiting_texts(state: &ChatState) -> impl Iterator<Item = &str> {
    let waiting = &state.composer.unsend.waiting;
    waiting.iter().map(|waiting| text_of(&waiting.action))
}

pub(super) fn version_of(action: &UserAction) -> Option<DraftVersion> {
    serde_json::from_value(action.param("draftVersion")?.clone()).ok()
}

fn flag(action: &UserAction, name: &str) -> bool {
    action.param(name) == Some(&Value::Bool(true))
}

/// The wait the host asks for, or `None` when it asks for none (off, an older host, or no number).
pub(super) fn wait_ms(action: &UserAction) -> Option<i64> {
    let asked = action.param("unsendMs").and_then(Value::as_f64)?;
    (asked.is_finite() && asked > 0.0).then(|| asked.clamp(MIN_WAIT_MS, MAX_WAIT_MS) as i64)
}

/// What the echo shows: the text the transcript will record (`send::draw_at_enter`).
fn drawn_text(text: &str) -> String {
    let cards = crate::questions::answer_pills::expand_cards(text);
    crate::composer::quote_pills::expand_quote_pills(
        &crate::composer::review_comments::expand_held_pills(cards.as_deref().unwrap_or(text)),
    )
}

/// Whether this Enter is a message that can wait, and not an answer to a question, a `/clear` with
/// its own way back, a side chat (never in this transcript), or a send that is refused anyway.
fn can_wait(state: &ChatState, action: &UserAction, attaching: bool) -> bool {
    let text = text_of(action);
    let images = images_of(action);
    if text.trim().is_empty() && images.is_empty() && !attaching {
        return false;
    }
    if crate::questions::page_import::is_exported_answers(text)
        || crate::composer::side_chat::starts_side_chat(state, text)
        || crate::composer::document::send_refused(state).is_some()
    {
        return false;
    }
    if action.kind == ActionKind::Send
        && crate::composer::clear_arm::would_arm(state, text, &images, flag(action, "clearArm"))
    {
        return false;
    }
    if action.kind != ActionKind::Send
        && !crate::composer::document::queue(state)
            .capabilities
            .can_queue
    {
        return false;
    }
    // Stash puts the message straight into the queue paused; it never sends to the agent, so it
    // does not wait out Unsend.
    if action.kind == ActionKind::Queue && flag(action, "paused") {
        return false;
    }
    !images.is_empty()
        || attaching
        || action.kind == ActionKind::Compact
        || crate::questions::inline_answers::typed_answers(state, text).is_none()
}

/// Send, Queue or Compact & Send from the chat box: `Some` when the message waits.
pub fn intercept(
    state: &mut ChatState,
    context: &ChatContext,
    action: &UserAction,
    named: Option<&str>,
) -> Option<Vec<Effect>> {
    let attaching = state
        .composer
        .attachment_slots
        .iter()
        .any(|slot| slot.hold.is_none());
    if !can_wait(state, action, attaching) {
        return None;
    }
    let wait = wait_ms(action).filter(|_| !flag(action, "sendNow"));
    // A message sent without a wait still goes after the ones typed before it.
    // So does one whose pictures are still on their way when it moves the chat into a worktree: the
    // move takes the whole message with it.
    let moves_whole = attaching
        && action.kind == ActionKind::Send
        && crate::menus::draft_worktree::moves_on_send(state);
    // And a new chat's first one until it is known where the chat runs.
    let asks_where =
        action.kind == ActionKind::Send && crate::menus::draft_worktree_ask::waits(state);
    // And a later one until gxserver has the start of its worktree ([`release`]).
    let starting = state.menus.draft_worktree.start_request.is_some();
    if wait.is_none()
        && state.composer.unsend.waiting.is_empty()
        && !moves_whole
        && !asks_where
        && !starting
    {
        return None;
    }
    if asks_where {
        crate::menus::draft_worktree_ask::begin_wait(state, context);
    }
    let id = match named {
        Some(named) => named.to_string(),
        None if context.random_ids[0] != 0 => context.random_id(0),
        None => return None,
    };
    let now = context.now_millis();
    let wait_ms = wait.unwrap_or(0);
    let mut action = action.clone();
    let queues = action.kind == ActionKind::Queue
        || (action.kind == ActionKind::Send
            && crate::composer::send::answers_queue(state, text_of(&action)))
        || (action.kind == ActionKind::Send
            && !flag(&action, "interrupt")
            && !flag(&action, "sendNow")
            && crate::composer::send::ordinary_send_queues(
                state,
                text_of(&action),
                !images_of(&action).is_empty(),
            ));
    // As `send::begin_named` prepares its text: the stand-ins of uploads on their way go, and the
    // text without them is the draft's next revision.
    let (stripped, stand_in) =
        crate::composer::upload_tokens::strip_upload_tokens(text_of(&action));
    let caret = stand_in.or_else(|| {
        action
            .param("caret")
            .and_then(Value::as_u64)
            .map(|caret| caret as usize)
    });
    let mut version = version_of(&action)
        .map(|version| crate::composer::send::unconsumed_version(state, context, version));
    if stand_in.is_some() {
        if let Some(version) = version.as_mut() {
            version.revision += 1;
        }
        action.params.insert("text".to_string(), json!(stripped));
    }
    action.params.remove("caret");
    action
        .params
        .insert("draftVersion".to_string(), json!(version));
    let text = text_of(&action).to_string();
    let attaching = crate::composer::attaching::claim(state, context, &text, caret);
    let pending_id = (!queues).then(|| {
        let pending_id = sends::begin_send(state, context, &drawn_text(&text), &images_of(&action));
        sends::hold_send(state, &pending_id);
        pending_id
    });
    let mut effects = submit_draft(state, &action, version, now);
    // It can't leave before the one ahead of it, so it is held along with that one.
    let held = wait.is_some()
        && (state.composer.unsend.waiting.last()).is_some_and(|ahead| ahead.left_ms.is_some());
    state.composer.unsend.waiting.push(WaitingMessage {
        id,
        again: false,
        action,
        pending_id,
        attaching,
        wait_ms,
        sent_at_ms: now,
        due_ms: now + wait_ms + if held { HOLD_LEASE_MS } else { 0 },
        left_ms: held.then_some(wait_ms),
        copy: Copy::None,
        recall: None,
        copies_dropped: 0,
        can_queue: false,
        copy_sends: false,
        push: None,
        pushed: false,
        pairing: crate::session::computer::pairing(state),
    });
    name_as_before(state);
    if wait.is_none() {
        for waiting in &mut state.composer.unsend.waiting {
            waiting.due_ms = waiting.due_ms.min(now);
            waiting.left_ms = None;
        }
    } else {
        let at = state.composer.unsend.waiting.len() - 1;
        effects.extend(keep_copy(state, context, at));
    }
    state.core.request_render();
    Some(effects)
}

pub(super) fn submit_draft(
    state: &mut ChatState,
    action: &UserAction,
    version: Option<DraftVersion>,
    now: i64,
) -> Vec<Effect> {
    // The draft left the box: nothing about it is still to save, and a chat opened again does not
    // find it in the box (the record brings it back when it never went out).
    state.composer.draft_attachment_count = 0;
    crate::composer::draft_sync::cancel_pending_push(state);
    let text = text_of(action).to_string();
    let mut effects = Vec::new();
    if !crate::composer::send::holds_newer_typing(state, &text, version.as_ref()) {
        let record = StoredDraftRecord {
            text: text.clone(),
            updated_at: Some(now as f64),
            version,
            submitted: true,
            parked: false,
        };
        state.composer.stored_draft = Some(record.clone());
        effects.push(Effect::WriteStorage {
            key: crate::composer::storage::draft_key(&state.identity.session_key),
            value: Some(encode_stored_draft(&StoredDraftRecord {
                text: masked(&text),
                ..record
            })),
            durable: false,
        });
    }
    effects.push(Effect::HostAction {
        action: "draftSubmitted".to_string(),
        params: Box::new(json!({
            "method": action.kind.as_str(),
            "text": text,
            "version": action.param("draftVersion"),
        })),
    });
    effects
}

fn masked(text: &str) -> String {
    crate::composer::secret_like::mask_key_fragments(text).unwrap_or_else(|| text.to_string())
}

/// The newest message takes the id of one that came back to the chat box with the same words: the
/// computer knows a message by its id, and its copy may be typed long before the message leaves.
/// After other words, nothing goes under that id any more.
fn name_as_before(state: &mut ChatState) {
    let Some(waiting) = state.composer.unsend.waiting.last() else {
        return;
    };
    let mode = match waiting.action.kind {
        ActionKind::Compact => SubmissionMode::Compact,
        _ if waiting.pending_id.is_none() => SubmissionMode::Queue,
        _ => SubmissionMode::Send,
    };
    let (text, _) = as_sent(state, text_of(&waiting.action));
    // With a picture still on its way it is another message.
    let whole = waiting.attaching.is_none();
    let before = crate::composer::send::id_from_before(state, mode, &text).filter(|_| whole);
    let composer = &mut state.composer;
    let same = (composer.failed_send.as_ref()).is_some_and(|failed| failed.text == text);
    if let Some(id) = before {
        if let Some(waiting) = composer.unsend.waiting.last_mut() {
            waiting.id = id;
            waiting.again = true;
        }
    } else if !whole || !same {
        composer.failed_send = None;
    }
}

/// The words as `send::begin_named` writes them, a question card's pill and the skill pills, and how
/// many revisions of the draft that takes.
pub(super) fn as_sent(state: &ChatState, typed: &str) -> (String, i64) {
    let cards = crate::questions::answer_pills::expand_cards(typed);
    let opened = cards.is_some();
    let typed = cards.unwrap_or_else(|| typed.to_string());
    let pilled = crate::composer::skill_invocation::pill_typed_skills(
        &typed,
        state.composer.sources.skills.as_deref().unwrap_or_default(),
        state.session.agent.as_deref(),
    );
    let revisions = i64::from(opened) + i64::from(pilled.is_some());
    (pilled.unwrap_or(typed), revisions)
}

/// Asks gxserver to keep a copy of the message at `at`, once its text is whole.
///
/// The copy is the call the message will make. What takes more than that one call (a compact, the
/// `/clear` ahead of it, a move into a worktree) has none; the record alone stands behind it.
fn keep_copy(state: &mut ChatState, context: &ChatContext, at: usize) -> Vec<Effect> {
    // Nor of a held one, whose time nobody knows yet.
    if uploads_ahead(state, at) || state.composer.unsend.waiting[at].left_ms.is_some() {
        state.composer.unsend.waiting[at].copy = Copy::Owed;
        return Vec::new();
    }
    state.composer.unsend.waiting[at].copy = Copy::None;
    let waiting = &state.composer.unsend.waiting[at];
    let action = waiting.action.clone();
    if waiting.attaching.is_some()
        // A later copy would leave gxserver before the phone has uploaded the pictures ahead.
        || crate::composer::kept_pictures::waiting(state)
        || !crate::session::computer::is_its_computer(state, waiting.pairing.as_deref())
        || action.kind == ActionKind::Compact
        || state.composer.clear_armed
        || crate::composer::send::gate_shut(state)
    {
        return Vec::new();
    }
    let images = images_of(&action);
    let typed = text_of(&action).to_string();
    // A copy now would start the agent in the project's folder.
    if crate::menus::draft_worktree_ask::waits(state) {
        state.composer.unsend.waiting[at].copy = Copy::Owed;
        return Vec::new();
    }
    // Asked of a copy of the chat, which only a new chat with a tray pays for.
    if state.session.available_agents.is_some() {
        let mut probe = state.clone();
        probe.composer.unsend.leaving = Some(Leaving::default());
        if crate::menus::draft_worktree::intercept_send(&mut probe, context, &typed, &images)
            .is_some()
        {
            return Vec::new();
        }
    }
    let queues = waiting.pending_id.is_none();
    let (id, due_ms) = (waiting.id.clone(), waiting.due_ms);
    let name = copy_name(waiting);
    // A second copy goes under the revision of the first.
    let pushes = !waiting.pushed && waiting.push.is_none();
    let (text, revisions) = as_sent(state, &typed);
    let mut version = version_of(&action);
    if let Some(version) = version.as_mut() {
        version.revision += revisions;
    }
    let can_push = crate::composer::document::queue(state)
        .capabilities
        .can_sync_draft
        && !crate::composer::draft_sync::keeps_out_of_drafts(&text);
    let mut effects = Vec::new();
    // gxserver takes a send under a draft revision only when it has that revision's text.
    let version = version.filter(|_| can_push);
    if let Some(version) = version.as_ref().filter(|_| pushes) {
        let request_id = state.core.allocate_request_id();
        state.composer.unsend.waiting[at].push = Some(request_id);
        effects.push(Effect::SendRpc {
            request_id,
            method: ChatRpcMethod::SetSessionChatDraft,
            params: Box::new(json!({
                "clientId": state.identity.client_id,
                "content": text,
                "draftVersion": version,
            })),
        });
    }
    let mut body = json!({
        "text": if queues { text.trim() } else { text.as_str() },
        "draftVersion": version,
        "sendRequestId": id,
    });
    if !images.is_empty() {
        body["imagePaths"] = json!(images);
    }
    if flag(&action, "interrupt")
        && crate::composer::send::interrupts_turn(state, SubmissionMode::Send)
    {
        body["interrupt"] = json!(true);
    }
    crate::menus::draft_worktree_along::mark(state, &mut body);
    let method = if queues {
        ChatRpcMethod::QueueSessionChatPrompt
    } else {
        ChatRpcMethod::SendSessionChatMessage
    };
    let request_id = state.core.allocate_request_id();
    let for_ms = (due_ms - context.now_millis()).max(0) + COPY_GRACE_MS;
    state.composer.unsend.waiting[at].copy = Copy::Kept {
        request: request_id,
        until_ms: context.now_millis() + for_ms,
        confirmed: false,
    };
    effects.push(Effect::SendRpc {
        request_id,
        method: ChatRpcMethod::HoldSessionChatAnswer,
        params: Box::new(json!({
            "op": "hold",
            "holdId": name,
            "forMs": for_ms,
            "method": method.as_str(),
            "body": body,
        })),
    });
    effects
}

/// Whether a message typed before the one at `at` still waits for a picture or file. gxserver's
/// copies go out by their own clocks, so one kept now could reach the agent ahead of that message.
fn uploads_ahead(state: &ChatState, at: usize) -> bool {
    let composer = &state.composer;
    composer
        .submitting
        .iter()
        .chain(composer.waiting.iter())
        .any(|submission| submission.attaching.is_some())
        || composer.unsend.waiting[..at]
            .iter()
            .any(|waiting| waiting.attaching.is_some())
}

/// Asks for the copies that stood back for an upload ahead of them, once it is in or gone.
fn keep_owed_copies(state: &mut ChatState, context: &ChatContext) -> Vec<Effect> {
    let now = context.now_millis();
    let mut effects = Vec::new();
    for at in 0..state.composer.unsend.waiting.len() {
        let waiting = &state.composer.unsend.waiting[at];
        if waiting.copy == Copy::Owed && waiting.left_ms.is_none() && waiting.due_ms > now {
            effects.extend(keep_copy(state, context, at));
        }
    }
    effects
}

pub(super) fn hold_id(id: &str) -> String {
    format!("unsend-{id}")
}

/// What gxserver calls the copy of `waiting`.
fn copy_name(waiting: &WaitingMessage) -> String {
    match waiting.copies_dropped {
        0 => hold_id(&waiting.id),
        dropped => format!("{}-{}", hold_id(&waiting.id), dropped + 1),
    }
}

/// The pointer is on a waiting message, or its menu is open (`held`): its countdown stands still, and
/// so do those of the messages typed after it, which would only wait behind it. Said again every
/// second while it lasts; `held` false lets every message go on with the time it had left.
///
/// gxserver's copy counts on by itself, so it is dropped when a hold gets long and asked for again
/// ([`keep_owed_copies`]) once the message is let go. An app that closes meanwhile finds the message
/// on its record and puts it back into the chat box: what is held never goes out unseen.
pub fn hold(
    state: &mut ChatState,
    context: &ChatContext,
    message: Option<&str>,
    held: bool,
) -> Vec<Effect> {
    let now = context.now_millis();
    let from = (message.filter(|_| held))
        .and_then(|message| position(state, message))
        .unwrap_or(usize::MAX);
    let mut changed = false;
    let mut recalls = Vec::new();
    for (at, waiting) in state.composer.unsend.waiting.iter_mut().enumerate() {
        if at < from {
            if let Some(left) = waiting.left_ms.take() {
                waiting.due_ms = now + left;
                changed = true;
            }
            continue;
        }
        let left = match waiting.left_ms {
            Some(left) => left,
            // Its time is over: it only waits for a picture, or for the one ahead.
            None if waiting.due_ms <= now => continue,
            None => {
                changed = true;
                waiting.due_ms - now
            }
        };
        waiting.left_ms = Some(left);
        waiting.due_ms = now + HOLD_LEASE_MS + left;
        if let Copy::Kept { until_ms, .. } = waiting.copy {
            if until_ms <= now + left + COPY_GRACE_MS / 2 && waiting.recall.is_none() {
                recalls.push(at);
            }
        }
    }
    if changed {
        state.core.request_publish();
    }
    recalls
        .into_iter()
        .flat_map(|at| recall::begin(state, context, at, recall::After::Countdown))
        .collect()
}

/// `unsend`: the named message, or the newest one waiting, comes back into the chat box.
pub fn unsend(state: &mut ChatState, context: &ChatContext, message: Option<&str>) -> Vec<Effect> {
    let at = match message {
        Some(message) => position(state, message),
        None => state.composer.unsend.waiting.len().checked_sub(1),
    };
    let Some(at) = at else {
        // Its wait ended between the press and now: the agent has it, and nothing else happens
        // (an Escape that came too late never stops the agent).
        if message.is_some() {
            return vec![too_late()];
        }
        return Vec::new();
    };
    let waiting = &state.composer.unsend.waiting[at];
    if waiting.recall.is_some()
        || (waiting.left_ms.is_some() && matches!(waiting.copy, Copy::Kept { .. }))
    {
        return recall::begin(state, context, at, recall::After::TakeBack);
    }
    let mut effects = take_back(state, vec![at]);
    effects.extend(release(state, context));
    effects
}

/// Stop: every waiting message comes back, oldest first.
pub fn unsend_all(state: &mut ChatState) -> Vec<Effect> {
    let all = (0..state.composer.unsend.waiting.len()).collect();
    take_back(state, all)
}

fn too_late() -> Effect {
    Effect::Toast {
        level: "error".to_string(),
        message: "Too late to unsend. The agent already has this message.".to_string(),
    }
}

fn position(state: &ChatState, message: &str) -> Option<usize> {
    state
        .composer
        .unsend
        .waiting
        .iter()
        .position(|waiting| shown_id(waiting) == message)
}

fn shown_id(waiting: &WaitingMessage) -> String {
    match &waiting.pending_id {
        Some(pending_id) => format!("{PENDING_ID_PREFIX}{pending_id}"),
        None => format!("{UNSENDING_PROMPT_ID_PREFIX}{}", waiting.id),
    }
}

/// Takes the messages at `at` (ascending) out of the wait and gives their words back.
fn take_back(state: &mut ChatState, at: Vec<usize>) -> Vec<Effect> {
    let mut effects = Vec::new();
    let mut texts = Vec::new();
    let mut shown = String::new();
    for (removed, at) in at.into_iter().enumerate() {
        let waiting = state.composer.unsend.waiting.remove(at - removed);
        shown = shown_id(&waiting);
        effects.extend(drop_waiting(state, &waiting, true));
        texts.push(text_of(&waiting.action).to_string());
    }
    texts.retain(|text| !text.trim().is_empty());
    if !texts.is_empty() {
        effects.extend(give_back(state, &shown, texts.join("\n")));
    }
    state.core.request_render();
    effects
}

/// Takes every waiting message out of the wait: their words, in order, for whoever gives them back.
pub fn take_all_back(state: &mut ChatState) -> (Vec<String>, Vec<Effect>) {
    let mut texts = Vec::new();
    let mut effects = Vec::new();
    for waiting in std::mem::take(&mut state.composer.unsend.waiting) {
        effects.extend(drop_waiting(state, &waiting, true));
        texts.push(text_of(&waiting.action).to_string());
    }
    texts.retain(|text| !text.trim().is_empty());
    (texts, effects)
}

/// The bubble, the pictures still on their way and gxserver's copy of a message that goes nowhere.
fn drop_waiting(state: &mut ChatState, waiting: &WaitingMessage, unsend: bool) -> Vec<Effect> {
    if let Some(pending_id) = &waiting.pending_id {
        sends::drop_send(state, pending_id);
    }
    crate::composer::attaching::release(state, waiting.attaching.as_ref());
    match waiting.copy {
        Copy::Kept { until_ms, .. } => {
            vec![cancel(state, &copy_name(waiting), until_ms, unsend)]
        }
        Copy::None | Copy::Owed => Vec::new(),
    }
}

/// Appends `text` to what the chat box holds: the two steps of `queue_take_back.rs`.
fn give_back(state: &mut ChatState, message_id: &str, text: String) -> Vec<Effect> {
    match state.composer.queue_take_back.as_mut() {
        Some(reading) if reading.stage == QueueTakeBackStage::Reading => {
            reading.text = format!("{}\n{text}", reading.text);
            Vec::new()
        }
        Some(_) => vec![crate::composer::send::submission_failed(
            SubmissionMode::Send,
            &text,
        )],
        None => {
            let request_id = state.core.allocate_request_id();
            state.composer.queue_take_back = Some(QueueTakeBack {
                request_id,
                stage: QueueTakeBackStage::Reading,
                message_id: message_id.to_string(),
                text,
            });
            vec![Effect::SendRpc {
                request_id,
                method: ChatRpcMethod::ReadNativeComposer,
                params: Box::new(json!({})),
            }]
        }
    }
}

/// Send now on a waiting message: it goes, and the ones typed before it go first. Without a name
/// (the key in the chat box) everything that waits goes, in order. A message that was unsent or
/// has left in the meantime is not here any more, so nothing is sent twice.
pub fn send_now(
    state: &mut ChatState,
    context: &ChatContext,
    message: Option<&str>,
) -> Vec<Effect> {
    // Paused while its picture was on its way, it is not paused any more. A single row's press
    // leaves earlier rows paused; SendWaitingNow (no name) sends everything that waits.
    match message {
        Some(message) => {
            if let Some(at) = position(state, message) {
                let id = state.composer.unsend.waiting[at].id.clone();
                crate::composer::queue_early::resume_waiting(state, &id);
            }
        }
        None => {
            let ids: Vec<String> = state
                .composer
                .unsend
                .waiting
                .iter()
                .map(|waiting| waiting.id.clone())
                .collect();
            for id in ids {
                crate::composer::queue_early::resume_waiting(state, &id);
            }
        }
    }
    end_wait(state, context, message)
}

/// [`send_now`] without its press: what the user paused stays paused.
fn end_wait(state: &mut ChatState, context: &ChatContext, message: Option<&str>) -> Vec<Effect> {
    let at = match message {
        Some(message) => position(state, message),
        None => state.composer.unsend.waiting.len().checked_sub(1),
    };
    let Some(at) = at else {
        return Vec::new();
    };
    let now = context.now_millis();
    // Its time is over and it only waits to know where the chat runs: that wait ends too.
    if state.composer.unsend.waiting[..=at]
        .iter()
        .all(|waiting| waiting.due_ms <= now)
        && crate::menus::draft_worktree_ask::waits(state)
    {
        crate::menus::draft_worktree_ask::end_wait(state);
    }
    for waiting in &mut state.composer.unsend.waiting[..=at] {
        waiting.due_ms = waiting.due_ms.min(now);
        waiting.left_ms = None;
    }
    state.core.request_render();
    release(state, context)
}

/// Whether `waiting` is a message that would go to the agent, and could go to its queue instead. Not
/// one that answers the agent, which would then wait for a turn that may wait for it.
fn queues_instead(waiting: &WaitingMessage) -> bool {
    let text = text_of(&waiting.action);
    waiting.pending_id.is_some()
        && waiting.action.kind == ActionKind::Send
        && !crate::questions::box_answers::is_answers(text)
        && crate::questions::answer_pills::expand_cards(text).is_none()
}

/// Offers Queue beside the waiting messages from the moment the agent works.
fn offer_queue(state: &mut ChatState) {
    let waits = |waiting: &WaitingMessage| !waiting.can_queue && queues_instead(waiting);
    if !state.composer.unsend.waiting.iter().any(waits)
        || !crate::session::working::is_working(state)
        || state.composer.clear_armed
        || crate::questions::model_switch::is_open(state)
        || !crate::composer::document::queue(state)
            .capabilities
            .can_queue
    {
        return;
    }
    for waiting in &mut state.composer.unsend.waiting {
        waiting.can_queue |= queues_instead(waiting);
    }
    state.core.request_publish();
}

/// Queue on a waiting message: it goes to the queue now, and so do the ones typed after it, which
/// would reach the agent ahead of it otherwise. Without a name (the key in the chat box) all that
/// can go there do. Messages typed before it keep their wait, and it leaves behind them.
///
/// gxserver's copy stays what it was, a plain send: the queue call names it (`heldAs`) and takes its
/// place there in one step. So if the app closes before that call, the message still goes, once and
/// in its order, only without waiting for the agent's turn to end. A second copy under another name
/// could go out beside the first.
pub fn queue(state: &mut ChatState, context: &ChatContext, message: Option<&str>) -> Vec<Effect> {
    let first = match message {
        Some(message) => position(state, message),
        None => Some(0),
    };
    let Some(first) = first else {
        // Its wait ended between the press and now. A second press on one that was queued finds no
        // bubble either, and says nothing.
        let sent = message
            .and_then(|message| message.strip_prefix(PENDING_ID_PREFIX))
            .is_some_and(|id| state.pending.sends.iter().any(|entry| entry.id == id));
        return if sent {
            vec![Effect::Toast {
                level: "error".to_string(),
                message: "Too late to queue. The agent already has this message.".to_string(),
            }]
        } else {
            Vec::new()
        };
    };
    let mut ahead_ms = context.now_millis();
    let mut bubbles = Vec::new();
    for (at, waiting) in state.composer.unsend.waiting.iter_mut().enumerate() {
        if at >= first && waiting.can_queue && queues_instead(waiting) {
            waiting.action.kind = ActionKind::Queue;
            waiting.copy_sends = matches!(waiting.copy, Copy::Kept { .. });
            waiting.action.params.remove("interrupt");
            waiting.due_ms = waiting.due_ms.min(ahead_ms);
            waiting.left_ms = None;
            bubbles.extend(waiting.pending_id.take());
        }
        ahead_ms = ahead_ms.max(waiting.due_ms);
    }
    for bubble in bubbles {
        sends::drop_send(state, &bubble);
    }
    state.core.request_render();
    release(state, context)
}

/// Queue & Pause on a waiting message: it goes to the queue now, paused, as the same row of Send's
/// popup puts what is in the box there. The others keep their wait: a paused one stands below them
/// all, so nothing has to follow it.
pub fn queue_paused(state: &mut ChatState, context: &ChatContext, message: &str) -> Vec<Effect> {
    let Some(at) =
        position(state, message).filter(|at| queues_instead(&state.composer.unsend.waiting[*at]))
    else {
        // It says that this came too late.
        return queue(state, context, Some(message));
    };
    let waiting = &mut state.composer.unsend.waiting[at];
    waiting.action.kind = ActionKind::Queue;
    waiting.action.params.remove("interrupt");
    waiting.left_ms = None;
    let bubble = waiting.pending_id.take();
    let row = shown_id(waiting);
    if let Some(bubble) = bubble {
        sends::drop_send(state, &bubble);
    }
    pause(state, context, &row, true)
}

/// Pause on a waiting row of the queue strip: it goes to the queue now, paused. The messages typed
/// before it keep their wait, since a paused one stands below them all anyway. One whose picture is
/// still on its way stays here meanwhile, and Resume (`paused` false) undoes its pause.
pub fn pause(
    state: &mut ChatState,
    context: &ChatContext,
    message: &str,
    paused: bool,
) -> Vec<Effect> {
    let Some(at) = position(state, message) else {
        // Its wait ended between the press and now, so its row has the queue's name.
        let name = message.trim_start_matches(UNSENDING_PROMPT_ID_PREFIX);
        let mut action = UserAction::new(ActionKind::PauseQueue);
        action.params.insert(
            "promptId".to_string(),
            json!(format!(
                "{}{name}",
                crate::composer::document::QUEUEING_PROMPT_ID_PREFIX
            )),
        );
        action.params.insert("paused".to_string(), json!(paused));
        return crate::composer::queue_early::press(state, &action, context).unwrap_or_else(|| {
            // Gone to the agent, so there is nothing left to resume.
            if paused {
                vec![too_late()]
            } else {
                Vec::new()
            }
        });
    };
    let id = state.composer.unsend.waiting[at].id.clone();
    if !paused {
        crate::composer::queue_early::resume_waiting(state, &id);
        return Vec::new();
    }
    crate::composer::queue_early::pause_waiting(state, &id);
    // A paused queue call may sit behind an upload or another message, or fail offline.
    // Do not hand it to that path while the independent send can still win.
    if matches!(state.composer.unsend.waiting[at].copy, Copy::Kept { .. }) {
        return recall::begin(state, context, at, recall::After::Pause);
    }
    state.composer.unsend.waiting[at].copy = Copy::None;
    let mut effects = Vec::new();
    state.core.request_render();
    if state.composer.unsend.waiting[at].attaching.is_some() {
        // It leaves when its picture is in.
        let now = context.now_millis();
        let waiting = &mut state.composer.unsend.waiting[at];
        waiting.due_ms = waiting.due_ms.min(now);
        return effects;
    }
    let waiting = state.composer.unsend.waiting.remove(at);
    effects.extend(leave(state, context, waiting));
    effects.extend(release(state, context));
    effects
}

/// The chat is about to change its agent, its project or its computer, which would leave behind
/// what waits here: everything goes to the agent it was typed for, in [`settle`] of this event.
/// Returns whether anything waited, so the change asks first, as it does while the agent works.
pub fn send_before_change(state: &mut ChatState) -> bool {
    for waiting in &mut state.composer.unsend.waiting {
        waiting.due_ms = 0;
    }
    !state.composer.unsend.waiting.is_empty()
}

/// The phone is about to stop running this chat (the app went to the background, where the clock
/// stands still): what gxserver has no confirmed copy of leaves now, so no message sits on a
/// locked phone. A copy it has goes out by itself, unless the message was queued since: that copy
/// would go into the running turn, or stop it. An open menu and the messages behind it
/// keep their pause through backgrounding. The next visible frame renews the timer.
pub fn send_uncopied(state: &mut ChatState, context: &ChatContext) -> Vec<Effect> {
    let mut effects = Vec::new();
    let first_held = state
        .composer
        .unsend
        .waiting
        .iter()
        .position(|waiting| waiting.left_ms.is_some());
    if let Some(first) = first_held {
        state.composer.unsend.sleeping = true;
        for at in first..state.composer.unsend.waiting.len() {
            if matches!(state.composer.unsend.waiting[at].copy, Copy::Kept { .. }) {
                effects.extend(recall::begin(state, context, at, recall::After::Countdown));
            }
        }
    }
    let before = first_held.unwrap_or(state.composer.unsend.waiting.len());
    let last = state.composer.unsend.waiting[..before]
        .iter()
        .rposition(|waiting| {
            waiting.copy_sends
                || waiting.again
                || !matches!(
                    waiting.copy,
                    Copy::Kept {
                        confirmed: true,
                        ..
                    }
                )
        });
    if let Some(at) = last {
        let message = shown_id(&state.composer.unsend.waiting[at]);
        effects.extend(end_wait(state, context, Some(&message)));
    }
    effects
}

/// Remove on a waiting row of the queue strip.
pub fn remove(state: &mut ChatState, message: &str) -> Vec<Effect> {
    let Some(at) = position(state, message) else {
        return Vec::new();
    };
    let waiting = state.composer.unsend.waiting.remove(at);
    state.core.request_render();
    drop_waiting(state, &waiting, true)
}

/// Whether `prompt_id` names a waiting row of the queue strip.
pub fn is_waiting_row(prompt_id: &str) -> bool {
    prompt_id.starts_with(UNSENDING_PROMPT_ID_PREFIX)
}

/// A picture a waiting message waited for landed or failed (`attaching::landed`). `None` when no
/// waiting message holds it.
pub fn landed(
    state: &mut ChatState,
    context: &ChatContext,
    slot: &AttachmentSlot,
    paths: &[String],
    error: Option<&str>,
) -> Option<Vec<Effect>> {
    let at = state.composer.unsend.waiting.iter().position(|waiting| {
        waiting
            .attaching
            .as_ref()
            .is_some_and(|hold| Some(hold.id) == slot.hold)
    })?;
    state.core.request_publish();
    if let Some(error) = error {
        state.core.fail(error.to_string(), None);
        let mut effects = take_back(state, vec![at]);
        effects.extend(release(state, context));
        return Some(effects);
    }
    let waiting = &mut state.composer.unsend.waiting[at];
    let hold = waiting.attaching.as_mut()?;
    hold.waiting = hold.waiting.saturating_sub(1);
    let done = hold.waiting == 0;
    if !paths.is_empty() {
        let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
        let edit = crate::composer::references::insert_path_references(
            text_of(&waiting.action),
            &paths,
            hold.caret,
            hold.caret,
        );
        hold.caret = edit.caret;
        let version = version_of(&waiting.action).map(|version| DraftVersion {
            revision: version.revision + 1,
            ..version
        });
        let params = &mut waiting.action.params;
        params.insert("text".to_string(), json!(edit.text));
        params.insert("draftVersion".to_string(), json!(version));
    }
    if done {
        waiting.attaching = None;
    }
    let text = drawn_text(text_of(&waiting.action));
    if let Some(pending_id) = waiting.pending_id.clone() {
        sends::update_attaching_send(state, &pending_id, &text, false);
    }
    let mut effects = Vec::new();
    if done && state.composer.unsend.waiting[at].due_ms > context.now_millis() {
        effects.extend(keep_copy(state, context, at));
    }
    effects.extend(release(state, context));
    Some(effects)
}

/// Sends every message whose wait is over, oldest first, and arms the clock for the next one.
fn release(state: &mut ChatState, context: &ChatContext) -> Vec<Effect> {
    let now = context.now_millis();
    let mut effects = Vec::new();
    while state
        .composer
        .unsend
        .waiting
        .first()
        .is_some_and(|head| head.due_ms <= now && head.attaching.is_none()
            && head.recall.is_none() && !(state.composer.unsend.sleeping && head.left_ms.is_some()))
        && !crate::menus::draft_worktree_ask::waits(state)
        // Until gxserver has the start, it would hand a later message to this draft's own agent.
        && state.menus.draft_worktree.start_request.is_none()
    {
        let waiting = state.composer.unsend.waiting.remove(0);
        effects.extend(leave(state, context, waiting));
        state.core.request_render();
    }
    match state.composer.unsend.waiting.first() {
        Some(head) if head.due_ms > now => {
            state
                .core
                .timers
                .arm(TIMER, context.now_ms, (head.due_ms - now) as f64);
        }
        _ => {
            state.core.timers.cancel(TIMER);
        }
    }
    effects
}

/// Runs the Enter now.
fn leave(state: &mut ChatState, context: &ChatContext, waiting: WaitingMessage) -> Vec<Effect> {
    let copy_until_ms = match waiting.copy {
        Copy::Kept { until_ms, .. } => Some(until_ms),
        Copy::None | Copy::Owed => None,
    };
    // A waiting `/clear` goes first and the message only once it is taken (`clear_arm.rs`), so
    // the bubble gives way until then, as it always did.
    let clears = state.composer.clear_armed;
    let name = copy_name(&waiting);
    state.composer.unsend.leaving = Some(if clears {
        Leaving {
            pairing: waiting.pairing.clone(),
            ..Leaving::default()
        }
    } else {
        Leaving {
            pairing: waiting.pairing.clone(),
            pending_id: waiting.pending_id.clone(),
            ticket: Some(Ticket {
                id: waiting.id.clone(),
                copy_name: name.clone(),
                copy_until_ms,
                named: false,
                pushed: waiting.pushed,
            }),
        }
    });
    let mut effects = crate::composer::actions::submit_now(
        state,
        &waiting.action,
        context,
        Some(waiting.id.clone()),
    );
    let left = state.composer.unsend.leaving.take().unwrap_or_default();
    let echo = if clears {
        waiting.pending_id
    } else {
        left.pending_id
    };
    if let Some(pending_id) = echo {
        sends::drop_send(state, &pending_id);
    }
    // Refused on the spot, or it went another way (a worktree's own start): its copy must not go.
    if left.ticket.is_some() || clears {
        if let Some(until_ms) = copy_until_ms {
            effects.push(cancel(state, &name, until_ms, false));
        }
    }
    effects
}

/// Whether the message that leaves now waited out its Unsend.
pub(super) fn waited(state: &ChatState) -> bool {
    let leaving = state.composer.unsend.leaving.as_ref();
    leaving.is_some_and(|leaving| leaving.ticket.is_some())
}

/// The submission being built takes the message's ticket over.
pub fn take_ticket(state: &mut ChatState) -> Option<Ticket> {
    state.composer.unsend.leaving.as_mut()?.ticket.take()
}

/// The bubble the message waited as, for the send that draws it now.
pub fn take_echo(state: &mut ChatState) -> Option<String> {
    let pending_id = state.composer.unsend.leaving.as_mut()?.pending_id.take()?;
    state
        .pending
        .sends
        .iter()
        .any(|entry| entry.id == pending_id)
        .then_some(pending_id)
}

/// Names gxserver's copy on the delivery call that takes its place. Only the first attempt: a
/// repeat goes by its `sendRequestId` alone, or it would be answered with what the copy got.
pub fn name_copy(state: &mut ChatState, context: &ChatContext, params: &mut Value) {
    crate::menus::draft_worktree_along::mark(state, params);
    let Some(ticket) = state
        .composer
        .submitting
        .as_mut()
        .and_then(|submission| submission.unsend.as_mut())
    else {
        return;
    };
    if std::mem::replace(&mut ticket.named, true) {
        return;
    }
    if ticket
        .copy_until_ms
        .is_some_and(|until_ms| context.now_millis() < until_ms)
    {
        params["heldAs"] = json!(ticket.copy_name);
    }
}

/// gxserver's copy of a submission whose words go back to the chat box: it must not go out too.
pub(super) fn drop_copy(state: &mut ChatState, ticket: Option<Ticket>) -> Option<Effect> {
    let ticket = ticket?;
    let until_ms = ticket.copy_until_ms?;
    // The bubble goes at once, not when gxserver has answered this call.
    state.core.request_publish();
    Some(cancel(state, &ticket.copy_name, until_ms, false))
}

/// Stop: the copies of the messages that left their wait and have not reached the agent go now,
/// not when the send ahead of them answers, which can be after their copy went out. One whose own
/// call is on its way took its copy's place already.
pub(super) fn drop_leaving_copies(state: &mut ChatState) -> Vec<Effect> {
    let composer = &mut state.composer;
    let mut dropped = Vec::new();
    for submission in composer
        .submitting
        .iter_mut()
        .chain(composer.waiting.iter_mut())
    {
        let undelivered = submission
            .phases
            .iter()
            .any(|phase| matches!(phase, SendPhase::SendText | SendPhase::QueueText));
        let calling = submission.request.is_some();
        let Some(ticket) = submission.unsend.as_mut() else {
            continue;
        };
        if !undelivered || (ticket.named && calling) {
            continue;
        }
        if let Some(until_ms) = ticket.copy_until_ms.take() {
            dropped.push((ticket.copy_name.clone(), until_ms));
        }
    }
    dropped
        .into_iter()
        .map(|(name, until_ms)| cancel(state, &name, until_ms, true))
        .collect()
}

fn cancel(state: &mut ChatState, name: &str, until_ms: i64, unsend: bool) -> Effect {
    let request_id = state.core.allocate_request_id();
    state.composer.unsend.cancels.push(Cancel {
        name: name.to_string(),
        request: Some(request_id),
        until_ms,
        unsend,
    });
    cancel_call(request_id, name)
}

fn cancel_call(request_id: u64, name: &str) -> Effect {
    Effect::SendRpc {
        request_id,
        method: ChatRpcMethod::HoldSessionChatAnswer,
        params: Box::new(json!({ "op": "cancel", "holdId": name })),
    }
}

/// No answer from Ghostex's service: it is away, or still starting.
pub(crate) fn unanswered(code: Option<&str>) -> bool {
    code.is_none()
        || crate::session::reads::is_unreachable(code)
        || matches!(code, Some("serverStarting" | "computerUnreachable"))
}

/// The answers to this file's own calls.
fn settle_rpc(
    state: &mut ChatState,
    context: &ChatContext,
    request_id: u64,
    outcome: &RpcOutcome,
) -> Vec<Effect> {
    if let Some(effects) = recall::settle(state, context, request_id, outcome) {
        return effects;
    }
    let unsend = &mut state.composer.unsend;
    for waiting in &mut unsend.waiting {
        if waiting.push == Some(request_id) {
            waiting.push = None;
            waiting.pushed = matches!(outcome, RpcOutcome::Ok { .. });
            state.core.claim_refusal();
            if let RpcOutcome::Ok { result } = outcome {
                if let Some(draft) = result.get("draft") {
                    crate::composer::settle::adopt_pushed_draft(state, draft);
                }
            }
            return Vec::new();
        }
        if matches!(waiting.copy, Copy::Kept { request, .. } if request == request_id) {
            state.core.claim_refusal();
            match outcome {
                // An older gxserver keeps no copies. One that did not answer may have it all the same.
                RpcOutcome::Err { code, .. } if !unanswered(code.as_deref()) => {
                    waiting.copy = Copy::None;
                }
                RpcOutcome::Ok { .. } => {
                    if let Copy::Kept { confirmed, .. } = &mut waiting.copy {
                        *confirmed = true;
                    }
                }
                RpcOutcome::Err { .. } => {}
            }
            return Vec::new();
        }
    }
    if let Some(at) = unsend
        .cancels
        .iter()
        .position(|cancel| cancel.request == Some(request_id))
    {
        state.core.claim_refusal();
        let lost = matches!(outcome, RpcOutcome::Err { code, .. } if unanswered(code.as_deref()));
        if lost && context.now_millis() < unsend.cancels[at].until_ms {
            unsend.cancels[at].request = None;
            state
                .core
                .timers
                .arm_once(CANCEL_TIMER, context.now_ms, CANCEL_RETRY_MS);
            return Vec::new();
        }
        let cancel = unsend.cancels.remove(at);
        let went = matches!(outcome, RpcOutcome::Ok { result } if result["sent"] == true);
        return match (cancel.unsend, went, lost) {
            (true, true, _) => vec![too_late()],
            (true, _, true) => vec![Effect::Toast {
                level: "error".to_string(),
                message: "Couldn't reach Ghostex to unsend. The agent may have this message."
                    .to_string(),
            }],
            _ => Vec::new(),
        };
    }
    if let Some(at) = unsend
        .left_over
        .iter()
        .position(|left| left.request == Some(request_id))
    {
        state.core.claim_refusal();
        let waits = matches!(outcome, RpcOutcome::Ok { result } if result["waiting"] == true);
        let lost = matches!(outcome, RpcOutcome::Err { code, .. } if unanswered(code.as_deref()));
        let arrived = matches!(outcome, RpcOutcome::Ok { result } if result["sent"] == true)
            || (unsend.left_over[at].kept.version.clone())
                .is_some_and(|version| crate::composer::send::is_consumed(state, &version));
        let refused = matches!(outcome, RpcOutcome::Err { .. }) && !lost;
        // A live Unsend copy can have fired while the app was away. Never turn an
        // interrupted hold into a fresh draft. Ordinary sends keep their original id below.
        let unsend = &mut state.composer.unsend;
        let kept = &unsend.left_over[at].kept;
        if !arrived
            && (kept.until_ms != 0 || kept.paused)
            && matches!(outcome, RpcOutcome::Ok { result } if result["unknown"] == true)
        {
            let left = unsend.left_over.remove(at).kept;
            if let Some(echo) = &left.echo {
                sends::drop_send(state, echo);
            }
            crate::composer::delivery::keep_uncertain(
                state,
                context,
                &left.text,
                left.echo.is_none(),
                left.paused,
                if left
                    .text_masked
                    .unwrap_or_else(|| left.text.contains(crate::composer::secret_like::MASK))
                {
                    Uncertain::Masked
                } else {
                    Uncertain::Whole
                },
            );
            return Vec::new();
        }
        if !arrived
            && matches!(outcome, RpcOutcome::Ok { result } if result["waiting"] == false && result["sent"] == false)
        {
            unsend.left_over[at].kept.copy = None;
        }
        // It is not there, or nobody can say: this device has it and sends it.
        let mut effects = Vec::new();
        if !waits && !arrived && !refused && keep_left_over(state, context) {
            effects = crate::session::computer::kept_go_first(state, context);
        }
        // Another one may be all that this device could send.
        let unsend = &mut state.composer.unsend;
        let Some(at) = (unsend.left_over.iter()).position(|left| left.request == Some(request_id))
        else {
            return effects;
        };
        if waits || lost {
            unsend.left_over[at].request = None;
            state
                .core
                .timers
                .arm_once(CHECK_TIMER, context.now_ms, CHECK_RETRY_MS);
            return effects;
        }
        let left = unsend.left_over.remove(at).kept;
        // An older gxserver can't say what became of a message that had already left. It most
        // likely went, and its bubble is still in the chat: handing the words back would invite a
        // second send. One that was still waiting out its Unsend never left.
        if matches!(outcome, RpcOutcome::Err { .. }) && left.until_ms == 0 {
            return effects;
        }
        let sent = matches!(outcome, RpcOutcome::Ok { result } if result["sent"] == true)
            || left
                .version
                .as_ref()
                .is_some_and(|version| crate::composer::send::is_consumed(state, version));
        if !sent {
            if let Some(echo) = &left.echo {
                sends::drop_send(state, echo);
            }
            // Sent again unchanged, it is the same message to the computer, which may have it after
            // all: a restart there cut it off, or it is still on its way.
            hand_to_box(state, &left.id, &left.text);
            state.composer.failed_send = Some(crate::state::FailedSend {
                text: left.text.clone(),
                mode: SubmissionMode::Send,
                send_request_id: left.id,
            });
            effects.extend(give_back(state, "", left.text));
            if matches!(outcome, RpcOutcome::Ok { result } if result["unknown"] == true) {
                effects.push(Effect::Toast {
                    level: "error".to_string(),
                    message: crate::composer::arrived::MAY_HAVE_IT.to_string(),
                });
            }
            return effects;
        }
        // Answers from the chat box went after the app closed: what the reader was writing before
        // them still waits to come back.
        if crate::questions::box_answers::is_answers(&left.text) {
            let version = left.version.as_ref();
            effects.extend(crate::questions::box_answers::sent(
                state, context, &left.text, version,
            ));
        }
        return effects;
    }
    if let Some(at) = (state.composer.unsend.unasked.iter()).position(|id| *id == request_id) {
        state.composer.unsend.unasked.remove(at);
        state.core.claim_refusal();
    }
    Vec::new()
}

/// What an earlier run of this chat left on its way is a message this device keeps, like any other
/// its computer could not take: it is shown, and it goes in its order under its first id. Whether
/// there was any.
pub(crate) fn keep_left_over(state: &mut ChatState, context: &ChatContext) -> bool {
    if !crate::session::computer::keeps_here(state) {
        return false;
    }
    let now = context.now_millis();
    let mut kept = false;
    for left in std::mem::take(&mut state.composer.unsend.left_over) {
        // A plain send can still win against Pause. A replacement hold is also
        // invisible to a check using the original name. Check those copies first.
        if left
            .kept
            .copy
            .as_ref()
            .is_some_and(|name| left.kept.paused || *name != hold_id(&left.kept.id))
        {
            state.composer.unsend.left_over.push(left);
            continue;
        }
        let goes = (left.kept.goes.clone())
            .filter(|goes| crate::session::computer::still_keeps(goes.sent_at_ms(), now));
        let Some(goes) = goes else {
            state.composer.unsend.left_over.push(left);
            continue;
        };
        state.composer.unsend.unasked.extend(left.request);
        let goes = goes.may_have_arrived();
        crate::composer::delivery::restore_unsent(state, context, goes, left.kept.text);
        kept = true;
    }
    if kept {
        let unsent = &mut state.composer.unsent;
        unsent.sort_by_key(|unsent| unsent.echo.sent_at_ms);
    }
    kept
}

/// Everything here that moves with time: the waits, the record and what an earlier run left.
pub fn settle(state: &mut ChatState, event: &Event, context: &ChatContext) -> Vec<Effect> {
    let mut effects = Vec::new();
    match event {
        Event::Visibility { shown: true } if state.composer.unsend.sleeping => {
            state.composer.unsend.sleeping = false;
            for waiting in &mut state.composer.unsend.waiting {
                if let Some(left) = waiting.left_ms {
                    waiting.due_ms = context.now_millis() + HOLD_LEASE_MS + left;
                }
            }
        }
        Event::ComposerBootRead(_) if !state.composer.unsend.record_read => {
            state.composer.unsend.record_read = true;
            effects.push(Effect::ReadStorage {
                key: record_key(state),
            });
        }
        Event::StorageLoaded { key, value } if *key == record_key(state) => {
            effects.extend(adopt_record(state, context, value.as_deref()));
        }
        Event::RpcSettled {
            request_id,
            outcome,
        } => effects.extend(settle_rpc(state, context, *request_id, outcome)),
        _ => {}
    }
    effects.extend(recall::retry(state, context));
    if state.core.timer_fired(CANCEL_TIMER) {
        for at in 0..state.composer.unsend.cancels.len() {
            if state.composer.unsend.cancels[at].request.is_none() {
                let request_id = state.core.allocate_request_id();
                let cancel = &mut state.composer.unsend.cancels[at];
                cancel.request = Some(request_id);
                effects.push(cancel_call(request_id, &cancel.name));
            }
        }
    }
    if state.composer.unsend.recovering_pictures() && crate::session::computer::keeps_here(state) {
        state.composer.unsend.picture_queue_ready = true;
        // A crash between writing the chat record and acknowledging it to the phone leaves
        // the same send in both. The phone only replays its journal for ids missing here.
        let ids: Vec<_> = state
            .composer
            .unsend
            .recorded
            .iter()
            .map(|entry| &entry.0)
            .collect();
        effects.push(Effect::HostAction {
            action: "pictureQueueReady".to_string(),
            params: Box::new(json!({ "ids": ids })),
        });
        // The computer may already have been ready when storage answered. Start the upload
        // after the host has matched the journal, without waiting for another chat event.
        if crate::composer::kept_pictures::waiting(state) {
            effects.extend(crate::session::computer::kept_go_first(state, context));
        }
    }
    settle_handed(state, event);
    // This entry may be another computer now (`session/computer.rs`, `settle_kept`).
    if crate::session::computer::remote(state).is_some()
        && !crate::session::computer::keeps_here(state)
    {
        for left in &mut state.composer.unsend.left_over {
            left.kept.goes = None;
        }
    }
    // Nobody can be asked now, and the reader sees what waits.
    if !state.composer.unsend.left_over.is_empty() && crate::session::computer::holds_sends(state) {
        keep_left_over(state, context);
    }
    if state.core.timer_fired(CHECK_TIMER) {
        effects.extend(check_left_over(state, context));
    }
    offer_queue(state);
    let released = release_due(state, context);
    state.core.publish_after(&released);
    effects.extend(released);
    effects.extend(keep_owed_copies(state, context));
    effects.extend(drop_parked_copies(state));
    effects.extend(sync_record(state, context));
    effects
}

fn release_due(state: &mut ChatState, context: &ChatContext) -> Vec<Effect> {
    if state.composer.unsend.waiting.is_empty() {
        return Vec::new();
    }
    release(state, context)
}

/// A send parked behind the gate waits here for as long as the gate is shut, so gxserver's copies
/// of it and of what was typed after it must not go out ahead of it.
fn drop_parked_copies(state: &mut ChatState) -> Vec<Effect> {
    if !state
        .composer
        .submitting
        .as_ref()
        .is_some_and(|submission| submission.awaiting_gate)
    {
        return Vec::new();
    }
    let mut dropped = Vec::new();
    let composer = &mut state.composer;
    for ticket in composer
        .submitting
        .iter_mut()
        .chain(composer.waiting.iter_mut())
        .filter_map(|submission| submission.unsend.as_mut())
    {
        if let Some(until_ms) = ticket.copy_until_ms.take() {
            dropped.push((ticket.copy_name.clone(), until_ms));
        }
    }
    for waiting in &mut composer.unsend.waiting {
        if waiting.recall.is_some() {
            continue;
        }
        let name = copy_name(waiting);
        if let Copy::Kept { until_ms, .. } = std::mem::take(&mut waiting.copy) {
            dropped.push((name, until_ms));
        }
    }
    dropped
        .into_iter()
        .map(|(name, until_ms)| cancel(state, &name, until_ms, false))
        .collect()
}

fn record_key(state: &ChatState) -> StorageKey {
    StorageKey {
        store: UNSEND_STORE.to_string(),
        suffix: state.identity.session_key.clone(),
    }
}

/// What the record should hold: every message that left the chat box and is not delivered yet.
fn kept(state: &ChatState, context: &ChatContext) -> Vec<Kept> {
    use crate::composer::delivery;
    let composer = &state.composer;
    let on_their_way = composer
        .submitting
        .iter()
        .chain(composer.waiting.iter())
        .filter_map(|submission| {
            // A handoff stays in the chat box, and a side chat's question is not this chat's.
            let sends = !submission.handoff
                && crate::composer::side_chat::side_chat_question(&submission.text).is_none();
            let id = match &submission.unsend {
                Some(ticket) => &ticket.id,
                None => submission.send_request_id.as_ref().filter(|_| sends)?,
            };
            // Losing the delivery request does not mean the server dropped its timed copy.
            let active = submission.unsend.as_ref().and_then(|ticket| {
                ticket
                    .copy_until_ms
                    .map(|until| (ticket.copy_name.clone(), until))
            });
            if let Some(waits) =
                delivery::waiting_as_kept(state, context, submission).filter(|_| active.is_none())
            {
                return Some(as_row(&waits));
            }
            let text = masked(submission.typed_text());
            Some(Kept {
                id: id.clone(),
                text_masked: Some(text != submission.typed_text()),
                text,
                version: submission.version.clone(),
                echo: submission.pending_id.clone(),
                paused: crate::composer::queue_early::is_paused(state, submission),
                until_ms: active.as_ref().map_or(0, |(_, until)| *until),
                copy: active.map(|(name, _)| name),
                unsent: None,
                goes: delivery::as_kept(state, context, submission).and_then(|kept| whole(&kept)),
                boxed: false,
                moved: None,
            })
        });
    // One another computer is being asked to hold is nowhere else until that answers.
    let holding = crate::session::computer::holding(state).map(|unsent| {
        let row = as_row(unsent);
        Kept {
            unsent: row.unsent.map(KeptUnsent::asked),
            ..row
        }
    });
    let not_sent = composer.unsent.iter().map(as_row).chain(holding);
    let waiting = composer.unsend.waiting.iter().map(|waiting| {
        let typed = text_of(&waiting.action);
        let text = masked(typed);
        Kept {
            id: waiting.id.clone(),
            text_masked: Some(text != typed),
            text,
            version: version_of(&waiting.action),
            echo: waiting.pending_id.clone(),
            // Only a real server deadline matters here. A moving hover deadline would write
            // storage every second. A nonzero value also marks an unsent wait on an older server.
            paused: crate::composer::queue_early::paused(state, Some(&waiting.id)),
            until_ms: match waiting.copy {
                Copy::Kept { until_ms, .. } => until_ms,
                Copy::Owed | Copy::None => 1,
            },
            copy: matches!(waiting.copy, Copy::Kept { .. }).then(|| copy_name(waiting)),
            unsent: None,
            goes: goes_later(state, waiting).and_then(|kept| whole(&kept)),
            boxed: false,
            moved: None,
        }
    });
    composer
        .unsend
        .left_over
        .iter()
        .map(|left| left.kept.clone())
        .chain(not_sent)
        .chain(on_their_way)
        .chain(waiting)
        .chain(composer.unsend.handed.iter().map(|handed| Kept {
            id: handed.id.clone(),
            text: handed.text.clone(),
            version: None,
            echo: None,
            until_ms: 0,
            copy: None,
            paused: false,
            text_masked: None,
            unsent: None,
            goes: None,
            boxed: true,
            moved: None,
        }))
        .chain(to_refuse(state).map(|id| Kept {
            id: id.to_string(),
            text: String::new(),
            version: None,
            echo: None,
            until_ms: 0,
            copy: None,
            paused: false,
            text_masked: None,
            unsent: None,
            goes: None,
            boxed: true,
            moved: None,
        }))
        .collect()
}

/// The messages that were taken back, and whose computer has not heard it yet: opened again, the
/// chat still tells it, and the reader when that is too late.
fn to_refuse(state: &ChatState) -> impl Iterator<Item = &str> {
    let keeps = crate::session::computer::keeps_here(state);
    let handed = &state.composer.unsend.handed;
    crate::composer::arrived::taken_back(state)
        .filter(move |id| keeps && !handed.iter().any(|handed| handed.id == *id))
}

/// A message that comes back as its row.
fn as_row(unsent: &UnsentSend) -> Kept {
    let text = masked(&unsent.typed);
    let row = whole(unsent);
    let hidden = row.is_none() || unsent.interrupted == Some(Uncertain::Masked);
    let row = row.or_else(|| {
        unsent
            .interrupted
            .map(|_| KeptUnsent::of(unsent, Some(&text)))
    });
    Kept {
        id: unsent
            .send_request_id
            .clone()
            .unwrap_or_else(|| unsent.echo.id.clone()),
        text,
        text_masked: Some(hidden),
        copy: None,
        paused: unsent.paused,
        version: None,
        echo: None,
        until_ms: 0,
        unsent: row,
        goes: None,
        boxed: false,
        moved: None,
    }
}

/// How a message goes again. What is sent must be what was typed, so words that are kept masked
/// come back into the chat box instead, for the reader to put right.
fn whole(unsent: &UnsentSend) -> Option<KeptUnsent> {
    (masked(&unsent.typed) == unsent.typed
        && masked(&unsent.text) == unsent.text
        && masked(&unsent.echo.text) == unsent.echo.text)
        .then(|| KeptUnsent::of(unsent, None))
}

/// A message waiting out its Unsend as one this device keeps: the one call its copy makes too
/// ([`keep_copy`]). `None` for what takes more than that, which comes back into the chat box.
fn goes_later(state: &ChatState, waiting: &WaitingMessage) -> Option<UnsentSend> {
    let action = &waiting.action;
    let typed = text_of(action);
    // Neither an open menu nor an unresolved Unsend gives permission to send on restart.
    let pausing = crate::composer::queue_early::paused(state, Some(&waiting.id));
    let alone = waiting.left_ms.is_none() && (waiting.recall.is_none() || pausing)
        && matches!(action.kind, ActionKind::Send | ActionKind::Queue)
        && waiting.attaching.is_none()
        && !state.composer.clear_armed
        // A new chat's first message may move it into a worktree.
        && state.session.available_agents.is_none()
        && crate::questions::answer_pills::expand_cards(typed).is_none()
        && !typed.trim().is_empty();
    if !alone {
        return None;
    }
    let images = images_of(action);
    let sent_at_ms = waiting.sent_at_ms;
    let (mode, echo) = match &waiting.pending_id {
        Some(pending_id) => {
            let mut sends = state.pending.sends.iter();
            let echo = sends.find(|entry| &entry.id == pending_id)?.clone();
            (SubmissionMode::Send, echo)
        }
        None => (
            SubmissionMode::Queue,
            crate::composer::delivery::queued_echo(&waiting.id, typed, &images, sent_at_ms),
        ),
    };
    let text = crate::composer::skill_invocation::pill_typed_skills(
        typed,
        state.composer.sources.skills.as_deref().unwrap_or_default(),
        state.session.agent.as_deref(),
    );
    let mut unsent = UnsentSend {
        echo,
        typed: typed.to_string(),
        text: text.unwrap_or_else(|| typed.to_string()),
        mode,
        image_paths: images,
        send_request_id: Some(waiting.id.clone()),
        interrupt: flag(action, "interrupt"),
        away: true,
        uncertain: true,
        interrupted: None,
        paused: pausing,
        waits: false,
        pictures_at_ms: None,
        pairing: waiting.pairing.clone(),
    };
    unsent.waits = crate::session::computer::keeps(state, &unsent);
    unsent.waits.then_some(unsent)
}

/// A message on the record: its id, its words, and what may still change of its row, or of how it
/// goes.
type Mark = (
    String,
    String,
    [Option<RowMark>; 2],
    Option<String>,
    i64,
    bool,
    Option<bool>,
    bool,
);

/// What tells one state of the record from the next.
fn marks(kept: &[Kept]) -> Vec<Mark> {
    kept.iter()
        .map(|kept| {
            let marks = [&kept.unsent, &kept.goes].map(|row| row.as_ref().map(KeptUnsent::mark));
            (
                kept.id.clone(),
                kept.text.clone(),
                marks,
                kept.copy.clone(),
                kept.until_ms,
                kept.paused,
                kept.text_masked,
                kept.boxed,
            )
        })
        .collect()
}

/// A picture send cannot go before its id and all its references are durable. A late answer
/// about an earlier write is no acknowledgement of the last message.
pub(crate) fn record_written(state: &mut ChatState, event: &Event, context: &ChatContext) {
    let Event::StorageWritten { key, error } = event else {
        return;
    };
    if *key != record_key(state) {
        return;
    }
    let record = &mut state.composer.unsend;
    record.write_failed |= error.is_some();
    record.writing = record.writing.saturating_sub(1);
    if record.writing != 0 {
        return;
    }
    // Acknowledgements carry only the key. If any failed, retry the newest record.
    if std::mem::take(&mut record.write_failed) {
        state.core.timers.arm(RETRY_RECORD, context.now_ms, 5_000.0);
    } else {
        state.core.timers.cancel(RETRY_RECORD);
        if std::mem::take(&mut record.picture_checkpoint) {
            crate::session::computer::pictures_changed(state);
        }
    }
}

/// Writes the record when a message joined it, changed its words, failed or left it.
fn sync_record(state: &mut ChatState, context: &ChatContext) -> Vec<Effect> {
    let composer = &state.composer;
    if composer.unsend.record_read && !composer.unsend.record_here {
        return Vec::new();
    }
    let retry = state.core.timer_fired(RETRY_RECORD);
    if !retry
        && composer.unsend.recorded.is_empty()
        && composer.unsend.waiting.is_empty()
        && composer.unsend.left_over.is_empty()
        && composer.unsend.handed.is_empty()
        && composer.submitting.is_none()
        && composer.waiting.is_empty()
        && composer.unsent.is_empty()
        && crate::session::computer::holding(state).next().is_none()
        && to_refuse(state).next().is_none()
    {
        return Vec::new();
    }
    let kept = kept(state, context);
    let now = marks(&kept);
    if !retry && now == state.composer.unsend.recorded {
        return Vec::new();
    }
    state.composer.unsend.recorded = now;
    state.composer.unsend.writing += 1;
    vec![Effect::WriteStorage {
        key: record_key(state),
        value: (!kept.is_empty()).then(|| serde_json::to_string(&kept).unwrap_or_default()),
        durable: true,
    }]
}

/// The record is written before the draft it takes over from is marked as sent: with the app closed
/// between the two writes, the message was neither in the chat box nor on the record. In both,
/// it is only on its way (`draft_sync::sent_before_closing`). And it is written before the computer
/// is asked to take a message back: one that still waited there would go again, as a new one. And
/// before another computer lets go of one it holds, which then has its words no longer.
pub(crate) fn record_first(effects: &mut Vec<Effect>) {
    let writes = |store: &str, effect: &Effect| matches!(effect, Effect::WriteStorage { key, value: Some(_), .. } if key.store == store);
    let takes_back = |effect: &Effect| matches!(effect, Effect::SendRpc { method, params, .. } if params["takeBack"] == true || *method == ChatRpcMethod::CancelHeldSessionChatSend);
    let Some(record) = (effects.iter()).position(|effect| writes(UNSEND_STORE, effect)) else {
        return;
    };
    let later = (effects[..record].iter()).position(|effect| {
        writes(crate::composer::storage::DRAFTS_STORE, effect) || takes_back(effect)
    });
    if let Some(later) = later {
        let record = effects.remove(record);
        effects.insert(later, record);
    }
}

/// Words on their way back into the chat box: the host puts them into the field, and the draft
/// that has them is written after that.
#[derive(Clone, Debug, PartialEq)]
struct Handed {
    id: String,
    text: String,
    in_box: bool,
}

impl Handed {
    fn new(id: String, text: String) -> Self {
        Self {
            id,
            text,
            in_box: false,
        }
    }
}

/// A message this device kept goes back to the chat box: its words stay on the record until the
/// draft that holds them is written, so that closing the app in between does not lose them.
pub(crate) fn hand_to_box(state: &mut ChatState, id: &str, typed: &str) {
    if crate::session::computer::keeps_here(state) && !typed.trim().is_empty() {
        let new = Handed::new(id.to_string(), masked(typed));
        let handed = &mut state.composer.unsend.handed;
        handed.retain(|handed| (&handed.id, &handed.text) != (&new.id, &new.text));
        handed.push(new);
    }
}

/// Somebody else took the words of this message, so they do not come to this chat box.
pub(crate) fn not_handed(state: &mut ChatState, id: &str) {
    let handed = &mut state.composer.unsend.handed;
    handed.retain(|handed| handed.id != id);
}

fn settle_handed(state: &mut ChatState, event: &Event) {
    if state.composer.unsend.handed.is_empty() {
        return;
    }
    // Sent again already.
    let mut handed = std::mem::take(&mut state.composer.unsend.handed);
    handed.retain(|handed| !crate::session::computer::goes_under(state, &handed.id));
    state.composer.unsend.handed = handed;
    match event {
        Event::Action(action) if action.kind == ActionKind::RestoreSubmission => {
            let text = masked(text_of(action));
            for handed in &mut state.composer.unsend.handed {
                handed.in_box |= text.contains(&handed.text);
            }
        }
        Event::StorageWritten { key, error: None }
            if *key == crate::composer::storage::draft_key(&state.identity.session_key) =>
        {
            let text = masked(&state.composer.text);
            let handed = &mut state.composer.unsend.handed;
            handed.retain(|handed| !handed.in_box && !text.contains(&handed.text));
        }
        _ => {}
    }
}

/// Puts `bubbles`, each an id in `pending.sends` with its queue row, on the record of the session
/// this chat's messages moved to, which draws them on its first frame.
///
/// CDXC:Worktrees 2026-12-26 WHY: the new chat has the message in its queue, but only learns so from
/// gxserver's first answer; until then it was blank, then faded in, so the message blinked at the
/// switch, for longer the farther the computer is. `prompt_id` is that queue row, so the two are
/// one bubble from the start. Words the record would mask are left to the queue.
pub fn hand_over(
    state: &ChatState,
    project_id: &str,
    session_id: &str,
    bubbles: &[(String, Option<String>)],
) -> Option<Effect> {
    let identity = &state.identity;
    let computer = identity
        .session_key
        .strip_suffix(&format!("{}:{}", identity.project_id, identity.session_id))?;
    let kept: Vec<Kept> = bubbles
        .iter()
        .filter_map(|(pending_id, prompt_id)| {
            let echo = state
                .pending
                .sends
                .iter()
                .find(|entry| &entry.id == pending_id)
                .filter(|entry| masked(&entry.text) == entry.text)?;
            Some(Kept {
                id: echo.id.clone(),
                text: echo.text.clone(),
                text_masked: Some(false),
                version: None,
                echo: None,
                until_ms: 0,
                copy: None,
                unsent: None,
                paused: false,
                goes: None,
                boxed: false,
                moved: Some(KeptSend {
                    queued_prompt_id: prompt_id.clone(),
                    ..KeptSend::of(echo)
                }),
            })
        })
        .collect();
    if kept.is_empty() {
        return None;
    }
    Some(Effect::WriteStorage {
        key: StorageKey {
            store: UNSEND_STORE.to_string(),
            suffix: format!("{computer}{project_id}:{session_id}"),
        },
        value: Some(serde_json::to_string(&kept).ok()?),
        durable: true,
    })
}

/// Draws the bubble a move brought here, unless the queue already did. A gxserver from before
/// `firstPromptId` doesn't say which row of the queue it is, so there the words and the number of
/// pictures tell, as in `session/startup_sends.rs`.
fn take_over(state: &mut ChatState, moved: KeptSend, at: usize) -> bool {
    use crate::session::text::normalize_pending_text;
    let drawn = state.pending.sends.iter().any(|entry| {
        entry.id == moved.id
            || match &moved.queued_prompt_id {
                Some(prompt_id) => entry.queued_prompt_id.as_ref() == Some(prompt_id),
                None => {
                    entry.id.starts_with("startup:")
                        && entry.image_paths.len() == moved.image_paths.len()
                        && normalize_pending_text(&entry.text)
                            == normalize_pending_text(&moved.text)
                }
            }
    });
    if drawn {
        return false;
    }
    let at = at.min(state.pending.sends.len());
    state.pending.sends.insert(at, moved.echo());
    state.messages.new_composition_identity();
    state.core.request_publish();
    true
}

/// Takes in what an earlier run of this chat left waiting. gxserver is asked only once its copy
/// had time to go out, so a chat opened again at once does not take a message back that goes.
fn adopt_record(state: &mut ChatState, context: &ChatContext, value: Option<&str>) -> Vec<Effect> {
    let stored: Vec<Kept> = value
        .and_then(|value| serde_json::from_str(value).ok())
        .unwrap_or_default();
    let now = context.now_millis();
    let mut wait: i64 = 0;
    let mut taken_over = 0;
    state.composer.unsend.record_here = true;
    state.composer.unsend.recorded = marks(&stored);
    let mut effects = Vec::new();
    for sent in stored.iter().filter_map(|kept| kept.version.as_ref()) {
        effects.extend(crate::composer::draft_sync::sent_before_closing(
            state, context, sent,
        ));
    }
    let sent_again: Vec<String> = (stored.iter().filter(|kept| !kept.boxed))
        .map(|kept| kept.id.clone())
        .collect();
    for kept in stored {
        if kept.boxed && sent_again.contains(&kept.id) {
            continue;
        }
        if kept.boxed {
            crate::session::computer::was_taken_back(state, context, &kept.id);
            if !masked(&state.composer.text).contains(&kept.text) {
                effects.push(crate::composer::send::submission_failed(
                    SubmissionMode::Send,
                    &kept.text,
                ));
                state
                    .composer
                    .unsend
                    .handed
                    .push(Handed::new(kept.id, kept.text));
            }
            continue;
        }
        let known = state.composer.taken_send_ids.contains(&kept.id)
            || state
                .composer
                .unsend
                .left_over
                .iter()
                .any(|left| left.kept.id == kept.id);
        if let Some(moved) = kept.moved {
            // A chat first opened here much later has its message in the transcript.
            if ((now - moved.sent_at_ms) as f64) < KEPT_SEND_MAX_AGE_MS {
                // In the order they were sent.
                taken_over += usize::from(take_over(state, moved, taken_over));
            }
            continue;
        }
        if known || kept.text.trim().is_empty() {
            continue;
        }
        if let Some(unsent) = kept.unsent {
            crate::composer::delivery::restore_unsent(state, context, unsent, kept.text);
            continue;
        }
        // A clock that was set back never makes this wait longer than a copy can.
        wait = wait.max((kept.until_ms - now).clamp(0, MAX_WAIT_MS as i64 + COPY_GRACE_MS));
        state.composer.unsend.left_over.push(LeftOver {
            kept,
            request: None,
        });
    }
    // The record groups local rows before messages another computer was being asked
    // to hold. After a restart those groups share a queue again. A later Stash must
    // not overtake an earlier Send whose hold request had no answer.
    state.composer.unsent.sort_by_key(|row| row.echo.sent_at_ms);
    if !state.composer.unsend.left_over.is_empty() {
        state
            .core
            .timers
            .arm(CHECK_TIMER, context.now_ms, (wait + 500) as f64);
    }
    effects
}

fn check_left_over(state: &mut ChatState, _context: &ChatContext) -> Vec<Effect> {
    let mut effects = Vec::new();
    for at in 0..state.composer.unsend.left_over.len() {
        if state.composer.unsend.left_over[at].request.is_some() {
            continue;
        }
        let request_id = state.core.allocate_request_id();
        let left = &mut state.composer.unsend.left_over[at];
        left.request = Some(request_id);
        effects.push(Effect::SendRpc {
            request_id,
            method: ChatRpcMethod::HoldSessionChatAnswer,
            params: Box::new(json!({
                "op": "check", "handlesUnknown": true,
                "holdId": left.kept.copy.clone().unwrap_or_else(|| hold_id(&left.kept.id)),
                "sendRequestId": left.kept.id,
            })),
        });
    }
    effects
}

/// The waiting messages, oldest first.
pub fn document(state: &ChatState, context: &ChatContext) -> Vec<UnsendingMessage> {
    let now = context.now_millis();
    let waiting = &state.composer.unsend.waiting;
    let can_pause = waiting.iter().any(queues_instead)
        && !state.composer.clear_armed
        && !crate::questions::model_switch::is_open(state)
        && crate::composer::document::queue(state)
            .capabilities
            .can_stash;
    waiting
        .iter()
        .map(|waiting| UnsendingMessage {
            id: shown_id(waiting),
            due_ms: waiting.due_ms,
            wait_ms: waiting.wait_ms,
            attaching: waiting.attaching.is_some() && waiting.due_ms <= now,
            can_queue: waiting.can_queue && waiting.pending_id.is_some(),
            can_queue_paused: can_pause && queues_instead(waiting),
            held_ms: waiting.left_ms,
        })
        .collect()
}

/// The pictures still on their way into a waiting message's bubble, for its loading tiles.
pub fn attaching_messages(state: &ChatState) -> Vec<crate::composer::attaching::AttachingMessage> {
    state
        .composer
        .unsend
        .waiting
        .iter()
        .filter_map(|waiting| {
            Some(crate::composer::attaching::AttachingMessage {
                id: format!("{PENDING_ID_PREFIX}{}", waiting.pending_id.as_ref()?),
                pictures: waiting.attaching.as_ref()?.waiting,
                status: false,
            })
        })
        .collect()
}

/// The waiting messages the queue strip draws: each row's id, words and pictures.
pub fn strip_rows(state: &ChatState) -> Vec<(String, String, Vec<String>)> {
    state
        .composer
        .unsend
        .waiting
        .iter()
        .filter(|waiting| waiting.pending_id.is_none())
        .map(|waiting| {
            (
                shown_id(waiting),
                text_of(&waiting.action).to_string(),
                images_of(&waiting.action),
            )
        })
        .collect()
}
