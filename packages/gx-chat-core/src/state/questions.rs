//! Family c's state: the blocking question card, the async question strip, and the notices.
//!
//! **This file belongs to family c (questions, approvals, notices).** No other family edits it.
//!
//! Read from, never write to: `ChatState::session::prompt` and
//! `ChatState::session::terminal_notice` (family a folds both; an omission on a frame that can
//! carry them means CLEARED), `ChatState::session::retired_async_question_ids` and
//! `ChatState::session::async_questions_since`.

use crate::document::QuestionDraft;
use crate::questions::drafts::AnswerDrafts;
use crate::questions::notice_state::DismissedNotice;
use crate::state::PendingSend;

/// Pending coarse `resource_index` fallback claim for an untracked page awaiting its real row.
#[derive(Clone, Debug, PartialEq)]
pub struct UntrackedIndexedClaim {
    pub prompt_id: String,
    pub answers: serde_json::Value,
    pub boundary: PendingSend,
}

/// What the question and notice surfaces remember between frames.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct QuestionsState {
    // ---- the blocking card ------------------------------------------------
    /// What the current prompt is, as the card identifies it (`question:<count>:<first>` or
    /// `approval:<tool>:<summary>`). `None` when nothing is blocking.
    pub prompt_key: Option<String>,
    /// The prompt key the user answered or cancelled, which hides the card until a new one
    /// arrives.
    pub dismissed_prompt: Option<String>,
    /// The asking call's `toolUseId` of the dismissed prompt, when the prompt carried one, so the
    /// same question asked again by a new call still shows.
    pub dismissed_tool_use_id: Option<String>,
    /// Which question of the set the card is showing.
    pub question_index: usize,
    /// The whole prompt's identity, which is what the saved answers are keyed by. A changed
    /// content key resets the card and re-reads its drafts.
    pub question_content_key: Option<String>,
    /// The saved answers are still being read back.
    pub question_drafts_loading: bool,
    /// A write is in flight between two questions, so the controls are held.
    pub question_transition: bool,
    /// One draft per question, in question order.
    pub question_drafts: Vec<QuestionDraft>,
    /// The answer is in flight.
    pub answering: bool,
    /// The answer call in flight, and what it dismisses when it succeeds.
    pub answer_request: Option<AnswerRequest>,
    /// The safety check card answered on this device last, whose new chat this device opens.
    pub answered_safety_stop: Option<String>,
    /// The interrupt a cancelled question card asked for.
    pub cancel_request: Option<u64>,
    /// The sign-in card's code on its way to gxserver (`questions::sign_in::send_code`), and the
    /// sign-in it was for (`signInId`). The code itself is never kept.
    pub sign_in_code_request: Option<u64>,
    pub sign_in_code_for: String,
    /// The last code's refusal, with the sign-in it was for.
    pub sign_in_code_error: Option<(String, String)>,
    /// Keys and search text sent to an open picker or pass-through screen, which do not hold the
    /// card (`crate::questions::terminal_picker::is_navigation_answer`).
    pub picker_requests: Vec<u64>,
    /// The search text in flight to an open picker, and the newest text waiting behind it.
    pub picker_query_request: Option<u64>,
    pub pending_picker_query: Option<serde_json::Value>,
    /// The content key the draft write in flight belongs to; a later prompt drops its answer.
    pub draft_write_content_key: Option<String>,
    /// That write was a single-select pick, so landing it moves the card on.
    pub advance_after_write: bool,
    /// The card's age and the last answer, for a second click meant for neither.
    pub press_guard: crate::questions::press_guard::PressGuard,

    // ---- notices ----------------------------------------------------------
    /// `kind:detectedAt` of the notice currently on screen.
    pub active_notice_key: Option<String>,
    /// The detection whose picker the user already answered, which hides the card while gxserver
    /// still reports it.
    pub answered_notice_key: Option<String>,
    /// The detection whose answer failed, which stops blocking the composer.
    pub retired_notice_key: Option<String>,
    /// The pass-through detection the user gave the keyboard back from: its card stays hidden
    /// for as long as that detection lasts, and the composer has its keys again.
    pub released_notice_key: Option<String>,
    /// The dismissal this session remembers, read back from client storage.
    pub dismissed_notice: Option<DismissedNotice>,
    /// The refusal the notice card shows instead of the composer's error line.
    pub notice_error: Option<String>,
    /// The approval answer on its way, which keeps its card drawn dimmed until the prompt is gone
    /// (`crate::questions::pending_approval`).
    pub pending_approval: Option<crate::questions::pending_approval::PendingApproval>,
    /// The request whose card shows the Skip permissions notice (`crate::questions::approval_why`).
    pub stop_asking_open: Option<crate::questions::approval_why::StopNotice>,
    /// The "Approved" / "Denied" row an answered approval left in the dock, until
    /// `settled_until` (`extras::dock_approvals`).
    pub settled_approval: Option<serde_json::Value>,
    /// When the settled row leaves, stamped the first time the dock saw it.
    pub settled_until: Option<f64>,
    /// Whether the notice card is on screen, kept true by [`crate::questions::sync`] after every
    /// event.
    ///
    /// Nothing reads it: family d calls [`crate::questions::gates::notice_visible`] directly, and
    /// the document key comes from the same gate. Kept as the cache the surfaces may move back to
    /// rather than deleted, because the gate walks the whole question list on every read.
    pub notice_visible: bool,
    /// Whether the notice on screen is the detection whose answer was refused, so it no longer
    /// holds the agent's input line. Kept beside `notice_visible`, and unread for the same reason.
    pub notice_retired: bool,

    // ---- the async strip --------------------------------------------------
    pub async_questions: AsyncQuestionsState,

    // ---- question forms ---------------------------------------------------
    /// The reader's side of each ```questions form, by form id (`crate::questions::forms`).
    pub forms: crate::state::Stamped<std::collections::BTreeMap<String, FormState>>,
    /// Every dictation typed into a form's boxes, by form id and box, oldest first: what a copy of
    /// the box that has not shown them yet is given again (`crate::questions::dictation::edited`).
    /// A form's go once it can take no more text (`crate::questions::forms::sync`).
    pub dictations: std::collections::BTreeMap<
        String,
        std::collections::BTreeMap<String, Vec<crate::questions::dictation::Typed>>,
    >,
    /// This core's name for the `rev`s it gives its form boxes (`FormState::dictated`): a fresh
    /// id with its first event (`crate::questions::dictation::name_core`), which no core started
    /// in its place has.
    pub core_id: String,
    /// The real answer rows and send boundaries in the current loaded transcript.
    pub form_answer_index: crate::state::Stamped<crate::session::answer_echoes::AnswerIndex>,
    /// Confirmed `(prompt_id, answers, (row_id, occurrence))` claims for queued sends whose
    /// pages are not in `forms` (for example standalone visual pages), preventing one transcript
    /// row from confirming more queued prompts than its envelope count across `settle` calls.
    pub untracked_confirmed_queue_answers:
        std::collections::BTreeMap<String, Vec<(String, serde_json::Value, (String, usize))>>,
    /// Coarse page-level `resource_index` fallback claims (`page_id -> claim`), capped at one
    /// queued prompt per page when no transcript row is present, carrying its answer value and send
    /// boundary so the claim transfers cleanly once its transcript row lands.
    pub untracked_indexed_claims: std::collections::BTreeMap<String, UntrackedIndexedClaim>,
    /// One-click answers being changed (`crate::questions::inline_answers`).
    pub inline_answers: crate::state::Stamped<crate::questions::inline_answers::InlineAnswersState>,

    /// Tapped answers on their way into the chat box (`crate::questions::box_answers`).
    pub box_answers: crate::questions::box_answers::BoxAnswersState,

    // ---- unanswered questions --------------------------------------------
    /// The Previous question pill's place and the last jump (`crate::questions::open_questions`).
    pub open_questions: crate::questions::open_questions::OpenQuestionsState,
    /// Exported pages' answers on their way to gxserver, by request id, with the text that brought
    /// them (`crate::questions::page_import`).
    pub page_imports: std::collections::BTreeMap<u64, String>,
    /// Exported files being made for the phone's Export, by request id, with the page's id
    /// (`crate::questions::page_export`).
    pub page_exports: std::collections::BTreeMap<u64, String>,
    /// The For later marks set here that gxserver has not confirmed yet (`crate::questions::later`).
    pub later: crate::state::Stamped<crate::questions::later::LaterState>,
    /// The pages that ask nothing and the charts the ? pill's list names (`crate::questions::content`).
    pub content: crate::questions::content::ContentScan,
    /// The form or chart a Resources row opened in the floating modal (`crate::questions::resource_modal`).
    pub resource_modal:
        crate::state::Stamped<Option<crate::questions::resource_modal::ResourceModal>>,
    /// A "Go to chat" waiting for its item to be among the loaded rows.
    pub resource_go: Option<crate::questions::resource_modal::ResourceGo>,
    /// Loaded forms' answers read back from outside the loaded rows
    /// (`crate::questions::recorded_answers`).
    pub recorded_answers:
        crate::state::Stamped<crate::questions::recorded_answers::RecordedAnswers>,
}

/// One question form's picks while it is open, and its send.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FormState {
    /// One draft per question: the picked choices, optional legacy `other_picked`, and the note or
    /// custom/text answer.
    pub drafts: Vec<QuestionDraft>,
    /// What the reader wrote in the form's own notes box (a form of two or more questions).
    pub notes: String,
    /// The saved picks have been asked for.
    pub load_requested: bool,
    /// The reader changed the form, so saved picks that arrive later no longer replace it.
    pub touched: bool,
    /// The saved picks were forgotten once the transcript carried the answers.
    pub cleared: bool,
    /// The send in flight: its call, what it drew, and the answers it carries.
    pub send: Option<FormSend>,
    /// The answers accepted for delivery, which the form shows until the transcript carries them.
    pub sent: Option<serde_json::Value>,
    /// The transcript boundary frozen at the start of the current send.
    pub confirmation_boundary: Option<PendingSend>,
    /// The current send's answers appeared in the transcript.
    pub confirmed: bool,
    /// Confirmed transcript row and envelope occurrence pairs, so a new send needs its own envelope.
    pub confirmed_message_ids: Vec<(String, usize)>,
    /// The queue receipt returned for the current send, when it took the queue path.
    pub queued_prompt_id: Option<String>,
    /// Confirmed queue receipts: queue id, answers, and the transcript `(row_id, occurrence)` that recorded them.
    pub confirmed_queue_answers: Vec<(String, serde_json::Value, (String, usize))>,
    /// Per receipt: latest queue update time, failure state, retry occurrence, and answer text.
    pub queue_receipt_versions:
        std::collections::BTreeMap<String, (i64, bool, Option<u32>, String)>,
    /// Whether an accepted answer is still held in gxserver's queue.
    pub sent_waiting_for_idle: bool,
    /// On a Ghostex Collab guest's page, the held message that carries the answers while the
    /// chat's owner has not approved it yet (`extras::collab::settle_held_answers`).
    pub held_for_owner: Option<String>,
    /// Why the last send was refused.
    pub error: Option<String>,
    /// The reader opened the answered form again (`formToggle`); answered forms start collapsed.
    pub expanded: bool,
    /// The `rev` of each box that took a dictation, by box (a question's index, or `notes`): how
    /// many this core typed into it (`crate::questions::dictation`).
    pub dictated: std::collections::BTreeMap<String, u64>,
}

/// Recovery data for a merged multi-part resend emitted after taking back an agent-queued message.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CombinedFormSend {
    /// Echo id in `state.pending.sends` when `begin_send` created an optimistic row for this send.
    pub pending_id: Option<String>,
    /// Complete merged text (`env(A) + env(B_new) + prose`) moved into `composer.unsent` on permanent error.
    pub text: String,
    /// Seed echo used when no `pending.sends` row existed (e.g. `answers_wait_for_idle = true`).
    pub echo_seed: PendingSend,
}

/// A question form's answers on their way to the agent.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FormSend {
    pub request_id: u64,
    pub answers: serde_json::Value,
    /// The call's parameters, sent again unchanged (same `sendRequestId`) while gxserver is away.
    pub params: serde_json::Value,
    /// Keep the selected delivery path if an unreachable call needs a retry after Settings change.
    pub queue_until_idle: bool,
    /// See [`crate::questions::unreachable_retry`].
    pub retry: crate::questions::unreachable_retry::Retry,
    /// Present only for combined resends produced by an inline agent-queue take-back.
    pub combined_recovery: Option<CombinedFormSend>,
}

/// The answer call in flight and what settling it means.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AnswerRequest {
    pub request_id: u64,
    /// The card that sent the answer. A late tick must not change a replacement card.
    pub notice_key: Option<String>,
    /// The prompt key to dismiss when this succeeds.
    pub prompt_key: Option<String>,
    /// `question`, `approval`, `terminalChoice`, `terminalDialog`, …
    pub answer_kind: String,
    /// The saved answers this send retires, for the storage clear that follows it.
    pub submitted: AnswerDrafts,
    /// The content key the clear belongs to.
    pub content_key: Option<String>,
    /// The dismissal this send replaced when it hid the card at once, put back if it fails.
    pub restore_dismissed: Option<(Option<String>, Option<String>)>,
    /// The call's parameters with its `sendRequestId`, sent again unchanged while gxserver is away.
    pub params: serde_json::Value,
    /// See [`crate::questions::unreachable_retry`].
    pub retry: crate::questions::unreachable_retry::Retry,
}

/// Async question selection, explicit submission, retirement and draft persistence.
#[derive(Clone, Debug, PartialEq)]
pub struct AsyncQuestionsState {
    /// The saved answer per question key.
    pub drafts: AnswerDrafts,
    /// The question keys this client has retired, newest last.
    pub retired: Vec<String>,
    /// Which question the strip is showing, by key. `None` follows the first pending one.
    pub active_key: Option<String>,
    pub collapsed: bool,
    pub submitting: bool,
    /// The saved answers have not been read back yet, which holds every control.
    pub loading: bool,
    /// The host is still writing pasted pictures, so an answer would be sent without them.
    pub saving_images: bool,
    /// The last send or skip refusal.
    pub error: Option<String>,
    /// The last storage refusal, which the strip shows until a write succeeds.
    pub save_error: String,
    /// The reads that have not answered yet, so `loading` drops once both have.
    pub pending_reads: u32,
    /// The one read per chat has been asked for.
    pub load_started: bool,
    /// The send or skip in flight.
    pub submit: Option<AsyncSubmit>,
    /// The question keys the user typed an answer to in this view, or whose answer was refused
    /// here (`crate::questions::past_questions::give_back`).
    pub answering_here: Vec<String>,
}

impl Default for AsyncQuestionsState {
    fn default() -> Self {
        Self {
            drafts: AnswerDrafts::new(),
            retired: Vec::new(),
            active_key: None,
            collapsed: false,
            submitting: false,
            // The controller starts loading and only the read clears it, so the strip cannot send
            // before its saved answers are back.
            loading: true,
            saving_images: false,
            error: None,
            save_error: String::new(),
            pending_reads: 0,
            load_started: false,
            submit: None,
            answering_here: Vec::new(),
        }
    }
}

/// The async answer in flight.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AsyncSubmit {
    pub request_id: u64,
    /// The question key being answered.
    pub key: String,
    /// The send was a skip, which changes the refusal copy.
    pub skip: bool,
    /// The draft this send retires, so a later edit is not cleared with it.
    pub submitted: AnswerDrafts,
}
