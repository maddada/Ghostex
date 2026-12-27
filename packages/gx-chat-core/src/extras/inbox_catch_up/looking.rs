//! A done item opened again from the list, and Restore.
//!
//! CDXC:Coordinators 2026-12-26 DECISION:
//! User, of the done rows in the list beside the open item: "I'm not able to re click on one of these in order to restore it. … I should see a button to restore them. And if I click on them, it doesn't restore, it just shows them, okay?" A click opens the item as it was, saying what was done with it, and it stays done. Restore, on the row and where Seen was on its card, takes the way back that Recent's Mark as unread takes. What has no way back opens without Restore and says why.
//! SEE-ALSO: packages/gx-core/src/inbox_run.rs keeps the same for the Inbox of every project.

use serde_json::{json, Value};

use super::super::{inbox_hints, page_menu};
use super::cards::{self, Stand};
use super::steps::Step;
use super::{held, started_row, text, CatchUpState, Now, Took};
use crate::effect::Effect;
use crate::state::{ChatContext, ChatState};

/// What this chat has behind it: Recent's rows, the snoozed ones and the suggestions in the queue,
/// as the dock lists them.
pub struct Past<'a> {
    pub recent: &'a [Value],
    pub snoozed: &'a [Value],
    pub queued: &'a [Value],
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
                    // The dock's row of a page or a form is `dock-questions:<id>`, Recent's
                    // `answered:questions:<id>` or `dismissed:questions:<id>`.
                    let asker = id.strip_prefix("dock-questions:");
                    let key = text(row, "key");
                    let of = |before: &str, id: &str| {
                        (key.strip_prefix(before)).is_some_and(|own| own.eq_ignore_ascii_case(id))
                    };
                    names("pageId", asker.unwrap_or(id))
                        || of("answered:", id)
                        || of("answered:status:", id)
                        || of("dismissed:", id)
                        || asker.is_some_and(|id| {
                            of("answered:questions:", id) || of("dismissed:questions:", id)
                        })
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
        if let Some(command) = self.unqueue(id) {
            return Some(command);
        }
        reopens(self.recent_of(id)?)
    }

    /// The command that takes the suggestion `id` out of the queue, which has not gone out yet.
    fn unqueue(&self, id: &str) -> Option<Value> {
        let row = (self.queued.iter()).find(|row| text(row, "id").eq_ignore_ascii_case(id))?;
        Some(row["takeBack"]["command"].clone())
    }

    /// The command that takes the reader's answer to the page `id` back (`page_menu`).
    pub(super) fn take_back(&self, id: &str) -> Option<Value> {
        page_menu::take_back_command(self.recent_of(id)?)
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
    if run.held.as_ref().is_some_and(|held| held.item == id) || is_approved(run, id) {
        return None;
    }
    if let Some(command) = past.take_back(id).or_else(|| past.unqueue(id)) {
        return Some(command);
    }
    if run.settled_as(id) == Some("answered") {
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
    let back = way_back_of(run, id, state, past);
    // Recent's row of it, whose menu a page has here too.
    item["recentKey"] = (past.recent_of(id)).map_or(Value::Null, |row| row["key"].clone());
    item["restore"] = match &back {
        Some(back) => json!({
            "label": inbox_hints::restore_label(back),
            "hint": inbox_hints::restore_hint(back),
            "tip": inbox_hints::restore_tip(back),
            "command": restore_command(id),
        }),
        None => Value::Null,
    };
    item["stays"] = if back.is_some() {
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
    let back = way_back_of(run, id, how, past);
    let takes_back = back.as_ref().is_some_and(inbox_hints::takes_back);
    let line = if takes_back {
        inbox_hints::ANSWERED_PAGE.to_string()
    } else if back.is_some() {
        inbox_hints::DONE.to_string()
    } else if label == "Answered" {
        inbox_hints::stays_answered(answer)
    } else {
        why_not(run, id).to_string()
    };
    let stand = Stand::Done {
        notice: json!({
            "label": label,
            "line": line,
            "newest": Value::Null,
            // One button is all the bar has then, as for one that was answered somewhere else.
            "elsewhere": back.is_none(),
        }),
        label: back.as_ref().map_or("", inbox_hints::restore_label),
        hint: back.as_ref().map_or("", inbox_hints::restore_hint),
        restore: if back.is_some() {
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

/// The run's own side of an item that is open again.
fn open_again(run: &mut CatchUpState, id: &str) {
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
}

/// The run's items that are the page `page_id`.
fn of_page<'a>(run: &'a CatchUpState, page_id: &'a str) -> impl Iterator<Item = &'a String> {
    (run.rows.iter())
        .filter(move |(_, row)| text(&row["open"]["page"], "pageId").eq_ignore_ascii_case(page_id))
        .map(|(id, _)| id)
}

/// The reader took their answers to the page `page_id` back, here or anywhere else.
pub(crate) fn reopened(run: &mut CatchUpState, page_id: &str) {
    let ids: Vec<String> = of_page(run, page_id).cloned().collect();
    for id in ids {
        open_again(run, &id);
    }
}

/// gxserver took the answers to `page_id` back from a press here: a step of the open run, with its
/// Undo. `false` when the run is closed or does not have the page.
///
/// CDXC:Coordinators 2026-12-26 WHY:
/// The app's own notice stands over the page, and a page under a notice is a still picture of
/// itself (CDXC:CefRuntime 2026-11-29): for as long as it showed, the page read as answered and
/// took no clicks. The run's notice stands beside the page.
pub(crate) fn taken_back(run: &mut CatchUpState, page_id: &str) -> bool {
    if !run.open || of_page(run, page_id).next().is_none() {
        return false;
    }
    run.steps.push(Step::new(
        Took::TakenBack,
        vec![page_id.to_string()],
        page_menu::TAKEN_BACK,
        page_menu::NOT_TOLD,
    ));
    true
}

/// Makes the done item `id` open again, back in its place in the list. The card moves only when it
/// is the one being looked at.
pub(super) fn restore(state: &mut ChatState, context: &ChatContext, id: &str) -> Vec<Effect> {
    let dock = super::super::work_cards::dock(state, context);
    let list = |name: &str| dock[name].as_array().cloned().unwrap_or_default();
    let (recent, snoozed) = (list("recent"), list("snoozed"));
    let queued = crate::extras::suggestion_queue::rows(state);
    let past = Past {
        recent: &recent,
        snoozed: &snoozed,
        queued: &queued,
    };
    // An answer goes back at gxserver first, which can refuse; the item is open again here when the
    // page says so (`reopened`).
    let run = &state.extras.panels.inbox_catch_up;
    if started_row(run, id).is_some() && run.held.as_ref().is_none_or(|held| held.item != id) {
        let action = (past.take_back(id))
            .and_then(|back| serde_json::from_value::<crate::action::UserAction>(back).ok());
        if let Some(action) = action {
            return held::run_now(state, &action, context);
        }
    }
    let run = &mut state.extras.panels.inbox_catch_up;
    let later = run.later.iter().chain(&run.kept).any(|known| known == id);
    let command = past.way_back(id);
    if started_row(run, id).is_none() || is_approved(run, id) || !(later || command.is_some()) {
        return Vec::new();
    }
    open_again(run, id);
    let action = (command.filter(|_| !later))
        .and_then(|command| serde_json::from_value::<crate::action::UserAction>(command).ok());
    match action {
        Some(action) => held::run_now(state, &action, context),
        None => Vec::new(),
    }
}
