//! The two dropdowns people come to Settings > Agents for, on an agent's row in the list and on its
//! own page: the model new chats start on, and what the agent may do without asking.
use super::super::super::catalog::SettingOption;
use super::super::super::fields::{
    fitted_select_width, settings_select, settings_select_described, skeleton,
};
use super::super::super::palette::SettingsPalette;
use super::AgentsTab;
use super::default_model_picker::DefaultModelRow;
use super::model::{AgentButton, permission_mode_options, supports_accept_all};
use ghostex_gx_chat_core::menus::catalog;
use gpui::{AnyElement, Context, IntoElement as _, SharedString, Window};
use serde_json::Value;

/// How wide the two are on a row of the list, and the gap between them.
/// What it may do grows with the app's language ([`AgentsTab::permission_width`]).
/// The model's fits "Gemini 4 Neon · Medium", and gives way to the least where a longer language
/// needs the room.
pub(super) const ROW_MODEL_WIDTH: f32 = 215.0;
pub(super) const ROW_MODEL_WIDTH_LEAST: f32 = 196.0;
/// The same on an agent's own page, with its logo.
pub(super) const PAGE_MODEL_WIDTH: f32 = 240.0;
pub(super) const ROW_PERMISSION_WIDTH: f32 = 190.0;
/// "Ask for risky things" in the longest language fits.
const PERMISSION_WIDTH_MAX: f32 = 290.0;
pub(super) const ROW_CONTROL_GAP: f32 = 10.0;

pub(super) enum ModelControl {
    Pick {
        control: AnyElement,
        description: &'static str,
        /// What went wrong with the last pick.
        error: Option<String>,
    },
    /// Neon Hub while OpenCode lists no Neon models.
    NoNeonModels,
}

/// What the agent may do as it is saved, `inherit` when it has no answer of its own.
pub(super) fn permission_mode(agent: &AgentButton) -> &str {
    agent
        .accept_all_mode
        .as_deref()
        .filter(|mode| !mode.is_empty())
        .unwrap_or("inherit")
}

/// The agent has no answer of its own to what it may do, so it follows Agent Permissions.
pub(super) fn follows_every_agent(agent: &AgentButton) -> bool {
    permission_mode(agent) == "inherit"
}

impl AgentsTab {
    /// Settings > Agent Permissions' answer, in its words.
    pub(super) fn every_agents_permission(&self, cx: &Context<Self>) -> String {
        ghostex_settings_catalog::permission_level::computer_level(self.store.read(cx).settings())
            .label()
            .to_string()
    }

    /// The one width at which none of these agents' dropdowns for what they may do cuts off its
    /// words: some languages need more than `least`.
    pub(super) fn permission_width<'a>(
        &self,
        agents: impl IntoIterator<Item = &'a AgentButton>,
        least: f32,
        window: &Window,
        cx: &Context<Self>,
    ) -> f32 {
        let every_agent = self.every_agents_permission(cx);
        let words: Vec<String> = agents
            .into_iter()
            .map(|agent| {
                if follows_every_agent(agent) {
                    return every_agent.clone();
                }
                let mode = permission_mode(agent);
                permission_mode_options(&agent.agent_id, agent.icon.as_deref(), &every_agent)
                    .into_iter()
                    .find(|(option, _)| option.value == mode)
                    .map(|(option, _)| option.label)
                    .unwrap_or_default()
            })
            .collect();
        fitted_select_width(
            words.iter().map(String::as_str),
            least,
            PERMISSION_WIDTH_MAX,
            window,
        )
    }

    /// The dropdown for what an agent may do. While the agent follows Agent Permissions it reads
    /// that page's answer in grey.
    pub(super) fn permission_control(
        &mut self,
        p: &SettingsPalette,
        agent: &AgentButton,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let every_agent = self.every_agents_permission(cx);
        let inherits = follows_every_agent(agent);
        let mode = permission_mode(agent).to_string();
        let save_agent = agent.clone();
        let fixed = !supports_accept_all(&agent.agent_id, agent.icon.as_deref());
        let waits = self.list_waits();
        settings_select_described(
            self,
            p,
            SharedString::from(format!("agent-permission-{}", agent.agent_id)),
            &permission_mode_options(&agent.agent_id, agent.icon.as_deref(), &every_agent),
            &mode,
            Some(width),
            fixed || waits.is_some(),
            if fixed {
                Some("Ghostex can't change this for this agent.".into())
            } else {
                waits
            },
            inherits.then(|| SharedString::from(every_agent.clone())),
            move |page: &mut Self, value, _window, cx| page.save_agent_mode(&save_agent, value, cx),
            window,
            cx,
        )
    }

    /// The dropdown for the model an agent's new chats start on; `None` for an agent Ghostex knows
    /// no models of.
    pub(super) fn model_control(
        &mut self,
        p: &SettingsPalette,
        agent: &AgentButton,
        width: f32,
        with_logo: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<ModelControl> {
        let lineups = crate::app::gx_chat::current_model_catalog()?;
        let family = super::model::default_model_key(agent).to_string();
        let lineup = catalog::agent_lineup(&lineups, &family)
            .map(std::borrow::Cow::into_owned)
            .or_else(|| lineups.agents.get(&agent.agent_id).cloned())?;
        let options: Vec<SettingOption> = lineup
            .models
            .iter()
            .filter(|model| {
                !catalog::is_placeholder_model_value(&model.value)
                    && !catalog::is_placeholder_model_label(&model.label)
            })
            .map(|model| SettingOption {
                label: model.label.clone(),
                value: model.value.clone(),
            })
            .collect();
        if options.is_empty() {
            return ghostex_gx_protocol::agent_presets::is_neon_hub(&agent.agent_id)
                .then_some(ModelControl::NoNeonModels);
        }
        let offered = |value: &str| options.iter().any(|option| option.value == value);
        let explicit = self
            .store
            .read(cx)
            .value("agentDefaultModels")
            .get(&family)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| offered(value))
            .map(str::to_string);
        let remembered = self
            .agent_model_pins
            .get(&family)
            .filter(|value| offered(value))
            .cloned();
        // Without a pick here it is the one last used, which comes with the list.
        let unknown = explicit.is_none() && self.roster_unread;
        let shown = |control: AnyElement| match unknown {
            true => skeleton(p, control).into_any_element(),
            false => control,
        };
        let current = explicit.or(remembered).unwrap_or_else(|| {
            catalog::preferred_default_model(&family, &lineup)
                .map(|model| model.value.clone())
                .unwrap_or_else(|| options[0].value.clone())
        });
        let icon = agent.icon.as_deref().unwrap_or(&agent.agent_id);
        // An agent the new session's picker has a tab for picks its model and effort there
        // (default_model_picker.rs); any other keeps the list.
        let has_tab =
            ghostex_gx_chat_core::menus::picker::model_picker::model_picker_provider(Some(icon))
                .is_some();
        if let Some(model) = lineup
            .models
            .iter()
            .find(|model| model.value == current)
            .filter(|_| has_tab)
        {
            let (control, error) = self.default_model_picker_control(
                p,
                DefaultModelRow {
                    agent_id: &agent.agent_id,
                    icon,
                    family: &family,
                    model,
                    catalog: &lineups,
                },
                width,
                with_logo,
                cx,
            );
            return Some(ModelControl::Pick {
                control: shown(control),
                description: "Model and effort new chats and threads of this agent start on. Overrides the last model picked in chat.",
                error,
            });
        }
        let control = settings_select(
            self,
            p,
            SharedString::from(format!("agent-default-model-{}", agent.agent_id)),
            &options,
            &current,
            Some(width),
            false,
            None,
            move |page: &mut Self, value, _window, cx| page.set_default_model(&family, value, cx),
            window,
            cx,
        );
        Some(ModelControl::Pick {
            control: shown(control),
            description: "Model new chats and threads of this agent start on. Overrides the last model picked in chat.",
            error: None,
        })
    }
}
