//! A suggestion's rating, P0 to P3 (gx-protocol `suggestion_ratings`, with the user's words): what
//! its row says, its place in the list, and the menu that changes it.
//!
//! CDXC:Coordinators 2026-12-28 WHY:
//! The menu's choice shows at once and moves the row, before gxserver has answered. It holds only
//! while gxserver still has the rating it was made over, so what comes in after that always wins.

use ghostex_gx_protocol::suggestion_ratings::{self, SUGGESTION_RATINGS};
use serde_json::{json, Value};

use crate::effect::Effect;
use crate::state::ChatState;

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// A rating chosen here that gxserver has not confirmed yet.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChosenRating {
    pub rating: String,
    /// What gxserver had when it was chosen.
    pub over: String,
}

/// The rating of `note` as it shows now, or empty.
pub(super) fn of<'a>(state: &'a ChatState, note: &'a Value) -> &'a str {
    let own = text(note, "priority");
    let chosen = &state.extras.panels.chosen_ratings;
    chosen
        .get(&text(note, "id").to_ascii_lowercase())
        .filter(|chosen| chosen.over == own)
        .map_or(own, |chosen| chosen.rating.as_str())
}

/// Puts the rating of `note` on its `row`: `priority`, its word, and `rate`, the choices of its
/// menu when gxserver takes one.
pub(super) fn mark(state: &ChatState, row: &mut Value, note: &Value) {
    let own = of(state, note).to_string();
    row["priority"] = json!(own);
    row["priorityWord"] = json!(suggestion_ratings::parse(&own).map_or("", |rating| rating.word));
    let takes =
        (state.session.needs_you.as_ref()).is_some_and(|value| value["ratesSuggestions"] == true);
    if !takes {
        return;
    }
    let id = text(note, "id");
    row["rate"] = (SUGGESTION_RATINGS.iter())
        .map(|rating| {
            json!({
                "id": rating.id,
                "label": rating.label,
                "checked": rating.id == own,
                "command": { "type": "inboxStatuses", "op": "rate", "id": id, "priority": rating.id },
            })
        })
        .collect();
}

/// A row's place among the suggestions; every other row has the same one.
pub(super) fn rank(row: &Value) -> u8 {
    suggestion_ratings::rank(text(row, "priority"))
}

/// `op: "rate"`: the user rates suggestion `id`.
pub(super) fn handle(
    state: &mut ChatState,
    params: &serde_json::Map<String, Value>,
    request_id: u64,
) -> Option<Effect> {
    let field = |key: &str| params.get(key).and_then(Value::as_str).unwrap_or_default();
    let rating = suggestion_ratings::parse(field("priority"))?.id;
    let id = field("id");
    let id_lower = id.to_ascii_lowercase();
    let over = (super::inbox_statuses::notes(state).iter())
        .find(|note| text(note, "id").eq_ignore_ascii_case(id))
        .map(|note| text(note, "priority").to_string())?;
    let panels = &mut state.extras.panels;
    let previous = panels.chosen_ratings.insert(
        id_lower.clone(),
        ChosenRating {
            rating: rating.to_string(),
            over,
        },
    );
    panels.board_change_requests.insert(
        request_id,
        crate::state::PendingBoardChange::RateSuggestion { id_lower, previous },
    );
    state.core.request_publish();
    Some(Effect::SendRpc {
        request_id,
        method: crate::wire::ChatRpcMethod::CoordinatorBoard,
        params: Box::new(json!({
            "projectId": state.identity.project_id,
            "sessionId": state.identity.session_id,
            "op": "rate",
            "item": id,
            "priority": rating,
        })),
    })
}

/// Lets go of the choices gxserver has moved past.
pub(super) fn settle(state: &mut ChatState) {
    if state.extras.panels.chosen_ratings.is_empty() {
        return;
    }
    let now: std::collections::BTreeMap<String, String> = super::inbox_statuses::notes(state)
        .iter()
        .map(|note| {
            (
                text(note, "id").to_ascii_lowercase(),
                text(note, "priority").to_string(),
            )
        })
        .collect();
    (state.extras.panels.chosen_ratings)
        .retain(|id, chosen| now.get(id).is_some_and(|own| *own == chosen.over));
}

/// The call failed: what was chosen before it shows again.
pub(super) fn failed(state: &mut ChatState, id_lower: &str, previous: Option<ChosenRating>) {
    let chosen = &mut state.extras.panels.chosen_ratings;
    match previous {
        Some(previous) => chosen.insert(id_lower.to_string(), previous),
        None => chosen.remove(id_lower),
    };
}
