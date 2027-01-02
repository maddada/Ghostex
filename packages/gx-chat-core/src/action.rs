//! Everything the user can do in the chat, as the renderer reports it.
//!
//! The renderer sends `{"type": "<kind>", ...}`; the brain dispatches on `type` alone and reads
//! the rest per kind. The kinds and their payloads are the ones `action` in
//! `packages/shared/session-chat-controller/native-host.ts` received (plus the four sub-controllers
//! it asked first), and the senders are the `json!({"type": ...})` sites under
//! `apps/desktop/src/app/native_chat/`.
//!
//! The payload stays a free-form map on purpose: each port family types its own actions as it
//! ports their handlers, and until then an unmodelled field must survive a round trip.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// One user action: its kind plus whatever fields that kind carries.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UserAction {
    #[serde(rename = "type")]
    pub kind: ActionKind,
    /// The kind's own fields, flattened beside `type` the way the renderer sends them.
    #[serde(flatten)]
    pub params: Map<String, Value>,
}

impl UserAction {
    /// An action with no fields.
    pub fn new(kind: ActionKind) -> Self {
        Self {
            kind,
            params: Map::new(),
        }
    }

    /// A field of the action's payload.
    pub fn param(&self, name: &str) -> Option<&Value> {
        self.params.get(name)
    }
}

macro_rules! action_kinds {
    ($($variant:ident => $wire:literal),+ $(,)?) => {
        /// The kind of a user action. Open: an unknown kind is kept verbatim, so a renderer newer
        /// than the core cannot lose an action on the way in or out.
        #[derive(Clone, Debug, PartialEq, Eq, Hash)]
        pub enum ActionKind {
            $($variant,)+
            /// A kind this build does not know; kept verbatim.
            Other(String),
        }

        impl ActionKind {
            /// The wire spelling.
            pub fn as_str(&self) -> &str {
                match self {
                    $(Self::$variant => $wire,)+
                    Self::Other(value) => value.as_str(),
                }
            }

            /// Maps a wire spelling to a kind; never fails.
            pub fn from_wire(value: &str) -> Self {
                match value {
                    $($wire => Self::$variant,)+
                    other => Self::Other(other.to_string()),
                }
            }

            /// Every kind this build knows, in the order the receiver handles them.
            pub const KNOWN: &'static [&'static str] = &[$($wire,)+];
        }
    };
}

action_kinds! {
    // View state the sub-controllers answer before the main switch.
    RowDetails => "rowDetails",
    ToggleAgentFleet => "toggleAgentFleet",
    ToggleAgentTasks => "toggleAgentTasks",
    ToggleAgentTasksCompleted => "toggleAgentTasksCompleted",
    ToggleCoordinatorThreadsMore => "toggleCoordinatorThreadsMore",
    ToggleCoordinatorBoardGroup => "toggleCoordinatorBoardGroup",
    CoordinatorBoardMore => "coordinatorBoardMore",
    ShowCoordinatorBoardGroup => "showCoordinatorBoardGroup",
    CoordinatorBoardChange => "coordinatorBoardChange",
    CoordinatorBoardAnswer => "coordinatorBoardAnswer",
    JumpToWorkCard => "jumpToWorkCard",
    LoadPageQuestionCounts => "loadPageQuestionCounts",
    PageSubmitPending => "pageSubmitPending",
    PageSubmitSettled => "pageSubmitSettled",
    PageSubmitFailed => "pageSubmitFailed",
    PageChangePending => "pageChangePending",
    PageChangeSettled => "pageChangeSettled",
    PageChangeFailed => "pageChangeFailed",
    WithdrawPage => "withdrawPage",
    UndoWithdrawPage => "undoWithdrawPage",
    TakeBackAnswer => "takeBackAnswer",
    PutAnswerBack => "putAnswerBack",
    RequestPageChanges => "requestPageChanges",
    SnoozeWorkAsk => "snoozeWorkAsk",
    SetWorkTopic => "setWorkTopic",
    UnsnoozeWorkAsk => "unsnoozeWorkAsk",
    BeingBuilt => "beingBuilt",
    InboxStatuses => "inboxStatuses",
    InboxReview => "inboxReview",
    InboxPings => "inboxPings",
    // Search in the Inbox opened or closed, `{open}` (extras/inbox_search.rs).
    InboxSearch => "inboxSearch",
    InboxCatchUp => "inboxCatchUp",
    // An answer given in the Inbox of every project (extras/inbox_catch_up/elsewhere.rs).
    InboxAnswer => "inboxAnswer",
    RunNeedsYouCommand => "runNeedsYouCommand",
    StopNeedsYouCommand => "stopNeedsYouCommand",
    OpenConnectStep => "openConnectStep",
    ShowInChat => "showInChat",
    HideWorkDock => "hideWorkDock",
    ShowWorkDock => "showWorkDock",
    InsertBoardReference => "insertBoardReference",
    ToggleAutopilot => "toggleAutopilot",
    // An Autopilot row's switch, `{everywhere, on}` (extras/autopilot_switch.rs).
    SetAutopilot => "setAutopilot",
    // Chat extensions (extras/chat_extensions.rs): an Extensions pill row, a slot's answer, Undo.
    RunChatExtensionAction => "runChatExtensionAction",
    ApplyChatExtensionEffects => "applyChatExtensionEffects",
    UndoChatExtension => "undoChatExtension",
    LeaveAutopilotCard => "leaveAutopilotCard",
    ToggleBoost => "toggleBoost",
    SetBoostTab => "setBoostTab",
    RefreshBoosts => "refreshBoosts",
    SaveAsBoost => "saveAsBoost",
    DismissNativeSwitchOffer => "dismissNativeSwitchOffer",
    SetCoordinatorQualityCollapsed => "setCoordinatorQualityCollapsed",
    // A new chat's Coordinator switch, `{on}` (menus/draft_coordinator.rs).
    SetDraftCoordinator => "setDraftCoordinator",
    SetGbotDeskOpen => "setGbotDeskOpen",
    SetCollabGuest => "setCollabGuest",
    ResolveCollabMessage => "resolveCollabMessage",
    ToggleBackgroundTasks => "toggleBackgroundTasks",
    OpenCoordinatorThread => "openCoordinatorThread",
    OpenSideChat => "openSideChat",
    BringBackSideChat => "bringBackSideChat",
    DeleteSideChat => "deleteSideChat",
    AnswerSecretRequest => "answerSecretRequest",
    AnswerOwnerAsk => "answerOwnerAsk",
    OwnerAskSettled => "ownerAskSettled",
    // The cards above the chat box the core makes itself (extras/composer_cards.rs).
    ComposerCard => "composerCard",
    AnswerRelayedApproval => "answerRelayedApproval",
    DismissThreadCard => "dismissThreadCard",
    SearchOpen => "searchOpen",
    SearchClose => "searchClose",
    SearchQuery => "searchQuery",
    SearchNext => "searchNext",
    SearchPrevious => "searchPrevious",
    SearchFolds => "searchFolds",
    TerminalTailHover => "terminalTailHover",
    TerminalTailToggle => "terminalTailToggle",
    // Copy Report (extras/report.rs).
    CopyReport => "copyReport",
    OpenSubagent => "openSubagent",
    SubagentBack => "subagentBack",
    SubagentClose => "subagentClose",
    SubagentRetry => "subagentRetry",
    SubagentLoadEarlier => "subagentLoadEarlier",

    // Composer text, suggestions and references.
    CompleteComposerCommand => "completeComposerCommand",
    ComposerSelection => "composerSelection",
    SuggestionKey => "suggestionKey",
    SuggestionPick => "suggestionPick",
    SuggestionHighlight => "suggestionHighlight",
    SuggestionRetry => "suggestionRetry",
    SuggestionDismiss => "suggestionDismiss",
    MeasureComposer => "measureComposer",
    AppendToDraft => "appendToDraft",
    EditDraft => "editDraft",
    SaveDraft => "saveDraft",
    RecallHistory => "recallHistory",
    AcceptNextMessage => "acceptNextMessage",
    DismissNextMessage => "dismissNextMessage",
    OpenComposerReference => "openComposerReference",
    OpenMarkdownLink => "openMarkdownLink",
    ReviewFileChanges => "reviewFileChanges",
    OpenAgentSession => "openAgentSession",
    RunInTerminal => "runInTerminal",
    PasteInTerminal => "pasteInTerminal",
    RefreshComposerChrome => "refreshComposerChrome",
    Stash => "stash",
    RestoreReturned => "restoreReturned",
    BoxAnswersPlaced => "boxAnswersPlaced",
    ApplyReturned => "applyReturned",
    RestoreSubmission => "restoreSubmission",
    EditUnsent => "editUnsent",
    ToggleDeliveryDetails => "toggleDeliveryDetails",

    // Attachments.
    KeepPictures => "keepPictures",
    PicturesUploaded => "picturesUploaded",
    AttachmentsStarted => "attachmentsStarted",
    AttachmentsFinished => "attachmentsFinished",
    AttachPaths => "attachPaths",
    InsertAttachments => "insertAttachments",
    RemoveAttachment => "removeAttachment",
    ToggleSideChat => "toggleSideChat",
    InsertSkill => "insertSkill",
    LoadImage => "loadImage",
    LoadPageThumbnail => "loadPageThumbnail",
    GbotCard => "gbotCard",

    // Sending.
    Send => "send",
    Queue => "queue",
    Compact => "compact",
    CompactPromptOpen => "compactPromptOpen",
    CompactPromptClose => "compactPromptClose",
    CompactPromptDismiss => "compactPromptDismiss",
    CompactPromptHold => "compactPromptHold",
    CompactPromptHover => "compactPromptHover",
    ClearKeep => "clearKeep",
    SendKey => "sendKey",
    Interrupt => "interrupt",
    Handoff => "handoff",
    ReceiveHandoff => "receiveHandoff",
    DismissIncomingDraft => "dismissIncomingDraft",
    UseIncomingDraft => "useIncomingDraft",

    // The queue.
    RetryQueue => "retryQueue",
    // Pause or Resume a queued row (`paused` true or false).
    PauseQueue => "pauseQueue",
    RemoveQueue => "removeQueue",
    TakeBackQueued => "takeBackQueued",
    Unsend => "unsend",
    SendWaitingNow => "sendWaitingNow",
    // A message that waits out its Unsend goes to the queue instead (composer/unsend.rs).
    // With `paused`, Queue & Pause.
    QueueWaiting => "queueWaiting",
    // Its countdown stands still while `held`, said again every second (composer/unsend.rs `hold`).
    HoldWaiting => "holdWaiting",
    // A new coordinator's first message card (composer/first_message.rs).
    FirstMessageStart => "firstMessageStart",
    FirstMessageEdit => "firstMessageEdit",
    FirstMessageToggle => "firstMessageToggle",
    FirstMessageConfirmModel => "firstMessageConfirmModel",
    SendQueue => "sendQueue",
    ReorderQueue => "reorderQueue",
    MoveQueue => "moveQueue",

    // Questions, approvals and notices.
    Answer => "answer",
    QuestionText => "questionText",
    QuestionBack => "questionBack",
    QuestionOption => "questionOption",
    QuestionNext => "questionNext",
    QuestionCancel => "questionCancel",
    FormChoice => "formChoice",
    FormText => "formText",
    FormNotes => "formNotes",
    FormSend => "formSend",
    FormToggle => "formToggle",
    InsertDictation => "insertDictation",
    InlineAnswer => "inlineAnswer",
    InlineAnswerChange => "inlineAnswerChange",
    InlineAnswerText => "inlineAnswerText",
    PreviousQuestion => "previousQuestion",
    JumpToQuestion => "jumpToQuestion",
    StepPage => "stepPage",
    QuestionForLater => "questionForLater",
    ImportPageAnswers => "importPageAnswers",
    ExportPage => "exportPage",
    QuestionRemove => "questionRemove",
    PageStar => "pageStar",
    SnoozeQuestion => "snoozeQuestion",
    CancelQuestion => "cancelQuestion",
    MarkQuestionAnswered => "markQuestionAnswered",
    MarkPagesSeen => "markPagesSeen",
    MarkAllInboxRead => "markAllInboxRead",
    UndoMarkAllInboxRead => "undoMarkAllInboxRead",
    MarkInboxUnread => "markInboxUnread",
    RecentReply => "recentReply",
    QuestionRestore => "questionRestore",
    PageOpened => "pageOpened",
    QuestionsReply => "questionsReply",
    QuestionListFilter => "questionListFilter",
    QuestionListSearch => "questionListSearch",
    OpenResource => "openResource",
    CloseResource => "closeResource",
    GoToResource => "goToResource",
    QuestionListMore => "questionListMore",
    QuestionListReset => "questionListReset",
    AsyncQuestionToggle => "asyncQuestionToggle",
    AsyncQuestionNavigate => "asyncQuestionNavigate",
    AsyncQuestionText => "asyncQuestionText",
    AsyncQuestionImagesPending => "asyncQuestionImagesPending",
    AsyncQuestionOption => "asyncQuestionOption",
    AsyncQuestionSend => "asyncQuestionSend",
    AsyncQuestionSkip => "asyncQuestionSkip",
    DismissNotice => "dismissNotice",
    // An approval card's "Stop asking in this chat" and its notice (`questions/approval_why.rs`).
    StopAsking => "stopAsking",
    SignInCode => "signInCode",
    NoticePrimary => "noticePrimary",
    NoticeSecondary => "noticeSecondary",

    // Options, models and accounts.
    SelectOption => "selectOption",
    // The Mode menu's "Restart in Bypass when idle" switch (`menus/mode_restart.rs`).
    RestartInMode => "restartInMode",
    // The Mode menu's "Claude in Chrome" switch (`menus/chrome_switch.rs`).
    SetClaudeChrome => "setClaudeChrome",
    // An automatic compaction's row turns its setting off or on (`transcript/compaction.rs`).
    SetAutomaticCompaction => "setAutomaticCompaction",
    // Restart now, under a restart-when-idle switch held by background tasks.
    RestartWaitingNow => "restartWaitingNow",
    ModelMenuView => "modelMenuView",
    ModelMenuFavorite => "modelMenuFavorite",
    ModelMenuPick => "modelMenuPick",
    ModelMenuTrait => "modelMenuTrait",
    // The picker's Fetch latest models button (`menus/picker/refresh.rs`).
    ModelMenuRefresh => "modelMenuRefresh",
    Accounts => "accounts",
    SwitchDraftAgent => "switchDraftAgent",
    SwitchDraftRunLocation => "switchDraftRunLocation",
    SetDraftWorktree => "setDraftWorktree",
    SetDraftCloudBox => "setDraftCloudBox",
    OpenCloudBoxSettings => "openCloudBoxSettings",
    // The model picker's "+" after the agent tabs: Settings > Agents (`menus/actions.rs`).
    OpenAgentSettings => "openAgentSettings",
    SwitchToTerminal => "switchToTerminal",
    SelectForkBranch => "selectForkBranch",
    BringBackFork => "bringBackFork",
    // The way back on a model change's row (`transcript/model_change.rs`).
    GoBackToModel => "goBackToModel",

    // Context.
    ContextEdit => "contextEdit",
    ContextCancel => "contextCancel",
    ContextQuery => "contextQuery",
    ContextShown => "contextShown",
    // Folds or unfolds Customize session details' More group.
    ContextMore => "contextMore",
    ContextStar => "contextStar",
    ContextReorder => "contextReorder",
    ContextReset => "contextReset",
    ContextSave => "contextSave",
    ContextCompact => "contextCompact",

    // The session note and Save to Markdown.
    ToggleNote => "toggleNote",
    EditNote => "editNote",
    ClearNote => "clearNote",
    SaveNote => "saveNote",
    // Catch me up (`composer/catch_up.rs`).
    CatchUp => "catchUp",
    CatchUpRefresh => "catchUpRefresh",
    CatchUpClose => "catchUpClose",
    // Files and links (`composer/files_links.rs`).
    FilesLinks => "filesLinks",
    FilesLinksRefresh => "filesLinksRefresh",
    FilesLinksClose => "filesLinksClose",
    FilesLinksFilter => "filesLinksFilter",
    FilesLinksShowAll => "filesLinksShowAll",
    FilesLinksJump => "filesLinksJump",
    // History (`composer/sent_history.rs`).
    SentHistory => "sentHistory",
    SentHistoryClose => "sentHistoryClose",
    SentHistoryFilter => "sentHistoryFilter",
    SentHistoryKind => "sentHistoryKind",
    SentHistoryMore => "sentHistoryMore",
    SentHistoryJump => "sentHistoryJump",
    MarkdownSaveOpen => "markdownSaveOpen",
    MarkdownSaveFolder => "markdownSaveFolder",
    MarkdownSaveName => "markdownSaveName",
    MarkdownSaveCancel => "markdownSaveCancel",
    MarkdownSaveSubmit => "markdownSaveSubmit",

    // The Session details panel (`extras/session_details/actions.rs`).
    SessionDetailsVisible => "sessionDetailsVisible",
    SessionDetailsRefresh => "sessionDetailsRefresh",
    SessionDetailsSection => "sessionDetailsSection",
    SessionDetailsList => "sessionDetailsList",
    SessionDetailsStop => "sessionDetailsStop",
    SessionDetailsOpen => "sessionDetailsOpen",
    SessionDetailsReloadConnectors => "sessionDetailsReloadConnectors",
    // Stop all running background work for this session (Background pill menu).
    StopBackgroundWork => "stopBackgroundWork",

    // The where pill's Copy branch and Open folder (`extras/where_pill.rs`).
    WherePill => "wherePill",

    // Per-message actions.
    RewindOpen => "rewindOpen",
    RewindCancel => "rewindCancel",
    RewindSubmit => "rewindSubmit",
    SavePrompt => "savePrompt",
    // Expand text on a sent message's quote pill (`composer/quote_pills.rs`).
    ExpandSentQuote => "expandSentQuote",

    // Read aloud (`read_aloud/actions.rs`).
    ReadAloudMessage => "readAloudMessage",
    ReadAloudLastReply => "readAloudLastReply",
    ReadAloudStop => "readAloudStop",
    ReadAloudAuto => "readAloudAuto",

    // Modes and loading.
    ToggleSummary => "toggleSummary",
    SetVerbose => "setVerbose",
    SetDetailLevel => "setDetailLevel",
    Retry => "retry",
    // Retry on the card of a session whose computer is offline (`session/computer.rs`).
    ComputerRetry => "computerRetry",
    Refresh => "refresh",
    LoadEarlier => "loadEarlier",
    // The reader is back at the newest rows: older history paged in may be let go
    // (`session::actions::release_history`).
    ReleaseHistory => "releaseHistory",
    LoadWork => "loadWork",
}

impl Serialize for ActionKind {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for ActionKind {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(Self::from_wire(&String::deserialize(deserializer)?))
    }
}
