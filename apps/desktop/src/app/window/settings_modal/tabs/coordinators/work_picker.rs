//! Settings > Coordinators' Thread models rows: each kind of work opens the new session's model
//! picker (fields/model_picker.rs) to pick the agent, model and effort its threads start on.
//! gxserver projects the picker over the agents that can start threads and saves a pick into the
//! shared setup (`/api/coordinatorWorkMenu`, server/src/server/coordinator_work_menu.rs); its
//! answer carries the page, so the buttons read the new pick at once.
//!
//! See CDXC:Coordinators 2026-12-08 DECISION in server/src/server/coordinator_work_menu.rs.

use super::super::super::fields::model_picker::{
    ModelPickerConfig, ModelPickerEvent, ModelPickerField,
};
use super::super::super::fields::row::{RowSpec, setting_row};
use super::super::super::palette::SettingsPalette;
use super::super::super::store::SettingsStore;
use super::{CoordinatorsTab, agent_name, text};
use gpui::{AnyElement, AppContext as _, Context, Entity, IntoElement as _, SharedString};
use serde_json::{Value, json};

const ENDPOINT: &str = "/api/coordinatorWorkMenu";

/// The three rows' pickers, in the page's order (large, focused, simple).
pub(super) type WorkPickers = [Entity<ModelPickerField>; 3];

/// Makes the three pickers; a pick's answer is the page's new state.
pub(super) fn work_pickers(
    store: &Entity<SettingsStore>,
    cx: &mut Context<CoordinatorsTab>,
) -> WorkPickers {
    [
        "coordinator-work-large",
        "coordinator-work-focused",
        "coordinator-work-simple",
    ]
    .map(|id| {
        let field = cx.new(|_| {
            ModelPickerField::new(
                store.clone(),
                ModelPickerConfig {
                    id: id.into(),
                    endpoint: ENDPOINT,
                    menu_op: "menu",
                    pick_op: "pick",
                    extra: None,
                },
            )
        });
        cx.subscribe(
            &field,
            |page: &mut CoordinatorsTab, _, event: &ModelPickerEvent, cx| {
                match event {
                    ModelPickerEvent::Picked(answer) => {
                        if answer["page"].is_object() {
                            page.view = Some(answer["page"].clone());
                            page.error = None;
                        }
                    }
                    ModelPickerEvent::Failed(error) => page.error = Some(error.clone()),
                }
                cx.notify();
            },
        )
        .detach();
        field
    })
}

/// How a saved pick reads on its button: the model and effort ("Opus 5.5 · High") beside the
/// agent's logo, or the agent's name when it starts on its own model.
fn pick_label(pick: &Value) -> String {
    let model = text(pick, "modelLabel");
    let effort = text(pick, "effortLabel");
    match (model.is_empty(), effort.is_empty()) {
        (true, _) => agent_name(text(pick, "agentLabel")).to_string(),
        (false, true) => model.to_string(),
        (false, false) => format!("{model} · {effort}"),
    }
}

impl CoordinatorsTab {
    /// One Thread models row: its title, and the button that opens its picker.
    pub(super) fn work_pick_row(
        &mut self,
        p: &SettingsPalette,
        index: usize,
        kind: &'static str,
        title: &'static str,
        pick: &Value,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let icon = self
            .agents()
            .iter()
            .find(|agent| text(agent, "agentId") == text(pick, "agent"))
            .map(|agent| text(agent, "icon").to_string())
            .filter(|icon| !icon.is_empty())
            .or_else(|| Some(text(pick, "agent").to_string()).filter(|id| !id.is_empty()));
        let field = self.work_pickers[index].clone();
        field.update(cx, |field, _| {
            field.sync(p, pick_label(pick), icon, json!({ "kind": kind }), false)
        });
        setting_row(
            p,
            // Another computer's rows carry another id, so this computer's "From <main>" line
            // (fields/primary_line.rs) stays off them.
            SharedString::from(if self.machine.is_some() {
                format!("coordinatorWork-{kind}-remote")
            } else {
                format!("coordinatorWork-{kind}")
            }),
            RowSpec::new(title),
            None,
            field.into_any_element(),
            cx,
        )
    }
}
