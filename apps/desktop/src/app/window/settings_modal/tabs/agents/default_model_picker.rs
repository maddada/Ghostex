//! Settings > Agents' per-agent Default model row: the new session's model picker
//! (fields/model_picker.rs) with only that agent's tab, for the model and effort new chats and
//! threads of the agent start on (`agentDefaultModels.<family>`, `agentDefaultEfforts.<family>`,
//! read by server/src/agent_model_pins.rs `resolve_launch_default`). gxserver projects the picker
//! for the pick this row sends (`/api/agentDefaultModelMenu`); this page saves the answer.
//!
//! See CDXC:AgentProviders 2026-12-08 DECISION in server/src/server/agent_default_model_menu.rs.

use super::super::super::fields::model_picker::{
    ModelPickerConfig, ModelPickerEvent, ModelPickerField,
};
use super::super::super::fields::row::{RowSpec, setting_row};
use super::super::super::palette::SettingsPalette;
use super::AgentsTab;
use ghostex_gx_chat_core::menus::catalog::{AgentModelCatalog, CatalogModel};
use gpui::{AnyElement, AppContext as _, Context, Entity, IntoElement as _, SharedString};
use serde_json::{Value, json};

/// Settings key for the per-agent default effort map (`{ "<family>": "<effort>" }`).
pub(super) const AGENT_DEFAULT_EFFORTS: &str = "agentDefaultEfforts";
const ENDPOINT: &str = "/api/agentDefaultModelMenu";

/// One agent's row: its picker, and the last call that failed (shown under the row).
pub(super) struct DefaultModelPicker {
    field: Entity<ModelPickerField>,
    error: Option<String>,
}

/// What the row shows: the agent, the model new chats start on now and whether the user chose it.
pub(super) struct DefaultModelRow<'a> {
    pub(super) agent_id: &'a str,
    /// The agent's icon, which names its picker tab and its logo.
    pub(super) icon: &'a str,
    /// The settings maps' key for the agent (`canonical_model_family`).
    pub(super) family: &'a str,
    pub(super) model: &'a CatalogModel,
    pub(super) catalog: &'a AgentModelCatalog,
}

impl AgentsTab {
    /// The agent's picker, made the first time its row draws.
    fn default_model_picker(
        &mut self,
        agent_id: &str,
        family: &str,
        cx: &mut Context<Self>,
    ) -> Entity<ModelPickerField> {
        if let Some(picker) = self.default_model_pickers.get(agent_id) {
            return picker.field.clone();
        }
        let store = self.store.clone();
        let id = SharedString::from(format!("agent-default-model-{agent_id}"));
        let field = cx.new(|_| {
            ModelPickerField::new(
                store,
                ModelPickerConfig {
                    id,
                    endpoint: ENDPOINT,
                    menu_op: "menu",
                    pick_op: "pick",
                    extra: None,
                },
            )
        });
        let (key, save_family) = (agent_id.to_string(), family.to_string());
        cx.subscribe(
            &field,
            move |page: &mut Self, _, event: &ModelPickerEvent, cx| {
                let error = match event {
                    ModelPickerEvent::Picked(answer) => {
                        let text = |name: &str| answer["pick"][name].as_str().unwrap_or_default();
                        if !text("model").is_empty() {
                            page.set_default_model(&save_family, text("model").to_string(), cx);
                            page.set_default_effort(&save_family, text("effort"), cx);
                        }
                        None
                    }
                    ModelPickerEvent::Failed(error) => Some(error.clone()),
                };
                if let Some(picker) = page.default_model_pickers.get_mut(&key) {
                    picker.error = error;
                }
                cx.notify();
            },
        )
        .detach();
        self.default_model_pickers.insert(
            agent_id.to_string(),
            DefaultModelPicker {
                field: field.clone(),
                error: None,
            },
        );
        field
    }

    /// The Default model row: the button reads the model and effort new chats start on.
    pub(super) fn default_model_picker_row(
        &mut self,
        p: &SettingsPalette,
        row: DefaultModelRow<'_>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let offered = |value: &str| row.model.efforts.iter().any(|effort| effort == value);
        let saved = self
            .store
            .read(cx)
            .value(AGENT_DEFAULT_EFFORTS)
            .get(row.family)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| offered(value))
            .map(str::to_string);
        // Without a saved level the model starts on its own (the chat picker's middle level when
        // the agent names none), as gxserver's launch does.
        let effort = saved
            .or_else(|| {
                row.model
                    .default_effort
                    .clone()
                    .filter(|value| offered(value))
            })
            .or_else(|| row.model.efforts.get(row.model.efforts.len() / 2).cloned())
            .unwrap_or_default();
        let label = if effort.is_empty() {
            row.model.label.clone()
        } else {
            format!(
                "{} · {}",
                row.model.label,
                row.catalog.effort_label(&effort)
            )
        };
        let field = self.default_model_picker(row.agent_id, row.family, cx);
        // Neon Hub's tab is OpenCode's with its own models, so it is asked for by id.
        let menu_agent = if ghostex_gx_protocol::agent_presets::is_neon_hub(row.agent_id) {
            row.agent_id
        } else {
            row.icon
        };
        let params = json!({ "agent": menu_agent, "model": row.model.value, "effort": effort });
        field.update(cx, |field, _| {
            field.sync(p, label, Some(row.icon.to_string()), params, false)
        });
        let mut spec = RowSpec::new("Default model").description(
            "Model and effort new chats and threads of this agent start on. Overrides the last model picked in chat.",
        );
        if let Some(error) = self
            .default_model_pickers
            .get(row.agent_id)
            .and_then(|picker| picker.error.clone())
        {
            spec = spec.hint(error);
        }
        setting_row(
            p,
            SharedString::from(format!("agent-default-model-row-{}", row.agent_id)),
            spec,
            None,
            field.into_any_element(),
            cx,
        )
    }

    fn set_default_effort(&mut self, family: &str, effort: &str, cx: &mut Context<Self>) {
        let mut map = self
            .store
            .read(cx)
            .value(AGENT_DEFAULT_EFFORTS)
            .as_object()
            .cloned()
            .unwrap_or_default();
        let changed = if effort.is_empty() {
            map.remove(family).is_some()
        } else {
            map.insert(family.to_string(), json!(effort)).as_ref() != Some(&json!(effort))
        };
        if changed {
            self.save(AGENT_DEFAULT_EFFORTS, Value::Object(map), cx);
        }
    }
}
