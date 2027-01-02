//! The current ping's answers in Catch up: numbered, for the list right above the bar, and a
//! thread's approval with what it asks, so nothing has to be opened to answer it.

use serde_json::{json, Value};

use crate::action::{ActionKind, UserAction};
use crate::state::{ChatContext, ChatState};

use super::text;

/// How many answers have a number key.
const NUMBERED: usize = 4;

pub(super) struct Answers {
    /// `[{label, tooltip, description, recommended, tone, number, command, signIn?, staysOpen?, takesNote?}]`, or `null`.
    pub list: Value,
    /// The thread's approval as `relayed_approvals::project` draws it, or `null`.
    pub approval: Value,
}

/// A thread wait's open approval card in this chat, whose key the dock put on the row.
fn card(state: &ChatState, context: &ChatContext, row: &Value) -> Option<Value> {
    let key = text(row, "card");
    if key.is_empty() {
        return None;
    }
    crate::extras::relayed_approvals::project(state, context)
        .as_array()?
        .iter()
        .find(|card| text(card, "key") == key && card["open"] == true)
        .cloned()
}

pub(super) fn of(state: &ChatState, context: &ChatContext, row: &Value) -> Answers {
    if let Some(card) = card(state, context, row) {
        let choices = card["choices"].as_array().cloned().unwrap_or_default();
        let list = numbered(choices.iter().enumerate().map(|(index, choice)| {
            let mut answer = json!({
                "label": choice["label"],
                "tooltip": choice["tooltip"],
                "description": choice["hint"],
                "recommended": false,
                "tone": choice["tone"],
                "busy": card["busy"],
                "command": {
                    "type": "answerRelayedApproval",
                    "key": card["key"],
                    "choice": index,
                    "undoLabel": choice["label"],
                },
            });
            if choice["signIn"].is_object() {
                answer["signIn"] = choice["signIn"].clone();
            }
            if choice["staysOpen"] == true {
                answer["staysOpen"] = json!(true);
            }
            answer
        }));
        return Answers {
            list,
            approval: card,
        };
    }
    let buttons = row["buttons"].as_array().map_or(&[][..], Vec::as_slice);
    // Ticked in one menu and sent together, or an Open step that answers nothing.
    let own = row["multiple"] == true || text(row, "kind") == "threadWait" || buttons.is_empty();
    let list = if own {
        Value::Null
    } else {
        numbered(buttons.iter().map(|button| {
            let mut answer = button.clone();
            answer["busy"] = row["busy"].clone();
            if answer["command"].is_object() {
                answer["command"]["undoLabel"] = button["label"].clone();
            }
            if row["reply"].is_object() && takes_note(&answer["command"]) {
                answer["takesNote"] = json!(true);
            }
            answer
        }))
    };
    Answers {
        list,
        approval: Value::Null,
    }
}

/// Whether an answer's command carries what the reader wrote beside it (`note`): a client adds the
/// words that stand in the Reply box when the answer is pressed.
fn takes_note(command: &Value) -> bool {
    matches!(
        text(command, "type"),
        "coordinatorBoardAnswer" | "inlineAnswer"
    )
}

pub(super) fn numbered(answers: impl Iterator<Item = Value>) -> Value {
    json!(answers
        .enumerate()
        .map(|(index, mut answer)| {
            answer["number"] = if index < NUMBERED {
                json!(index + 1)
            } else {
                Value::Null
            };
            answer
        })
        .collect::<Vec<_>>())
}

/// Which of a permission's answers its one-line row in the full Inbox has as buttons (`role`:
/// `allow`, `deny`) and which are in the row's menu (`more`), such as Always allow. Unmarked when
/// they are not told apart for certain, as the ones read from an agent's own screen.
pub(super) fn with_roles(mut answers: Value) -> Value {
    let Some(list) = answers.as_array_mut() else {
        return answers;
    };
    // "Approve" from a gxserver before 2026-12-26.
    let role = |answer: &Value| match text(answer, "label") {
        "Allow" | "Approve" => "allow",
        "Deny" => "deny",
        _ => "more",
    };
    let one = |wanted: &str| list.iter().filter(|answer| role(answer) == wanted).count() == 1;
    if one("allow") && one("deny") {
        for answer in list.iter_mut() {
            answer["role"] = json!(role(answer));
        }
    }
    answers
}

/// The commands that can answer an item. One that is new here is run in headless/inbox_turn.rs too.
pub(super) fn may_answer(kind: &ActionKind) -> bool {
    matches!(
        kind,
        ActionKind::Answer
            | ActionKind::AnswerOwnerAsk
            | ActionKind::AnswerRelayedApproval
            | ActionKind::CoordinatorBoardAnswer
            | ActionKind::FormChoice
            | ActionKind::FormSend
            | ActionKind::InboxStatuses
            | ActionKind::InlineAnswer
            | ActionKind::InlineAnswerText
            | ActionKind::QuestionsReply
    )
}

pub(super) fn is_approval(kind: &ActionKind) -> bool {
    matches!(
        kind,
        ActionKind::Answer | ActionKind::AnswerOwnerAsk | ActionKind::AnswerRelayedApproval
    )
}

/// What only the user may allow is answered at once, with no Undo: the app gives the answer itself
/// (`owner_asks`), so it can't be held here.
pub(super) fn goes_at_once(kind: &ActionKind) -> bool {
    matches!(kind, ActionKind::AnswerOwnerAsk)
}

/// What approval a row stands for: its key, and the thread's card when it is one.
pub(super) fn approval_id(row: &Value) -> String {
    format!("{}\n{}", text(row, "key"), text(row, "card"))
}

/// Whether `action` answers `row` for good. A key pressed on a thread's screen, or an account
/// turned on, leaves its card open for the next press and is never held.
pub(super) fn answers_row(
    state: &ChatState,
    context: &ChatContext,
    action: &UserAction,
    row: &Value,
) -> bool {
    let field = |name: &str| {
        action
            .param(name)
            .and_then(Value::as_str)
            .unwrap_or_default()
    };
    let question = |id: &str| {
        !id.is_empty()
            && text(row, "key")
                .strip_prefix("dock-questions:")
                .is_some_and(|own| own.eq_ignore_ascii_case(id))
    };
    match action.kind {
        ActionKind::Answer => {
            text(row, "kind") == "approval"
                && row["buttons"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|button| Some(&button["command"]["answer"]) == action.param("answer"))
        }
        ActionKind::AnswerOwnerAsk => crate::extras::owner_asks::is_row_of(row, field("id")),
        ActionKind::AnswerRelayedApproval => {
            !text(row, "card").is_empty()
                && field("key") == text(row, "card")
                && crate::extras::relayed_approvals::is_final(state, action, context)
        }
        ActionKind::CoordinatorBoardAnswer => field("key") == text(row, "key"),
        ActionKind::InboxStatuses => {
            field("op") == "answer"
                && !field("id").is_empty()
                && field("id").eq_ignore_ascii_case(text(row, "statusId"))
        }
        ActionKind::QuestionsReply => question(field("id")),
        ActionKind::InlineAnswerText if field("form").is_empty() => {
            !field("tag").is_empty() && row["reply"]["tag"].as_str() == Some(field("tag"))
        }
        _ => question(field("form")),
    }
}
