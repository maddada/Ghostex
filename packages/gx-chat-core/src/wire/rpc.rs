//! The gxserver requests the chat brain makes, and what comes back.
//!
//! Every one is a `POST /api/<method>` whose body is the params object and whose reply is the
//! envelope `packages/gx-protocol/src/rpc.rs` describes. The core never performs the call: it asks
//! for it with [`crate::Effect::SendRpc`] and the host answers with
//! [`crate::Event::RpcSettled`].

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub use ghostex_gx_protocol::RpcErrorCode;

/// A gxserver method the chat brain calls.
///
/// Open: an unknown name is kept verbatim so a newer host can drive a method this build does not
/// know.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ChatRpcMethod {
    /// The transcript read, also used for history pages and subagent transcripts.
    ReadSessionChat,
    ReadSessionChatSkills,
    ReadSessionChatFiles,
    /// The `#` list's pull requests (`composer/pull_requests.rs`).
    ReadSessionChatPullRequests,
    ReadSessionChatImage,
    /// The whole text of a tool output gxserver cut (`transcript::output_cut`).
    ReadSessionChatToolOutput,
    /// The texts of messages this session's agent sent (`transcript::sent_texts`).
    ReadSentAgentMessages,
    /// One form, page or chart of the session's resource index, read back by its offsets
    /// (`server/src/session_chat_resources.rs`).
    ReadSessionChatResource,
    /// A published page's picture for its chat card (`server/src/visual_pages/thumbnail.rs`).
    ReadVisualPageThumbnail,
    /// A published page's state for the dock: how many of its questions the reader's draft
    /// answers and how many it asks (`server/src/visual_pages/source.rs`).
    ReadVisualPageSource,
    /// Answers brought back from an exported page (`questions/page_import.rs`).
    ImportVisualPageAnswers,
    /// A page as its exported file, for the phone's Export (`questions/page_export.rs`).
    ExportVisualPage,
    /// User-initiated "Withdraw page" (instant local hide, 10s Undo, then passive notify).
    WithdrawVisualPage,
    /// Reverses a user-initiated "Withdraw page" within its 10s Undo window.
    UndoWithdrawVisualPage,
    /// Takes the reader's answers to a page back, or with `undo` puts them back.
    TakeBackVisualPageAnswers,
    /// User-initiated "Ask for changes…" (`<ghostex-page-change>`).
    RequestVisualPageChanges,
    SendSessionChatMessage,
    InterruptSessionChat,
    AnswerSessionChatPrompt,
    /// Keeps a copy of an answer waiting out its Undo in Catch up, or drops it
    /// (`extras/inbox_catch_up/held.rs`, server/src/server/held_answers.rs).
    HoldSessionChatAnswer,
    RewindSessionChat,
    SelectSessionChatModel,
    QueueSessionChatPrompt,
    UpdateSessionChatQueuedPrompt,
    RemoveSessionChatQueuedPrompt,
    ReorderSessionChatQueue,
    SendSessionChatQueuedPrompt,
    SetSessionChatDraft,
    /// A chat's view pick, kept by the session's computer (`transcript/view_sync.rs`).
    SetSessionChatView,
    AcknowledgeSessionChatDraftHandoff,
    ReadSessionTerminalTail,
    /// Copy Report's text about this session's terminal (`/api/readSessionChatReport`).
    ReadSessionChatReport,
    SessionForkBranches,
    /// Sends a fork's new turns back into its parent conversation (`/api/bringBackFork`).
    BringBackFork,
    SwitchDraftAgent,
    SwitchChatAgent,
    /// Where a draft will run (`/api/draftRunLocation`), read and changed by the Run on row.
    DraftRunLocation,
    /// A draft's worktree tray and its move (`/api/draftWorktree`).
    DraftWorktree,
    AgentAccounts,
    ReadSessionAgentNote,
    SaveSessionAgentNote,
    ListStashedPrompts,
    SaveStashedPrompt,
    ImportNativeAttachments,
    /// The composer field's current text, which the HOST answers rather than gxserver.
    ReadNativeComposer,
    RunProjectDocsAction,
    /// Every thread of a coordinator, behind its Threads panel's "N more" row.
    ReadCoordinatorThreads,
    /// Resumes a coordinator's closed thread before one of its Threads panel rows opens it.
    OpenCoordinatorThread,
    /// Moves a row of a coordinator's board to Removed, or restores it
    /// (server/src/coordinators/board.rs).
    CoordinatorBoard,
    /// Autopilot's choices (`/api/autopilot`, server/src/server/autopilot_http.rs): the pill.
    Autopilot,
    /// A click on a chat extension's action (`/api/ext/v1/chat/action`,
    /// server/src/extensions/script/): the Extensions pill's rows and their keys
    /// (`extras/chat_extensions.rs`). Its answer is the bare `ChatExtensionResponse`
    /// (`{ok, effects, message?}`), not the `{ok, result}` envelope.
    ChatExtensionAction,
    /// The Boosts' edited prompts and one-time hint (`/api/boosts`, server/src/boosts/): the
    /// Boost pill, its prompt editor and the hint (`extras/boosts.rs`).
    Boosts,
    /// Ghostex Collab's owner calls (`/api/collab`, forwarded by server/src/collab_shim/http.rs to the Collab component): the answer
    /// to a guest's message.
    Collab,
    /// A shared chat's chat box is being typed into (`/api/collabTyping`).
    CollabTyping,
    /// Forks the session into a side chat that starts with a question (server/src/side_chats/).
    StartSideChat,
    /// Sends what a side chat said to its main session.
    BringBackSideChat,
    /// Stops a side chat and removes it.
    DeleteSideChat,
    /// The user's answer to an agent's secret request (server/src/secret_requests/).
    AnswerSecretRequest,
    /// Takes a message the agent CLI queued back out of its queue, for the composer.
    TakeBackSessionChatQueuedMessage,
    /// Start and Edit on a new coordinator's first message card (`composer/first_message.rs`).
    StartSessionChatFirstMessage,
    EditSessionChatFirstMessage,
    /// A short summary of where the session stands (`composer/catch_up.rs`).
    CatchUpSession,
    /// Every attachment, file and link the session and its threads mentioned
    /// (`composer/files_links.rs`).
    ReadSessionFilesLinks,
    /// The messages the user sent in this chat, for the History pill (`composer/sent_history.rs`).
    ReadSessionChatSent,
    /// What the Session details panel shows (`extras/session_details/`).
    ReadSessionDetails,
    /// Where the session runs, for the where pill (`extras/where_pill.rs`).
    ReadSessionWhere,
    /// The branches of a started chat's folder and its switch, for the branch chip's picker
    /// (`extras/branch_picker.rs`).
    SessionBranch,
    /// Ends one of the session's background commands (the Session details panel's stop button).
    StopSessionBackgroundTask,
    /// Session details > Connectors' Reload connectors (server/src/connectors/reload/api.rs).
    ReloadSessionConnectors,
    /// The Mode menu's "Restart in Bypass when idle" switch (server/src/session_chat_mode_restart.rs).
    RestartSessionInMode,
    StopAskingInChat,
    /// The Mode menu's retired "Claude in Chrome" switch, answered only by a gxserver older than
    /// the Claude in Chrome setting (menus/chrome_switch.rs).
    SetSessionClaudeChrome,
    /// An automatic compaction's row turns its setting off or on, on the chat's own computer
    /// (server/src/chat_compactions.rs).
    SetAutomaticCompaction,
    /// Hold a message on THIS computer's gxserver for a session whose computer is offline
    /// (`session/computer.rs`). The host sends these three to its own gxserver, never the
    /// session's.
    HoldSessionChatSend,
    ListHeldSessionChatSends,
    CancelHeldSessionChatSend,
    /// The model picker's Fetch latest models: reads one agent's model list from its CLI again
    /// (`menus/picker/refresh.rs`).
    RefreshAgentModelLineup,
    /// The model picker opened on an agent's tab: its list is read from its CLI in the background
    /// (`menus/picker/refresh.rs` `opened`).
    AgentModelPickerOpened,
    /// The sign-in card's code box: the code its sign-in page showed, into the agent's running
    /// login on the session's computer (server/src/agent_sign_in.rs `send_code`).
    AgentSignInCode,
    /// A method this build does not know; kept verbatim.
    Other(String),
}

impl ChatRpcMethod {
    /// The wire spelling, which is also the `/api/` path segment.
    pub fn as_str(&self) -> &str {
        match self {
            Self::ReadSessionChat => "readSessionChat",
            Self::ReadSessionChatSkills => "readSessionChatSkills",
            Self::ReadSessionChatFiles => "readSessionChatFiles",
            Self::ReadSessionChatPullRequests => "readSessionChatPullRequests",
            Self::ReadSessionChatImage => "readSessionChatImage",
            Self::ReadSessionChatToolOutput => "readSessionChatToolOutput",
            Self::ReadSentAgentMessages => "readSentAgentMessages",
            Self::ReadSessionChatResource => "readSessionChatResource",
            Self::ReadVisualPageThumbnail => "readVisualPageThumbnail",
            Self::ReadVisualPageSource => "readVisualPageSource",
            Self::ImportVisualPageAnswers => "importVisualPageAnswers",
            Self::ExportVisualPage => "exportVisualPage",
            Self::WithdrawVisualPage => "withdrawVisualPage",
            Self::UndoWithdrawVisualPage => "undoWithdrawVisualPage",
            Self::TakeBackVisualPageAnswers => "takeBackVisualPageAnswers",
            Self::RequestVisualPageChanges => "requestVisualPageChanges",
            Self::SendSessionChatMessage => "sendSessionChatMessage",
            Self::InterruptSessionChat => "interruptSessionChat",
            Self::AnswerSessionChatPrompt => "answerSessionChatPrompt",
            Self::HoldSessionChatAnswer => "holdSessionChatAnswer",
            Self::RewindSessionChat => "rewindSessionChat",
            Self::SelectSessionChatModel => "selectSessionChatModel",
            Self::QueueSessionChatPrompt => "queueSessionChatPrompt",
            Self::UpdateSessionChatQueuedPrompt => "updateSessionChatQueuedPrompt",
            Self::RemoveSessionChatQueuedPrompt => "removeSessionChatQueuedPrompt",
            Self::ReorderSessionChatQueue => "reorderSessionChatQueue",
            Self::SendSessionChatQueuedPrompt => "sendSessionChatQueuedPrompt",
            Self::SetSessionChatDraft => "setSessionChatDraft",
            Self::SetSessionChatView => "setSessionChatView",
            Self::AcknowledgeSessionChatDraftHandoff => "acknowledgeSessionChatDraftHandoff",
            Self::ReadSessionTerminalTail => "readSessionTerminalTail",
            Self::ReadSessionChatReport => "readSessionChatReport",
            Self::SessionForkBranches => "sessionForkBranches",
            Self::BringBackFork => "bringBackFork",
            Self::SwitchDraftAgent => "switchDraftAgent",
            Self::SwitchChatAgent => "switchChatAgent",
            Self::DraftRunLocation => "draftRunLocation",
            Self::DraftWorktree => "draftWorktree",
            Self::AgentAccounts => "agentAccounts",
            Self::ReadSessionAgentNote => "readSessionAgentNote",
            Self::SaveSessionAgentNote => "saveSessionAgentNote",
            Self::ListStashedPrompts => "listStashedPrompts",
            Self::SaveStashedPrompt => "saveStashedPrompt",
            Self::ImportNativeAttachments => "importNativeAttachments",
            Self::ReadNativeComposer => "readNativeComposer",
            Self::RunProjectDocsAction => "runProjectDocsAction",
            Self::ReadCoordinatorThreads => "readCoordinatorThreads",
            Self::OpenCoordinatorThread => "openCoordinatorThread",
            Self::CoordinatorBoard => "coordinatorBoard",
            Self::Autopilot => "autopilot",
            Self::ChatExtensionAction => "ext/v1/chat/action",
            Self::Boosts => "boosts",
            Self::Collab => "collab",
            Self::CollabTyping => "collabTyping",
            Self::StartSideChat => "startSideChat",
            Self::BringBackSideChat => "bringBackSideChat",
            Self::DeleteSideChat => "deleteSideChat",
            Self::AnswerSecretRequest => "answerSecretRequest",
            Self::TakeBackSessionChatQueuedMessage => "takeBackSessionChatQueuedMessage",
            Self::StartSessionChatFirstMessage => "startSessionChatFirstMessage",
            Self::EditSessionChatFirstMessage => "editSessionChatFirstMessage",
            Self::CatchUpSession => "catchUpSession",
            Self::ReadSessionFilesLinks => "readSessionFilesLinks",
            Self::ReadSessionChatSent => "readSessionChatSent",
            Self::ReadSessionDetails => "readSessionDetails",
            Self::ReadSessionWhere => "readSessionWhere",
            Self::SessionBranch => "sessionBranch",
            Self::StopSessionBackgroundTask => "stopSessionBackgroundTask",
            Self::ReloadSessionConnectors => "reloadSessionConnectors",
            Self::RestartSessionInMode => "restartSessionInMode",
            Self::StopAskingInChat => "stopAskingInChat",
            Self::SetSessionClaudeChrome => "setSessionClaudeChrome",
            Self::SetAutomaticCompaction => "setAutomaticCompaction",
            Self::HoldSessionChatSend => "holdSessionChatSend",
            Self::ListHeldSessionChatSends => "listHeldSessionChatSends",
            Self::CancelHeldSessionChatSend => "cancelHeldSessionChatSend",
            Self::RefreshAgentModelLineup => "refreshAgentModelLineup",
            Self::AgentModelPickerOpened => "agentModelPickerOpened",
            Self::AgentSignInCode => "agentSignInCode",
            Self::Other(name) => name.as_str(),
        }
    }

    /// Maps a wire spelling to a method; never fails.
    pub fn from_wire(name: &str) -> Self {
        match name {
            "readSessionChat" => Self::ReadSessionChat,
            "readSessionChatSkills" => Self::ReadSessionChatSkills,
            "readSessionChatFiles" => Self::ReadSessionChatFiles,
            "readSessionChatPullRequests" => Self::ReadSessionChatPullRequests,
            "readSessionChatImage" => Self::ReadSessionChatImage,
            "readSessionChatToolOutput" => Self::ReadSessionChatToolOutput,
            "readSentAgentMessages" => Self::ReadSentAgentMessages,
            "readSessionChatResource" => Self::ReadSessionChatResource,
            "readVisualPageThumbnail" => Self::ReadVisualPageThumbnail,
            "readVisualPageSource" => Self::ReadVisualPageSource,
            "importVisualPageAnswers" => Self::ImportVisualPageAnswers,
            "exportVisualPage" => Self::ExportVisualPage,
            "withdrawVisualPage" => Self::WithdrawVisualPage,
            "undoWithdrawVisualPage" => Self::UndoWithdrawVisualPage,
            "takeBackVisualPageAnswers" => Self::TakeBackVisualPageAnswers,
            "requestVisualPageChanges" => Self::RequestVisualPageChanges,
            "sendSessionChatMessage" => Self::SendSessionChatMessage,
            "interruptSessionChat" => Self::InterruptSessionChat,
            "answerSessionChatPrompt" => Self::AnswerSessionChatPrompt,
            "holdSessionChatAnswer" => Self::HoldSessionChatAnswer,
            "rewindSessionChat" => Self::RewindSessionChat,
            "selectSessionChatModel" => Self::SelectSessionChatModel,
            "queueSessionChatPrompt" => Self::QueueSessionChatPrompt,
            "updateSessionChatQueuedPrompt" => Self::UpdateSessionChatQueuedPrompt,
            "removeSessionChatQueuedPrompt" => Self::RemoveSessionChatQueuedPrompt,
            "reorderSessionChatQueue" => Self::ReorderSessionChatQueue,
            "sendSessionChatQueuedPrompt" => Self::SendSessionChatQueuedPrompt,
            "setSessionChatDraft" => Self::SetSessionChatDraft,
            "setSessionChatView" => Self::SetSessionChatView,
            "acknowledgeSessionChatDraftHandoff" => Self::AcknowledgeSessionChatDraftHandoff,
            "readSessionTerminalTail" => Self::ReadSessionTerminalTail,
            "readSessionChatReport" => Self::ReadSessionChatReport,
            "sessionForkBranches" => Self::SessionForkBranches,
            "bringBackFork" => Self::BringBackFork,
            "switchDraftAgent" => Self::SwitchDraftAgent,
            "switchChatAgent" => Self::SwitchChatAgent,
            "draftRunLocation" => Self::DraftRunLocation,
            "draftWorktree" => Self::DraftWorktree,
            "agentAccounts" => Self::AgentAccounts,
            "readSessionAgentNote" => Self::ReadSessionAgentNote,
            "saveSessionAgentNote" => Self::SaveSessionAgentNote,
            "listStashedPrompts" => Self::ListStashedPrompts,
            "saveStashedPrompt" => Self::SaveStashedPrompt,
            "importNativeAttachments" => Self::ImportNativeAttachments,
            "readNativeComposer" => Self::ReadNativeComposer,
            "runProjectDocsAction" => Self::RunProjectDocsAction,
            "readCoordinatorThreads" => Self::ReadCoordinatorThreads,
            "openCoordinatorThread" => Self::OpenCoordinatorThread,
            "coordinatorBoard" => Self::CoordinatorBoard,
            "autopilot" => Self::Autopilot,
            "ext/v1/chat/action" => Self::ChatExtensionAction,
            "boosts" => Self::Boosts,
            "collab" => Self::Collab,
            "collabTyping" => Self::CollabTyping,
            "startSideChat" => Self::StartSideChat,
            "bringBackSideChat" => Self::BringBackSideChat,
            "deleteSideChat" => Self::DeleteSideChat,
            "answerSecretRequest" => Self::AnswerSecretRequest,
            "takeBackSessionChatQueuedMessage" => Self::TakeBackSessionChatQueuedMessage,
            "startSessionChatFirstMessage" => Self::StartSessionChatFirstMessage,
            "editSessionChatFirstMessage" => Self::EditSessionChatFirstMessage,
            "catchUpSession" => Self::CatchUpSession,
            "readSessionFilesLinks" => Self::ReadSessionFilesLinks,
            "readSessionChatSent" => Self::ReadSessionChatSent,
            "readSessionDetails" => Self::ReadSessionDetails,
            "readSessionWhere" => Self::ReadSessionWhere,
            "sessionBranch" => Self::SessionBranch,
            "stopSessionBackgroundTask" => Self::StopSessionBackgroundTask,
            "reloadSessionConnectors" => Self::ReloadSessionConnectors,
            "restartSessionInMode" => Self::RestartSessionInMode,
            "stopAskingInChat" => Self::StopAskingInChat,
            "setSessionClaudeChrome" => Self::SetSessionClaudeChrome,
            "setAutomaticCompaction" => Self::SetAutomaticCompaction,
            "holdSessionChatSend" => Self::HoldSessionChatSend,
            "listHeldSessionChatSends" => Self::ListHeldSessionChatSends,
            "cancelHeldSessionChatSend" => Self::CancelHeldSessionChatSend,
            "refreshAgentModelLineup" => Self::RefreshAgentModelLineup,
            "agentModelPickerOpened" => Self::AgentModelPickerOpened,
            "agentSignInCode" => Self::AgentSignInCode,
            other => Self::Other(other.to_string()),
        }
    }
}

impl Serialize for ChatRpcMethod {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for ChatRpcMethod {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(Self::from_wire(&String::deserialize(deserializer)?))
    }
}

/// How a request the core asked for ended.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RpcOutcome {
    /// The result body, still free-form: the per-method result types are added by the family that
    /// ports the caller.
    Ok { result: Value },
    /// A refusal, with the code the composer keys its `composerNotReady` card off.
    Err {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        code: Option<String>,
        message: String,
        /// The `/api/` path the refusal came from.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        endpoint: Option<String>,
    },
}
