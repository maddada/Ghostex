//! Settings > Agents' Quick tasks model row: the new session's model picker
//! (fields/model_picker.rs) over the agents Ghostex can run a quick task on, with an "Off" row and
//! a "Custom command" row while the page's Power User Flags show (or it is the pick). gxserver projects the picker and
//! answers a pick (server/src/server/title_agent_menu.rs); this page saves it as
//! `sessionTitleGenerationAgent`, `sessionTitleGenerationModel` and `sessionTitleGenerationEffort`.
//!
//! See CDXC:SessionTitles 2026-12-08 DECISION on `TitleModelPick`
//! (server/src/server/title_generation/title_command.rs).

use super::super::super::fields::model_picker::{
    ExtraRow, ModelPickerConfig, ModelPickerEvent, ModelPickerField,
};
use super::super::super::fields::row::{PageAction, RowSpec, setting_row};
use super::super::super::palette::SettingsPalette;
use super::super::super::store::{SettingsStore, store_gxserver_rpc};
use super::AgentsTab;
use gpui::{AnyElement, AppContext as _, Context, Entity, IntoElement as _};
use serde_json::{Value, json};
use std::time::Duration;

pub(super) const TITLE_AGENT: &str = "sessionTitleGenerationAgent";
pub(super) const TITLE_MODEL: &str = "sessionTitleGenerationModel";
pub(super) const TITLE_EFFORT: &str = "sessionTitleGenerationEffort";
/// The agent value that turns quick tasks off (CDXC:SessionTitles 2026-12-09 DECISION on
/// `quick_tasks_off` in server/src/server/title_generation/title_command.rs).
pub(super) const QUICK_TASKS_OFF: &str = "off";
const ENDPOINT: &str = "/api/titleAgentMenu";
const CALL_TIMEOUT: Duration = Duration::from_secs(10);

/// The row's picker and how its button reads.
pub(super) struct TitlePicker {
    field: Entity<ModelPickerField>,
    /// The saved pick (`agent|model|effort`) and gxserver's label for it.
    label: Option<(String, Value)>,
    /// The pick whose label is being asked for.
    asking: Option<String>,
    /// The last call that failed, shown under the row until the next pick.
    error: Option<String>,
}

/// What the row shows: the saved pick, how it reads and whether it can run.
pub(super) struct TitleRow {
    pub(super) agent: String,
    pub(super) model: String,
    pub(super) effort: String,
    /// The agent's name, for the fallback label and the Unavailable hint.
    pub(super) agent_name: String,
    /// The agent is switched off (never Custom, never before the agent list has loaded).
    pub(super) unavailable: bool,
    /// The Custom command row is offered.
    pub(super) show_custom: bool,
    /// Quick tasks are off.
    pub(super) off: bool,
}

fn pick_key(agent: &str, model: &str, effort: &str) -> String {
    format!("{agent}|{model}|{effort}")
}

pub(super) fn title_picker(
    store: &Entity<SettingsStore>,
    cx: &mut Context<AgentsTab>,
) -> TitlePicker {
    let field = cx.new(|_| {
        ModelPickerField::new(
            store.clone(),
            ModelPickerConfig {
                id: "title-agent".into(),
                endpoint: ENDPOINT,
                menu_op: "menu",
                pick_op: "pick",
                extra: Some(ExtraRow {
                    label: "Custom command",
                    detail: "Runs Custom Title Command with the prompt on stdin",
                    selected_key: "custom",
                    change: json!({ "custom": true }),
                }),
            },
        )
        .with_no_agent_hint(
            "No models available. Sign in to your agent in the terminal or turn on another agent in Settings > Agents.",
        )
        .with_always_row(ExtraRow {
            label: "Off",
            detail: "No automatic names, Generate name, Catch me up or board item names",
            selected_key: "off",
            change: json!({ "off": true }),
        })
    });
    cx.subscribe(
        &field,
        |page: &mut AgentsTab, _, event: &ModelPickerEvent, cx| {
            match event {
                ModelPickerEvent::Picked(answer) => {
                    let pick = &answer["pick"];
                    let text = |key: &str| pick[key].as_str().unwrap_or_default().to_string();
                    let (agent, model, effort) = (text("agent"), text("model"), text("effort"));
                    if agent.is_empty() {
                        return;
                    }
                    page.title_picker.error = None;
                    if answer["label"].is_object() {
                        page.title_picker.label =
                            Some((pick_key(&agent, &model, &effort), answer["label"].clone()));
                    }
                    page.save(TITLE_AGENT, json!(agent), cx);
                    page.save(TITLE_MODEL, json!(model), cx);
                    page.save(TITLE_EFFORT, json!(effort), cx);
                }
                ModelPickerEvent::Failed(error) => page.title_picker.error = Some(error.clone()),
            }
            cx.notify();
        },
    )
    .detach();
    TitlePicker {
        field,
        label: None,
        asking: None,
        error: None,
    }
}

impl AgentsTab {
    /// Asks gxserver how the saved pick reads, once per pick.
    fn ask_title_label(&mut self, row: &TitleRow, cx: &mut Context<Self>) {
        let key = pick_key(&row.agent, &row.model, &row.effort);
        if self
            .title_picker
            .label
            .as_ref()
            .is_some_and(|(known, _)| *known == key)
            || self.title_picker.asking.as_deref() == Some(key.as_str())
        {
            return;
        }
        self.title_picker.asking = Some(key.clone());
        let this = cx.weak_entity();
        store_gxserver_rpc(
            &self.store.clone(),
            ENDPOINT,
            json!({ "op": "label", "agent": row.agent, "model": row.model, "effort": row.effort }),
            CALL_TIMEOUT,
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    if page.title_picker.asking.as_deref() == Some(key.as_str()) {
                        page.title_picker.asking = None;
                    }
                    // An older gxserver has no label: the button keeps the agent's name.
                    if let Ok(label) = result
                        && label.is_object()
                    {
                        page.title_picker.label = Some((key, label));
                        cx.notify();
                    }
                });
            },
            cx,
        );
    }

    /// The Quick tasks model row with its picker.
    pub(super) fn title_agent_row(
        &mut self,
        p: &SettingsPalette,
        row: TitleRow,
        spec: RowSpec,
        reset: PageAction<Self>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.ask_title_label(&row, cx);
        let key = pick_key(&row.agent, &row.model, &row.effort);
        let known = self
            .title_picker
            .label
            .as_ref()
            .filter(|(known, _)| *known == key)
            .map(|(_, label)| label.clone());
        let label = if row.off {
            "Off".to_string()
        } else if row.unavailable {
            format!("Unavailable ({})", row.agent_name)
        } else {
            known
                .as_ref()
                .and_then(|label| label["label"].as_str().map(str::to_owned))
                .unwrap_or_else(|| row.agent_name.clone())
        };
        let icon = (row.agent != "custom" && !row.off).then(|| {
            known
                .as_ref()
                .and_then(|label| label["icon"].as_str().map(str::to_owned))
                .unwrap_or_else(|| row.agent.clone())
        });
        let params = json!({ "agent": row.agent, "model": row.model, "effort": row.effort });
        // A failed call first, then the big-model warning gxserver sends with the label
        // (CDXC:SessionTitles 2026-12-09 DECISION on `heavy_pick_warning` in
        // server/src/server/title_agent_menu.rs); an Unavailable hint is already on `spec`.
        let warning = known
            .as_ref()
            .and_then(|label| label["warning"].as_str().map(str::to_owned));
        let spec = match (self.title_picker.error.clone(), warning) {
            (Some(error), _) if !row.unavailable => spec.hint(error),
            (None, Some(warning)) if !row.unavailable && !row.off => spec.hint(warning),
            _ => spec,
        };
        let field = self.title_picker.field.clone();
        field.update(cx, |field, _| {
            field.sync(p, label, icon, params, row.show_custom)
        });
        setting_row(
            p,
            "titleGenerationAgent",
            spec,
            Some(reset),
            field.into_any_element(),
            cx,
        )
    }
}
