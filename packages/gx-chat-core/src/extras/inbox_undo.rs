//! Which presses on the Inbox's rows and on work cards wait behind an Undo, and the mark that says
//! so. The waiting itself is Catch up's (`inbox_catch_up/held.rs`).
//!
//! CDXC:Coordinators 2026-12-28 WHY:
//! A question's answer is the same command from its Inbox row and from the message that asked it in
//! the open chat, and only the row's waits. So a row's commands carry [`PARAM`] with the row's key,
//! and a renderer that builds a command from the row's `reply` copies it along.
//! SEE-ALSO: apps/desktop/src/app/native_chat/reply_popover.rs and
//! apps/mobile/app/src/chat/native/transcript/QuestionReply.tsx (the Reply boxes).

use serde_json::{json, Value};

use super::inbox_catch_up::{self, held};
use crate::action::{ActionKind, UserAction};
use crate::effect::Effect;
use crate::state::{ChatContext, ChatState};

/// On a command: the key of the Inbox row it was pressed on, where its Undo puts it back.
pub const PARAM: &str = "undoable";

/// What `action` does to its row, or `None` for one that never waits.
fn how(action: &UserAction) -> Option<&'static str> {
    let is = |name: &str, wanted: &str| action.param(name).and_then(Value::as_str) == Some(wanted);
    Some(match action.kind {
        ActionKind::CoordinatorBoardAnswer if is("op", "cancel") => "dismissed",
        ActionKind::InboxStatuses if !is("op", "answer") => return None,
        ActionKind::InboxStatuses if is("answer", "dismiss") => "dismissed",
        ActionKind::CancelQuestion => "dismissed",
        ActionKind::SnoozeQuestion | ActionKind::SnoozeWorkAsk => "snoozed",
        ActionKind::Answer
        | ActionKind::AnswerRelayedApproval
        | ActionKind::CoordinatorBoardAnswer
        | ActionKind::FormChoice
        | ActionKind::FormSend
        | ActionKind::InboxStatuses
        | ActionKind::InlineAnswer
        | ActionKind::InlineAnswerText
        | ActionKind::QuestionsReply
        | ActionKind::RecentReply
        | ActionKind::RequestPageChanges => "answered",
        _ => return None,
    })
}

/// Marks the commands of `row` as pressed on the row `key`.
pub(super) fn mark(row: &mut Value, key: &str) {
    match row {
        Value::Array(items) => items.iter_mut().for_each(|item| mark(item, key)),
        Value::Object(fields) => {
            let kind = fields.get("type").and_then(Value::as_str);
            let waits = kind.is_some_and(|kind| {
                kind == ActionKind::MarkAllInboxRead.as_str()
                    || how(&UserAction::new(ActionKind::from_wire(kind))).is_some()
                    || kind == ActionKind::InboxStatuses.as_str()
            });
            if waits {
                fields.insert(PARAM.to_string(), json!(key));
                return;
            }
            for (name, value) in fields.iter_mut() {
                if name == "reply" && value.is_object() {
                    value[PARAM] = json!(key);
                }
                mark(value, key);
            }
        }
        _ => {}
    }
}

/// Whether a row's `command` tells no agent anything: Seen, Snooze and Dismiss.
pub fn is_quiet(command: &Value) -> bool {
    let kind = command["type"].as_str().unwrap_or_default();
    if kind == ActionKind::MarkAllInboxRead.as_str() {
        return command["approve"] != true;
    }
    (serde_json::from_value::<UserAction>(command.clone()).ok())
        .and_then(|action| how(&action))
        .is_some_and(|how| how != "answered")
}

/// `action` without its mark, as every command ran before it.
pub(crate) fn plain(action: &UserAction) -> std::borrow::Cow<'_, UserAction> {
    if action.param(PARAM).is_none() || action.kind == ActionKind::MarkAllInboxRead {
        return std::borrow::Cow::Borrowed(action);
    }
    let mut plain = action.clone();
    plain.params.remove(PARAM);
    std::borrow::Cow::Owned(plain)
}

/// An answer, Snooze or Dismiss pressed on a row of the Inbox or a work card, held behind its Undo.
/// `None` for every other command.
pub(super) fn hold(
    state: &mut ChatState,
    context: &ChatContext,
    action: &UserAction,
) -> Option<Vec<Effect>> {
    context.undo_ms?;
    let how = how(action)?;
    let param = |name: &str| action.param(name).and_then(Value::as_str);
    // A card's own key: the Work panel and the Inbox show the same ask.
    let item = param(PARAM)
        .or_else(|| param("key").filter(|_| action.kind == ActionKind::CoordinatorBoardAnswer))
        .filter(|item| !item.is_empty())?
        .to_string();
    // A key pressed on a thread's screen, or a sign-in, is not an answer yet.
    if action.kind == ActionKind::AnswerRelayedApproval
        && !super::relayed_approvals::is_final(state, action, context)
    {
        return None;
    }
    // The second click of a double click.
    if held::is_held(state, &item) {
        return Some(Vec::new());
    }
    let title = inbox_catch_up::title_of(state, context, &item)
        .or_else(|| param("title").map(str::to_string))
        .unwrap_or_default();
    held::hold(
        state,
        context,
        held::Answer {
            item: &item,
            title: &title,
            how,
            action: &plain(action),
            read_after: None,
            from: held::Place::Row,
        },
    )
}
