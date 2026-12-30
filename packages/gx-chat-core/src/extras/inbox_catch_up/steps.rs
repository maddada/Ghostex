//! What was done in the open run, newest last: the notice in its corner names the newest, and Undo
//! goes back through them one by one.
//!
//! CDXC:Coordinators 2026-12-26 DECISION:
//! User, of the line over the card's buttons that said what the last press did: "I want it to look like the one we have in the rest of the app, but it should be always there. Shouldn't go away, basically, so I can undo." The newest step stays named as long as the run is open, and after an Undo the one before it is, while that one can still be taken back. An answer or an approval that went out keeps its line without Undo.
//! SEE-ALSO: packages/gx-core/src/inbox_run.rs keeps the same for the Inbox of every project.

use serde_json::{json, Value};

use crate::state::{ChatContext, ChatState};

use super::super::page_menu::{self, PageAnswer};
use super::{Past, Took};

const TIMER: &str = "extras.catchUpApproved";

/// One step of the run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    pub took: Took,
    /// The items it was about: page ids, note keys or an ask's key. A page's own id for answers
    /// taken back, which no item has.
    pub ids: Vec<String>,
    /// "Read".
    pub what: String,
    /// "Release notes"; "" for several at once.
    pub title: String,
    /// The approval it sent, for its Undo (`inbox_review`); "" for none.
    pub approval: String,
    /// The item that was on the card, which Undo goes back to.
    pub from: Option<String>,
    /// What had come in and was not on screen yet (`arrivals`), and whether only that came next.
    pub fresh: Vec<String>,
    pub back: bool,
    /// Until when it can be taken back; `None` for as long as the run is open.
    pub until_ms: Option<i64>,
    /// How long that was when it was done, for the countdown on its Undo.
    pub wait_ms: i64,
}

impl Step {
    /// A step that can be taken back as long as the run is open.
    pub(super) fn new(took: Took, ids: Vec<String>, what: &str, title: &str) -> Self {
        Self {
            took,
            ids,
            what: what.to_string(),
            title: title.to_string(),
            approval: String::new(),
            from: None,
            fresh: Vec::new(),
            back: false,
            until_ms: None,
            wait_ms: 0,
        }
    }

    pub(super) fn from(mut self, on: Option<String>) -> Self {
        self.from = on;
        self
    }

    /// An item that was snoozed or dismissed for real, which its Undo brings back.
    pub(super) fn is_out(&self) -> bool {
        self.took == Took::Held && self.until_ms.is_none()
    }

    fn can_undo(&self, now_ms: i64) -> bool {
        self.until_ms.is_none_or(|until| now_ms < until)
    }

    /// Whether every item of it was snoozed or dismissed, which can still be brought back after its
    /// answer went out.
    fn closed(&self, settled: &[(String, String)]) -> bool {
        self.ids.iter().all(|id| {
            settled
                .iter()
                .any(|(known, how)| known == id && matches!(&**how, "snoozed" | "dismissed"))
        })
    }
}

/// Whether the newest step took several items at once.
pub(super) fn took_many(steps: &[Step]) -> bool {
    steps.last().is_some_and(|step| step.ids.len() > 1)
}

/// The run's steps without the newest ones that are over: answers taken back that were sent again
/// or put back since.
pub(super) fn standing(state: &ChatState) -> &[Step] {
    let steps = &state.extras.panels.inbox_catch_up.steps;
    let over = (steps.iter().rev())
        .take_while(|step| {
            step.took == Took::TakenBack
                && (step.ids.iter())
                    .all(|id| page_menu::answer_of(state, id) != PageAnswer::TakenBack)
        })
        .count();
    &steps[..steps.len() - over]
}

/// Notes `step`, and has the notice drawn again when its Undo is over.
pub(super) fn note(state: &mut ChatState, context: &ChatContext, mut step: Step) {
    if !step.approval.is_empty() {
        step.until_ms = Some(context.now_millis() + super::super::inbox_review::undo_ms(context));
    }
    let run = &state.extras.panels.inbox_catch_up;
    step.wait_ms = (step.until_ms).map_or(0, |until| until - context.now_millis());
    step.fresh = run.fresh.clone();
    step.back = run.back;
    state.extras.panels.inbox_catch_up.steps.push(step);
    watch(state, context);
}

/// The clock of the newest step, when it is an approval: an answer has its own (`held`).
fn watch(state: &mut ChatState, context: &ChatContext) {
    let newest = state.extras.panels.inbox_catch_up.steps.last();
    let left = newest
        .filter(|step| step.took != Took::Held)
        .and_then(|step| step.until_ms)
        .map(|until| until - context.now_millis());
    match left {
        Some(left) if left > 0 => state.core.timers.arm(TIMER, context.now_ms, left as f64),
        _ => {
            state.core.timers.cancel(TIMER);
        }
    }
}

pub(super) fn tick(state: &mut ChatState) {
    if state.core.timer_fired(TIMER) {
        state.core.request_publish();
    }
}

/// The answer to `item` that waited out its Undo is on its way. A snoozed or dismissed item can still be
/// brought back, as Restore on its row does (`looking`).
pub(super) fn went_out(state: &mut ChatState, item: &str) {
    let run = &mut state.extras.panels.inbox_catch_up;
    for step in &mut run.steps {
        if step.took == Took::Held
            && step.until_ms.is_some()
            && step.ids.iter().any(|id| id == item)
        {
            step.until_ms = (!step.closed(&run.settled)).then_some(0);
        }
    }
}

/// `item`'s answer was refused and it is the run's again, so nothing was done.
pub(super) fn forget(state: &mut ChatState, item: &str) {
    (state.extras.panels.inbox_catch_up.steps)
        .retain(|step| step.took != Took::Held || step.ids.iter().all(|id| id != item));
}

/// Takes the newest step off, when it can still be taken back. The one before it is offered next;
/// when that one is past taking back, nothing is.
pub(super) fn take(state: &mut ChatState, context: &ChatContext) -> Option<Step> {
    let now_ms = context.now_millis();
    let steps = &mut state.extras.panels.inbox_catch_up.steps;
    let step = steps.pop_if(|step| step.can_undo(now_ms))?;
    if steps.last().is_some_and(|before| !before.can_undo(now_ms)) {
        steps.clear();
    }
    watch(state, context);
    Some(step)
}

/// `(undo, done)` of the run's document. `done` is the notice: `{what, title, undo}`, its `undo`
/// `null` once the step went out, and with `undoUntilMs` and `undoWaitMs` when that runs out: until
/// when, and how long that was. `undo` is `{label, command}` for a renderer that only draws what
/// can be taken back. `typed` is the row it answered and the words, which a renderer puts back in
/// its Reply box.
pub(super) fn values(
    steps: &[Step],
    settled: &[(String, String)],
    typed: Option<(&str, (String, Option<String>))>,
    past: &Past,
    now_ms: i64,
) -> (Value, Value) {
    let Some(step) = steps.last() else {
        return (Value::Null, Value::Null);
    };
    let comes_back = !step.is_out() || step.ids.iter().all(|id| past.way_back(id).is_some());
    let command = if step.can_undo(now_ms) && comes_back {
        let mut command = json!({ "type": "inboxCatchUp", "op": "undo" });
        if let Some((row, (words, draft))) = typed {
            command["row"] = json!(row);
            command["typed"] = json!(words);
            command["draft"] = json!(draft);
        }
        command
    } else {
        Value::Null
    };
    let undo = if command.is_null() {
        Value::Null
    } else {
        let label = match step.title.as_str() {
            "" => step.what.clone(),
            title => format!("{} \u{b7} {title}", step.what),
        };
        json!({ "label": label, "command": command })
    };
    let runs_out = (step.until_ms)
        .filter(|_| !command.is_null() && !(step.took == Took::Held && step.closed(settled)));
    let mut done = json!({ "what": step.what, "title": step.title, "undo": command });
    if let Some(until_ms) = runs_out {
        done["undoUntilMs"] = json!(until_ms);
        done["undoWaitMs"] = json!(step.wait_ms);
    }
    (undo, done)
}
