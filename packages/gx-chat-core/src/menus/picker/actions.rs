//! Family e2's picker actions: the model menu's tab, search, stars and picks, and the fork
//! branch switch.
//!
//! Port of the `modelMenu*` and `selectForkBranch` arms of
//! `packages/shared/session-chat-controller/native-host.ts`.

use serde_json::{json, Map, Value};

use crate::action::{ActionKind, UserAction};
use crate::effect::Effect;
use crate::menus::orchestrator_effort::orchestrator_may_use;
use crate::menus::picker::agent_tabs;
use crate::menus::picker::favorites::{
    model_favorites_key, serialize_model_favorites, toggle_model_favorite,
};
use crate::menus::picker::model_menu::ModelMenuTabId;
use crate::menus::picker::model_picker::{
    model_pick_scope, pick_is_secondary, ModelPickerSelection,
};
use crate::menus::picker::projection::{model_menu_pick, ModelMenuPick};
use crate::menus::picker::settle::queue_model_selection;
use crate::state::{ChatContext, ChatState};

/// Handles one model menu or fork branch action.
pub fn handle(state: &mut ChatState, action: &UserAction, context: &ChatContext) -> Vec<Effect> {
    match action.kind {
        ActionKind::ModelMenuView => model_menu_view(state, action, context),
        ActionKind::ModelMenuFavorite => model_menu_favorite(state, action),
        ActionKind::ModelMenuPick => model_menu_pick_action(state, action, context),
        ActionKind::ModelMenuTrait => model_menu_trait(state, action, context),
        ActionKind::ModelMenuRefresh => crate::menus::picker::refresh::refresh(state, action),
        ActionKind::SelectForkBranch => vec![Effect::HostAction {
            action: "selectForkBranch".to_string(),
            params: Box::new(Value::Object(action.params.clone())),
        }],
        ActionKind::BringBackFork => {
            if state.pickers.fork_branches.bring_back_request_id.is_some() {
                return Vec::new();
            }
            let request_id = state.core.allocate_request_id();
            state.pickers.fork_branches.bring_back_request_id = Some(request_id);
            vec![Effect::SendRpc {
                request_id,
                method: crate::wire::ChatRpcMethod::BringBackFork,
                params: Box::new(Value::Object(action.params.clone())),
            }]
        }
        _ => Vec::new(),
    }
}

/// `modelMenuView`. A null tab is the picker opening: stars set in other sessions since the last
/// open arrive here, which is the one read of the favorites record. A new chat also reads its
/// session again, so its agent tabs follow a Settings > Agents reorder made on another client:
/// nothing else wakes a chat when the agent list changes, and a draft's read is a few rows.
fn model_menu_view(
    state: &mut ChatState,
    action: &UserAction,
    context: &ChatContext,
) -> Vec<Effect> {
    let tab = action.param("tab");
    let mut effects = Vec::new();
    match tab {
        Some(Value::Null) => {
            state.pickers.model_menu_view.tab = None;
            state.pickers.model_menu_view.legacy_open = false;
            state.pickers.model_menu_view.side_list_open = None;
            effects.push(Effect::ReadStorage {
                key: model_favorites_key(),
            });
            if state
                .pickers
                .model_menu_context
                .as_ref()
                .is_some_and(|menu| menu.draft)
            {
                effects.extend(crate::session::reads::request_resync(state, context));
            }
            effects.extend(crate::menus::picker::refresh::opened(state));
        }
        Some(Value::String(tab)) => {
            let tab = Some(ModelMenuTabId::from_wire(tab));
            let moved = state.pickers.model_menu_view.tab != tab;
            if moved {
                state.pickers.model_menu_view.legacy_open = false;
                state.pickers.model_menu_view.side_list_open = None;
            }
            state.pickers.model_menu_view.tab = tab;
            if moved {
                effects.extend(crate::menus::picker::refresh::opened(state));
            }
        }
        // `command.tab === undefined` leaves the tab alone.
        _ => {}
    }
    if let Some(query) = action.param("query").and_then(Value::as_str) {
        state.pickers.model_menu_view.query = query.to_string();
    }
    if let Some(open) = action.param("legacyOpen").and_then(Value::as_bool) {
        state.pickers.model_menu_view.legacy_open = open;
    }
    effects
}

/// `modelMenuFavorite`: the star is written through the shared list, not a per-session copy.
fn model_menu_favorite(state: &mut ChatState, action: &UserAction) -> Vec<Effect> {
    let Some(key) = action.param("key").and_then(Value::as_str) else {
        return Vec::new();
    };
    // A "Start with <agent>" row names no model, so it has no star.
    if key.starts_with(crate::menus::picker::agent_tabs::START_ROW_KEY_PREFIX) {
        return Vec::new();
    }
    let next = toggle_model_favorite(&state.pickers.model_favorites, key);
    state.pickers.model_favorites = next.clone();
    vec![Effect::WriteStorage {
        key: model_favorites_key(),
        value: Some(serialize_model_favorites(&next)),
        durable: false,
    }]
}

/// `modelMenuPick`.
///
/// A pick on the session's own agent becomes a `selectOption`, which is family e1's; a pick on
/// another agent's model hands the conversation over, or switches a draft's agent.
fn model_menu_pick_action(
    state: &mut ChatState,
    action: &UserAction,
    context: &ChatContext,
) -> Vec<Effect> {
    let Some(menu) = state.pickers.model_menu_context.clone() else {
        return Vec::new();
    };
    let Some(key) = action.param("key").and_then(Value::as_str) else {
        return Vec::new();
    };
    // A backend's row lists its models under it, for a client that has no side list.
    if let Some(id) =
        key.strip_prefix(crate::menus::picker::model_menu::MODEL_MENU_SIDE_LIST_PREFIX)
    {
        let view = &mut state.pickers.model_menu_view;
        view.side_list_open = if view.side_list_open.as_deref() == Some(id) {
            None
        } else {
            Some(id.to_string())
        };
        return Vec::new();
    }
    // A new chat's "Start with <agent>" row (CDXC:Drafts 2026-11-30 in `picker::agent_tabs`).
    if let Some(agent_id) = key.strip_prefix(crate::menus::picker::agent_tabs::START_ROW_KEY_PREFIX)
    {
        if !menu
            .agent_tabs
            .iter()
            .any(|agent| agent.agent_id == agent_id)
        {
            return Vec::new();
        }
        state.pickers.model_menu_view = Default::default();
        if Some(agent_id) == menu.draft_agent_id.as_deref() {
            state.pickers.draft_handoff_model = None;
            return Vec::new();
        }
        return crate::menus::actions::switch_draft_agent_with(state, agent_id, None, None);
    }
    let rows = state.pickers.model_menu_rows(&menu);
    let Some(row) = rows.into_iter().find(|row| row.key == key) else {
        return Vec::new();
    };
    // A coordinator can't move to a level it can't run on (`orchestrator_effort.rs`).
    let level = action.param("effort").and_then(Value::as_str);
    if menu.coordinator
        && level.is_some_and(|level| !orchestrator_may_use(level))
        && level != menu.effort_value.as_deref()
    {
        return Vec::new();
    }
    // A model on another agent's tab of a new chat starts that agent with it, even when it is of
    // the family the chat runs now (Claude (work) next to Claude).
    let entries = menu.entries(&state.pickers.catalogs);
    let entries = menu.offered(&state.pickers.model_menu_view, &entries);
    let tab_agent = match menu.open_tab(&state.pickers.model_menu_view, &entries) {
        crate::menus::picker::agent_tabs::OpenTab::Models {
            agent: Some(agent), ..
        } if Some(agent.agent_id.as_str()) != menu.draft_agent_id.as_deref() => {
            Some(agent.agent_id.clone())
        }
        _ => None,
    };
    // A favorite the chat's own agent does not offer (another provider's model in a Neon Hub chat)
    // starts one that does.
    let own_offers = menu.draft_agent_id.as_deref().is_none_or(|agent_id| {
        ghostex_gx_protocol::agent_presets::agent_offers_model(agent_id, &row.entry.value)
    });
    let offering = if tab_agent.is_none() && !own_offers {
        let found =
            agent_tabs::agent_offering(&menu.agent_tabs, row.entry.provider, &row.entry.value);
        let Some(agent) = found else {
            return Vec::new();
        };
        Some(agent.agent_id.clone())
    } else {
        None
    };
    if let Some(agent_id) = tab_agent.or(offering) {
        let model = crate::menus::picker::model_menu::model_menu_pick_value(&row.entry, None);
        let effort = action
            .param("effort")
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_default();
        return switch_draft_to(state, context, &agent_id, row.entry.provider, model, effort);
    }
    // `modelMenuEffortFor` needs the other agent's option catalog, which is family e1's. Until
    // it is wired the hand-off starts the model on no effort, which is what an agent without one
    // already gets.
    let effort = action
        .param("effort")
        .and_then(Value::as_str)
        .map(str::to_string);
    let pick = model_menu_pick(&row, &menu, effort, |_, _, _| String::new());
    match pick {
        // A pick that carries a reasoning level queues model and level together.
        ModelMenuPick::Select {
            value,
            effort: Some(effort),
        } => {
            let Some(provider) = menu.provider else {
                return Vec::new();
            };
            let secondary = action.param("secondary").and_then(Value::as_bool) == Some(true);
            let scope = model_pick_scope(Some(provider), pick_is_secondary(state, secondary));
            queue_model_selection(
                state,
                ModelPickerSelection {
                    model: value,
                    effort,
                },
                Some(provider),
                scope,
                context.random_id(0),
            )
        }
        ModelMenuPick::Select {
            value,
            effort: None,
        } => {
            let mut params = Map::new();
            params.insert("type".into(), json!("selectOption"));
            params.insert("descriptorId".into(), json!(menu.model_id));
            params.insert("value".into(), json!(value));
            if let Some(secondary) = action.param("secondary") {
                params.insert("secondary".into(), secondary.clone());
            }
            vec![Effect::HostAction {
                action: "selectOption".to_string(),
                params: Box::new(Value::Object(params)),
            }]
        }
        ModelMenuPick::Handoff {
            provider,
            model,
            effort,
        } => {
            // Another agent's model switches the chat to that agent, a new chat and a started one
            // alike (`menus/chat_switch.rs`).
            //
            // CDXC:SessionChat 2026-09-22 WHY:
            // The agent is looked up HERE rather than handed to the host as a
            // `switchDraftAgentForProvider` action nobody performs: `native-host.ts:1058` did the
            // same `availableAgents.find(...)` before it dispatched `switchDraftAgent`, and the
            // core already holds the list.
            if crate::menus::chat_switch::agents(state).is_some() {
                // The family's first agent in the list that offers the model (a favorite names no
                // agent).
                let agent_id = agent_tabs::agent_offering(&menu.agent_tabs, provider, &model)
                    .map(|agent| agent.agent_id.clone());
                let Some(agent_id) = agent_id else {
                    state.pickers.model_menu_view = Default::default();
                    return Vec::new();
                };
                return switch_draft_to(state, context, &agent_id, provider, model, effort);
            }
            // Ghostex AI on a computer whose Ghostex is from before 2026-12-24: its picker changes
            // its agent as Change Agent on its row does there, with a new chat (GitHub #1807).
            let is_chief = crate::extras::coordinator_threads::is_chief(
                state.session.coordinator_threads.as_deref(),
            );
            if !is_chief && !crate::menus::chat_switch::hands_off(state) {
                // Its agent stays, and its picker lists no other agent's models.
                return Vec::new();
            }
            if is_chief {
                state.pickers.model_menu_view = Default::default();
            }
            vec![Effect::HostAction {
                action: if is_chief {
                    "changeChiefAgent"
                } else {
                    "handoffToModel"
                }
                .to_string(),
                params: Box::new(json!({
                    "provider": provider.as_str(),
                    "model": model,
                    "effort": effort,
                })),
            }]
        }
    }
}

/// Switches a new chat to `agent_id`, started on `model`.
///
/// CDXC:Drafts 2026-11-30 WHY: The model rides the switch itself for every agent whose launch takes one (gxserver's `launch_plan.rs` `apply_requested_agent_model`), so it reaches the new agent only and stays this chat's choice. Sending it once the chat read the session as the new agent raced the old agent's Native host, which stays connected about 0.3 s after the switch answers: a Cursor model reached Claude and was saved as Cursor's default. Only OpenCode (gxserver refuses its launch model outside a coordinator), and dsh, Kiro, fx and Command Code (their launches take no model, so gxserver refuses one) still wait for the new agent to run (`settle::deliver_draft_handoff_model`).
fn switch_draft_to(
    state: &mut ChatState,
    context: &ChatContext,
    agent_id: &str,
    provider: crate::menus::picker::model_picker::ModelPickerProvider,
    model: String,
    effort: String,
) -> Vec<Effect> {
    use crate::menus::picker::model_picker::ModelPickerProvider;
    state.pickers.model_menu_view = Default::default();
    let launch_model = !matches!(
        provider,
        ModelPickerProvider::OpenCode
            | ModelPickerProvider::Dsh
            | ModelPickerProvider::Kiro
            | ModelPickerProvider::Fx
            | ModelPickerProvider::CommandCode
    );
    // Cursor keeps the effort inside its model ids and refuses a launch effort.
    let launch_effort = launch_model && provider != ModelPickerProvider::Cursor;
    let carry = |on: bool, value: &str| (on && !value.is_empty()).then(|| value.to_string());
    let effects = crate::menus::actions::switch_draft_agent_with(
        state,
        agent_id,
        carry(launch_model, &model),
        carry(launch_effort, &effort),
    );
    if !launch_model && !model.is_empty() {
        let later = crate::state::DraftHandoffModel {
            agent_id: agent_id.to_string(),
            provider,
            selection: ModelPickerSelection { model, effort },
            until_ms: context.now_millis() + crate::menus::picker::settle::DRAFT_HANDOFF_MODEL_MS,
        };
        if state.menus.draft_agent_switch.is_some() {
            state.pickers.draft_handoff_model = Some(later);
        } else {
            crate::menus::chat_switch::keep_model(state, later);
        }
    }
    effects
}

/// A model clicked in a backend's side list (the desktop's, sent as a `modelMenuTrait`) is a model
/// pick: it is found among the backend's rows and picked like one (`model_menu_pick_action`), so
/// on another agent's tab it starts or hands over to that agent instead of changing the model of
/// the agent the chat runs.
fn side_list_pick(
    state: &mut ChatState,
    action: &UserAction,
    context: &ChatContext,
    side_list: &str,
) -> Vec<Effect> {
    let Some(menu) = state.pickers.model_menu_context.clone() else {
        return Vec::new();
    };
    let Some(value) = action.param("value").and_then(Value::as_str) else {
        return Vec::new();
    };
    let open = std::mem::replace(
        &mut state.pickers.model_menu_view.side_list_open,
        Some(side_list.to_string()),
    );
    let key = state
        .pickers
        .model_menu_rows(&menu)
        .into_iter()
        .find(|row| {
            row.side_list.is_none()
                && row.entry.value == value
                && row
                    .entry
                    .side_list
                    .as_ref()
                    .is_some_and(|list| list.id == side_list)
        })
        .map(|row| row.key);
    let Some(key) = key else {
        state.pickers.model_menu_view.side_list_open = open;
        return Vec::new();
    };
    let mut pick = UserAction::new(ActionKind::ModelMenuPick);
    pick.params.insert("key".into(), json!(key));
    for name in ["effort", "secondary"] {
        if let Some(param) = action.param(name) {
            pick.params.insert(name.into(), param.clone());
        }
    }
    // The pick looks its row up among the open backend's rows; the view goes back afterwards
    // unless the pick reset it.
    let effects = model_menu_pick_action(state, &pick, context);
    let view = &mut state.pickers.model_menu_view;
    if view.side_list_open.as_deref() == Some(side_list) {
        view.side_list_open = open;
    }
    effects
}

/// `modelMenuTrait`: a footer button becomes a `selectOption` on the descriptor it names, except
/// the context window, which picks a model variant.
fn model_menu_trait(
    state: &mut ChatState,
    action: &UserAction,
    context: &ChatContext,
) -> Vec<Effect> {
    let Some(menu) = state.pickers.model_menu_context.as_ref() else {
        return Vec::new();
    };
    let id = action
        .param("id")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if let Some(side_list) =
        id.strip_prefix(crate::menus::picker::model_menu::MODEL_MENU_SIDE_LIST_PREFIX)
    {
        return side_list_pick(state, action, context, side_list);
    }
    let descriptor_id = if id == "context" {
        json!(menu.model_id)
    } else {
        json!(id)
    };
    let mut params = Map::new();
    params.insert("type".into(), json!("selectOption"));
    params.insert("descriptorId".into(), descriptor_id);
    if let Some(value) = action.param("value") {
        params.insert("value".into(), value.clone());
    }
    if let Some(exit_plan) = action.param("exitPlan") {
        params.insert("exitPlan".into(), exit_plan.clone());
    }
    if let Some(secondary) = action.param("secondary") {
        params.insert("secondary".into(), secondary.clone());
    }
    vec![Effect::HostAction {
        action: "selectOption".to_string(),
        params: Box::new(Value::Object(params)),
    }]
}
