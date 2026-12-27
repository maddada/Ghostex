//! Several selected rows dropped at once: what each of them may do alone at that place, put
//! together into one order, one list of messages and one Undo.
//!
//! CDXC:Sidebar 2026-12-27 DECISION:
//! User, of 12 selected sessions of which a drag moved one: "i tried select a bunch and drag them to sessinos elow and it didn't work". Dragging a selected row drags the whole selection. The rows land together in the order the list draws them, a row that may not go there alone stays where it is and is named with the reason, and the drop is one notice with one Undo. Dragging a row that isn't selected moves only that row.
//!
//! SEE-ALSO: packages/gx-core/src/sidebar_drag/session_drop.rs (one row),
//! apps/desktop/src/app/native_sidebar/selection_drag.rs (the drag and the drop).

use std::collections::HashSet;

use serde_json::{json, Value};

use crate::core::Core;
use crate::flow_lanes::FlowEdit;
use crate::keys::SessionKey;
use crate::sidebar_actions::{plan_sidebar_undo, sidebar_undo_title, SidebarUndoStep};
use crate::sidebar_view::{DropLanding, SessionRow, SidebarInputs, SidebarViewModel};

use super::inventory::{group_by_id, group_of_session};
use super::session_drop::{drawn_manual_rows, drawn_pinned_rows, plan_session_drop, SessionDrop};
use super::session_place::{check_session_place, SessionPlace, SessionPlaceCheck};

/// Why a selected row stays where it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectionStay {
    /// A coordinator's thread stays with its coordinator.
    Coordinator,
    /// A chat of another computer, where only this computer's may go.
    OtherComputer,
    /// Not a place for this row.
    NotHere,
}

/// What dropping a selection does.
#[derive(Clone, Debug, PartialEq)]
pub struct SelectionDrop {
    pub messages: Vec<Value>,
    pub place: Option<SessionPlace>,
    pub landing: Option<DropLanding>,
    /// The rows that move, in the list's order.
    pub moved: Vec<String>,
    /// The rows that can't go there: their titles and why.
    pub stays: Vec<(String, SelectionStay)>,
    /// Puts back everything `messages` change; the place has an Undo of its own.
    pub undo: Vec<SidebarUndoStep>,
    /// The notice's words, `None` when a place says them.
    pub says: Option<String>,
}

/// How the rows that do go there keep one order.
enum Order {
    /// Pinned rows, by the pin call's `sidebarOrder`.
    Pinned,
    /// Rows of several projects under Manual order, by the same call without a pin.
    Drawn,
    /// One project's rows, or one session group's.
    Listed(String),
    /// The section's own order.
    None,
}

/// `commands` are the drops of the selected rows, each alone, in the order the list draws the rows.
/// `None` when no row moves.
pub fn plan_selection_drop(
    core: &Core,
    inputs: &SidebarInputs,
    model: &SidebarViewModel,
    commands: &[Value],
    now_ms: u64,
) -> Option<SelectionDrop> {
    // A coordinator's threads have an order of their own under it, which only a selection of
    // nothing else changes.
    let coordinator_of = |id: &str| {
        let (_, row) = model.group_of_row(id)?;
        let parent = row.coordinator_parent.as_ref();
        parent.filter(|_| row.stays_under_coordinator())
    };
    let mut parents = commands
        .iter()
        .filter_map(|command| Some(coordinator_of(command.get("sessionId")?.as_str()?)));
    let first_parent = parents.next().flatten();
    let siblings = first_parent.is_some() && parents.all(|parent| parent == first_parent);
    let stays_under = |id: &str| !siblings && coordinator_of(id).is_some();
    let rows: Vec<(&str, &Value, Option<SessionDrop>)> = commands
        .iter()
        .filter_map(|command| {
            let id = command.get("sessionId")?.as_str()?;
            let drop = plan_session_drop(core, inputs, model, command, now_ms);
            Some((id, command, drop.filter(moves).filter(|_| !stays_under(id))))
        })
        .collect();
    let selected: HashSet<&str> = rows.iter().map(|(id, ..)| *id).collect();
    let planned = |id: &str| rows.iter().find(|(row, ..)| *row == id)?.2.as_ref();

    let order = rows
        .iter()
        .filter_map(|(id, _, drop)| Some(order_of(id, drop.as_ref()?)))
        .find(|order| !matches!(order, Order::None))
        .unwrap_or(Order::None);
    let drops = || rows.iter().filter_map(|(_, _, drop)| drop.as_ref());
    let ordered = drops().find(|drop| !matches!(order_of("", drop), Order::None));
    // Else one that has a line to show.
    let lands = || drops().find(|drop| drop.landing.is_some());
    let first = ordered.or_else(lands).or_else(|| drops().next())?;
    let section = first
        .landing
        .as_ref()
        .map(|landing| (landing.group_id.clone(), landing.section.clone()));
    let stands_there = |id: &str| {
        section.as_ref().is_some_and(|(group, section)| {
            model.view().group(group).is_some_and(|group| {
                let mut sections = group.core.sections.iter();
                sections.any(|known| {
                    known.id.as_str() == section && known.session_ids.iter().any(|row| row == id)
                })
            })
        })
    };

    let mut moved: Vec<String> = Vec::new();
    let mut left: Vec<(&str, &Value)> = Vec::new();
    for (id, command, drop) in &rows {
        match drop {
            Some(_) => moved.push(id.to_string()),
            // Next to the place already: it still takes its turn in the new order.
            None if stands_there(id) && !stays_under(id) => {
                if !matches!(order, Order::None) {
                    moved.push(id.to_string());
                }
            }
            None => left.push((id, command)),
        }
    }
    let stays = left
        .into_iter()
        .filter_map(|(id, command)| {
            let (_, row) = model.group_of_row(id)?;
            let why = why_stays(core, inputs, model, row, command, &moved)?;
            Some((row.display_title.clone(), why))
        })
        .collect();

    // A row that changes its project or its session group takes no number here.
    let block: Vec<String> = moved
        .iter()
        .filter(|id| {
            planned(id).is_none_or(|drop| {
                let joins = |message: &Value| message["type"] == "moveSessionToGroup";
                drop.place.is_none() && !drop.messages.iter().any(joins)
            })
        })
        .cloned()
        .collect();

    // The place the drop names, after a coordinator's tree took its say.
    let target = first
        .command
        .get("targetSessionId")
        .and_then(Value::as_str)
        .zip(first.command.get("position").and_then(Value::as_str));
    let group_id = first.command.get("groupId")?.as_str()?.to_string();
    let mut messages: Vec<Value> = Vec::new();
    let mut landing = first.landing.clone();
    let numbered = |drawn: Vec<(String, Option<i64>)>, pinned: bool, messages: &mut Vec<Value>| {
        let ids: Vec<String> = drawn.iter().map(|(id, _)| id.clone()).collect();
        let next = with_block(&ids, &block, target);
        for (index, id) in next.iter().enumerate() {
            let number = ((index + 1) * 1000) as i64;
            let row = model.group_of_row(id).map(|(_, row)| row);
            let is_moved = block.contains(id);
            let changes = row.is_some_and(|row| row.is_pinned != pinned || row.is_parked);
            if is_moved && row.is_some_and(|row| row.is_parked) {
                messages
                    .push(json!({"type": "setSessionParked", "sessionId": id, "parked": false}));
            }
            let saved = drawn.iter().find(|(row, _)| row == id);
            if is_moved && changes || saved.and_then(|(_, saved)| *saved) != Some(number) {
                messages.push(json!({
                    "type": "setSessionPinned",
                    "sessionId": id,
                    "pinned": pinned,
                    "sidebarOrder": number,
                }));
            }
        }
        next
    };
    let flags_of = |id: &str, messages: &mut Vec<Value>| {
        let own = planned(id).into_iter().flat_map(|drop| &drop.messages);
        messages.extend(own.filter(|message| message["sessionId"] == id).cloned());
    };
    let next = match &order {
        Order::Pinned => {
            let drawn = drawn_pinned_rows(model, &group_id, "")?;
            Some(numbered(drawn, true, &mut messages))
        }
        Order::Drawn => {
            let drawn = drawn_manual_rows(&model.view().group(&group_id)?.core);
            Some(numbered(drawn, false, &mut messages))
        }
        Order::Listed(group) => {
            for id in &moved {
                flags_of(id, &mut messages);
            }
            let ids = group_by_id(core, inputs, group)?.session_ids();
            let next = with_block(&ids, &block, target);
            if next != ids {
                messages.push(
                    json!({"type": "syncSessionOrder", "groupId": group, "sessionIds": next}),
                );
            }
            Some(next)
        }
        Order::None => {
            // Into a session group, or out of one: one place after the other.
            let mut taken = 0;
            for id in &moved {
                let from = messages.len();
                flags_of(id, &mut messages);
                for message in &mut messages[from..] {
                    if message["type"] == "moveSessionToGroup" {
                        let at = message["targetIndex"].as_i64().unwrap_or(0).max(0);
                        message["targetIndex"] = json!(at + taken);
                        taken += 1;
                    }
                }
            }
            None
        }
    };
    if let (Some(next), Some(landing), Some((group, section))) = (next, &mut landing, &section) {
        let group = model.view().group(group)?;
        let mut sections = group.core.sections.iter();
        let section = sections
            .find(|known| known.id.as_str() == section)
            .map(|known| known.session_ids.clone())
            .unwrap_or_default();
        let from = next.iter().position(|id| block.contains(id))?;
        let drawn = |id: &&String| !selected.contains(id.as_str()) && section.contains(id);
        landing.after_session_id = next[..from].iter().rev().find(drawn).cloned();
        landing.before_session_id = next[from..].iter().find(drawn).cloned();
    }

    // Each back at a place of its own in the section: no one line is right for all.
    let spots = || drops().filter_map(|drop| drop.landing.as_ref());
    if let (Order::None, Some(landing)) = (&order, &mut landing) {
        let same = |other: &DropLanding| {
            other.after_session_id == landing.after_session_id
                && other.before_session_id == landing.before_session_id
        };
        if !spots().all(same) {
            landing.after_session_id = None;
            landing.before_session_id = None;
        }
    }

    let places: Vec<&SessionPlace> = rows
        .iter()
        .filter_map(|(_, _, drop)| drop.as_ref()?.place.as_ref())
        .collect();
    let place = merged_place(&places);
    if messages.is_empty() && place.is_none() {
        return None;
    }
    let undo = undo_of(core, inputs, model, &messages, now_ms);
    let says = place
        .is_none()
        .then(|| says(&undo, &moved, model))
        .flatten();
    Some(SelectionDrop {
        messages,
        place,
        landing,
        moved,
        stays,
        undo,
        says,
    })
}

fn moves(drop: &SessionDrop) -> bool {
    drop.place.is_some()
        || drop
            .landing
            .as_ref()
            .is_some_and(|landing| !landing.unchanged)
}

fn order_of(id: &str, drop: &SessionDrop) -> Order {
    let sorts = drop
        .messages
        .iter()
        .find(|message| message["type"] == "syncSessionOrder");
    if let Some(group) = sorts.and_then(|message| message["groupId"].as_str()) {
        return Order::Listed(group.to_string());
    }
    let pins = |pinned: bool| {
        drop.messages.iter().any(|message| {
            message["pinned"] == pinned
                && message["sidebarOrder"].is_i64()
                && (message["sessionId"] == id || drop.command["pinnedReorder"] == true)
        })
    };
    match () {
        _ if pins(true) => Order::Pinned,
        _ if pins(false) => Order::Drawn,
        _ => Order::None,
    }
}

/// `ids` with `block` together before or after `target`, or at the end without one. A target that
/// is in the block itself is where the block goes.
fn with_block(ids: &[String], block: &[String], target: Option<(&str, &str)>) -> Vec<String> {
    let at = target
        .and_then(|(target, position)| {
            let index = ids.iter().position(|id| id == target)?;
            Some(index + usize::from(position == "after"))
        })
        .unwrap_or(ids.len());
    let rest = |ids: &[String]| -> Vec<String> {
        let kept = ids.iter().filter(|id| !block.contains(id));
        kept.cloned().collect()
    };
    let (above, below) = ids.split_at(at);
    [rest(above), block.to_vec(), rest(below)].concat()
}

/// `None` for a row that stands there already, or goes along with its coordinator.
fn why_stays(
    core: &Core,
    inputs: &SidebarInputs,
    model: &SidebarViewModel,
    row: &SessionRow,
    command: &Value,
    moved: &[String],
) -> Option<SelectionStay> {
    if row.stays_under_coordinator() {
        let parent = row.coordinator_parent.as_ref();
        let parent = parent.map(SessionKey::to_sidebar_session_id);
        return (!parent.is_some_and(|parent| moved.contains(&parent)))
            .then_some(SelectionStay::Coordinator);
    }
    let check = check_session_place(core, inputs, model, command);
    if check == SessionPlaceCheck::Refused("standsThere") {
        return None;
    }
    let is_local = row.key.as_ref().is_some_and(|key| key.machine.is_local());
    Some(match is_local {
        true => SelectionStay::NotHere,
        false => SelectionStay::OtherComputer,
    })
}

/// The places of several chats as one change.
fn merged_place(places: &[&SessionPlace]) -> Option<SessionPlace> {
    let (first, rest) = places.split_first()?;
    let mut merged = (*first).clone();
    for place in rest {
        merged.names.extend(place.names.clone());
        for edit in &place.edits {
            let last = merged.edits.iter_mut().rev().find_map(|known| match known {
                FlowEdit::PutChats { lane, chats } => Some((None, Some((lane, chats)))),
                FlowEdit::Place { lane, order } => Some((Some((lane, order)), None)),
                _ => None,
            });
            match (edit, last) {
                (FlowEdit::PutChats { lane, chats }, Some((_, Some((into, known)))))
                    if lane == into =>
                {
                    known.extend(chats.iter().cloned());
                }
                // Each line of its own goes right under the one before it.
                (FlowEdit::Place { lane, .. }, Some((Some((above, order)), _))) => {
                    let mut order: Vec<String> =
                        order.iter().filter(|id| *id != lane).cloned().collect();
                    let at = order.iter().position(|id| id == above);
                    order.insert(at.map_or(order.len(), |at| at + 1), lane.clone());
                    merged.edits.push(FlowEdit::Place {
                        lane: lane.clone(),
                        order,
                    });
                }
                _ => merged.edits.push(edit.clone()),
            }
        }
    }
    Some(merged)
}

fn undo_of(
    core: &Core,
    inputs: &SidebarInputs,
    model: &SidebarViewModel,
    messages: &[Value],
    now_ms: u64,
) -> Vec<SidebarUndoStep> {
    let step = |id: &str, reverse: Value| SidebarUndoStep {
        sidebar_session_id: id.to_string(),
        title: model
            .group_of_row(id)
            .map(|(_, row)| row.display_title.clone())
            .unwrap_or_default(),
        verb: None,
        reverse: vec![reverse],
        reopen: None,
    };
    let undo = |message: &Value| {
        if let Some(step) = plan_sidebar_undo(model.view(), message, now_ms as i64) {
            return Some(step);
        }
        let text = |key: &str| message.get(key).and_then(Value::as_str);
        match text("type")? {
            // Only its place changes.
            "setSessionPinned" => {
                let id = text("sessionId")?;
                let (_, row) = model.group_of_row(id)?;
                let order = row.sidebar_order?;
                let back = json!({"type": "setSessionPinned", "sessionId": id, "pinned": row.is_pinned, "sidebarOrder": order});
                Some(step(id, back))
            }
            "syncSessionOrder" => {
                let group = text("groupId")?;
                let ids = group_by_id(core, inputs, group)?.session_ids();
                let back = json!({"type": "syncSessionOrder", "groupId": group, "sessionIds": ids});
                Some(step("", back))
            }
            "moveSessionToGroup" => {
                let id = text("sessionId")?;
                let from = group_of_session(core, inputs, id)?;
                let back = json!({"type": "moveSessionToGroup", "groupId": from.group_id, "sessionId": id, "targetIndex": from.index_of(id)?});
                Some(step(id, back))
            }
            _ => None,
        }
    };
    messages.iter().filter_map(undo).collect()
}

/// "Unpinned 12 chats" when that is what happened to every one of them, else "Moved 12 chats".
fn says(undo: &[SidebarUndoStep], moved: &[String], model: &SidebarViewModel) -> Option<String> {
    let of_moved: Vec<SidebarUndoStep> = undo
        .iter()
        .filter(|step| step.verb.is_some() && moved.contains(&step.sidebar_session_id))
        .cloned()
        .collect();
    let rows: HashSet<&str> = of_moved
        .iter()
        .map(|step| step.sidebar_session_id.as_str())
        .collect();
    let one_verb = of_moved.windows(2).all(|pair| pair[0].verb == pair[1].verb);
    if rows.len() == moved.len() && one_verb {
        return sidebar_undo_title(&of_moved);
    }
    Some(match moved {
        [one] => format!("Moved “{}”", model.group_of_row(one)?.1.display_title),
        _ => format!("Moved {} chats", moved.len()),
    })
}

#[cfg(test)]
#[path = "selection_drop_tests.rs"]
mod tests;
