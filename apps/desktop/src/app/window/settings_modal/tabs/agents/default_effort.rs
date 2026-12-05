//! The `↳ Default effort` row under OpenCode's Default model in Settings > Agents: the effort new
//! OpenCode chats and threads start on with that model (`agentDefaultEfforts.opencode`). It shows
//! only while a Default model is chosen and that model has levels, and lists only that model's
//! levels; gxserver starts on the model's own level when the saved one is not among them
//! (server/src/agent_model_pins.rs `resolve_launch_default`, where the user's decision is).

use super::super::super::catalog::SettingOption;
use super::super::super::fields::{RowSpec, SELECT_WIDTH, setting_row, settings_select};
use super::super::super::palette::SettingsPalette;
use super::AgentsTab;
use ghostex_gx_chat_core::menus::catalog::{AgentModelCatalog, CatalogModel};
use gpui::{AnyElement, Context, SharedString, Window};
use serde_json::{Value, json};

/// Settings key for the per-agent default effort map (`{ "<family>": "<effort>" }`).
pub(super) const AGENT_DEFAULT_EFFORTS: &str = "agentDefaultEfforts";

/// The agents whose panel offers the row.
fn offers_default_effort(family: &str) -> bool {
    family == "opencode"
}

impl AgentsTab {
    /// The row for `model` (the agent's chosen Default model), or `None` when it has no levels.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn default_effort_row(
        &mut self,
        p: &SettingsPalette,
        agent_id: &str,
        family: &str,
        model: &CatalogModel,
        catalog: &AgentModelCatalog,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !offers_default_effort(family) || model.efforts.is_empty() {
            return None;
        }
        let options: Vec<SettingOption> = model
            .efforts
            .iter()
            .map(|effort| SettingOption {
                label: catalog.effort_label(effort),
                value: effort.clone(),
            })
            .collect();
        let offered = |value: &str| model.efforts.iter().any(|effort| effort == value);
        let saved = self
            .store
            .read(cx)
            .value(AGENT_DEFAULT_EFFORTS)
            .get(family)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| offered(value))
            .map(str::to_string);
        // Without a saved level the model starts on its own (the chat picker's middle level when
        // OpenCode names none).
        let current = saved
            .or_else(|| model.default_effort.clone().filter(|value| offered(value)))
            .unwrap_or_else(|| model.efforts[model.efforts.len() / 2].clone());
        let save_family = family.to_string();
        let select = settings_select(
            self,
            p,
            SharedString::from(format!("agent-default-effort-{agent_id}")),
            &options,
            &current,
            Some(SELECT_WIDTH),
            false,
            None,
            move |page: &mut Self, value, _window, cx| {
                page.set_default_effort(&save_family, value, cx);
            },
            window,
            cx,
        );
        Some(setting_row(
            p,
            SharedString::from(format!("agent-default-effort-row-{agent_id}")),
            RowSpec::new("Default effort")
                .dependent()
                .description(
                    "Effort new chats and threads start on with this model. Lists only the levels this model has in OpenCode.",
                ),
            None,
            select,
            cx,
        ))
    }

    fn set_default_effort(&mut self, family: &str, effort: String, cx: &mut Context<Self>) {
        let mut map = self
            .store
            .read(cx)
            .value(AGENT_DEFAULT_EFFORTS)
            .as_object()
            .cloned()
            .unwrap_or_default();
        map.insert(family.to_string(), json!(effort));
        self.save(AGENT_DEFAULT_EFFORTS, Value::Object(map), cx);
    }
}
