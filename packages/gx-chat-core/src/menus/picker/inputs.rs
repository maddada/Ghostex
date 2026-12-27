//! Building the model menu's inputs from family e1's session option catalog.
//!
//! Port of the `modelMenuContext` half of `computeNativeChatOptions`
//! (`packages/shared/session-chat-controller/native-options.ts:129`), and of the
//! `sessionChatSessionOptionCatalog(provider)` sweep `modelMenuEntries()` makes.
//!
//! Family e1 owns the catalog, the descriptors and the option state; this reads its public
//! `compute_native_chat_options` and never writes to `ChatState::menus`.

use serde_json::{json, Map, Value};

use crate::menus::option_catalog::{session_option_catalog, OptionDescriptor};
use crate::menus::option_menu::{
    is_mode_button, option_rows, visible_options, OptionRows as CatalogRows,
};
use crate::menus::option_values::{option_value_label, ChoiceSection, OptionState};
use crate::menus::options::{compute_native_chat_options, NativeChatOptions};
use crate::menus::picker::model_menu::{
    ModelChoice, ModelMenuCatalog, ModelMenuCatalogs, MODEL_MENU_PROVIDERS,
};
use crate::menus::picker::model_picker::ModelPickerProvider;
use crate::menus::picker::projection::ModelMenuContext;
use crate::menus::picker::traits::{
    OptionChoice as TraitChoice, OptionRows, ResolvedOptionDescriptor,
};
use crate::state::{ChatContext, ChatState};

/// Everything family e2 needs for one frame, derived from e1's compute.
pub struct MenuInputs {
    /// `sessionOptions.catalog?.modelIcon`, which chooses the context details catalog.
    pub agent_icon: Option<String>,
    /// `modelMenuContext`, or `None` for an agent outside the model catalog.
    pub menu: Option<ModelMenuContext>,
    /// Every provider's model lineup, as `modelMenuEntries()` sweeps them.
    pub catalogs: std::sync::Arc<ModelMenuCatalogs>,
    /// What `catalogs` was built from ([`catalogs_key`]).
    pub catalogs_key: CatalogsKey,
}

/// Reads family e1's options and builds family e2's inputs.
pub fn menu_inputs(state: &ChatState, context: &ChatContext) -> MenuInputs {
    menu_inputs_from(state, &compute_native_chat_options(state, context))
}

/// [`menu_inputs`] from options the caller already computed.
pub fn menu_inputs_from(state: &ChatState, options: &NativeChatOptions) -> MenuInputs {
    let agent_icon = options
        .catalog
        .as_ref()
        .map(|catalog| catalog.model_icon.clone());
    let catalogs_key = catalogs_key(state, options.model_provider);
    // CDXC:SessionChat 2026-10-23 WHY: Sweeping every provider's option catalog was most of a
    // document's cost, and it ran three times per event (the picker settle and both assemblies of
    // the publish test), on every timer tick of every retained chat. It depends only on the agent
    // model catalog and on whether this is a Hermes chat, so the settle's sweep is reused while
    // both are unchanged. Every write to the catalog after that sweep bumps its generation; the
    // one that does not (the bundled seed in `picker::settle`) runs before it. The agents turned
    // on are part of the key too, so turning one off rebuilds the tabs.
    let catalogs = if state.pickers.catalogs_key == Some(catalogs_key) {
        std::sync::Arc::clone(&state.pickers.catalogs)
    } else {
        std::sync::Arc::new(model_menu_catalogs(
            state,
            options.model_provider,
            catalogs_key.2,
        ))
    };
    MenuInputs {
        menu: model_menu_context(state, options),
        catalogs,
        catalogs_key,
        agent_icon,
    }
}

/// What the provider sweep depends on: the agent model catalog's generation, whether the
/// session is a Hermes chat (whose picker shows its own tab alone), and which providers' agents
/// are turned on ([`shown_providers`]).
pub type CatalogsKey = (u64, bool, Option<u16>);

/// [`CatalogsKey`] for this frame.
pub fn catalogs_key(state: &ChatState, session_provider: Option<&str>) -> CatalogsKey {
    (
        state.menus.model_catalog_generation,
        session_provider == Some(ModelPickerProvider::Hermes.as_str()),
        shown_providers(state, session_provider),
    )
}

/// The providers whose model menu tab may show, one bit per [`MODEL_MENU_PROVIDERS`] slot, or
/// `None` (every provider) until a read has said which agents are on.
///
/// CDXC:AgentLauncher 2026-11-08 WHY:
/// Issue #486: with only OpenCode on in Settings › Agents, the model menu still showed a tab for
/// every agent. A tab now needs an agent that is on and runs that provider (a custom agent counts
/// for its base agent's icon). The session's own provider always keeps its tab, even when its
/// agent was turned off after the session started, since that tab is where its model is picked.
pub fn shown_providers(state: &ChatState, session_provider: Option<&str>) -> Option<u16> {
    let icons = state.session.enabled_agent_icons.as_ref()?;
    let mut mask = 0u16;
    for (slot, provider) in MODEL_MENU_PROVIDERS.into_iter().enumerate() {
        let on = session_provider == Some(provider.as_str())
            || icons.iter().any(|icon| {
                crate::menus::picker::model_picker::model_picker_provider(Some(icon))
                    == Some(provider)
            });
        if on {
            mask |= 1 << slot;
        }
    }
    Some(mask)
}

/// `sessionChatSessionOptionCatalog(provider)` for each provider in [`MODEL_MENU_PROVIDERS`].
///
/// CDXC:AgentProviders 2026-09-26 DECISION:
/// User (Bots mockup 08): a Hermes chat's model pill opens a picker "with one tab for this bot",
/// named after it, listing the bot's default model plus the models its sessions have used. Other
/// agents' tabs stay out of it, and the Hermes tab only exists in a Hermes chat, whose core alone
/// holds the profile's lineup.
fn model_menu_catalogs(
    state: &ChatState,
    session_provider: Option<&str>,
    shown: Option<u16>,
) -> ModelMenuCatalogs {
    let hermes = ModelPickerProvider::Hermes.as_str();
    let acp = ModelPickerProvider::Acp.as_str();
    let mut catalogs = ModelMenuCatalogs::new();
    for (slot, provider) in MODEL_MENU_PROVIDERS.into_iter().enumerate() {
        if session_provider == Some(hermes) && provider != ModelPickerProvider::Hermes {
            continue;
        }
        // A chat can't switch ZCode's model, so its tab is Thread models' alone (model_picker.rs).
        if provider == ModelPickerProvider::Zcode {
            continue;
        }
        if shown.is_some_and(|shown| shown & (1 << slot) == 0) {
            continue;
        }
        // An Any ACP agent's tab exists only in its own chat, read from its own lineup
        // (`acp-<id>`); every other chat's tabs stay as they were.
        let catalog_key = if provider == ModelPickerProvider::Acp {
            match (session_provider, state.session.agent.as_deref()) {
                (Some(session), Some(agent)) if session == acp => agent,
                _ => continue,
            }
        } else {
            provider.as_str()
        };
        let Some(catalog) = session_option_catalog(&state.menus.model_catalog, Some(catalog_key))
        else {
            continue;
        };
        let catalog_groups = catalog.model.choice_groups.as_deref();
        catalogs.insert(
            provider.as_str().to_string(),
            ModelMenuCatalog {
                // `acp-<id>` has no artwork of its own: every Any ACP agent draws the robot.
                model_icon: if provider == ModelPickerProvider::Acp {
                    acp.to_string()
                } else {
                    catalog.model_icon.clone()
                },
                choices: catalog
                    .model
                    .choice_list()
                    .iter()
                    .map(|choice| ModelChoice {
                        value: choice.value.clone(),
                        label: choice.label.clone(),
                        description: choice.description.clone(),
                        context_window: choice.context_window,
                        legacy: choice.group.as_deref()
                            == Some(crate::menus::catalog::LEGACY_GROUP_ID),
                        side_list: crate::menus::picker::model_menu::side_list_of(
                            provider,
                            choice,
                            catalog_groups,
                        ),
                    })
                    .collect(),
                agent_name: match provider {
                    ModelPickerProvider::Hermes | ModelPickerProvider::Acp => state
                        .menus
                        .model_catalog
                        .agents
                        .get(catalog_key)
                        .map(|agent| agent.name.clone()),
                    _ => None,
                },
            },
        );
    }
    catalogs
}

/// Agents outside the model catalog keep their own model and options pills; the picker needs a
/// provider's lineup. A new chat always gets the picker, since its agent tabs are where its agent
/// is picked (CDXC:Drafts 2026-11-30 in `picker::agent_tabs`).
fn model_menu_context(state: &ChatState, options: &NativeChatOptions) -> Option<ModelMenuContext> {
    let agent_tabs = crate::menus::picker::agent_tabs::agent_tabs(state);
    let provider = options
        .model_provider
        .and_then(ModelPickerProvider::from_wire);
    let (Some(provider), Some(catalog)) = (provider, options.catalog.as_ref()) else {
        return (!agent_tabs.is_empty()).then(|| draft_context_without_models(state, agent_tabs));
    };
    let caps = options.caps();
    let descriptors = visible_options(&options.option_descriptors, caps);
    let model_id = catalog.model.id.clone();
    let model_value = options
        .state
        .get(&model_id)
        .map(|entry| entry.value.clone());
    let effort_value = options.state.get("effort").map(|entry| entry.value.clone());
    let selection_error = state.pickers.model_selection.selection_error.clone();
    let mut raw = Map::new();
    raw.insert("provider".into(), json!(provider.as_str()));
    raw.insert("modelId".into(), json!(model_id));
    // `modelDefault: undefined` is a key `JSON.stringify` leaves out.
    if let Some(default_value) = catalog
        .model
        .default_value
        .as_ref()
        .filter(|_| state.messages.snapshot.is_some())
    {
        raw.insert("modelDefault".into(), json!(default_value));
    }
    raw.insert("modelLabel".into(), json!(options.option_labels.model));
    raw.insert(
        "descriptors".into(),
        serde_json::to_value(&descriptors).unwrap_or(Value::Null),
    );
    raw.insert(
        "state".into(),
        serde_json::to_value(&options.session_options.state).unwrap_or(Value::Null),
    );
    raw.insert(
        "caps".into(),
        json!({
            "canPickModel": caps.can_pick_model,
            "queuedControls": caps.queued_controls,
            "canSendKey": caps.can_send_key,
        }),
    );
    raw.insert("selectionError".into(), json!(selection_error));
    raw.insert("disabled".into(), json!(!options.can_pick_model));
    let draft = state.session.available_agents.is_some();
    raw.insert("draft".into(), json!(draft));
    raw.insert("nonCliMode".into(), json!(state.session.is_native()));
    Some(ModelMenuContext {
        provider: Some(provider),
        model_id: Some(catalog.model.id.clone()),
        model_label: options.option_labels.model.clone(),
        descriptors: resolved_descriptors(state, options, &descriptors),
        model_value,
        effort_value,
        selection_error,
        disabled: !options.can_pick_model,
        session_key: options.session_key.clone(),
        draft,
        hands_off: crate::menus::chat_switch::hands_off(state),
        keeps_agent: agent_tabs.is_empty()
            && !crate::menus::chat_switch::hands_off(state)
            && !crate::extras::coordinator_threads::is_chief(
                state.session.coordinator_threads.as_deref(),
            ),
        coordinator: crate::menus::options::is_orchestrator(state),
        picks_session_only: state.core.model_picks_session_only,
        raw: Value::Object(raw),
        taking_over: taking_over(state, &agent_tabs),
        agent_tabs,
        draft_agent_id: state.session.session_agent_id.clone(),
        provider_order: crate::menus::picker::agent_tabs::provider_order(state),
        only_neon_hub_runs_opencode: crate::menus::picker::agent_tabs::opencode_agents(state)
            .only_neon_hub(),
    })
}

/// The agent and model of the switch that runs now.
fn taking_over(
    state: &ChatState,
    agent_tabs: &[crate::menus::picker::agent_tabs::ModelMenuAgentTab],
) -> Option<crate::menus::picker::projection::TakingOver> {
    let switch = state.menus.draft_agent_switch.as_ref()?;
    let agent = agent_tabs
        .iter()
        .find(|agent| agent.agent_id == switch.agent_id)?;
    let later = state
        .pickers
        .draft_handoff_model
        .as_ref()
        .filter(|later| later.agent_id == switch.agent_id)
        .map(|later| &later.selection);
    Some(crate::menus::picker::projection::TakingOver {
        provider: agent.provider,
        name: agent.name.clone(),
        model: switch
            .model
            .clone()
            .or_else(|| later.map(|later| later.model.clone())),
        effort: switch
            .effort
            .clone()
            .or_else(|| later.map(|later| later.effort.clone())),
    })
}

/// A new chat whose agent's models chat cannot list (Copilot, an Any ACP agent): no model to
/// pick in place, only the agent tabs.
fn draft_context_without_models(
    state: &ChatState,
    agent_tabs: Vec<crate::menus::picker::agent_tabs::ModelMenuAgentTab>,
) -> ModelMenuContext {
    let draft = state.session.available_agents.is_some();
    let draft_agent_id = state.session.session_agent_id.clone();
    let model_label = agent_tabs
        .iter()
        .find(|agent| Some(&agent.agent_id) == draft_agent_id.as_ref())
        .map(|agent| agent.name.clone());
    ModelMenuContext {
        model_label: model_label.clone(),
        draft,
        raw: json!({
            "provider": Value::Null,
            "modelLabel": model_label,
            "descriptors": [],
            "state": {},
            "selectionError": Value::Null,
            "disabled": false,
            "draft": draft,
            "nonCliMode": state.session.is_native(),
        }),
        taking_over: taking_over(state, &agent_tabs),
        agent_tabs,
        draft_agent_id,
        provider_order: crate::menus::picker::agent_tabs::provider_order(state),
        only_neon_hub_runs_opencode: crate::menus::picker::agent_tabs::opencode_agents(state)
            .only_neon_hub(),
        ..Default::default()
    }
}

/// `others`: the visible descriptors without the Mode row's descriptor, each resolved against the
/// session's option state the way `modelMenuTraits` resolves them one at a time.
fn resolved_descriptors(
    state: &ChatState,
    options: &NativeChatOptions,
    descriptors: &[OptionDescriptor],
) -> Vec<ResolvedOptionDescriptor> {
    let caps = options.caps();
    descriptors
        .iter()
        .filter(|descriptor| !is_mode_button(descriptor))
        .map(|descriptor| ResolvedOptionDescriptor {
            id: descriptor.id.clone(),
            label: descriptor.label.clone(),
            action_label: descriptor.action_label.clone(),
            default_value: descriptor.default_value.clone(),
            held_value: held_value(&options.state, &descriptor.id),
            value_label: option_value_label(&state.menus.model_catalog, descriptor, &options.state),
            rows: resolve_rows(option_rows(descriptor, &options.state, caps)),
        })
        .collect()
}

fn held_value(state: &OptionState, id: &str) -> Option<String> {
    state.get(id).map(|entry| entry.value.clone())
}

/// `rows.sections.flatMap((section) => section.choices)`: the model menu's footer buttons are one
/// flat list, because a button either toggles or opens a side list.
fn resolve_rows(rows: CatalogRows) -> OptionRows {
    match rows {
        CatalogRows::Action { .. } => OptionRows::Action,
        CatalogRows::Toggle {
            checked,
            value,
            disabled,
            exit_plan,
            ..
        } => OptionRows::Toggle {
            checked,
            value,
            disabled,
            exit_plan,
        },
        CatalogRows::Choices { sections, current } => OptionRows::Choices {
            choices: sections
                .iter()
                .flat_map(|section| match section {
                    ChoiceSection::Choices { choices, .. } => choices.iter(),
                    ChoiceSection::Group { choices, .. } => choices.iter(),
                })
                .map(|choice| TraitChoice {
                    value: choice.value.clone(),
                    label: choice.label.clone(),
                })
                .collect(),
            current,
        },
    }
}
