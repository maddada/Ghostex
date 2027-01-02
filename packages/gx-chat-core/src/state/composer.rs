//! Family d's state: the composer, its drafts, the queue controls, suggestions and references.
//!
//! **This file belongs to family d (composer).** No other family edits it. It holds what
//! `packages/shared/session-chat-controller/queue.ts`, `submission.ts`, `native-suggestions.ts`,
//! `native-composer-chrome.ts`, `skills.ts`, `files.ts`, `note.ts`, `draft-handoff.ts` and the
//! plumbing's `native-composer.ts` kept: the draft text the core tracks (the host owns the text
//! field itself), the suggestion popup, the reference pills, the stash, the session note, the
//! attachment count and what is in flight.
//!
//! Read from, never write to: `ChatState::session::queue_prompts` (family a folds it; `None` is
//! the "daemon has no queue" capability probe), `ChatState::session::synced_draft`,
//! `ChatState::session::returned_prompt`, `ChatState::pending::sends` (family a owns the
//! optimistic echoes; a send adds one through family a's helper rather than by pushing here).

use crate::composer::history::ComposerHistory;
use crate::composer::note::{ComposerChromeState, NoteState};
use crate::composer::queue::{DraftVersion, TransportQueueMethods};
use crate::composer::storage::StoredDraftRecord;
use crate::composer::suggestions::{SuggestionDismissals, SuggestionSources};
use crate::composer::trigger::Skill;
use crate::document::{ComposerOverflow, IncomingDraft};

/// What the composer remembers between frames.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ComposerState {
    /// The draft text the host's field holds, mirrored here so every rule reads one value.
    pub text: String,
    /// The last submission whose call failed, for [`FailedSend`].
    pub failed_send: Option<FailedSend>,
    /// The messages that may have arrived although no answer came (`composer/arrived.rs`).
    pub arrivals: crate::composer::arrived::Arrivals,
    /// The caret, in UTF-16 code units, which is what a JavaScript string index is.
    pub caret: usize,
    /// The draft revision the next save carries, `None` before the boot read answers.
    pub version: Option<DraftVersion>,
    /// The stored draft this session booted with, so a handoff can tell a stale transfer apart.
    pub stored_draft: Option<StoredDraftRecord>,
    /// The `/`, `$` and `@` popup's own state.
    pub suggestions: ComposerSuggestionState,
    /// The two catalogs the popup filters.
    pub sources: SuggestionSources,
    /// Up-arrow recall of what this composer sent.
    pub history: ComposerHistory,
    /// The session note sheet.
    pub note: NoteState,
    /// The Catch me up card.
    pub catch_up: crate::composer::catch_up::CatchUpState,
    /// The Files and links card.
    pub files_links: crate::composer::files_links::FilesLinksState,
    /// The History pill's list of sent messages.
    pub sent_history: crate::composer::sent_history::SentHistoryState,
    /// The stash badge and the note dot.
    pub chrome: ComposerChromeState,
    /// Which toolbar controls the renderer could not fit.
    pub overflow: ComposerOverflow,
    /// Attachment reads the host has started but not finished.
    pub pending_attachments: u32,
    /// The `importNativeAttachments` reads in flight, so their answers reach this family and the
    /// `finally` that counts them back down runs exactly once each.
    pub attachment_imports: Vec<u64>,
    /// Every picture or file on its way into the chat box, oldest first, and the send waiting for
    /// it, if one is (`crate::composer::attaching`).
    pub attachment_slots: Vec<crate::composer::attaching::AttachmentSlot>,
    /// The last id given to an attachment the host named none for, or to a send that waits.
    pub attachment_counter: u64,
    /// The text a refused send put back in the chat box, until the box's own edit and save of it
    /// have come back: those two keep the error that says why (`dispatch/actions.rs`).
    pub restored_text: Option<String>,
    /// The `setSessionChatDraft` writes `saveDraft` started, so their answers reach
    /// `setSyncedDraft`. The send chain tracks its own through `Submission`.
    pub draft_pushes: Vec<u64>,
    /// How many image references the draft currently holds, which is what the thumbnails draw.
    pub draft_attachment_count: u32,
    /// A draft offered from another client, or `None`.
    pub incoming_draft: Option<IncomingDraft>,
    /// The offer's bookkeeping and the push waiting for typing to pause.
    pub draft_sync: crate::composer::draft_sync::DraftSyncState,
    /// Which queue and draft endpoints this host can actually call.
    pub transport: TransportQueueMethods,
    /// Whether this host can offer the session note, the stash, attachments and the terminal.
    pub actions: ComposerActionAvailability,
    /// A send is in flight and the composer is holding its text.
    pub submitting: Option<Submission>,
    /// Sends, queues and handoffs the user made while `submitting` was still in flight, oldest
    /// first. Each has already drawn its echo; it starts when the one ahead of it ends
    /// (`crate::composer::send::begin`).
    pub waiting: Vec<Submission>,
    /// The keystroke `sendKey` is waiting on: the request id, the key, and the marker to record
    /// only once the write is accepted.
    pub key_send: Option<(u64, String, String)>,
    /// A first Escape is waiting for the second that confirms the interrupt
    /// (`crate::composer::send::interrupt`); cleared when its timer runs out.
    pub interrupt_confirm_armed: bool,
    /// The red "Agent was interrupted" toast is up; cleared when its timer runs out.
    pub interrupted_toast: bool,
    /// Draft transfers being received right now, so a repeated `receiveHandoff` is a no-op.
    pub receiving_handoffs: Vec<String>,
    /// Draft transfers this composer has already taken, kept for the same reason across retries.
    pub received_handoffs: Vec<String>,
    /// The acknowledgement call for a transfer, by request id.
    pub handoff_acknowledgement: Option<(u64, String)>,
    /// The queue calls gxserver has not answered yet, oldest first.
    pub queue_mutations: Vec<crate::composer::queue_press::QueueMutation>,
    /// The latest of them that went through.
    pub queue_answered: u64,
    /// The questions the chat box answers now, and the text that was read for it
    /// (`crate::questions::box_answers`).
    pub in_box: crate::state::Stamped<crate::questions::box_answers::InBox>,
    pub in_box_text: String,
    /// Presses on messages gxserver has not answered for yet.
    pub queue_early: crate::composer::queue_early::QueueEarly,
    /// Edit on a queued row, between its removal and the text landing in the composer.
    pub queue_edit: Option<crate::composer::queue_edit::QueueEdit>,
    /// Unsend on a message the agent queued, until its text lands in the composer.
    pub queue_take_back: Option<crate::composer::queue_take_back::QueueTakeBack>,
    /// A new coordinator's first message card: Show all, and Start or Edit in flight.
    pub first_message: crate::composer::first_message::FirstMessageUi,
    /// The boot read has answered, so the two catalog reads may go out.
    pub boot_read: bool,
    /// The returned prompt whose claim is in flight: its id and the text to restore.
    ///
    /// `composer('claimReturned')` reads the applied-id list, and the restore only happens when
    /// the id was not already on it.
    pub claiming_returned: Option<(String, String)>,
    /// The returned prompt id the controller's `useEffect` last ran for (`[chat.returnedPrompt?.id]`).
    pub returned_effect_id: Option<String>,
    /// `sendBlockedReason(state)`, recomputed once per event by family d's settle.
    ///
    /// Family b's `rewindEnabled` is `sendBlockedReason(...) === null`, and `document::assemble`
    /// runs b before d, so the answer is cached on the state rather than read out of a half-built
    /// document.
    pub send_blocked_reason: Option<String>,
    /// How many sends, queues and compacts from the chat box this core has taken in, published as
    /// the document's `submissionsReceived` so the host can tell a message the core holds from one
    /// that never reached it (CDXC:SessionChat 2026-11-11 on `hold_words` in composer/policy.rs).
    pub submissions_received: u64,
    /// The `sendRequestId` of each send, queue and compact the chat box named that this core has
    /// taken in, newest last, at most [`TAKEN_SEND_IDS`]: the same action arriving again (the
    /// host sends it again while it cannot see it taken) is not a second message, and the
    /// document's `sendsTaken` tells the host which ones it has (`composer/delivery.rs`).
    pub taken_send_ids: Vec<String>,
    /// The messages whose send ended in a failure time cannot fix, which stay in the chat as rows
    /// saying so until Retry, Edit or Remove (`composer/delivery.rs`).
    pub unsent: Vec<UnsentSend>,
    /// The messages the user asked to go again, newest last, at most
    /// `delivery_card::RETRIED_LIMIT`: one that fails again says "Still not sent" and leads with
    /// Fix it (`composer/delivery_card.rs`).
    pub retried_prompt_ids: Vec<String>,
    /// The "Not sent" card whose Details are open, by its `promptId` (`composer/delivery_card.rs`).
    pub delivery_details_open: Option<String>,
    /// The suggested next message Esc hid (`composer/next_message.rs`), until the agent makes
    /// another.
    pub next_message_dismissed: Option<String>,
    /// The Ask-on-Enter compact-before-sending prompt is open above the chat box
    /// (`composer/compact_prompt.rs`).
    pub compact_prompt_open: bool,
    /// The user chose "Don't ask again -> This chat" for compact-before-sending in this session,
    /// now or before a restart (`composer/compact_prompt.rs`).
    pub compact_prompt_dismissed_session: bool,
    /// The session key that stored answer was asked for.
    pub compact_prompt_dismissed_read_for: Option<String>,
    /// When the open card runs the saved choice on its own (epoch ms), while its countdown runs;
    /// `None` once the user typed, pressed the card, or the chat was hidden
    /// (`composer/compact_prompt.rs`).
    pub compact_prompt_countdown_until: Option<f64>,
    /// What is left of the countdown (ms) while the pointer is over the card, which pauses it.
    pub compact_prompt_countdown_left: Option<f64>,
    /// How many times the card has opened in this chat, so each opening's auto pick runs once.
    pub compact_prompt_opens: u64,
    /// The opening whose countdown ran out: the renderer runs the saved choice once for it.
    pub compact_prompt_auto_run: Option<u64>,
    /// A typed `/clear` waits for the next message (`composer/clear_arm.rs`).
    pub clear_armed: bool,
    /// The message that goes once the waiting `/clear` it set off is taken.
    pub clear_then: Option<ClearThen>,
    /// The messages waiting out their Unsend (`composer/unsend.rs`).
    pub unsend: crate::composer::unsend::UnsendState,
}

/// A message held until the `/clear` sent ahead of it is taken (`composer/clear_arm.rs`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ClearThen {
    /// The `/clear` send's call.
    pub request_id: u64,
    pub text: String,
    pub image_paths: Vec<String>,
    pub version: Option<DraftVersion>,
    pub interrupt: bool,
    /// The pairing it was written for (`session/computer.rs`, `is_its_computer`).
    pub pairing: Option<String>,
}

/// How many taken send ids a core remembers. A host waits on a handful at most.
pub const TAKEN_SEND_IDS: usize = 64;

/// A message that was not sent and cannot be by waiting: its row, and what a Retry sends.
#[derive(Clone, Debug, PartialEq)]
pub struct UnsentSend {
    /// Its row, with the failure in its `startup_delivery`. The echo drawn at Enter, kept under
    /// the same id so the row stays where it was.
    pub echo: crate::state::PendingSend,
    /// The words the reader typed, which Edit gives back to the chat box.
    pub typed: String,
    /// The text the send delivers (the typed words, or what they became).
    pub text: String,
    pub mode: crate::composer::submission::SubmissionMode,
    pub image_paths: Vec<String>,
    /// The id a Retry sends under: the first attempt's, so gxserver still takes it once, or
    /// `None` when gxserver could not say what became of that attempt.
    pub send_request_id: Option<String>,
    pub interrupt: bool,
    /// The session's computer could not be reached and nothing could hold it, so nothing is wrong
    /// with the message itself: a Retry takes the earlier ones along.
    pub away: bool,
    /// A call with it left and never answered, so the agent may have it (`composer/arrived.rs`).
    pub uncertain: bool,
    /// The server confirmed an interrupted attempt. It has no retryable delivery id.
    pub interrupted: Option<crate::composer::delivery::Uncertain>,
    /// Stashed or paused: a Retry queues it paused.
    pub paused: bool,
    /// This device keeps it for its computer: it goes by itself once that is there, and its row is
    /// drawn as a held one (`session/computer.rs`, `settle_kept`).
    pub waits: bool,
    /// A picture send that still has its Unsend delay or awaits uploads on this phone.
    pub pictures_at_ms: Option<i64>,
    /// The pairing it was written for (`session/computer.rs`, `is_its_computer`).
    pub pairing: Option<String>,
}

/// The `/`, `$` and `@` popup's own state.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ComposerSuggestionState {
    /// Which lists Escape closed, per trigger.
    pub dismissed: SuggestionDismissals,
    /// The highlighted row.
    pub index: usize,
    /// Whether the `$` list was active last frame, so a skills read is asked for once.
    pub skill_active: bool,
    /// Whether the `@` list was active last frame, which is what asks for the file catalog.
    pub file_active: bool,
    /// Whether the `#` pull request list was active last frame, which asks for the list again.
    pub pull_request_active: bool,
    /// The draft and caret the dismissals were judged against.
    pub text: String,
    pub caret: usize,
}

/// Which composer controls the host can actually serve.
///
/// React gated these by only passing the handler it had; the native renderer needs the answer in
/// the document so a control that would do nothing stays out of the toolbar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ComposerActionAvailability {
    pub summary: bool,
    pub note: bool,
    pub stash: bool,
    pub attach: bool,
    pub terminal: bool,
}

impl Default for ComposerActionAvailability {
    fn default() -> Self {
        Self {
            summary: true,
            note: false,
            stash: true,
            attach: true,
            terminal: true,
        }
    }
}

/// A submission the composer is holding text for.
///
/// The TypeScript arm awaits five or six things in a row; the core cannot await, so the same
/// order is a list of phases walked one answer at a time (`crate::composer::send`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Submission {
    pub text: String,
    pub version: Option<DraftVersion>,
    pub mode: crate::composer::submission::SubmissionMode,
    /// Set by an interrupt that arrived before the send left, so the recovered draft is not
    /// delivered after it.
    pub cancelled: bool,
    /// The pictures riding with the draft.
    pub image_paths: Vec<String>,
    /// The phases still to run, head first; the head is the one in flight.
    pub phases: Vec<crate::composer::send::SendPhase>,
    /// The gxserver call the head phase is waiting for.
    pub request: Option<u64>,
    /// The stored record or flush the head phase is waiting for.
    pub storage: Option<crate::event::StorageKey>,
    /// Family a's optimistic echo, so a failed call can drop it.
    pub pending_id: Option<String>,
    /// The "Ran /x" marker's command and stamp, so a failed call can drop it.
    pub marker: Option<(String, i64)>,
    /// `chat.availableAgents !== null` when the send left: a draft session resyncs afterwards.
    pub refresh_after_send: bool,
    /// This is a `handoff`: the draft is parked for the terminal rather than delivered.
    pub handoff: bool,
    /// The head delivery phase is waiting for the send gate to clear.
    pub awaiting_gate: bool,
    /// The echo, the marker or the queued row was drawn when Enter was pressed, so the delivery
    /// phase does not draw it again.
    pub drawn: bool,
    /// The `sendRequestId` gxserver delivers this submission under at most once; `None` when the
    /// host supplied no random ids, which leaves naming the send to gxserver.
    pub send_request_id: Option<String>,
    /// Interrupt and send: gxserver stops the agent's running turn and sends this one now.
    pub interrupt: bool,
    /// A sleeping Cloud Box refused the draft push, so the box never saved this revision and the
    /// send that wakes it goes without one (`session/cloud_box.rs`).
    pub draft_unsaved: bool,
    /// The words the reader typed when `text` is what they became: the one-click answers envelope
    /// a message of typed answers goes as (`questions::inline_answers::typed_answers`). A send that
    /// did not leave gives these back to the chat box.
    pub typed: Option<String>,
    /// The compact card's countdown pressed Compact, not the user, so the compaction goes as
    /// Ghostex's own (`transcript/compaction.rs`).
    pub auto_compact: bool,
    /// The pictures this send waits for, which were still on their way into the chat box when
    /// Enter was pressed (`crate::composer::attaching`).
    pub attaching: Option<crate::composer::attaching::AttachingHold>,
    /// The delivery met a failure time can fix and goes again by itself: how many attempts
    /// failed, and what its row says meanwhile (`composer/delivery.rs`).
    pub retry: Option<SendRetry>,
    /// The delivery call has been out for a while: its row says it is still sending.
    pub slow: bool,
    /// Since when the session's computer owes this message an answer, epoch milliseconds, on a
    /// host that keeps sending to it for a while (`session/computer.rs`, `may_try`).
    pub unanswered_since: Option<i64>,
    /// When it was sent first, epoch milliseconds, also where it goes again.
    pub sent_at_ms: i64,
    /// A delivery call left and was not answered: the agent may have it.
    pub tried: bool,
    /// It was refused a place behind the messages another computer holds, so it goes past them.
    pub past_held: bool,
    /// A Retry of a message that was not sent: it has no draft of its own, so finishing it tells
    /// the host nothing about the chat box.
    pub resend: bool,
    /// It waited out its Unsend first, which already told the host the chat box is empty
    /// (`composer/unsend.rs`).
    pub unsend: Option<crate::composer::unsend::Ticket>,
    /// Queued directly as paused (Stash, Q3826): never held by the send gate or converted to Send.
    pub start_paused: bool,
    /// The pairing it was written for (`session/computer.rs`, `is_its_computer`).
    pub pairing: Option<String>,
}

/// A send waiting to go again after a failure time can fix.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SendRetry {
    /// How many attempts failed so far.
    pub attempts: u32,
    /// What the row says while it waits.
    pub words: String,
}

impl Submission {
    /// The text a send that did not leave gives back to the chat box.
    pub fn typed_text(&self) -> &str {
        self.typed.as_deref().unwrap_or(&self.text)
    }
}

/// A submission whose send or queue call failed, kept so pressing Enter again on the same text
/// retries the same send instead of making a new one.
#[derive(Clone, Debug, PartialEq)]
pub struct FailedSend {
    pub text: String,
    pub mode: crate::composer::submission::SubmissionMode,
    pub send_request_id: String,
}

impl ComposerState {
    /// The skills the `$` list offers, or an empty slice before the read answers.
    pub fn skills(&self) -> &[Skill] {
        self.sources.skills.as_deref().unwrap_or(&[])
    }
}
