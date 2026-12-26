//! One notice of the Inbox on its own: its row opens the card Catch up has for it, floating over the
//! app, with no list, no Later and nothing after it. Closing it answers nothing and the row stays;
//! once it is answered, here or anywhere else, the card goes with its row.
//! SEE-ALSO: extras/notice_rows.rs (the rows, and the user's decision).

use serde_json::{json, Value};

use super::{answers, ask_rows, cards, held, inbox, text, CatchUpState, Now};
use crate::effect::Effect;
use crate::state::{ChatContext, ChatState};

/// Opens the notice whose row is `key`. In an open Catch up it is the run's next card instead.
pub(super) fn open(state: &mut ChatState, context: &ChatContext, key: &str) -> Vec<Effect> {
    let run = &state.extras.panels.inbox_catch_up;
    if run.open && !run.solo && run.rows.iter().any(|(known, _)| known == key) {
        let params = json!({ "op": "jump", "id": key });
        return super::handle(
            state,
            context,
            params.as_object().unwrap_or(&Default::default()),
        );
    }
    let (rows, _) = inbox(state, context);
    let Some(row) = (ask_rows(&rows).into_iter())
        .find(|row| text(row, "key") == key)
        .cloned()
    else {
        return Vec::new();
    };
    let effects = held::flush(state, context);
    let before = std::mem::take(&mut state.extras.panels.inbox_catch_up);
    state.extras.panels.inbox_catch_up = CatchUpState {
        open: true,
        solo: true,
        asks: vec![key.to_string()],
        rows: vec![(key.to_string(), row)],
        hears_pages: before.hears_pages,
        sent: before.sent,
        hold_requests: before.hold_requests,
        cancels: before.cancels,
        ..CatchUpState::default()
    };
    state.core.request_publish();
    effects
}

/// The open notice as the renderers draw it: a run's `ask` card marked `solo`, `null` once its row
/// left.
pub(super) fn value(state: &ChatState, context: &ChatContext, now: &Now) -> Value {
    let Some(row) = now.ask().filter(|_| !now.gone) else {
        return Value::Null;
    };
    let mut ask = cards::ask(state, context, row, 1, &cards::Stand::Open);
    ask["later"] = Value::Null;
    ask["why"] = Value::Null;
    json!({
        "solo": true,
        "phase": "ask",
        "title": "Inbox",
        "counts": "",
        "close": { "type": "inboxCatchUp", "op": "close" },
        "progress": [],
        "undo": Value::Null,
        "done": Value::Null,
        "list": [],
        "queue": [],
        "queueMore": 0,
        "toCome": 0,
        "statusesSplit": 0,
        "part": Value::Null,
        "ask": ask,
    })
}

/// Closes the card when its row left the Inbox or asks something else now. Answers whether it did.
pub(super) fn close_when_over(state: &mut ChatState, rows: &[Value]) -> bool {
    let run = &mut state.extras.panels.inbox_catch_up;
    let Some((key, opened)) = run.rows.first() else {
        return false;
    };
    let same = ask_rows(rows).into_iter().any(|row| {
        text(row, "key") == key && answers::approval_id(row) == answers::approval_id(opened)
    });
    if same {
        return false;
    }
    let before = std::mem::take(run);
    *run = CatchUpState {
        sent: before.sent,
        hold_requests: before.hold_requests,
        cancels: before.cancels,
        ..CatchUpState::default()
    };
    true
}
