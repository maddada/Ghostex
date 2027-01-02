//! Family f's state: the minimap, transcript search, the subagent viewer, the agent fleet and task
//! panels, the working strip, the terminal tail, the loading stage and the Save to Markdown sheet.
//!
//! **This file belongs to family f (extras).** No other family edits it.
//!
//! Read from, never write to: `ChatState::session::agent_fleet`,
//! `ChatState::session::agent_tasks`, `ChatState::session::terminal_activity` (family a folds all
//! three; an omission on a frame that can carry them means CLEARED),
//! `ChatState::session::working_started_at_ms` and the derived working flags.

use serde_json::Value;

use crate::extras::minimap_rail::MinimapMarkerRow;
pub use crate::extras::subagent_target::SubagentTarget;
use crate::extras::transcript_search::{SearchFolds, TranscriptMatch};

/// What the panels, the minimap, search, the tail, the subagent viewer and the save sheet remember
/// between frames.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ExtrasState {
    /// The working strip's stint word and which stint it belongs to.
    pub working_word: WorkingWordState,
    /// The two folds above the composer.
    pub panels: crate::state::Stamped<PanelsState>,
    /// The loading run the two stage one-shots were armed for.
    ///
    /// `trackTranscriptLoading` calls `setTimeout` ONCE per run, and the indicator's delay is 0 ms.
    /// Re-arming it on every settle put a wake that had already come due into every frame's
    /// `nextWakeMs`, where the TypeScript's one-shot had been deleted by the tick that ran it.
    pub loading_timers_armed_at_ms: Option<f64>,
    /// The minimap rail as it was last projected.
    pub minimap: Vec<MinimapMarkerRow>,
    /// Cmd+F over the transcript.
    pub search: SearchState,
    /// The session's terminal screen, read only when the user asks for it.
    pub terminal_tail: TerminalTailState,
    /// The subagent transcript viewer.
    pub subagent: SubagentState,
    /// The Save to Markdown sheet.
    pub save_markdown: SaveMarkdownState,
    /// The Session details panel (`extras/session_details/`).
    pub session_details: crate::extras::session_details::SessionDetailsState,
    /// The where pill at the left of the pill strip (`extras/where_pill.rs`).
    pub where_pill: crate::extras::where_pill::WherePillState,
    /// The chat on its way to another project or computer.
    pub chat_move: crate::extras::chat_move::ChatMoveState,
    /// The Boosts: edited prompts, the one-time hint and the prompt editor (`extras/boosts.rs`).
    pub boosts: crate::extras::boosts::BoostsState,
    /// Script extensions' chat actions and slots, the click in flight and its Undo
    /// (`extras/chat_extensions.rs`).
    pub chat_extensions: crate::extras::chat_extensions::ChatExtensionsState,
    /// A coordinator's relayed thread approval cards: answers in flight and refusals.
    pub relayed_approvals: crate::extras::relayed_approvals::RelayedApprovalsState,
    /// Whether a GBot chat's desk is open below its strip (`extras/gbot_desk.rs`).
    pub gbot_desk_open: bool,
    /// Whether this coordinator chat hid its model warning pill.
    pub coordinator_quality: crate::extras::coordinator_quality::CoordinatorQualityState,
    /// Canonical agent families whose "Switch to Native" chip was dismissed locally in this chat.
    pub dismissed_native_switch_families: std::collections::BTreeSet<String>,
    /// When the current transcript read started, which is what the loading stage counts from.
    pub loading_started_at_ms: Option<f64>,
    /// The stage the empty region is showing while a read runs: `blank`, `indicator` or `retry`.
    pub loading_stage: String,
    /// The working strip's activity clock, `const [now, setNow] = useState(() => Date.now())` in
    /// `activity.ts`: latched, and moved only by its effect and its one-second interval.
    pub activity_now_ms: Option<f64>,
    /// The `[activity?.detectedAt, hasClock]` the activity clock's effect last ran for.
    pub activity_clock_deps: Option<(Option<String>, bool)>,
}

/// The stint word the pinned strip shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WorkingWordState {
    /// The word itself, empty until the first draw.
    pub word: String,
    /// The `working` flag the last draw was made against, so a stint is only re-worded once.
    pub last_working: Option<bool>,
}

/// The agent fleet strip's and the task panel's folds.
#[derive(Clone, Debug, PartialEq)]
pub struct PanelsState {
    /// The fleet card's override, or `None` to leave the default ("expanded unless Simple mode")
    /// to the renderer, which is the only side that knows the mode.
    pub fleet_open: Option<bool>,
    /// "I want the plan out of the way" is a preference, not a per-session view state, so this is
    /// restored from client storage and written back on every change.
    pub tasks_collapsed: bool,
    /// How many "Show more" presses the pill's done list has had, which a fresh plan or the
    /// popover closing resets.
    pub tasks_done_step: u32,
    /// The task list length the fold was last reset against; `-1` before the first projection.
    pub task_signature: i64,
    /// How far the list is unfolded: 0 in flight only, 1 with the recent ones ("Show recent"),
    /// 2+ with 30 more rows per step ("N more"). Back to 0 when its menu closes or a chat starts.
    pub threads_step: u32,
    /// The full thread list "N more" read: the revision it answers and its rows (`Null` when the
    /// read failed, so it is not retried until the list changes). Dropped when the list folds.
    pub threads_all: Option<(String, Value)>,
    /// The `readCoordinatorThreads` in flight and the revision it was asked for.
    pub threads_all_request: Option<(u64, String)>,
    /// The `openCoordinatorThread` in flight for a clicked thread row; a newer click replaces it.
    pub threads_open_request: Option<u64>,
    /// Whether that click opens the thread on its terminal (a relayed card's Open terminal).
    pub threads_open_terminal: bool,
    /// What it was opened for (`extras::inbox_sender::visit_of`): the moment its chat scrolls to,
    /// the Inbox item to come back to.
    pub threads_open_visit: Value,
    /// The side chat call in flight (`extras::side_chats`): Bring back or Delete, and the side
    /// chat it names.
    pub side_chat_request: Option<(u64, crate::extras::side_chats::SideChatCall)>,
    /// The secret request answers in flight (`extras::secret_requests`), by RPC id, and the
    /// last refusal of each card by its id. Never the typed value.
    pub attaching_secret: bool,
    pub secret_attachment_name: String,
    pub secret_request_calls: std::collections::BTreeMap<u64, PendingSecretCall>,
    pub secret_request_errors: std::collections::BTreeMap<String, String>,
    /// The owner asks this client is answering now (`extras::owner_asks`).
    pub owner_asks_answering: std::collections::BTreeSet<String>,
    /// Secret requests optimistically closed (dismissed via Got it, or declined) on this client
    /// until gxserver's frame confirms or the RPC fails and rolls back.
    pub secret_request_optimistic_closed: std::collections::BTreeMap<String, String>,
    /// The worker threads (project, session) whose secret requests came to this chat.
    pub secret_request_threads: std::collections::BTreeSet<(String, String)>,
    /// How long each open card's answer is to be kept (`extras::secret_requests::KEEP_CHOICES`),
    /// by request id, once the user picked something other than the default.
    pub secret_request_keep: std::collections::BTreeMap<String, String>,
    /// The cards above the chat box the core makes itself (`extras::composer_cards`): Agent not
    /// responding and Branch changed.
    pub composer_cards: crate::extras::composer_cards::ComposerCardsState,
    /// The grouped background-task row is unfolded to its tasks; folded by default, per chat.
    pub background_tasks_open: bool,
    /// The coordinator board's groups the reader folded or unfolded against their default (Done and
    /// Ideas start folded), per chat (`extras::coordinator_board`).
    pub board_toggled: std::collections::BTreeSet<String>,
    /// What this chat did to the Inbox's Being built list (`extras::being_built`).
    pub being_built: crate::extras::being_built::BeingBuiltState,
    /// What this chat did to the Inbox's Statuses section (`extras::inbox_statuses`).
    pub inbox_statuses: crate::extras::inbox_statuses::StatusesState,
    /// What this chat did in the Inbox's Review section (`extras::inbox_review`).
    pub inbox_review: crate::extras::inbox_review::ReviewState,
    /// What this chat did to the Inbox's Pings header (`extras::inbox_pings`).
    pub inbox_pings: crate::extras::inbox_pings::PingsState,
    /// The Inbox's search is open (`extras::inbox_search`).
    pub inbox_search: bool,
    /// The Inbox's Catch up run, while open (`extras::inbox_catch_up`).
    pub inbox_catch_up: crate::extras::inbox_catch_up::CatchUpState,
    /// Work asks snoozed or unsnoozed here, by card key: shown at once before gxserver's
    /// `snoozedUntil` comes back, held until server confirms (no fixed-duration timers), and
    /// rolled back on failure (`extras::work_cards::snoozed`).
    pub work_snoozed: std::collections::BTreeMap<String, WorkSnoozeEntry>,
    /// The dock above the chat box hidden by the reader (collapsed to its header on the computer):
    /// the rows it held then. It stays hidden until the reader shows it again or a row that is not
    /// among these arrives (`extras::work_cards::dock`).
    pub work_dock_hidden: Option<std::collections::BTreeSet<String>>,
    /// The board's groups showing every row instead of the first few.
    pub board_expanded: std::collections::BTreeSet<String>,
    /// The board changes in flight, mapped to their rollback snapshot so any failure restores the
    /// exact previous optimistic state and preserves typed text.
    pub board_change_requests: std::collections::BTreeMap<u64, PendingBoardChange>,
    /// The Topic the user just saved from here, shown at once until gxserver's frame carries it
    /// (`extras::work_source::topic`).
    pub work_topic_pending: Option<crate::extras::work_source::PendingTopic>,
    /// The answer this client sent for each board card that asks something, by card key.
    pub board_answers: std::collections::BTreeMap<String, String>,
    /// Version fingerprint (`askedAt` / `sentAt` / `at`) recorded beside each optimistic entry in
    /// `board_answers`, so a newer version of the same key from the agent shows at once instead of
    /// staying hidden behind an earlier answer.
    pub board_answer_versions: std::collections::BTreeMap<String, String>,
    /// Status note ids (lowercased) optimistically marked unread here (`mark_note_seen(..., false)`),
    /// overriding server `seenAt` until the server clears it or the RPC fails.
    pub status_note_reopening: std::collections::BTreeSet<String>,
    /// The ratings the user chose here, by the suggestion's id lowercased
    /// (`extras::suggestion_rating`).
    pub chosen_ratings:
        std::collections::BTreeMap<String, crate::extras::suggestion_rating::ChosenRating>,
    /// Seen, Approve and Undo of a status whose call before is still on its way, oldest first:
    /// `(its id lowercased, request id, params)`. Sent side by side over a slow connection, an Undo
    /// could arrive after the Seen that followed it.
    pub status_note_calls: Vec<(String, u64, Value)>,
    /// The suggestions queued here (id lowercased) whose call gxserver answered with the queue they
    /// wait in: from then on that queue alone says where they are.
    pub placed_suggestions: std::collections::BTreeSet<String>,
    /// Presses on the row of a suggestion gxserver has not answered for yet, by the suggestion's id
    /// lowercased (`extras::suggestion_queue::press`).
    pub queueing_presses: Vec<(String, crate::action::UserAction)>,
    /// Live page submissions (`Send`, `Seen`, `Archive`) started on
    /// this client, keyed by lowercased `pageId`: hides the page across Inbox, Work panel, Catch
    /// up, Open Questions, and transcript in the same frame and holds until server confirms or
    /// rolls back cleanly on terminal failure.
    pub pending_page_submits: std::collections::BTreeMap<String, PendingPageSubmit>,
    /// Optimistic user-initiated Live page withdrawals (`Withdraw page`), keyed by lowercased
    /// `pageId`: immediately hides from Pings, lists under Recent with Undo, and shows the 10s
    /// Undo toast.
    pub pending_page_withdrawals: std::collections::BTreeMap<String, PendingPageWithdrawal>,
    /// Optimistic user-initiated "Ask for changes…" requests, keyed by lowercased `pageId`:
    /// immediately leaves Pings and shows `Updating · <title>` under In progress.
    pub pending_page_updates: std::collections::BTreeMap<String, PendingPageUpdate>,
    /// Board answers being recorded with gxserver (op `answer`), by RPC id: the card's key, the
    /// answer, the message that goes once it is recorded, and whether it is the user's own words
    /// (a Reply).
    pub board_answer_requests: std::collections::BTreeMap<u64, (String, String, String, bool)>,
    /// Board answers' messages to the coordinator in flight, by RPC id: the card's key, the
    /// answer, and whether it is a Reply.
    pub board_answer_sends: std::collections::BTreeMap<u64, (String, String, bool)>,
    /// Cards whose answer gxserver recorded but whose message did not go: another try sends the
    /// message without recording it again.
    pub board_answer_unsent: std::collections::BTreeSet<String>,
    /// Per-card `sendRequestId` captured when a completion / answer begins, reused across retries
    /// of that same attempt and cleared once delivered (or rejected before recording) so a later
    /// completion after reopening gets a fresh delivery id.
    pub board_answer_delivery_ids: std::collections::BTreeMap<String, String>,
    /// What the user wrote beside an answer that went to an older gxserver as one text, by its
    /// card: refused, only this goes back in the Reply.
    pub board_answer_notes: std::collections::BTreeMap<String, String>,
    /// The bubble each card's answer is drawn as from the press until its message is delivered:
    /// its id in `pending.sends`, or `None` for one that belongs in another chat
    /// (`coordinator_board::draw_answers`).
    pub board_answer_bubbles: std::collections::BTreeMap<String, Option<String>>,
    /// Monotonic counter for disambiguating successive `work-done:` deliveries on the same item.
    pub board_answer_generation: u64,
    /// The parameters of each board answer call in flight (its record or its message), by RPC id,
    /// so a call gxserver never answered goes again as it was (`coordinator_board::wait_out_answer`).
    pub board_answer_calls: std::collections::BTreeMap<u64, serde_json::Value>,
    /// Board answer calls gxserver never answered, waiting to go again: the card's key, the
    /// answer, the message, whether it is a Reply, whether it is the message (else the record),
    /// the call's parameters, and the RPC id it went under.
    pub board_answer_waiting: Vec<(String, String, String, bool, bool, serde_json::Value, u64)>,
    /// Replies from Recent and answers to a status or suggestion gxserver never answered, waiting to
    /// go again with those: the change, its call's parameters, and the RPC id it went under.
    pub board_changes_waiting: Vec<(PendingBoardChange, serde_json::Value, u64)>,
    /// The answers above on this device's record (`coordinator_board/on_record.rs`).
    pub answers_record: crate::extras::coordinator_board::AnswersRecord,
    /// The records of [`Self::board_answer_requests`] that are repeats of one gxserver never
    /// answered, which it may have taken all the same.
    pub board_answer_resent: std::collections::BTreeSet<u64>,
    /// Each page's questions answered in the reader's draft, asked, and sent on their own ("Send
    /// this one"), `(answered, total, sent)`, by page id, as its gxserver last said (`extras::work_cards::load_page_counts`).
    pub page_question_counts: std::collections::BTreeMap<String, (u64, u64, u64)>,
    /// Pages whose gxserver explicitly reported `answered: true` on `readVisualPageSource`,
    /// lowercased by page id, so a remote or compacted chat clears them from Needs you right away.
    pub answered_page_ids: std::collections::BTreeSet<String>,
    pub taken_back_notice: Option<TakenBackNotice>,
    /// The page count reads in flight, by request id.
    pub page_count_requests: std::collections::BTreeMap<u64, String>,
    /// Each answered page's questions as its gxserver said (`readVisualPageSource` `questions`),
    /// lowercased by page id, so its answers receipt shows the page's own questions and choice
    /// labels (`transcript::page_labels`).
    pub page_forms: std::collections::BTreeMap<
        String,
        std::sync::Arc<crate::transcript::question_forms::QuestionForm>,
    >,
    /// Bumped whenever `page_forms` gains a page, so the transcript is projected again.
    pub page_forms_revision: u64,
    /// The page question reads in flight, by request id.
    pub page_form_requests: std::collections::BTreeMap<u64, String>,
    /// Pages whose questions were asked for, answered or not: not asked again, unless the read
    /// was refused (gxserver unreachable), which is asked again a few times (`page_form_refusals`).
    pub page_forms_asked: std::collections::BTreeSet<String>,
    /// How many reads of each page's questions were refused.
    pub page_form_refusals: std::collections::BTreeMap<String, u8>,
    /// The row a board pill in the chat asked the board to show (`board:B4`), and how many times
    /// one was clicked, so the renderers open the board and scroll to it once per click.
    pub board_focus: Option<(String, u64)>,
    /// The Work panel group briefly highlighted when a count in the Inbox header was clicked (Q4681).
    pub board_focus_group: Option<String>,
    /// What the last Seen, Dismiss or Clear Inbox press cleared, kept for its Undo toast so Undo
    /// brings back exactly those (`extras::actions`, `MarkAllInboxRead`).
    pub last_mark_all_read: Option<MarkAllReadUndo>,
    /// Pings' Dismiss all while it waits out its Undo (`extras::inbox_dismiss_all`).
    pub inbox_dismiss_all: Option<crate::extras::inbox_dismiss_all::DismissAll>,
    /// The last Snooze all while it can be undone (`extras::inbox_snooze_all`).
    pub inbox_snooze_all: Option<crate::extras::inbox_snooze_all::SnoozeAll>,
    /// The calls in flight that tell gxserver a wait is snoozed (`extras::row_snooze`).
    pub snooze_wait_calls: std::collections::BTreeSet<u64>,
    /// The Autopilot pill's save in flight, and what it showed before it flipped
    /// (`extras::autopilot`).
    pub autopilot_request: Option<(u64, Option<serde_json::Value>)>,
    /// The owner's answers to guest messages in flight, by RPC id, with the message's id
    /// (`extras::collab`).
    pub collab_requests: Vec<(u64, String)>,
    /// The last typing signal this chat box sent, whether it said typing, and its call.
    pub collab_typing_at: f64,
    pub collab_typing_on: bool,
    pub collab_typing_request: Option<u64>,
    /// Optimistic/settled Needs you one-click command runs, keyed by card row key
    /// (`extras::needs_you_command`).
    pub command_runs: std::collections::BTreeMap<String, serde_json::Value>,
    /// In-flight `runCommand` / `stopCommand` RPCs by request id: `(row_key, is_stop)`.
    pub command_run_requests: std::collections::BTreeMap<u64, (String, bool)>,
    /// Connect card steps whose page was just opened, by request id (`extras::connect_card`).
    pub connect_presses: std::collections::BTreeMap<u64, crate::extras::connect_card::Press>,
}

impl Default for PanelsState {
    fn default() -> Self {
        Self {
            fleet_open: None,
            tasks_collapsed: false,
            tasks_done_step: 0,
            task_signature: -1,
            threads_step: 0,
            threads_all: None,
            threads_all_request: None,
            threads_open_request: None,
            threads_open_terminal: false,
            threads_open_visit: Value::Null,
            side_chat_request: None,
            attaching_secret: false,
            secret_attachment_name: String::new(),
            secret_request_calls: Default::default(),
            secret_request_errors: Default::default(),
            owner_asks_answering: Default::default(),
            secret_request_optimistic_closed: Default::default(),
            secret_request_threads: Default::default(),
            secret_request_keep: Default::default(),
            composer_cards: Default::default(),
            background_tasks_open: false,
            board_toggled: Default::default(),
            being_built: Default::default(),
            inbox_statuses: Default::default(),
            inbox_review: Default::default(),
            inbox_pings: Default::default(),
            inbox_search: false,
            inbox_catch_up: Default::default(),
            work_snoozed: Default::default(),
            work_dock_hidden: None,
            board_expanded: Default::default(),
            board_change_requests: Default::default(),
            work_topic_pending: None,
            board_answers: Default::default(),
            board_answer_versions: Default::default(),
            status_note_reopening: Default::default(),
            chosen_ratings: Default::default(),
            status_note_calls: Vec::new(),
            placed_suggestions: Default::default(),
            queueing_presses: Vec::new(),
            pending_page_submits: Default::default(),
            pending_page_withdrawals: Default::default(),
            pending_page_updates: Default::default(),
            board_answer_requests: Default::default(),
            board_answer_sends: Default::default(),
            board_answer_unsent: Default::default(),
            board_answer_delivery_ids: Default::default(),
            board_answer_notes: Default::default(),
            board_answer_bubbles: Default::default(),
            board_answer_generation: 0,
            board_answer_calls: Default::default(),
            board_answer_waiting: Default::default(),
            board_changes_waiting: Default::default(),
            answers_record: Default::default(),
            board_answer_resent: Default::default(),
            page_question_counts: Default::default(),
            answered_page_ids: Default::default(),
            taken_back_notice: None,
            page_count_requests: Default::default(),
            page_forms: Default::default(),
            page_forms_revision: 0,
            page_form_requests: Default::default(),
            page_forms_asked: Default::default(),
            page_form_refusals: Default::default(),
            board_focus: None,
            board_focus_group: None,
            last_mark_all_read: None,
            inbox_dismiss_all: None,
            inbox_snooze_all: None,
            snooze_wait_calls: Default::default(),
            autopilot_request: None,
            collab_requests: Vec::new(),
            collab_typing_at: 0.0,
            collab_typing_on: false,
            collab_typing_request: None,
            command_runs: Default::default(),
            command_run_requests: Default::default(),
            connect_presses: Default::default(),
        }
    }
}

/// In-flight secret request RPC metadata (never holds the typed secret value).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingSecretCall {
    pub id: String,
    /// `"dismiss"`, `"decline"`, `"save"` or `"reply"`.
    pub kind: String,
}

/// An optimistic Live page submission (Send, Seen/Archive).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingPageSubmit {
    pub seen_only: bool,
    pub in_flight: bool,
    pub settled: bool,
    pub at_ms: Option<i64>,
    /// Whether `answered_page_ids` already held this page before this click (so a failed submit
    /// only removes it when this click added it).
    pub was_already_answered: bool,
}

/// An optimistic "Withdraw page" action with its 10-second Undo window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingPageWithdrawal {
    pub id: String,
    pub title: String,
    pub at_ms: i64,
    pub undo_until_ms: i64,
    pub undo_token: Option<String>,
    pub toast_id: u64,
}

/// An optimistic "Ask for changes…" request while the agent revises a Live page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingPageUpdate {
    pub id: String,
    pub title: String,
    pub note: String,
    pub target_title: String,
    pub target_state: String,
    pub computer_name: Option<String>,
    pub requested_at_ms: i64,
    /// Asked on the open page (`pageChangePending`), which every open chat of its computer hears
    /// of: it shows only in the chats that have the page.
    pub from_page: bool,
    /// Still on its way from the app that took it from the page.
    pub in_flight: bool,
}

/// An optimistic Snooze or Unsnooze on a work ask or to-do (no fixed-duration timers).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkSnoozeEntry {
    /// Request id of the RPC that created this entry, so a superseded earlier RPC settling or
    /// rolling back never mutates a newer overlapping operation's entry.
    pub op_id: u64,
    /// `Some(until_ms)` for an optimistic Snooze; `None` for an optimistic Unsnooze.
    pub until_ms: Option<i64>,
    /// The ask's version (`askedAt`) when clicked so a newer ask version shows immediately.
    pub version: String,
    /// Server's `snoozedUntil` string observed when Snooze or Unsnooze was clicked, so Unsnooze
    /// holds until the server clears/changes it and a new Snooze after an optimistic Unsnooze is
    /// never confirmed by an older wire `snoozedUntil`.
    pub replaced_server_until: Option<String>,
    /// True while the RPC is still in flight.
    pub in_flight: bool,
}

/// Rollback metadata for every `CoordinatorBoard` change RPC in flight.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PendingBoardChange {
    Generic,
    /// Review's calls (`extras::inbox_review`).
    Approve,
    UndoApprove,
    ReviewOpened,
    MarkNoteSeen {
        key: String,
        id_lower: String,
        seen: bool,
        previous_answer: Option<String>,
        previous_version: Option<String>,
        was_reopening: bool,
    },
    AnswerSuggestion {
        key: String,
        previous_answer: Option<String>,
        previous_version: Option<String>,
        reply_text: Option<String>,
        /// A Reply's message in this chat, by its id in `pending.sends`.
        bubble: Option<String>,
        /// Queue it, with a comment when `reply_text` is there.
        queued: bool,
    },
    /// Reply or Change my answer from Recent (`extras::recent_menu`).
    RecentReply {
        key: String,
        words: String,
        change: bool,
        /// Its message in this chat, by its id in `pending.sends`.
        bubble: Option<String>,
        /// The thread the menu said it goes to, or empty for this chat.
        thread: String,
    },
    RateSuggestion {
        id_lower: String,
        previous: Option<crate::extras::suggestion_rating::ChosenRating>,
    },
    ReopenTodo {
        key: String,
        previous_answer: Option<String>,
        previous_version: Option<String>,
    },
    SnoozeWorkAsk {
        key: String,
        previous: Option<WorkSnoozeEntry>,
    },
    UnsnoozeWorkAsk {
        key: String,
        previous: Option<WorkSnoozeEntry>,
    },
    BeingBuiltDrop {
        id: String,
    },
    WithdrawPage {
        id_lower: String,
        previous: Option<PendingPageWithdrawal>,
    },
    UndoWithdrawPage {
        id_lower: String,
        previous: Option<PendingPageWithdrawal>,
    },
    RequestPageChanges {
        id_lower: String,
        previous: Option<PendingPageUpdate>,
    },
    /// Take back answer, or with `undo` Put answer back.
    TakeBack {
        id: String,
        undo: bool,
    },
}

/// The answers the reader took back last here, for the notice with its Undo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TakenBackNotice {
    pub id: String,
    pub toast_id: u64,
    pub until_ms: i64,
    /// gxserver has done it; the notice shows only then.
    pub done: bool,
}

impl PanelsState {
    /// True when `page_id` is either reported answered by `readVisualPageSource` or has an active
    /// optimistic Live page submission (`pending_page_submits`).
    pub fn is_page_answered_or_pending(&self, page_id: &str) -> bool {
        let lower = page_id.to_ascii_lowercase();
        self.answered_page_ids.contains(&lower) || self.pending_page_submits.contains_key(&lower)
    }

    /// The union of server-reported `answered_page_ids` and client-side `pending_page_submits`,
    /// lowercased, for callers that expect a `BTreeSet<String>`.
    pub fn effective_answered_page_ids(&self) -> std::collections::BTreeSet<String> {
        if self.pending_page_submits.is_empty() {
            return self.answered_page_ids.clone();
        }
        let mut set = self.answered_page_ids.clone();
        set.extend(self.pending_page_submits.keys().cloned());
        set
    }

    /// Optimistic answer recorded for `key` if it applies to `current_version`. If both the stored
    /// version and `current_version` are non-empty and differ, the agent asked a newer version of
    /// the item so the older optimistic hide does not suppress it.
    pub fn board_answer_for(&self, key: &str, current_version: &str) -> Option<&str> {
        let answer = self.board_answers.get(key)?;
        if !current_version.is_empty() {
            if let Some(recorded) = self.board_answer_versions.get(key) {
                if !recorded.is_empty() && recorded != current_version {
                    return None;
                }
            }
        }
        Some(answer.as_str())
    }
}

/// What one Seen, Dismiss or Clear Inbox press cleared, so its Undo toast restores exactly
/// those: each page with the name the agent was going to be told (`later::dismissal_name`), and
/// each to-do by its tag.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MarkAllReadUndo {
    /// Which press this is, so a renderer shows one toast per press.
    pub id: u64,
    /// `(page id, dismissal name)`.
    pub pages: Vec<(String, String)>,
    pub todo_tags: Vec<String>,
    /// To-do style statuses (`S3`) marked seen (extras/inbox_statuses.rs).
    pub status_ids: Vec<String>,
    /// Pings marked read (extras/inbox_pings.rs), made unread again by Undo.
    pub ping_keys: Vec<String>,
    /// The approval this press sent, taken back by Undo (`extras::inbox_review`); "" for none.
    pub approval: String,
    /// What the toast says ("Marked 2 pages seen").
    pub label: String,
    pub expires_at_ms: i64,
}

/// Transcript search: what is typed, which occurrence is selected, and which rows carry a match.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SearchState {
    pub open: bool,
    pub query: String,
    pub active_index: usize,
    /// Identity of the selected occurrence, so a transcript refresh keeps it instead of snapping
    /// back to the first result.
    pub active_key: Option<String>,
    /// Bumped on every explicit move, so the renderer scrolls exactly once per move.
    pub revision: u64,
    pub matches: Vec<TranscriptMatch>,
    /// Which folds the renderer has open, so only what the reader can see is searched.
    pub folds: SearchFolds,
    /// Older history the chat has not loaded yet (`messages.has_more`), set on every settle: the
    /// counter's total is only what is loaded, so it carries a "+".
    pub more_unloaded: bool,
    /// A walk back through older history for the next match older than the loaded ones
    /// (`extras/search.rs`), one page per settle.
    pub seek: Option<SearchSeek>,
    /// The message a search result named: Find goes to its words, paging older history in until it
    /// is loaded, instead of to the newest match.
    pub target: Option<String>,
}

/// Find paging older history in until a match turns up older than the loaded ones.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SearchSeek {
    /// Pages this walk has asked for.
    pub pages: u32,
    /// The selected match when "Previous" ran out of loaded matches; `None` when the loaded rows
    /// hold no match at all. The walk ends when a match appears before it (or any, for `None`).
    pub anchor: Option<String>,
}

/// The terminal tail reader's two independent reads: the hover verdict and the expanded sheet.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TerminalTailState {
    /// The newest hover read, or `None` before the first one answered.
    pub tail: Option<Value>,
    /// Whether a turn was running and a question or approval was open when `tail` answered
    /// (`extras/terminal_tail.rs` `expire`).
    pub tail_measured_during: Option<(bool, bool)>,
    /// The request id of the hover read in flight, so an older answer is dropped.
    pub hover_request: Option<u64>,
    /// When a "not ready" verdict reads the screen again by itself (`extras/terminal_tail.rs`
    /// `recheck_due`), so it clears once the input box reads again; `None` otherwise.
    pub recheck_at_ms: Option<f64>,
    /// The hover read in flight is a recheck, so its answer schedules the slower follow-up.
    pub rechecking: bool,
    pub notice_request: Option<u64>,
    /// Copy Report's read in flight (extras/report.rs).
    pub report_request: Option<u64>,
    pub notice_open: bool,
    pub notice_loading: bool,
    pub notice_error: Option<String>,
    pub notice_tail: Option<Value>,
}

/// The subagent transcript viewer's navigation stack and its current page.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SubagentState {
    /// The opened targets, deepest last. Empty means the viewer is closed.
    pub stack: Vec<SubagentTarget>,
    /// The page the viewer is showing, or `None` while the first read is in flight.
    pub page: Option<Value>,
    pub error: Option<String>,
    pub loading_earlier: bool,
    /// A read is in flight, which is what stops a second one starting.
    pub busy: bool,
    /// The read this viewer is waiting for; anything else is a cancelled target's answer.
    pub request: Option<SubagentRequest>,
    /// Bumped by every restart, so an in-flight read for a retired target is dropped.
    pub generation: u64,
    /// When the newest page may be re-read.
    pub poll_at_ms: Option<f64>,
    /// Whether the open child's lifecycle says it is working. The viewer's own projection keeps
    /// a landed fold sticky through a blip (`view.fold_settled_at`).
    pub working: bool,
    /// The viewer's OWN transcript projection.
    ///
    /// `native-subagent.ts:48` holds a second `NativeChatPresentation`, built fresh by every
    /// `restart()`, so the child transcript has its own `agentPath`, its own projection cache and
    /// its own placeholder queue while the session's list behind the modal keeps every row it had.
    /// The same struct carries both here; the fields the viewer never uses (the rewind sheet, the
    /// saved prompts, the deferred-work reads) stay at their defaults, because a child transcript
    /// has none of them.
    pub view: crate::state::TranscriptViewState,
}

/// One read the viewer is waiting on.
#[derive(Clone, Debug, PartialEq)]
pub struct SubagentRequest {
    pub request_id: u64,
    pub generation: u64,
    /// The read is a Load earlier, not a refresh of the newest page.
    pub earlier: bool,
    /// The page the read started from, so a late answer merges against the right one.
    pub base: Option<Value>,
    /// The window being assembled, once a refresh has started filling the gap between the newest
    /// page and the one already shown.
    pub gap: Option<SubagentGap>,
}

/// A refresh walking backwards until it reaches the page the viewer already has, so a burst of new
/// messages cannot leave a hole in the middle of the list.
#[derive(Clone, Debug, PartialEq)]
pub struct SubagentGap {
    /// The new window, with every page read so far already prepended.
    pub page: Value,
    /// The offset the next gap read starts from.
    pub cursor: f64,
    /// Whether anything older than `cursor` is left.
    pub has_more: bool,
    /// The offset of the newest message the viewer already has, which is where the walk stops.
    pub last_offset: f64,
    /// The child the gap reads are addressed to.
    pub selector: String,
}

/// The Save to Markdown sheet's own lifecycle, which stops a stale listing replacing a typed name
/// or a later sheet.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SaveMarkdownState {
    /// The open sheet, or `None` when it is closed.
    pub sheet: Option<SaveMarkdownSheet>,
    /// The Docs listing, or `None` until it answers. Submit waits for it.
    pub paths: Option<Vec<String>>,
    /// Bumped by every open and close, so an older listing or save is ignored.
    pub generation: u64,
    /// The session title the suggestion is built from.
    pub title: String,
    /// The Markdown the renderer handed over, written back byte for byte.
    pub markdown: String,
    /// The Docs listing in flight, as `(request id, generation)`.
    pub list_request: Option<(u64, u64)>,
    /// The Docs correlation ids this sheet has handed out. Monotonic, never reused, because the
    /// core may not call `crypto.randomUUID()`.
    pub docs_request_seq: u64,
    /// The Docs save in flight, and then the path read that follows it.
    pub save_request: Option<SaveMarkdownRequest>,
}

/// One Docs call the sheet is waiting on.
#[derive(Clone, Debug, PartialEq)]
pub struct SaveMarkdownRequest {
    pub request_id: u64,
    pub generation: u64,
    /// The Docs `requestId` the answer must echo.
    pub correlation: String,
    /// The path the save was asked for, which the follow-up read resolves to an absolute one.
    pub path: String,
    /// The save itself, or the absolute-path read that follows it.
    pub stage: SaveMarkdownStage,
}

/// Which half of the two-call save is in flight.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveMarkdownStage {
    /// `action: "save"`.
    Save,
    /// `action: "copyFullPath"`.
    ResolvePath,
}

/// The sheet's fields, which are what the document publishes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SaveMarkdownSheet {
    pub folder: String,
    pub file_name: String,
    /// The name is still the one this sheet suggested, so a fresh listing may replace it.
    pub suggested: bool,
    pub loading: bool,
    pub saving: bool,
    pub folder_error: Option<String>,
    pub file_name_error: Option<String>,
    pub listing_error: Option<String>,
}

/// `blank`, `indicator` or `retry` while a transcript read is running.
///
/// CDXC:SessionChat 2026-09-18 WHY:
/// React advanced the empty region through the shared loading stages on timers of its own. The
/// native chat renders whatever the document says, so the same stages are computed here.
pub const LOADING_STAGE_BLANK: &str = "blank";
pub const LOADING_STAGE_INDICATOR: &str = "indicator";
pub const LOADING_STAGE_RETRY: &str = "retry";
