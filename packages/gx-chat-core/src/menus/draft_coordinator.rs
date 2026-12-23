//! A new chat's Coordinator switch, as the menus see it: from the moment it is on, the Reasoning
//! list dims the levels a coordinator can't run on (`orchestrator_effort.rs`), and a level already
//! picked from those drops to the one a coordinator starts on.
//!
//! The switch itself is the renderer's (it decides what Send does); it tells the core with
//! `setDraftCoordinator {on}`.
//!
//! CDXC:Coordinators 2026-12-23 DECISION:
//! User, on the 14.1.0 warnings page (Max and Ultracode stayed available until the coordinator ran): "Dim them right away. Switching Coordinator on dims both at once. If one was already picked, the chat goes to High."
//! SEE-ALSO: apps/desktop/src/app/native_chat/worktree_tray.rs (`sync_draft_coordinator`), apps/mobile/app/src/chat/native/composer/NativeComposer.tsx.

use serde_json::{json, Value};

use crate::action::{ActionKind, UserAction};
use crate::effect::Effect;
use crate::menus::options::compute_native_chat_options;
use crate::menus::orchestrator_effort::{default_orchestrator_effort, orchestrator_may_use};
use crate::state::{ChatContext, ChatState};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DraftCoordinator {
    pub on: bool,
    /// The agent and level the chat was last moved off, kept while the switch is on: a refused change
    /// puts the level back, and must not be sent again and again.
    moved_off: Option<(Option<String>, String)>,
}

/// `setDraftCoordinator {on}`.
pub fn set(state: &mut ChatState, action: &UserAction) {
    let on = action.param("on").and_then(Value::as_bool) == Some(true);
    if state.menus.draft_coordinator.on != on {
        state.menus.draft_coordinator = DraftCoordinator {
            on,
            moved_off: None,
        };
        state.core.request_render();
    }
}

/// Moves a new coordinator off a level it can't run on. Runs after every event, because the level
/// can also arrive later: the chat's options load, or its agent is switched.
pub fn settle(state: &mut ChatState, context: &ChatContext) -> Vec<Effect> {
    if !state.menus.draft_coordinator.on || state.session.available_agents.is_none() {
        return Vec::new();
    }
    let options = compute_native_chat_options(state, context);
    let level = options.state.get("effort").map(|entry| entry.value.clone());
    let Some(level) = level.filter(|level| !orchestrator_may_use(level)) else {
        return Vec::new();
    };
    let moving = Some((state.session.agent.clone(), level));
    if state.menus.draft_coordinator.moved_off == moving {
        return Vec::new();
    }
    let levels: Vec<String> = options
        .option_descriptors
        .iter()
        .filter(|descriptor| descriptor.id == "effort")
        .flat_map(|descriptor| descriptor.choice_list())
        .map(|choice| choice.value.clone())
        .collect();
    let Some(start) = default_orchestrator_effort(&levels) else {
        return Vec::new();
    };
    let pick = UserAction {
        kind: ActionKind::SelectOption,
        params: json!({ "descriptorId": "effort", "value": start })
            .as_object()
            .cloned()
            .unwrap_or_default(),
    };
    let effects = crate::menus::actions::select_option(state, &pick, context);
    if !effects.is_empty() {
        state.menus.draft_coordinator.moved_off = moving;
    }
    effects
}
