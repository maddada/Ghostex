//! Settings > Autopilot's "Supervisor model" and "When it's at its limit" rows: each opens the new
//! session's model picker (fields/model_picker.rs). gxserver projects what it shows
//! (`supervisorMenu`) and saves a pick (`supervisorPick`), server/src/server/autopilot_supervisor_menu.rs.
//!
//! See CDXC:Autopilot 2026-11-26 DECISION in fields/model_picker.rs (issue #765; Q5008 picker,
//! Q5009 the fallback row with "Automatic" at its top).

use super::super::super::fields::model_picker::{
    ExtraRow, ModelPickerConfig, ModelPickerEvent, ModelPickerField,
};
use super::super::super::fields::row::{RowSpec, setting_row};
use super::super::super::palette::SettingsPalette;
use super::super::super::store::SettingsStore;
use super::AutopilotTab;
use gpui::{AnyElement, AppContext as _, Context, Entity, IntoElement as _, Window};
use serde_json::{Value, json};

/// The two rows.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Slot {
    Supervisor,
    Fallback,
}

impl Slot {
    fn wire(self) -> &'static str {
        match self {
            Self::Supervisor => "supervisor",
            Self::Fallback => "fallback",
        }
    }

    fn index(self) -> usize {
        match self {
            Self::Supervisor => 0,
            Self::Fallback => 1,
        }
    }
}

/// The two rows' pickers.
pub(crate) type SupervisorPickers = [Entity<ModelPickerField>; 2];

/// Makes the two pickers; their picks and failures land on the page.
pub(super) fn supervisor_pickers(
    store: &Entity<SettingsStore>,
    cx: &mut Context<AutopilotTab>,
) -> SupervisorPickers {
    [Slot::Supervisor, Slot::Fallback].map(|slot| {
        let field = cx.new(|_| {
            ModelPickerField::new(
                store.clone(),
                ModelPickerConfig {
                    id: match slot {
                        Slot::Supervisor => "autopilot-supervisor",
                        Slot::Fallback => "autopilot-fallback",
                    }
                    .into(),
                    endpoint: "/api/autopilot",
                    menu_op: "supervisorMenu",
                    pick_op: "supervisorPick",
                    extra: (slot == Slot::Fallback).then(|| ExtraRow {
                        label: "Automatic",
                        detail: "Opus 5.5 · Medium, then GPT 6.1 Sol · High",
                        selected_key: "automatic",
                        change: json!({ "automatic": true }),
                    }),
                },
            )
        });
        cx.subscribe(
            &field,
            |page: &mut AutopilotTab, _, event: &ModelPickerEvent, cx| {
                match event {
                    // A pick answers with the page's new state.
                    ModelPickerEvent::Picked(answer) => {
                        page.view = Some(answer.clone());
                        page.error = None;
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

impl AutopilotTab {
    /// One of the two rows: its title and line, and the button that opens its picker.
    pub(super) fn supervisor_pick_row(
        &mut self,
        p: &SettingsPalette,
        slot: Slot,
        spec: RowSpec,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let labels = self
            .view
            .as_ref()
            .map(|view| view["supervisorLabels"][slot.wire()].clone())
            .unwrap_or(Value::Null);
        let label = labels["label"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| "Automatic".to_string());
        let icon = labels["icon"].as_str().map(str::to_owned);
        let field = self.pickers[slot.index()].clone();
        let params = json!({ "slot": slot.wire(), "limit": self.log_limit });
        field.update(cx, |field, _| field.sync(p, label, icon, params, true));
        setting_row(
            p,
            match slot {
                Slot::Supervisor => "autopilotSupervisor",
                Slot::Fallback => "autopilotSupervisorFallback",
            },
            spec,
            None,
            field.into_any_element(),
            cx,
        )
    }
}
