//! Which family handles which user action.
//!
//! One arm per kind, so the owner of an action is a fact you can grep rather than a guess. The
//! table follows `docs/2026-09-21/rust-chat/SEAM.md` section 4: an action belongs to the family
//! that owns the TypeScript file handling it today.
//!
//! Adding a kind means adding it to [`crate::ActionKind`] and to the arm of its owner here. Nobody
//! edits another family's arm.

use crate::action::{ActionKind, UserAction};
use crate::effect::Effect;
use crate::state::{ChatContext, ChatState};
use crate::{composer, extras, menus, questions, read_aloud, session, transcript};

/// The family that owns an action kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    /// Family a: state, wire fold, merge, pagination, pending, persistence.
    Session,
    /// Family b: transcript rows.
    Transcript,
    /// Family c: questions, approvals, notices.
    Questions,
    /// Family d: composer.
    Composer,
    /// Family e: menus, pickers, options, accounts, context.
    Menus,
    /// Family f: minimap, search, subagents, panels, terminal tail, Save to Markdown.
    Extras,
    /// Read aloud (`crate::read_aloud`).
    ReadAloud,
}

/// Who handles this kind.
///
/// An unknown kind has no owner: the renderer is newer than this build, and the TypeScript threw
/// on one (`native-host.ts:1610`) while this drops it. That difference is deliberate; a renderer
/// must never be able to crash the brain.
pub fn owner(kind: &ActionKind) -> Option<Family> {
    Some(match kind {
        ActionKind::Retry
        | ActionKind::Refresh
        | ActionKind::LoadEarlier
        | ActionKind::LoadOlder
        | ActionKind::ReaderPlace
        | ActionKind::ReleaseHistory
        | ActionKind::ComputerRetry => Family::Session,

        ActionKind::RowDetails
        | ActionKind::ToggleSummary
        | ActionKind::SetVerbose
        | ActionKind::SetDetailLevel
        | ActionKind::LoadWork
        | ActionKind::RewindOpen
        | ActionKind::RewindCancel
        | ActionKind::RewindSubmit
        | ActionKind::SavePrompt
        | ActionKind::ExpandSentQuote
        | ActionKind::OpenMarkdownLink
        | ActionKind::ReviewFileChanges
        | ActionKind::OpenAgentSession
        | ActionKind::RunInTerminal
        | ActionKind::PasteInTerminal
        | ActionKind::LoadImage
        | ActionKind::LoadPageThumbnail
        | ActionKind::GbotCard => Family::Transcript,

        ActionKind::Answer
        | ActionKind::QuestionText
        | ActionKind::QuestionBack
        | ActionKind::QuestionOption
        | ActionKind::QuestionNext
        | ActionKind::QuestionCancel
        | ActionKind::FormChoice
        | ActionKind::FormText
        | ActionKind::FormNotes
        | ActionKind::FormSend
        | ActionKind::FormToggle
        | ActionKind::InsertDictation
        | ActionKind::InlineAnswer
        | ActionKind::InlineAnswerChange
        | ActionKind::InlineAnswerText
        | ActionKind::PreviousQuestion
        | ActionKind::JumpToQuestion
        | ActionKind::StepPage
        | ActionKind::QuestionForLater
        | ActionKind::ImportPageAnswers
        | ActionKind::ExportPage
        | ActionKind::QuestionRemove
        | ActionKind::QuestionRestore
        | ActionKind::PageStar
        | ActionKind::SnoozeQuestion
        | ActionKind::CancelQuestion
        | ActionKind::MarkQuestionAnswered
        | ActionKind::MarkPagesSeen
        | ActionKind::PageOpened
        | ActionKind::QuestionsReply
        | ActionKind::QuestionListFilter
        | ActionKind::QuestionListSearch
        | ActionKind::OpenResource
        | ActionKind::CloseResource
        | ActionKind::GoToResource
        | ActionKind::QuestionListMore
        | ActionKind::QuestionListReset
        | ActionKind::AsyncQuestionToggle
        | ActionKind::AsyncQuestionNavigate
        | ActionKind::AsyncQuestionText
        | ActionKind::AsyncQuestionImagesPending
        | ActionKind::AsyncQuestionOption
        | ActionKind::AsyncQuestionSend
        | ActionKind::AsyncQuestionSkip
        | ActionKind::DismissNotice
        | ActionKind::StopAsking
        | ActionKind::SignInCode
        | ActionKind::NoticePrimary
        | ActionKind::NoticeSecondary => Family::Questions,

        ActionKind::CompleteComposerCommand
        | ActionKind::ComposerSelection
        | ActionKind::SuggestionKey
        | ActionKind::SuggestionPick
        | ActionKind::SuggestionHighlight
        | ActionKind::SuggestionRetry
        | ActionKind::SuggestionDismiss
        | ActionKind::MeasureComposer
        | ActionKind::AppendToDraft
        | ActionKind::EditDraft
        | ActionKind::SaveDraft
        | ActionKind::RecallHistory
        | ActionKind::AcceptNextMessage
        | ActionKind::DismissNextMessage
        | ActionKind::OpenComposerReference
        | ActionKind::RefreshComposerChrome
        | ActionKind::Stash
        | ActionKind::RestoreReturned
        | ActionKind::BoxAnswersPlaced
        | ActionKind::ApplyReturned
        | ActionKind::RestoreSubmission
        | ActionKind::EditUnsent
        | ActionKind::ToggleDeliveryDetails
        | ActionKind::AttachmentsStarted
        | ActionKind::AttachmentsFinished
        | ActionKind::AttachPaths
        | ActionKind::InsertAttachments
        | ActionKind::RemoveAttachment
        | ActionKind::ToggleSideChat
        | ActionKind::InsertSkill
        | ActionKind::Send
        | ActionKind::Queue
        | ActionKind::Compact
        | ActionKind::CompactPromptOpen
        | ActionKind::CompactPromptClose
        | ActionKind::CompactPromptDismiss
        | ActionKind::CompactPromptHold
        | ActionKind::CompactPromptHover
        | ActionKind::ClearKeep
        | ActionKind::SendKey
        | ActionKind::Interrupt
        | ActionKind::Handoff
        | ActionKind::ReceiveHandoff
        | ActionKind::DismissIncomingDraft
        | ActionKind::UseIncomingDraft
        | ActionKind::RetryQueue
        | ActionKind::PauseQueue
        | ActionKind::RemoveQueue
        | ActionKind::TakeBackQueued
        | ActionKind::Unsend
        | ActionKind::SendWaitingNow
        | ActionKind::QueueWaiting
        | ActionKind::FirstMessageStart
        | ActionKind::FirstMessageEdit
        | ActionKind::FirstMessageToggle
        | ActionKind::FirstMessageConfirmModel
        | ActionKind::SendQueue
        | ActionKind::ReorderQueue
        | ActionKind::MoveQueue
        | ActionKind::ToggleNote
        | ActionKind::EditNote
        | ActionKind::ClearNote
        | ActionKind::SaveNote
        | ActionKind::CatchUp
        | ActionKind::CatchUpRefresh
        | ActionKind::CatchUpClose
        | ActionKind::FilesLinks
        | ActionKind::FilesLinksRefresh
        | ActionKind::FilesLinksClose
        | ActionKind::FilesLinksFilter
        | ActionKind::FilesLinksShowAll
        | ActionKind::FilesLinksJump
        | ActionKind::SentHistory
        | ActionKind::SentHistoryClose
        | ActionKind::SentHistoryFilter
        | ActionKind::SentHistoryKind
        | ActionKind::SentHistoryMore
        | ActionKind::SentHistoryJump => Family::Composer,

        ActionKind::SelectOption
        | ActionKind::RestartInMode
        | ActionKind::SetClaudeChrome
        | ActionKind::SetAutomaticCompaction
        | ActionKind::SetDraftCoordinator
        | ActionKind::RestartWaitingNow
        | ActionKind::ModelMenuView
        | ActionKind::ModelMenuFavorite
        | ActionKind::ModelMenuPick
        | ActionKind::ModelMenuTrait
        | ActionKind::ModelMenuRefresh
        | ActionKind::Accounts
        | ActionKind::SwitchDraftAgent
        | ActionKind::SwitchDraftRunLocation
        | ActionKind::SetDraftWorktree
        | ActionKind::SetDraftCloudBox
        | ActionKind::OpenCloudBoxSettings
        | ActionKind::OpenAgentSettings
        | ActionKind::SwitchToTerminal
        | ActionKind::SelectForkBranch
        | ActionKind::BringBackFork
        | ActionKind::GoBackToModel
        | ActionKind::ContextEdit
        | ActionKind::ContextCancel
        | ActionKind::ContextQuery
        | ActionKind::ContextShown
        | ActionKind::ContextMore
        | ActionKind::ContextStar
        | ActionKind::ContextReorder
        | ActionKind::ContextReset
        | ActionKind::ContextSave
        | ActionKind::ContextCompact => Family::Menus,

        ActionKind::ToggleAgentFleet
        | ActionKind::ToggleAgentTasks
        | ActionKind::ToggleAgentTasksCompleted
        | ActionKind::ToggleCoordinatorThreadsMore
        | ActionKind::ToggleCoordinatorBoardGroup
        | ActionKind::CoordinatorBoardMore
        | ActionKind::ShowCoordinatorBoardGroup
        | ActionKind::CoordinatorBoardChange
        | ActionKind::CoordinatorBoardAnswer
        | ActionKind::JumpToWorkCard
        | ActionKind::LoadPageQuestionCounts
        | ActionKind::PageSubmitPending
        | ActionKind::PageSubmitSettled
        | ActionKind::PageSubmitFailed
        | ActionKind::PageChangePending
        | ActionKind::PageChangeSettled
        | ActionKind::PageChangeFailed
        | ActionKind::MarkAllInboxRead
        | ActionKind::UndoMarkAllInboxRead
        | ActionKind::MarkInboxUnread
        | ActionKind::RecentReply
        | ActionKind::SnoozeWorkAsk
        | ActionKind::SetWorkTopic
        | ActionKind::UnsnoozeWorkAsk
        | ActionKind::BeingBuilt
        | ActionKind::InboxStatuses
        | ActionKind::InboxReview
        | ActionKind::InboxPings
        | ActionKind::InboxSearch
        | ActionKind::InboxCatchUp
        | ActionKind::InboxAnswer
        | ActionKind::WithdrawPage
        | ActionKind::UndoWithdrawPage
        | ActionKind::TakeBackAnswer
        | ActionKind::PutAnswerBack
        | ActionKind::RequestPageChanges
        | ActionKind::RunNeedsYouCommand
        | ActionKind::StopNeedsYouCommand
        | ActionKind::OpenConnectStep
        | ActionKind::ShowInChat
        | ActionKind::HideWorkDock
        | ActionKind::ShowWorkDock
        | ActionKind::InsertBoardReference
        | ActionKind::ToggleAutopilot
        | ActionKind::SetAutopilot
        | ActionKind::RunChatExtensionAction
        | ActionKind::ApplyChatExtensionEffects
        | ActionKind::UndoChatExtension
        | ActionKind::LeaveAutopilotCard
        | ActionKind::ToggleBoost
        | ActionKind::SetBoostTab
        | ActionKind::RefreshBoosts
        | ActionKind::SaveAsBoost
        | ActionKind::DismissNativeSwitchOffer
        | ActionKind::SetCoordinatorQualityCollapsed
        | ActionKind::SetGbotDeskOpen
        | ActionKind::SetCollabGuest
        | ActionKind::ResolveCollabMessage
        | ActionKind::ToggleBackgroundTasks
        | ActionKind::OpenCoordinatorThread
        | ActionKind::OpenSideChat
        | ActionKind::BringBackSideChat
        | ActionKind::DeleteSideChat
        | ActionKind::AnswerSecretRequest
        | ActionKind::AnswerOwnerAsk
        | ActionKind::OwnerAskSettled
        | ActionKind::ComposerCard
        | ActionKind::AnswerRelayedApproval
        | ActionKind::DismissThreadCard
        | ActionKind::SearchOpen
        | ActionKind::SearchClose
        | ActionKind::SearchQuery
        | ActionKind::SearchNext
        | ActionKind::SearchPrevious
        | ActionKind::SearchFolds
        | ActionKind::TerminalTailHover
        | ActionKind::TerminalTailToggle
        | ActionKind::CopyReport
        | ActionKind::OpenSubagent
        | ActionKind::SubagentBack
        | ActionKind::SubagentClose
        | ActionKind::SubagentRetry
        | ActionKind::SubagentLoadEarlier
        | ActionKind::MarkdownSaveOpen
        | ActionKind::MarkdownSaveFolder
        | ActionKind::MarkdownSaveName
        | ActionKind::MarkdownSaveCancel
        | ActionKind::MarkdownSaveSubmit
        | ActionKind::SessionDetailsVisible
        | ActionKind::SessionDetailsRefresh
        | ActionKind::SessionDetailsSection
        | ActionKind::SessionDetailsList
        | ActionKind::SessionDetailsStop
        | ActionKind::SessionDetailsOpen
        | ActionKind::SessionDetailsReloadConnectors
        | ActionKind::StopBackgroundWork
        | ActionKind::WherePill => Family::Extras,

        ActionKind::ReadAloudMessage
        | ActionKind::ReadAloudLastReply
        | ActionKind::ReadAloudStop
        | ActionKind::ReadAloudAuto => Family::ReadAloud,

        ActionKind::Other(_) => return None,
    })
}

/// Routes one action to its owner.
///
/// Every arm of `action` in `packages/shared/session-chat-controller/native-host.ts` ended in a
/// publish, whatever it changed (native-host.ts:1637), so one is asked for here rather than in six
/// family directories. The arm was `async`, so that publish ran after its last `await`: an action
/// that asked the host for something publishes when the answer lands, which is what
/// [`crate::state::CoreState::publish_after`] records. The arms that return early
/// (`rowDetails` and the sub-controller commands) never reach the closing publish.
pub fn dispatch(state: &mut ChatState, action: &UserAction, context: &ChatContext) -> Vec<Effect> {
    // `if (!controller) { if (command.type === 'retry') start(bootConfig); return; }`
    // (`native-host.ts`, the top of `action`): until the boot read answers there is no controller,
    // so every gesture is dropped.
    // Every `action` call is its own promise, so what it awaits is a chain of its own. A dispatch
    // nested inside another (the controller's own `restoreReturned` effect) hands the outer chain
    // back when it returns.
    // An answer given in the Inbox or in Catch up waits behind its Undo first
    // (extras/inbox_catch_up/held.rs).
    if state.core.controller_started {
        if let Some(effects) = crate::extras::inbox_catch_up::intercept(state, action, context) {
            return effects;
        }
    }
    let action = &*crate::extras::inbox_undo::plain(action);
    state.core.quiet_action = renders_nothing(&action.kind);
    let outer_chain = state.core.publish_chain;
    state.core.begin_publish_chain();
    let mut effects = dispatch_action(state, action, context);
    // Up walks through every message of the window.
    if matches!(action.kind, ActionKind::RecallHistory) {
        effects.extend(crate::session::older_rows::want(state, context));
    }
    if outer_chain.is_some() {
        state.core.publish_chain = outer_chain;
    }
    effects
}

fn dispatch_action(
    state: &mut ChatState,
    action: &UserAction,
    context: &ChatContext,
) -> Vec<Effect> {
    if !state.core.controller_started {
        return match action.kind {
            ActionKind::Retry => crate::session::events::restart_boot(state),
            // A Find started while opening a chat from session search can arrive before the boot
            // read answers; keep its state so the first settle runs it and pages older history if
            // needed.
            ActionKind::SearchOpen => {
                let query = action.param("query").and_then(serde_json::Value::as_str);
                let message = action
                    .param("messageId")
                    .and_then(serde_json::Value::as_str);
                crate::extras::search::open_with_query(&mut state.extras.search, query, message);
                Vec::new()
            }
            ActionKind::SearchQuery => {
                let query = action
                    .param("query")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                crate::extras::search::set_query(&mut state.extras.search, query);
                Vec::new()
            }
            ActionKind::SearchClose => {
                crate::extras::search::close(&mut state.extras.search);
                Vec::new()
            }
            // A chat that opens where its reader left off says so once, as its screen appears.
            ActionKind::ReaderPlace => {
                let up = action.param("up").and_then(serde_json::Value::as_bool);
                state.messages.older.reader_up = up == Some(true);
                Vec::new()
            }
            // The app tells a chat of an answer still on its way as it opens it, and only then.
            ActionKind::InboxAnswer => {
                crate::extras::inbox_catch_up::elsewhere::note(state, context, action);
                Vec::new()
            }
            _ => Vec::new(),
        };
    }
    // `const clearedError = operationError !== undefined`, read just above the clear because two
    // arms publish only when it was true.
    state.core.cleared_error = state.core.operation_error.is_some();
    state.core.skip_closing_publish = false;
    state.core.effects_not_awaited = false;
    if clears_error(&action.kind) && !echoes_restored_text(state, action) {
        state.core.clear_error();
    }
    let effects = match owner(&action.kind) {
        Some(Family::Session) => session::handle(state, action, context),
        Some(Family::Transcript) => transcript::handle(state, action, context),
        Some(Family::Questions) => questions::handle(state, action, context),
        Some(Family::Composer) => composer::handle(state, action, context),
        Some(Family::Menus) => menus::handle(state, action, context),
        Some(Family::Extras) => extras::handle(state, action, context),
        Some(Family::ReadAloud) => read_aloud::handle(state, action, context),
        None => return Vec::new(),
    };
    read_aloud::after_action(state, &action.kind);
    if std::mem::take(&mut state.core.skip_closing_publish) {
        return effects;
    }
    // The four sub-controllers and the open-row list publish ON THE SPOT and return
    // (native-host.ts:786, :795); they never await, so their publish is not the closing one.
    if publishes_at_once(&action.kind) {
        state.core.request_publish();
        return effects;
    }
    // An arm that did not await what it raised publishes on its own turn; the answer publishes
    // again when it lands, through the owner's own `changed()`.
    let awaited =
        !std::mem::take(&mut state.core.effects_not_awaited) && state.core.publish_after(&effects);
    if publishes_on_return(&action.kind) && !awaited {
        state.core.request_publish();
    }
    effects
}

/// CDXC:SessionChat 2026-11-09 WHY:
/// A refused send (and a message whose picture could not be saved, composer/attaching.rs) puts its
/// text back in the chat box and says why in the chat box's error card. The box answers the text it
/// was given with its own `editDraft` and `saveDraft`, and those cleared the card before it was
/// ever drawn: the text came back with no reason. Only the box echoing the text it was handed keeps
/// the card; the user's next keystroke clears it as before.
fn echoes_restored_text(state: &mut ChatState, action: &UserAction) -> bool {
    let Some(restored) = state.composer.restored_text.as_deref() else {
        return false;
    };
    match action.kind {
        ActionKind::EditDraft => {
            action.param("text").and_then(serde_json::Value::as_str) == Some(restored)
        }
        ActionKind::SaveDraft => {
            let echoes =
                action.param("content").and_then(serde_json::Value::as_str) == Some(restored);
            state.composer.restored_text = None;
            echoes
        }
        _ => {
            state.composer.restored_text = None;
            false
        }
    }
}

/// Whether this action clears the refusal the composer is showing.
///
/// `native-host.ts` cleared `operationError` just before its switch, so every gesture that can
/// itself refuse starts from a clean line. Two groups do not reach it: the five kinds listed
/// there, which are measurements and selection changes rather than gestures, and the arms that
/// return earlier (the composer wheel, the open-row list, and the panel, search, terminal-tail and
/// subagent sub-controllers, which are pure view state and never clear a send error).
fn clears_error(kind: &ActionKind) -> bool {
    !matches!(
        kind,
        ActionKind::RestoreSubmission
            | ActionKind::ComposerSelection
            | ActionKind::SuggestionHighlight
            | ActionKind::MeasureComposer
            | ActionKind::RowDetails
            | ActionKind::ToggleAgentFleet
            | ActionKind::ToggleAgentTasks
            | ActionKind::ToggleAgentTasksCompleted
            | ActionKind::ToggleCoordinatorThreadsMore
            | ActionKind::ToggleCoordinatorBoardGroup
            | ActionKind::CoordinatorBoardMore
            | ActionKind::ShowCoordinatorBoardGroup
            | ActionKind::CoordinatorBoardChange
            | ActionKind::CoordinatorBoardAnswer
        | ActionKind::JumpToWorkCard
        | ActionKind::LoadPageQuestionCounts
        | ActionKind::PageSubmitPending
        | ActionKind::PageSubmitSettled
        | ActionKind::PageSubmitFailed
        | ActionKind::PageChangePending
        | ActionKind::PageChangeSettled
        | ActionKind::PageChangeFailed
        | ActionKind::MarkAllInboxRead
        | ActionKind::UndoMarkAllInboxRead
        | ActionKind::MarkInboxUnread
        | ActionKind::RecentReply
        | ActionKind::SnoozeWorkAsk
        | ActionKind::SetWorkTopic
        | ActionKind::UnsnoozeWorkAsk
        | ActionKind::BeingBuilt
        | ActionKind::InboxStatuses
        | ActionKind::InboxReview
        | ActionKind::InboxPings
        | ActionKind::InboxSearch
        | ActionKind::InboxCatchUp
        | ActionKind::InboxAnswer
        | ActionKind::WithdrawPage
        | ActionKind::UndoWithdrawPage
        | ActionKind::TakeBackAnswer
        | ActionKind::PutAnswerBack
        | ActionKind::RequestPageChanges
        | ActionKind::RunNeedsYouCommand
        | ActionKind::StopNeedsYouCommand
        | ActionKind::OpenConnectStep
        | ActionKind::ShowInChat
        | ActionKind::HideWorkDock
        | ActionKind::ShowWorkDock
            | ActionKind::InsertBoardReference
        | ActionKind::ToggleAutopilot
        | ActionKind::SetAutopilot
        | ActionKind::RunChatExtensionAction
        | ActionKind::ApplyChatExtensionEffects
        | ActionKind::UndoChatExtension
        | ActionKind::LeaveAutopilotCard
        | ActionKind::ToggleBoost
        | ActionKind::SetBoostTab
        | ActionKind::RefreshBoosts
        | ActionKind::SaveAsBoost
        | ActionKind::DismissNativeSwitchOffer
        | ActionKind::SetCoordinatorQualityCollapsed
        | ActionKind::SetGbotDeskOpen
        | ActionKind::SetCollabGuest
        | ActionKind::ResolveCollabMessage
            | ActionKind::ToggleBackgroundTasks
            | ActionKind::OpenCoordinatorThread
            | ActionKind::OpenSideChat
            | ActionKind::BringBackSideChat
            | ActionKind::DeleteSideChat
            | ActionKind::AnswerSecretRequest
            | ActionKind::AnswerOwnerAsk
            | ActionKind::OwnerAskSettled
            | ActionKind::ComposerCard
            | ActionKind::AnswerRelayedApproval
            | ActionKind::DismissThreadCard
            | ActionKind::SearchOpen
            | ActionKind::SearchClose
            | ActionKind::SearchQuery
            | ActionKind::SearchNext
            | ActionKind::SearchPrevious
            | ActionKind::SearchFolds
            | ActionKind::TerminalTailHover
            | ActionKind::TerminalTailToggle
        | ActionKind::CopyReport
            | ActionKind::OpenSubagent
            | ActionKind::SubagentBack
            | ActionKind::SubagentClose
            | ActionKind::SubagentRetry
            | ActionKind::SubagentLoadEarlier
            // Reading aloud is not a gesture that can itself refuse.
            | ActionKind::ReadAloudMessage
            | ActionKind::ReadAloudLastReply
            | ActionKind::ReadAloudStop
            | ActionKind::ReadAloudAuto
            | ActionKind::Other(_)
    )
}

/// Whether this kind publishes immediately and returns, rather than at the end of an async arm.
///
/// `rowDetails` and the four sub-controller commands (panels, transcript search, the terminal tail
/// and the subagent viewer) are handled before the switch and end in `publish(chat); return;`
/// (native-host.ts:783-796). An effect one of them asks for is answered later and publishes again
/// through its own `changed()` callback, not by ending this arm.
/// The kinds whose arm touched only `native-host.ts`'s module variables and published without a
/// `useState` setter, so the controller did not re-render: the at-once publishers, and the
/// renderer's measurements and caret reports.
fn renders_nothing(kind: &ActionKind) -> bool {
    publishes_at_once(kind)
        || matches!(
            kind,
            ActionKind::MeasureComposer | ActionKind::ComposerSelection
        )
}

fn publishes_at_once(kind: &ActionKind) -> bool {
    matches!(
        kind,
        ActionKind::RowDetails
            | ActionKind::ToggleAgentFleet
            | ActionKind::ToggleAgentTasks
            | ActionKind::ToggleAgentTasksCompleted
            | ActionKind::ToggleCoordinatorThreadsMore
            | ActionKind::ToggleCoordinatorBoardGroup
            | ActionKind::CoordinatorBoardMore
            | ActionKind::ShowCoordinatorBoardGroup
            | ActionKind::CoordinatorBoardChange
            | ActionKind::CoordinatorBoardAnswer
            | ActionKind::JumpToWorkCard
            | ActionKind::SnoozeWorkAsk
            | ActionKind::SetWorkTopic
            | ActionKind::UnsnoozeWorkAsk
            | ActionKind::BeingBuilt
            | ActionKind::InboxStatuses
            | ActionKind::InboxReview
            | ActionKind::InboxPings
            | ActionKind::InboxSearch
            | ActionKind::InboxCatchUp
            | ActionKind::InboxAnswer
            | ActionKind::RunNeedsYouCommand
            | ActionKind::StopNeedsYouCommand
            | ActionKind::OpenConnectStep
            | ActionKind::ShowInChat
            | ActionKind::HideWorkDock
            | ActionKind::ShowWorkDock
            | ActionKind::InsertBoardReference
            | ActionKind::ToggleAutopilot
            | ActionKind::SetAutopilot
            | ActionKind::RunChatExtensionAction
            | ActionKind::ApplyChatExtensionEffects
            | ActionKind::UndoChatExtension
            | ActionKind::LeaveAutopilotCard
            | ActionKind::ToggleBoost
            | ActionKind::SetBoostTab
            | ActionKind::RefreshBoosts
            | ActionKind::SaveAsBoost
            | ActionKind::DismissNativeSwitchOffer
            | ActionKind::SetCoordinatorQualityCollapsed
            | ActionKind::SetGbotDeskOpen
            | ActionKind::SetCollabGuest
            | ActionKind::ResolveCollabMessage
            | ActionKind::ToggleBackgroundTasks
            | ActionKind::OpenCoordinatorThread
            | ActionKind::OpenSideChat
            | ActionKind::BringBackSideChat
            | ActionKind::DeleteSideChat
            | ActionKind::AnswerSecretRequest
            | ActionKind::AnswerOwnerAsk
            | ActionKind::OwnerAskSettled
            | ActionKind::ComposerCard
            | ActionKind::AnswerRelayedApproval
            | ActionKind::DismissThreadCard
            | ActionKind::SearchOpen
            | ActionKind::SearchClose
            | ActionKind::SearchQuery
            | ActionKind::SearchNext
            | ActionKind::SearchPrevious
            | ActionKind::SearchFolds
            | ActionKind::TerminalTailHover
            | ActionKind::TerminalTailToggle
            | ActionKind::CopyReport
            | ActionKind::OpenSubagent
            | ActionKind::SubagentBack
            | ActionKind::SubagentClose
            | ActionKind::SubagentRetry
            | ActionKind::SubagentLoadEarlier
    )
}

/// Whether this kind reaches the closing `publish(controller.current())`.
fn publishes_on_return(kind: &ActionKind) -> bool {
    !matches!(kind, ActionKind::Other(_))
}
