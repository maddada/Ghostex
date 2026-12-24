//! A new chat's picker: one tab per agent the chat can start with, in Settings > Agents order.
//!
//! CDXC:Drafts 2026-11-30 DECISION:
//! User (Q264, option A "One tab per agent"): "We shouldn't have two places where I can click to set the agent. Please only let me set the agent from the bottom left there in the chat box." and "If too many agents to fit the we need to make the list of agents scrollable. Also we need to make the list of tabs match the order we have in settings - Agents page." A new chat's model picker has a tab for every agent of its agent list (`availableAgents`, which gxserver sends in Settings > Agents order; a new chat reads it again each time its picker opens, `actions::model_menu_view`, so a reorder made on another computer or window shows at once), so the agent chip above the chat box is gone. An agent whose models chat can list shows them; any other agent (Copilot, another Any ACP agent than the one the chat runs, Pi before its models are known) shows one "Start with <agent>" row and starts on its own default model. A second agent of the same family (Claude (work)) gets its own tab, and a pick there starts that agent. A started chat's family tabs follow the same order. The tab row scrolls when it does not fit (desktop `option_menu/model_menu/render.rs`, phone `ModelMenuSheet.tsx`). The examples changed on 2026-11-30 with the Kiro, fx and Any ACP model lists the user OK'd (Q253): Kiro and fx tabs list their models once chat knows them (only in a chat that ran that agent; elsewhere they show "Start with"), and so does the tab of the Any ACP agent the chat runs, since only its models are known.
//! SEE-ALSO: `actions::model_menu_pick_action` (what a pick on an agent tab starts), server/src/agents/drafts.rs `available_draft_agents` and `enabled_agent_icons` (the order).

use std::borrow::Cow;

use ghostex_gx_protocol::agent_presets::{
    agent_offers_model, is_neon_hub, NEON_HUB_AGENT_ID, NEON_HUB_ICON, NEON_HUB_NAME,
};
use serde_json::{json, Value};

use crate::menus::option_menus::DraftAgent;
use crate::menus::picker::model_menu::{
    model_menu_favorites_tab, model_menu_has_models, model_menu_opening_tab_in, model_menu_tabs_in,
    ModelMenuEntries, ModelMenuTab, ModelMenuTabId, MODEL_MENU_PROVIDERS,
};
use crate::menus::picker::model_picker::{model_picker_provider, ModelPickerProvider};
use crate::state::ChatState;

/// A "Start with <agent>" row's key is this prefix and the agent's id.
pub const START_ROW_KEY_PREFIX: &str = "start:";

/// One agent of a new chat's agent list, as its tab needs it.
#[derive(Clone, Debug, PartialEq)]
pub struct ModelMenuAgentTab {
    pub agent_id: String,
    pub name: String,
    pub icon: Option<String>,
    /// The model family whose models the tab lists, when chat knows it.
    pub provider: Option<ModelPickerProvider>,
}

/// The agents this chat can start or go on with, in their order (Settings > Agents); empty for a
/// started chat that keeps its agent (`menus/chat_switch.rs`).
pub fn agent_tabs(state: &ChatState) -> Vec<ModelMenuAgentTab> {
    DraftAgent::list(crate::menus::chat_switch::agents(state))
        .unwrap_or_default()
        .into_iter()
        .map(|agent| {
            let provider = model_picker_provider(agent.icon.as_deref())
                .or_else(|| model_picker_provider(agent.base_agent_id.as_deref()))
                // The Any ACP tab lists the models of the agent this chat runs, so only that
                // agent's tab is the Any ACP tab; another Any ACP agent starts on its own default.
                .filter(|provider| {
                    *provider != ModelPickerProvider::Acp
                        || state.session.session_agent_id.as_deref()
                            == Some(agent.agent_id.as_str())
                });
            ModelMenuAgentTab {
                provider,
                agent_id: agent.agent_id,
                name: agent.name,
                icon: agent.icon,
            }
        })
        .collect()
}

/// The model families in Settings > Agents order (the first agent of each family places it),
/// then every other family in the picker's own order.
pub fn provider_order(state: &ChatState) -> Vec<ModelPickerProvider> {
    let mut order: Vec<ModelPickerProvider> = Vec::new();
    for icon in state.session.enabled_agent_icons.iter().flatten() {
        if let Some(provider) = model_picker_provider(Some(icon)) {
            if MODEL_MENU_PROVIDERS.contains(&provider) && !order.contains(&provider) {
                order.push(provider);
            }
        }
    }
    for provider in MODEL_MENU_PROVIDERS {
        if !order.contains(&provider) {
            order.push(provider);
        }
    }
    order
}

/// The rows agent `agent_id` offers. Neon Hub runs OpenCode on one of its providers, so its
/// OpenCode rows are that provider's alone, under Neon Hub's name and logo; every other agent
/// offers its whole family.
pub fn offered_entries<'a>(
    entries: &'a ModelMenuEntries,
    agent_id: Option<&str>,
) -> Cow<'a, ModelMenuEntries> {
    if !agent_id.is_some_and(is_neon_hub) {
        return Cow::Borrowed(entries);
    }
    let mut offered = as_neon_hub(entries);
    if let Some(rows) = offered.get_mut(ModelPickerProvider::OpenCode.as_str()) {
        rows.retain(|entry| agent_offers_model(NEON_HUB_AGENT_ID, &entry.value));
    }
    Cow::Owned(offered)
}

/// Every agent's rows as a chat of agent `agent_id` names them: in a Neon Hub chat the gateway's
/// models are Neon Hub's.
pub fn named_entries<'a>(
    entries: &'a ModelMenuEntries,
    agent_id: Option<&str>,
) -> Cow<'a, ModelMenuEntries> {
    if agent_id.is_some_and(is_neon_hub) {
        Cow::Owned(as_neon_hub(entries))
    } else {
        Cow::Borrowed(entries)
    }
}

/// `entries` with the gateway's models under Neon Hub's name and logo.
fn as_neon_hub(entries: &ModelMenuEntries) -> ModelMenuEntries {
    let mut named = entries.clone();
    for entry in named
        .get_mut(ModelPickerProvider::OpenCode.as_str())
        .into_iter()
        .flatten()
        .filter(|entry| agent_offers_model(NEON_HUB_AGENT_ID, &entry.value))
    {
        entry.icon = NEON_HUB_ICON.to_string();
        entry.agent_name = NEON_HUB_NAME.to_string();
    }
    named
}

/// The turned-on agents that run OpenCode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OpenCodeAgents {
    pub neon_hub: bool,
    /// Any other: OpenCode itself or a custom agent on it, whatever its logo.
    pub others: bool,
}

impl OpenCodeAgents {
    /// Neon Hub alone, so a tab that belongs to no one agent offers its models alone.
    pub fn only_neon_hub(self) -> bool {
        self.neon_hub && !self.others
    }
}

/// Read from the chat's agent list, else from the icons of the agents turned on, where gxserver
/// sends `neon` for Neon Hub only (`enabled_agent_icons` in server/src/agents/drafts.rs).
pub fn opencode_agents(state: &ChatState) -> OpenCodeAgents {
    let mut found = OpenCodeAgents::default();
    let mut add = |neon_hub: bool| match neon_hub {
        true => found.neon_hub = true,
        false => found.others = true,
    };
    let tabs = agent_tabs(state);
    if tabs.is_empty() {
        for icon in state.session.enabled_agent_icons.iter().flatten() {
            if model_picker_provider(Some(icon)) == Some(ModelPickerProvider::OpenCode) {
                add(icon == NEON_HUB_ICON || is_neon_hub(icon));
            }
        }
    } else {
        for agent in tabs {
            if agent.provider == Some(ModelPickerProvider::OpenCode) {
                add(is_neon_hub(&agent.agent_id));
            }
        }
    }
    found
}

/// The first agent of the chat's list that runs `provider` and offers `model`.
pub fn agent_offering<'a>(
    tabs: &'a [ModelMenuAgentTab],
    provider: ModelPickerProvider,
    model: &str,
) -> Option<&'a ModelMenuAgentTab> {
    tabs.iter().find(|agent| {
        agent.provider == Some(provider) && agent_offers_model(&agent.agent_id, model)
    })
}

/// What the open tab lists.
#[derive(Clone, Debug, PartialEq)]
pub enum OpenTab<'a> {
    /// The favorites tab or a family's models; `agent` is set on a new chat's agent tab.
    Models {
        tab: ModelMenuTabId,
        agent: Option<&'a ModelMenuAgentTab>,
    },
    /// An agent whose models chat cannot list: its one "Start with" row.
    Start(&'a ModelMenuAgentTab),
}

impl OpenTab<'_> {
    /// The favorites or family tab whose models are listed; `None` on a "Start with" tab.
    pub fn models_tab(&self) -> Option<ModelMenuTabId> {
        match self {
            Self::Models { tab, .. } => Some(tab.clone()),
            Self::Start(_) => None,
        }
    }
}

/// The tab the picker opens on: in a new chat its own agent's tab.
pub fn opening_tab(
    tabs: &[ModelMenuAgentTab],
    draft_agent_id: Option<&str>,
    entries: &ModelMenuEntries,
    provider: Option<ModelPickerProvider>,
    order: &[ModelPickerProvider],
) -> ModelMenuTabId {
    if tabs.is_empty() {
        return model_menu_opening_tab_in(entries, provider, order);
    }
    tabs.iter()
        .find(|agent| Some(agent.agent_id.as_str()) == draft_agent_id)
        .or_else(|| tabs.first())
        .map(|agent| ModelMenuTabId::agent(&agent.agent_id))
        .unwrap_or(ModelMenuTabId::Favorites)
}

/// Resolves the open tab against the agent list. An agent tab whose agent has left the list
/// opens the chat's own agent instead.
pub fn resolve<'a>(
    tab: &ModelMenuTabId,
    tabs: &'a [ModelMenuAgentTab],
    draft_agent_id: Option<&str>,
    entries: &ModelMenuEntries,
) -> OpenTab<'a> {
    let Some(agent_id) = tab.agent_id() else {
        return OpenTab::Models {
            tab: tab.clone(),
            agent: None,
        };
    };
    let agent = tabs
        .iter()
        .find(|agent| agent.agent_id == agent_id)
        .or_else(|| {
            tabs.iter()
                .find(|agent| Some(agent.agent_id.as_str()) == draft_agent_id)
        })
        .or_else(|| tabs.first());
    match agent {
        Some(agent) => match agent
            .provider
            .filter(|provider| model_menu_has_models(entries, *provider))
        {
            Some(provider) => OpenTab::Models {
                tab: ModelMenuTabId::Provider(provider),
                agent: Some(agent),
            },
            None => OpenTab::Start(agent),
        },
        None => OpenTab::Models {
            tab: ModelMenuTabId::Favorites,
            agent: None,
        },
    }
}

/// The tab row: favorites, then a new chat's agents or a started chat's families.
pub fn tabs(
    tabs: &[ModelMenuAgentTab],
    entries: &ModelMenuEntries,
    open: &ModelMenuTabId,
    open_agent: Option<&str>,
    order: &[ModelPickerProvider],
) -> Vec<ModelMenuTab> {
    if tabs.is_empty() {
        return model_menu_tabs_in(entries, open.clone(), order);
    }
    let mut row = vec![model_menu_favorites_tab(*open == ModelMenuTabId::Favorites)];
    row.extend(tabs.iter().map(|agent| ModelMenuTab {
        id: ModelMenuTabId::agent(&agent.agent_id).as_str().to_string(),
        icon: agent.icon.clone(),
        name: agent.name.clone(),
        active: open_agent == Some(agent.agent_id.as_str()),
        handoff: false,
    }));
    row
}

/// The one row of an agent whose models chat cannot list. It has no star: favorites hold models.
/// `draft` is a new chat; a started one goes on with the agent.
pub fn start_row(agent: &ModelMenuAgentTab, selected: bool, draft: bool) -> Value {
    let (label, description) = if draft {
        (
            format!("Start with {}", agent.name),
            format!("Starts {} on its own default model.", agent.name),
        )
    } else {
        (
            format!("Switch to {}", agent.name),
            format!(
                "Continues this chat with {} on its own default model.",
                agent.name
            ),
        )
    };
    json!({
        "icon": agent.icon.clone().unwrap_or_default(),
        "agentName": agent.name,
        "value": "",
        "label": label,
        "description": description,
        "variants": [],
        "key": format!("{START_ROW_KEY_PREFIX}{}", agent.agent_id),
        "favorite": false,
        "selected": selected,
        "shortcut": 1,
        "showAgent": false,
        "efforts": [],
        "effort": "",
        "start": true,
    })
}
