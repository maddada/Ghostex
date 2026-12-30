//! The card of a run as the renderers draw it: `status` for what finished or is for review, `ask`
//! for a ping or a suggestion.

use serde_json::{json, Value};

use super::{
    answers, elsewhere_notice, gone_notice, is_suggestion, note_status_id, retired_ids, settling,
    text, why, CatchUpState,
};
use crate::state::{ChatContext, ChatState};

/// Whether the item on the card is still to be answered.
pub(super) enum Stand {
    Open,
    /// Its agent retired or replaced its page while it was open here (#1549).
    TakenBack,
    /// It left the Inbox somewhere else.
    Elsewhere,
    /// Done, and opened again from the list: what was done, and the command that makes it open again.
    Done {
        notice: Value,
        /// What the button says, and what it does on hover.
        label: &'static str,
        hint: &'static str,
        restore: Value,
    },
}

impl Stand {
    pub(super) fn of(state: &ChatState, gone: bool, page_id: &str) -> Self {
        if !gone {
            Self::Open
        } else if retired_ids(state).contains(&page_id.to_ascii_lowercase()) {
            Self::TakenBack
        } else {
            Self::Elsewhere
        }
    }

    fn notice(&self, state: &ChatState, page_id: &str) -> Value {
        match self {
            Self::Open => Value::Null,
            Self::TakenBack => gone_notice(state, page_id),
            Self::Elsewhere => elsewhere_notice(),
            Self::Done { notice, .. } => notice.clone(),
        }
    }
}

pub(super) fn status(
    state: &ChatState,
    run: &CatchUpState,
    id: &str,
    row: &Value,
    stand: &Stand,
) -> Value {
    let note = note_status_id(id).is_some();
    let gone = !matches!(stand, Stand::Open);
    // They name their card: a press that lands after the run went on does nothing (`names_another`).
    let own = |op: &str| json!({ "type": "inboxCatchUp", "op": op, "key": id });
    let for_review = row["review"].is_object();
    // Seen or approved somewhere else: nothing is left to press but Next.
    let pass = json!({ "type": "inboxCatchUp", "op": "pass", "key": id, "how": "read" });
    let (read, read_label, later, later_label) = match stand {
        Stand::Elsewhere => (pass.clone(), "Next", pass, "Later"),
        // Approve stands above the bar (`answers`): the bar only goes on (seats.rs).
        Stand::Open if for_review => (own("later"), "Next", own("later"), "Later"),
        Stand::TakenBack if for_review => (pass.clone(), "Next", pass, "Later"),
        Stand::Done { restore, label, .. } if restore.is_object() => {
            (restore.clone(), *label, own("back"), "Back")
        }
        Stand::Done { .. } => (own("back"), "Back", own("back"), "Back"),
        _ => (own("read"), "Seen", own("later"), "Later"),
    };
    let review = &row["review"];
    let thread = (run.statuses.iter())
        .find(|(known, _)| known == id)
        .map_or("", |(_, thread)| thread.as_str());
    let from_thread = run
        .statuses
        .iter()
        .filter(|(_, other)| !thread.is_empty() && other == thread)
        .count();
    let place = run
        .statuses
        .iter()
        .filter(|(_, other)| other == thread)
        .position(|(other, _)| other == id)
        .unwrap_or(0)
        + 1;
    json!({
        // A to-do style status (`note`) has no page: it draws its floating card's content
        // from `row`, whose Seen is the bar's.
        "pageId": if note { "" } else { id },
        "id": id,
        "note": note,
        "row": if note { row.clone() } else { Value::Null },
        "thread": thread,
        "place": if from_thread > 1 { format!("{place} of {from_thread} from this thread") } else { String::new() },
        "title": row["title"],
        "key": id,
        // "Finished by Opening hours", "Question from Cake orders".
        "from": why::on_card(state, row, "", why::Item::Finished),
        // Who sent a page, which has no row of its own here (`inbox_sender`).
        "sender": row["sender"],
        "openThread": row["openThread"],
        "sent": super::super::inbox_statuses::sent_words(text(&row, "sent")),
        "why": why::asked(state, row),
        "open": row["open"],
        // Its words to the agent, in the bar (a page's own reply box is hidden here): sent,
        // they mark it read and move on.
        "reply": if gone { Value::Null } else { row["reply"].clone() },
        "snooze": if gone { Value::Null } else { settling(id, "snoozed", super::super::row_snooze::choices(row)) },
        "read": read,
        "later": later,
        "readLabel": read_label,
        "readHint": match stand {
            Stand::Done { hint, .. } => *hint,
            _ => "",
        },
        // What the agent asked to check, over the item's own words (`inbox_review`).
        "review": review,
        // Numbered above the bar, as an ask's.
        "answers": if for_review && matches!(stand, Stand::Open) {
            answers::numbered([json!({ "label": review["approve"]["label"], "command": own("read") })].into_iter())
        } else {
            Value::Null
        },
        "laterLabel": later_label,
        "openLabel": "Pop out",
        "hint": if matches!(stand, Stand::Done { .. }) { "" } else if for_review { "Swipe to go on. It stays in your Inbox." } else { "Swipe right for Seen, left for later" },
        // Its agent retired or replaced it while it was open here (#1549), or it was seen
        // somewhere else.
        "gone": stand.notice(state, id),
    })
}

/// `place` changes with each new ask, for `seq`.
pub(super) fn ask(
    state: &ChatState,
    context: &ChatContext,
    row: &Value,
    place: usize,
    stand: &Stand,
) -> Value {
    let key = text(row, "key");
    // Its page was retired or replaced while it was open here (#1549): it stays until Next,
    // and the row's own Snooze and Dismiss have nothing left to act on.
    let gone = !matches!(stand, Stand::Open);
    let page_id = text(&row["open"]["page"], "pageId");
    let next = |how: &str| json!({ "label": "Next", "command": { "type": "inboxCatchUp", "op": "pass", "key": key, "how": how } });
    let (later, restore) = match stand {
        Stand::Open => (
            json!({ "label": "Later", "command": { "type": "inboxCatchUp", "op": "askLater", "key": key } }),
            Value::Null,
        ),
        Stand::TakenBack => (next("dismissed"), Value::Null),
        Stand::Elsewhere => (next("answered"), Value::Null),
        Stand::Done { restore, .. } => (
            json!({ "label": "Back", "command": { "type": "inboxCatchUp", "op": "back" } }),
            restore.clone(),
        ),
    };
    let answers = answers::of(state, context, row);
    let approval = answers.approval;
    // One whose only answer is Done asks for a step, not a question.
    let only_done = answers
        .list
        .as_array()
        .is_some_and(|list| matches!(list.as_slice(), [only] if text(only, "label") == "Done"));
    let asked = if is_suggestion(row) {
        why::Item::Suggestion
    } else if only_done {
        why::Item::ToDo
    } else {
        why::Item::Ask
    };
    // An approval shown inside says what it asks by itself, so its row's words stay off.
    let mut shown = row.clone();
    if approval.is_object() {
        shown["detail"] = json!([]);
        shown["preview"] = json!("");
    }
    if matches!(stand, Stand::Done { .. }) {
        shown["buttons"] = json!([]);
        shown["reply"] = Value::Null;
        shown["needs"] = json!(false);
    }
    json!({
        "key": key,
        "title": if approval.is_object() { approval["title"].clone() } else { row["title"].clone() },
        // What opens it full size: a page opens as itself (`open`), any other ask in the
        // Inbox's own ask panel (`panel`, the dock row's key). `seq` changes with each new ask and
        // with what an approval asks, so a renderer opens each one once.
        "open": row["open"],
        "panel": if row["open"]["page"]["url"].is_string() { Value::Null } else { json!(key) },
        "seq": format!("{place}:{key}:{}", text(row, "card")),
        "why": why::asked(state, row),
        "from": why::on_card(state, row, text(&approval, "threadTitle"), asked),
        // Its answers, numbered, for the list right above the bar; `null` for one that is
        // answered in its own content (a page, a form, a pick of several).
        "answers": if gone { Value::Null } else { answers.list },
        // The box of a suggestion's Comment + queue, which stands before Queue it (`suggestion_queue::in_card_order`).
        "comment": if gone { Value::Null } else { row["comment"].clone() },
        // What a thread asks to be allowed, as its card in the chat says it; its answers are
        // `answers`.
        "approval": approval,
        "openLabel": "Pop out",
        "later": later,
        // Where Seen is on what finished, on a done one that can be open again.
        "restore": match stand {
            Stand::Done { label, hint, .. } if restore.is_object() => {
                json!({ "label": label, "hint": hint, "command": restore })
            }
            _ => Value::Null,
        },
        "stop": { "label": "Stop", "command": { "type": "inboxCatchUp", "op": "close" } },
        "gone": stand.notice(state, page_id),
        // The bar's Snooze lengths and Dismiss, each noted by the run first.
        "snooze": if gone { Value::Null } else { settling(key, "snoozed", super::super::row_snooze::choices(row)) },
        "dismiss": if row["dismiss"].is_object() && !gone {
            json!({
                "label": row["dismissLabel"].as_str().filter(|label| !label.is_empty()).unwrap_or("Dismiss"),
                "command": { "type": "inboxCatchUp", "op": "settle", "key": key, "how": "dismissed", "command": row["dismiss"] },
            })
        } else {
            Value::Null
        },
        // The Inbox row itself, so an ask that is not a page draws inside the card: its
        // details and its answer buttons.
        "row": shown,
    })
}
