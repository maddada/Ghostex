//! A done item opened again from the list, and Restore.
//!
//! CDXC:Coordinators 2026-12-26 DECISION:
//! User, of the done rows in the list beside the open item: "I'm not able to re click on one of these in order to restore it. … I should see a button to restore them. And if I click on them, it doesn't restore, it just shows them, okay?" A click opens the item as it was, saying what was done with it, and it stays done. Restore, on the row and where Seen was on its card, takes the way back that Recent's Mark as unread takes. What has no way back opens without Restore and says why.
//! SEE-ALSO: packages/gx-core/src/inbox_run.rs keeps the same for the Inbox of every project.

use serde_json::{json, Value};

use super::super::inbox_hints;
use super::cards::{self, Stand};
use super::{held, started_row, text, CatchUpState, Now, Took};
use crate::effect::Effect;
use crate::state::{ChatContext, ChatState};

/// What this chat has behind it: Recent's rows and the snoozed ones, as the dock lists them.
pub struct Past<'a> {
    pub recent: &'a [Value],
    pub snoozed: &'a [Value],
}

impl<'a> Past<'a> {
    /// Recent's row of the item `id` of a run (a page's id, a `status-note:` or an ask's row key).
    pub(super) fn recent_of(&self, id: &str) -> Option<&'a Value> {
        self.recent.iter().find(|row| {
            let back = &row["markUnread"];
            let names = |field: &str, id: &str| text(back, field).eq_ignore_ascii_case(id);
            match super::note_status_id(id) {
                Some(note) => names("statusId", note),
                None => {
                    let key = text(row, "key");
                    let of = |before: &str| {
                        (key.strip_prefix(before)).is_some_and(|own| own.eq_ignore_ascii_case(id))
                    };
                    names("pageId", id)
                        || of("answered:")
                        || of("answered:status:")
                        || of("dismissed:")
                }
            }
        })
    }

    /// The command that makes `id` open again: Recent's Mark as unread, or the end of a snooze.
    /// `None` for what has reached its agent: an answer, an approval.
    pub(super) fn way_back(&self, id: &str) -> Option<Value> {
        let snoozed = self.snoozed.iter().find(|row| {
            let names = |field: &str| text(row, field).eq_ignore_ascii_case(id);
            names("key") || names("pageId")
        });
        if let Some(row) = snoozed {
            return Some(row["unsnooze"].clone()).filter(Value::is_object);
        }
        reopens(self.recent_of(id)?)
    }
}

/// The command that makes the Recent row open again, for its Restore: none for an answer or an
/// approval, which has reached its agent.
pub(in crate::extras) fn reopens(row: &Value) -> Option<Value> {
    let back = &row["markUnread"];
    let settled = text(row, "settledWord");
    let answered = if back["todoTag"].is_string() {
        settled != "Dismissed"
    } else {
        settled == "Answered"
    };
    (back.is_object() && !answered && row["outcome"] != "Approved").then(|| back.clone())
}

/// The done item on the card, if one was opened again and is still done.
pub(super) fn on<'a>(run: &'a CatchUpState, now: &Now) -> Option<&'a str> {
    let id = run.looking.as_deref()?;
    (started_row(run, id).is_some() && !now.left.contains(&id)).then_some(id)
}

/// Whether, and how, the done item `id` can be open again. One kept for later only leaves that
/// list (`null`).
fn way_back_of(run: &CatchUpState, id: &str, state: &str, past: &Past) -> Option<Value> {
    if state == "later" {
        return Some(Value::Null);
    }
    // An answer that still waits has the notice's Undo.
    let sent = run.settled_as(id) == Some("answered")
        || run.held.as_ref().is_some_and(|held| held.item == id);
    if sent || is_approved(run, id) {
        return None;
    }
    past.way_back(id)
}

fn is_approved(run: &CatchUpState, id: &str) -> bool {
    run.read.iter().any(|(read, _)| read == id)
        && started_row(run, id).is_some_and(super::super::inbox_review::is_review)
}

fn restore_command(id: &str) -> Value {
    json!({ "type": "inboxCatchUp", "op": "restore", "id": id })
}

/// What a done row of the list does: a click opens it (`command`), and `restore` is the button it
/// shows under the pointer, or `stays` why there is none.
pub(super) fn offer(item: &mut Value, run: &CatchUpState, id: &str, state: &str, past: &Past) {
    // One kept for later is still in the Inbox, so it opens as it is.
    let op = if state == "later" { "jump" } else { "look" };
    item["command"] = json!({ "type": "inboxCatchUp", "op": op, "id": id });
    let back = way_back_of(run, id, state, past).is_some();
    item["restore"] = if back {
        json!({ "label": "Restore", "hint": inbox_hints::RESTORE, "command": restore_command(id) })
    } else {
        Value::Null
    };
    item["stays"] = if back {
        Value::Null
    } else {
        json!(why_not(run, id))
    };
}

fn why_not(run: &CatchUpState, id: &str) -> &'static str {
    if is_approved(run, id) {
        inbox_hints::STAYS_APPROVED
    } else if run.settled_as(id) == Some("answered") {
        inbox_hints::STAYS_ANSWERED
    } else {
        inbox_hints::STAYS_CLOSED
    }
}

/// Draws the done item `id` instead of the run's own card.
pub(super) fn draw(
    out: &mut Value,
    state: &ChatState,
    context: &ChatContext,
    run: &CatchUpState,
    id: &str,
    past: &Past,
) {
    let Some(row) = started_row(run, id) else {
        return;
    };
    let status = run.statuses.iter().any(|(known, _)| known == id);
    let how = match run.settled_as(id) {
        Some(how) => how,
        None if run.read.iter().any(|(read, _)| read == id) => "read",
        None if status => "read",
        None => "answered",
    };
    let recent = past.recent_of(id);
    let label = match how {
        "read" if is_approved(run, id) => "Approved",
        "read" => "Seen",
        "snoozed" => "Snoozed",
        "dismissed" => "Dismissed",
        _ => match recent.map(|row| text(row, "settledWord")) {
            Some("Dismissed") => "Dismissed",
            _ => "Answered",
        },
    };
    let answer = (label == "Answered")
        .then(|| {
            let own = recent.map(|row| text(row, "outcome")).unwrap_or_default();
            let sent = (run.steps.iter())
                .find(|step| step.took == Took::Held && step.ids.iter().any(|known| known == id))
                .and_then(|step| step.what.strip_prefix("Sent: "));
            if own.is_empty() {
                sent.unwrap_or_default()
            } else {
                own
            }
        })
        .unwrap_or_default();
    let back = way_back_of(run, id, how, past).is_some();
    let mut words: Vec<String> = Vec::new();
    if !answer.is_empty() {
        words.push(format!("Your answer: {answer}."));
    }
    if !back {
        words.push(why_not(run, id).to_string());
    } else if words.is_empty() {
        words.push(inbox_hints::DONE.to_string());
    }
    let stand = Stand::Done {
        notice: json!({
            "label": label,
            "line": words.join(" "),
            "newest": Value::Null,
            // One button is all the bar has then, as for one that was answered somewhere else.
            "elsewhere": !back,
        }),
        restore: if back {
            restore_command(id)
        } else {
            Value::Null
        },
    };
    if status {
        out["phase"] = json!("status");
        out["card"] = cards::status(state, run, id, row, &stand);
    } else {
        out["phase"] = json!("ask");
        out["ask"] = cards::ask(state, context, row, 0, &stand);
    }
    out["looking"] = json!(true);
}

pub(super) fn look(state: &mut ChatState, id: String) {
    let run = &mut state.extras.panels.inbox_catch_up;
    if started_row(run, &id).is_some() {
        run.looking = Some(id);
    }
}

pub(super) fn take_out_of_later(run: &mut CatchUpState, id: &str) {
    run.later.retain(|known| known != id);
    run.kept.retain(|known| known != id);
    run.kept_rows.retain(|row| text(row, "id") != id);
}

/// Makes the done item `id` open again, back in its place in the list. The card moves only when it
/// is the one being looked at.
pub(super) fn restore(state: &mut ChatState, context: &ChatContext, id: &str) -> Vec<Effect> {
    let dock = super::super::work_cards::dock(state, context);
    let list = |name: &str| dock[name].as_array().cloned().unwrap_or_default();
    let (recent, snoozed) = (list("recent"), list("snoozed"));
    let past = Past {
        recent: &recent,
        snoozed: &snoozed,
    };
    let run = &mut state.extras.panels.inbox_catch_up;
    let later = run.later.iter().chain(&run.kept).any(|known| known == id);
    let command = past.way_back(id);
    if started_row(run, id).is_none() || is_approved(run, id) || !(later || command.is_some()) {
        return Vec::new();
    }
    if run.looking.as_deref() == Some(id) {
        run.looking = None;
        run.at = Some(id.to_string());
        run.back = false;
    }
    take_out_of_later(run, id);
    run.read.retain(|(known, _)| known != id);
    run.settled.retain(|(known, _)| known != id);
    // Undo has nothing left to take back of it.
    for step in &mut run.steps {
        step.ids.retain(|known| known != id);
    }
    run.steps.retain(|step| !step.ids.is_empty());
    let action = (command.filter(|_| !later))
        .and_then(|command| serde_json::from_value::<crate::action::UserAction>(command).ok());
    match action {
        Some(action) => held::run_now(state, &action, context),
        None => Vec::new(),
    }
}
