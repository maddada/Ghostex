//! What changes in the Inbox while Catch up is open: what comes in joins the run, and the card the
//! reader is on stays.
//!
//! CDXC:Coordinators 2026-12-26 DECISION: User (W1083): "When I'm in catchup and new inbox items
//! come in, please show them in their correct spot. Don't keep them hidden from me until I close it
//! and have to reopen it again. The only thing is, we need to add them to the top of the list of the
//! particular thing that they are a part of. When I go through everything, I go back to them in case
//! I didn't see them or whatever. They need to be at the top, actually, of their own category because
//! they are the newest, right?" So a new item stands first in its section, the run still goes on
//! below where the reader is (W1067), and at the end of the list it goes to the ones that came in
//! above and were never on screen, before it says all caught up; a finished run shows a new one too.
//! What was answered or closed somewhere else leaves the list quietly, but the card on screen stays,
//! saying so, until the reader moves on.
//! SEE-ALSO: packages/gx-core/src/inbox_run.rs (the full Inbox's run follows the same order).

use serde_json::Value;

use super::{answers, ask_rows, caught_up_statuses, now, retired_ids, status_id, text};
use crate::state::ChatState;

/// Takes in the Inbox as this publish built it (`dock`): new items join the run, and the card on
/// screen is noted. Answers whether the run has more in it than the document says.
pub(crate) fn take_in(state: &mut ChatState, dock: &Value) -> bool {
    if !state.extras.panels.inbox_catch_up.open {
        return false;
    }
    let (rows, statuses) = &super::rows_of(dock);
    if state.extras.panels.inbox_catch_up.solo {
        return super::solo::close_when_over(state, rows);
    }
    let retired = retired_ids(state);
    let run = &mut state.extras.panels.inbox_catch_up;
    let back = run.back;
    keep_rows(run, statuses);
    // Before anything joins: the new ones would stand above a card that is still at the top.
    note_card(run, rows, statuses, &retired);
    let joined = join(run, rows, statuses);
    if joined {
        note_card(run, rows, statuses, &retired);
    }
    joined || run.back != back
}

/// Keeps each status as the Inbox has it now, until something is done with it: an agent can move
/// one from Finished to Review, and it stays in the section it was last seen in.
fn keep_rows(run: &mut super::CatchUpState, statuses: &[Value]) {
    for row in statuses {
        let id = status_id(row);
        if run.is_done(id) || super::is_suggestion(row) {
            continue;
        }
        let own = (run.rows.iter_mut()).find(|(known, own)| known == id && own != row);
        if let Some((_, own)) = own {
            own.clone_from(row);
        }
    }
}

/// Holds the run at the card on screen, which is not new any more.
fn note_card(
    run: &mut super::CatchUpState,
    rows: &[Value],
    statuses: &[Value],
    retired: &std::collections::BTreeSet<String>,
) {
    // Behind a done one that is being looked at, the card is not on screen.
    if run.looking.is_some() {
        return;
    }
    let current = now(run, rows, statuses, retired)
        .current
        .map(str::to_string);
    if let Some(current) = &current {
        let order = super::in_order(run, statuses);
        let place = |id: &str| order.iter().position(|known| *known == id);
        let went_up = run.fresh.contains(current)
            && (run.at.as_deref()).is_some_and(|at| place(current) < place(at));
        run.back |= went_up;
        run.fresh.retain(|id| id != current);
        run.at = Some(current.clone());
    }
    if run.on != current {
        run.on = current;
        run.acted = false;
    }
}

/// Puts what the run does not have yet first in its lists; the sections keep their order.
fn join(run: &mut super::CatchUpState, rows: &[Value], statuses: &[Value]) -> bool {
    let part = run.part;
    let asks: Vec<&Value> = ask_rows(rows)
        .into_iter()
        // Only what the open one goes through: what finished has a Catch up of its own.
        .filter(|row| part.takes_ask(row))
        .filter(|row| match super::started_row(run, text(row, "key")) {
            None => true,
            // The next approval of a thread that already had one answered here.
            Some(before) => {
                run.settled_as(text(row, "key")).is_some()
                    && !text(row, "card").is_empty()
                    && answers::approval_id(before) != answers::approval_id(row)
            }
        })
        .collect();
    let new_statuses: Vec<Value> = caught_up_statuses(statuses)
        .into_iter()
        .filter(|row| part.takes_status(row))
        .filter(|row| super::started_row(run, status_id(row)).is_none())
        .collect();
    if asks.is_empty() && new_statuses.is_empty() {
        return false;
    }
    let new_asks: Vec<(String, Value)> = asks
        .into_iter()
        .map(|row| (text(row, "key").to_string(), row.clone()))
        .collect();
    // A chat's next approval takes the row of the one before to the top. A reader who stands there, at
    // the end of the list, comes up with it, and must not go through the whole list again after it.
    run.back |= new_asks.iter().any(|(key, _)| run.at.as_ref() == Some(key));
    for (key, _) in &new_asks {
        run.rows.retain(|(known, _)| known != key);
        run.asks.retain(|known| known != key);
        run.settled.retain(|(known, _)| known != key);
    }
    let came = |id: &str| id.to_string();
    run.fresh.extend(new_asks.iter().map(|(key, _)| came(key)));
    run.fresh
        .extend(new_statuses.iter().map(|row| came(status_id(row))));
    run.asks
        .splice(0..0, new_asks.iter().map(|(key, _)| came(key)));
    run.statuses.splice(
        0..0,
        (new_statuses.iter()).map(|row| (came(status_id(row)), text(row, "thread").to_string())),
    );
    let new_statuses = (new_statuses.into_iter()).map(|row| (status_id(&row).to_string(), row));
    run.rows
        .splice(0..0, new_asks.into_iter().chain(new_statuses));
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::ChatContext;
    use serde_json::json;

    /// `pings` by key, and statuses as (id, whether it is for review).
    fn dock(pings: &[(&str, &str)], statuses: &[(&str, bool)]) -> Value {
        let pings = (pings.iter())
            .map(|(key, card)| json!({ "key": key, "card": card, "kind": "approval" }));
        let statuses = statuses.iter().map(|(id, review)| {
            let review = if *review { json!({}) } else { Value::Null };
            json!({ "key": id, "kind": "status", "review": review })
        });
        json!({
            "rows": pings.collect::<Vec<_>>(),
            "statuses": { "rows": statuses.collect::<Vec<_>>() },
        })
    }

    fn opened(dock: &Value) -> ChatState {
        let mut state = ChatState::default();
        state.extras.panels.inbox_catch_up.open = true;
        take_in(&mut state, dock);
        state.extras.panels.inbox_catch_up.fresh.clear();
        state
    }

    fn press(state: &mut ChatState, op: &str, id: &str) {
        let params = json!({ "op": op, "id": id, "key": id });
        super::super::handle(state, &ChatContext::default(), params.as_object().unwrap());
    }

    fn on(state: &ChatState) -> Option<&str> {
        state.extras.panels.inbox_catch_up.on.as_deref()
    }

    /// The user, 2026-12-31: "ALWAYS take me to the next one after it in the sidebar order and we
    /// don't go back to the start". The full Inbox has the same in gx-core `catch_up_next_one.rs`.
    #[test]
    fn a_chats_next_approval_does_not_start_the_list_again() {
        let mut state = opened(&dock(&[("a", ""), ("b", ""), ("chat", "1")], &[]));
        press(&mut state, "jump", "chat");
        take_in(
            &mut state,
            &dock(&[("a", ""), ("b", ""), ("chat", "1")], &[]),
        );
        press(&mut state, "pass", "chat");
        take_in(&mut state, &dock(&[("a", ""), ("b", "")], &[]));
        assert_eq!(on(&state), None, "the end of the list");
        let again = dock(&[("chat", "2"), ("a", ""), ("b", "")], &[]);
        take_in(&mut state, &again);
        assert_eq!(on(&state), Some("chat"));
        press(&mut state, "pass", "chat");
        take_in(&mut state, &dock(&[("a", ""), ("b", "")], &[]));
        assert_eq!(on(&state), None, "a and b were passed over and wait");
    }

    #[test]
    fn an_item_that_changed_its_section_is_left_downwards() {
        let mut state = opened(&dock(&[], &[("b", true), ("a", true), ("c", false)]));
        let moved = dock(&[], &[("a", true), ("b", false), ("c", false)]);
        take_in(&mut state, &moved);
        press(&mut state, "jump", "b");
        take_in(&mut state, &moved);
        press(&mut state, "pass", "b");
        take_in(&mut state, &dock(&[], &[("a", true), ("c", false)]));
        assert_eq!(on(&state), Some("c"));
    }

    #[test]
    fn it_goes_past_a_folded_section_and_keeps_the_card_of_one() {
        let all = dock(&[("a", ""), ("b", "")], &[("r", true), ("f", false)]);
        let mut state = opened(&all);
        let fold = |state: &mut ChatState, section: &str| {
            let params = json!({ "op": "fold", "section": section });
            let context = ChatContext::default();
            super::super::handle(state, &context, params.as_object().unwrap());
        };
        fold(&mut state, "review");
        fold(&mut state, "pings");
        take_in(&mut state, &all);
        assert_eq!(on(&state), Some("a"), "the card on screen stays");
        press(&mut state, "pass", "a");
        let left = dock(&[("b", "")], &[("r", true), ("f", false)]);
        take_in(&mut state, &left);
        assert_eq!(on(&state), Some("f"));
        press(&mut state, "pass", "f");
        take_in(&mut state, &left);
        assert_eq!(on(&state), None, "the end says what waits folded");
    }
}
