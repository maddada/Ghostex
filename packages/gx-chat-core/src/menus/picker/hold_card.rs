//! The `modelHoldCard` document key: one card in the dock while a model change the agent refused
//! for good is still the session's last pick. Messages are not held behind it (CDXC:SessionChat
//! 2026-12-15 in server/src/session_chat_model_selection_alert.rs); the card says so.

use std::sync::Arc;

use ghostex_gx_protocol::Tri;
use serde_json::{json, Value};

use crate::menus::picker::projection::ModelMenuContext;
use crate::state::ChatState;

/// What the card tells the user to do, in its footer.
pub const MODEL_HOLD_WAY_OUT: &str = "Pick a model to try again.";

/// The diagnostic a failed model change is explained with.
///
/// CDXC:SessionChat 2026-10-30 SEE-ALSO: gxserver writes this diagnostic as the sidebar's red-dot reason (`note_model_selection_failure` in server/src/session_chat_model_selection_alert.rs calls this); the card keeps it behind Details.
pub fn model_selection_failure_reason(model: &str, effort: &str, message: &str) -> String {
    match (model.is_empty(), effort.is_empty()) {
        (true, true) => format!("The chat option change failed: {message}"),
        (false, true) => format!("The change to {model} failed: {message}"),
        (true, false) => format!("The change to {effort} failed: {message}"),
        (false, false) => format!("The change to {model} {effort} failed: {message}"),
    }
}

/// What the card is built from, read in place: the failed pick's model, effort and reason.
struct HoldInputs<'a> {
    model: &'a str,
    effort: &'a str,
    message: &'a str,
}

/// The inputs while the session's last pick failed for good, else `None`.
fn hold_inputs(state: &ChatState) -> Option<HoldInputs<'_>> {
    let Tri::Value(pending) = &state.session.pending_model_selection else {
        return None;
    };
    let text = |key: &str| pending.get(key).and_then(Value::as_str).unwrap_or_default();
    if text("state") != "failed" {
        return None;
    }
    Some(HoldInputs {
        model: text("model"),
        effort: text("effort"),
        message: text("errorMessage"),
    })
}

/// Whether the session's last model change failed for good, the state the card is drawn for.
///
/// CDXC:SessionChat 2026-11-03 WHY: The card's way out is "Pick a model again", and a pick that applies clears the failed change and the sidebar's red dot. The model the user means is usually the one the session still runs, because the failed change never applied, but for agents whose picker has no session-or-default scope (OMP among them) the chat dropped a pick of the running model as a change to nothing: a plain click in `select_option` (menus/actions.rs), and a pick carrying the level the agent already reports in `queue_model_selection` (menus/picker/settle.rs). The menu closed, nothing was queued, and the failure stayed. While a change has failed, such a pick is queued like any other, replaces the failed change, and gxserver applies it the way it applies every pick. Otherwise the earlier rules stay: a pick that changes neither the model, the level nor the scope sends nothing, and the default-scope picks of Claude, Codex and OpenCode are sent as before.
/// SEE-ALSO: `note_model_selection_failure` in server/src/session_chat_model_selection_alert.rs (picking a model again clears the mark).
pub fn model_change_failed(state: &ChatState) -> bool {
    hold_inputs(state).is_some()
}

/// The dock row's key for the failed change: one key per failed pick, so collapsing the dock over
/// one failure does not keep a later failure's row hidden as already seen.
pub fn model_hold_row_key(state: &ChatState) -> String {
    let id = match &state.session.pending_model_selection {
        Tri::Value(pending) => pending
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default(),
        _ => "",
    };
    format!("model-hold:{id}")
}

/// The last card built and what it was built from.
///
/// CDXC:SessionChat 2026-10-30 WHY: Every event of a retained chat assembles the document once to test whether anything changed (an unchanged timer tick stops there), and again when it publishes, and building the card's sentence and object on each assembly cost about 25 allocations while nothing changed. The picker's settle keeps the card here and the document shares it while the inputs are the same, as it already does for the provider catalogs (`menus/picker/inputs.rs`); a state the settle has not seen yet still gets a freshly built card.
#[derive(Clone, Debug, PartialEq)]
pub struct ModelHoldMemo {
    model: String,
    effort: String,
    message: String,
    card: Arc<Value>,
}

impl ModelHoldMemo {
    fn matches(&self, inputs: &HoldInputs<'_>) -> bool {
        self.model == inputs.model && self.effort == inputs.effort && self.message == inputs.message
    }

    fn build(inputs: &HoldInputs<'_>) -> Self {
        Self {
            model: inputs.model.to_string(),
            effort: inputs.effort.to_string(),
            message: inputs.message.to_string(),
            card: Arc::new(card(inputs)),
        }
    }
}

fn card(inputs: &HoldInputs<'_>) -> Value {
    let title = match (inputs.model.is_empty(), inputs.effort.is_empty()) {
        (true, true) => "Chat setting change failed",
        (true, false) => "Thinking-level change failed",
        (false, _) => "Model change failed",
    };
    let body = "Your messages go to the agent on the model it runs now.";
    let detail = if inputs.message.trim().is_empty() {
        String::new()
    } else {
        model_selection_failure_reason(inputs.model, inputs.effort, inputs.message)
    };
    json!({
        "tone": "warning",
        "title": title,
        "body": body,
        "detail": detail,
        "note": MODEL_HOLD_WAY_OUT,
        "action": { "id": "pickModel", "label": "Pick model" },
    })
}

/// Keeps `PickersState::model_hold` current, rebuilding the card only when what it is built from
/// changed. Run by the picker's settle on every event.
pub fn remember_model_hold(state: &mut ChatState) {
    let next = match (hold_inputs(state), &state.pickers.model_hold) {
        (Some(inputs), Some(memo)) if memo.matches(&inputs) => return,
        (None, None) => return,
        (Some(inputs), _) => Some(ModelHoldMemo::build(&inputs)),
        (None, Some(_)) => None,
    };
    state.pickers.model_hold = next;
}

/// The card, or `None` while no change has failed for good.
///
/// CDXC:SessionChat 2026-12-15 WHY: A model change picked in the chat can fail for good (the agent refused it, an OMP compaction was cancelled or failed, or three tries went unconfirmed). Since the 2026-12-15 decision in server/src/session_chat_model_selection_alert.rs messages are no longer held behind it, so the card no longer counts held messages: it says the change failed, that messages go on the model the agent runs now, gives the reason and opens the model menu with Pick model. It is drawn only where that menu exists: until the agent's model list is available, the sidebar's mark alone explains the failure. A change still retrying draws nothing, as in the model menu (the 2026-09-18 decision in menus/option_menus.rs). Like the sidebar's red dot it leaves when a pick applies. Supersedes the 2026-10-30 card that counted the messages held behind the change.
/// SEE-ALSO: extras/dock_stack.rs, which makes it a row of the dock that the desktop and the phone draw (apps/desktop/src/app/native_chat/work_cards.rs, apps/mobile/app/src/chat/native/cards/WorkCards.tsx).
pub fn model_hold_card(state: &ChatState, menu: Option<&ModelMenuContext>) -> Option<Arc<Value>> {
    menu?;
    let inputs = hold_inputs(state)?;
    Some(match &state.pickers.model_hold {
        Some(memo) if memo.matches(&inputs) => Arc::clone(&memo.card),
        _ => Arc::new(card(&inputs)),
    })
}
