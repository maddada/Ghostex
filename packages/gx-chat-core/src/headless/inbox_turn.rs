//! What a chat with no window does with its read, with a press of a row and with the answer to a
//! call.
//!
//! CDXC:Inbox 2026-12-27 WHY:
//! gxserver used to put these through the turn of a chat with a window (`crate::turn::dispatch`),
//! which knows every action and lets ten families follow up on each, so it carried the code of the
//! chat box, the menus, the search and the side panels to answer a row. The rules are the same ones
//! (`extras::inbox_actions`, `questions::row_actions`); only the way to them is short. So nothing
//! here may reach `crate::dispatch`'s `dispatch`: an action a row starts to carry is added to the
//! two lists below.
//!
//! CDXC:Inbox 2026-12-27 SEE-ALSO:
//! `extras/inbox_catch_up/items.rs` and `extras/inbox_catch_up/looking.rs` (`way_back`) decide which
//! commands a row carries.

use crate::action::{ActionKind, UserAction};
use crate::effect::Effect;
use crate::extras::inbox_actions;
use crate::questions::{press_guard, row_actions};
use crate::state::{ChatContext, ChatState};
use crate::wire::RpcOutcome;

/// Puts the chat's one read on its state.
pub(super) fn read(
    state: &mut ChatState,
    result: &ghostex_gx_protocol::ReadSessionChatResult,
    context: &ChatContext,
) {
    crate::session::events::read_once(state, result, context);
    follow(state, None, context);
}

/// Runs a row's command.
pub(super) fn press(
    state: &mut ChatState,
    action: &UserAction,
    context: &ChatContext,
) -> Vec<Effect> {
    // A row's mark for its Undo is no part of its command (`crate::dispatch` takes it off too).
    let action = &*crate::extras::inbox_undo::plain(action);
    if press_guard::ignores(state, action, context) {
        return Vec::new();
    }
    state.core.clear_error();
    let mut effects = match action.kind {
        ActionKind::Answer
        | ActionKind::CancelQuestion
        | ActionKind::DismissNotice
        | ActionKind::InlineAnswer
        | ActionKind::InlineAnswerText
        | ActionKind::MarkQuestionAnswered
        | ActionKind::QuestionForLater
        | ActionKind::QuestionsReply
        | ActionKind::SnoozeQuestion => row_actions::handle(state, action, context),
        ActionKind::AnswerRelayedApproval
        | ActionKind::CoordinatorBoardAnswer
        | ActionKind::DismissThreadCard
        | ActionKind::InboxPings
        | ActionKind::InboxStatuses
        | ActionKind::MarkAllInboxRead
        | ActionKind::MarkInboxUnread
        | ActionKind::SnoozeWorkAsk
        | ActionKind::UnsnoozeWorkAsk => inbox_actions::handle(state, action, context),
        _ => {
            debug_assert!(false, "no row of the Inbox carries {:?}", action.kind);
            Vec::new()
        }
    };
    effects.extend(follow(state, None, context));
    effects
}

/// Takes the answer to a call, and gives what follows from it.
pub(super) fn answered(
    state: &mut ChatState,
    request_id: u64,
    mut outcome: RpcOutcome,
    context: &ChatContext,
) -> Vec<Effect> {
    crate::turn::note_answer(state, &mut outcome, context);
    let mut effects = follow(state, Some((request_id, &outcome)), context);
    if crate::dispatch::events::answered_elsewhere(&outcome) {
        effects.retain(|effect| !matches!(effect, Effect::Toast { .. }));
    }
    effects
}

/// What every turn ends with: the answer's owner takes it, and the cards and the rows follow.
fn follow(
    state: &mut ChatState,
    answered: Option<(u64, &RpcOutcome)>,
    context: &ChatContext,
) -> Vec<Effect> {
    let mut effects = row_actions::settle(state, answered, context);
    effects.extend(inbox_actions::settle(state, answered, context));
    crate::turn::refresh(state, context);
    effects
}
