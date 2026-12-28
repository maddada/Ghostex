//! The chat's state: one struct, six owners.
//!
//! Each family owns exactly one file here (`docs/2026-09-21/rust-chat/FAMILIES.md`). Adding a
//! family's own module below is the only edit anyone makes outside their own directory.

mod chat;
mod composer;
mod context;
mod extras;
mod menus;
mod messages;
mod pending;
mod pickers;
mod questions;
mod read_aloud;
mod session;
mod stamped;
mod transcript_view;

pub use crate::state::chat::{ChatState, CoreState, PublishAwait};
pub use crate::state::composer::{
    ClearThen, ComposerState, FailedSend, SendRetry, Submission, UnsentSend, TAKEN_SEND_IDS,
};
pub use crate::state::context::{
    ChatContext, ClockFormat, DateOrder, FormattedTime, FormattedTimeStyle,
};
pub use crate::state::extras::{
    ExtrasState, MarkAllReadUndo, PanelsState, PendingBoardChange, PendingPageSubmit,
    PendingPageUpdate, PendingPageWithdrawal, PendingSecretCall, SaveMarkdownRequest,
    SaveMarkdownSheet, SaveMarkdownStage, SaveMarkdownState, SearchSeek, SearchState, SubagentGap,
    SubagentRequest, SubagentState, SubagentTarget, TakenBackNotice, TerminalTailState,
    WorkSnoozeEntry, WorkingWordState, LOADING_STAGE_BLANK, LOADING_STAGE_INDICATOR,
    LOADING_STAGE_RETRY,
};
pub use crate::state::menus::{DraftAgentSwitch, MenusState};
pub use crate::state::messages::{
    messages_of, ChatRow, FramePosition, LoadEarlierRequest, MessagesState, OutstandingRead,
    PushedSince, ReadKind, ResyncState,
};
pub use crate::state::pending::{
    CardSend, CommandMarker, PendingSend, PendingState, TerminalStream,
};
pub use crate::state::pickers::{
    ContextPreferencesByAgent, ContextState, DraftHandoffModel, ForkBranchesState, PickersState,
};
pub use crate::state::questions::{
    AnswerRequest, AsyncQuestionsState, AsyncSubmit, CombinedFormSend, FormSend, FormState,
    QuestionsState, UntrackedIndexedClaim,
};
pub use crate::state::read_aloud::{Notice, Playing, ReadAloudState};
pub use crate::state::session::{SessionIdentity, SessionState};
pub use crate::state::stamped::Stamped;
pub use crate::state::transcript_view::{
    OpenRow, ProjectedMessage, ProjectionInputs, QuietCard, RewindRequest, TranscriptViewState,
    BACKFILL_BATCH, EAGER_TAIL_ITEMS, ROOT_AGENT_PATH,
};
