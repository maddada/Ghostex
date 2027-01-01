//! Settings > Coordinators' Thread models rows: each kind of work opens the new session's model
//! picker (fields/model_picker.rs) to pick the agent, model and effort its threads start on.
//! gxserver projects the picker over the agents that can start threads and saves a pick into the
//! shared setup (`/api/coordinatorWorkMenu`, server/src/server/coordinator_work_menu.rs); its
//! answer carries the page, so the buttons read the new pick at once.
//!
//! See CDXC:Coordinators 2026-12-08 DECISION in server/src/server/coordinator_work_menu.rs.
//!
//! CDXC:Coordinators 2027-01-01 DECISION:
//! User (GitHub discussion #3600, picked "Below each other"): several models for a kind of work stand below each other in its row, with "then" between them, a grip to drag and Add model. With one model the row looks as it did, and Add another model at the bottom of its picker is the only new thing; with more, Remove stands there too. The order is the order they are used in (server/src/coordinators/setup_lineup.rs).

use super::super::super::fields::model_picker::{
    ModelPickerConfig, ModelPickerEvent, ModelPickerField, PickerAction,
};
use super::super::super::fields::reorder::{
    move_index, reorder_handle, reorder_order, reorder_row,
};
use super::super::super::fields::row::{RowSpec, setting_row};
use super::super::super::fields::{ButtonVariant, icon, settings_button, settings_icon};
use super::super::super::palette::SettingsPalette;
use super::super::super::store::SettingsStore;
use super::{CoordinatorsTab, KINDS, agent_name, text};
use crate::app::window::native_modal_kit::{MODAL_RADIUS_CONTROL, hsla};
use gpui::{
    AnyElement, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, Styled as _, div, px,
};
use gpui_component::{h_flex, v_flex};
use serde_json::{Value, json};

const ENDPOINT: &str = "/api/coordinatorWorkMenu";

/// How many models a kind of work can name (server/src/coordinators/setup_lineup.rs).
const MODELS_MAX: usize = 6;
const ADD: PickerAction = PickerAction {
    id: "add",
    label: "Add another model",
    icon: icon::PLUS,
};
const REMOVE: PickerAction = PickerAction {
    id: "remove",
    label: "Remove",
    icon: icon::TRASH,
};

/// Each row's pickers, in the page's order (large, focused, simple): one for each place in its
/// list. The one after the last model adds one.
pub(super) type WorkPickers = [[Entity<ModelPickerField>; MODELS_MAX]; 3];

/// Makes the pickers; a pick's answer is the page's new state.
pub(super) fn work_pickers(
    store: &Entity<SettingsStore>,
    cx: &mut Context<CoordinatorsTab>,
) -> WorkPickers {
    std::array::from_fn(|index| std::array::from_fn(|at| work_picker(store, index, at, cx)))
}

fn work_picker(
    store: &Entity<SettingsStore>,
    index: usize,
    at: usize,
    cx: &mut Context<CoordinatorsTab>,
) -> Entity<ModelPickerField> {
    let kind = KINDS[index].1;
    // The first keeps the id it had when a row held one model.
    let id = if at == 0 {
        format!("coordinator-work-{kind}")
    } else {
        format!("coordinator-work-{kind}-{at}")
    };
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
        move |page: &mut CoordinatorsTab, _, event: &ModelPickerEvent, cx| {
            match event {
                ModelPickerEvent::Picked(answer) => {
                    if answer["page"].is_object() {
                        page.view = Some(answer["page"].clone());
                        page.error = None;
                    }
                }
                ModelPickerEvent::Failed(error) => page.error = Some(error.clone()),
                ModelPickerEvent::Action("add") => page.add_model = Some(index),
                ModelPickerEvent::Action(_) => {
                    page.set(
                        json!({ "work": { "kind": kind, "at": at, "remove": true } }),
                        cx,
                    );
                }
            }
            cx.notify();
        },
    )
    .detach();
    if at > 0 {
        // The row shows the button of a model to come only while its picker is open.
        cx.observe(&field, |_, _, cx| cx.notify()).detach();
    }
    field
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

/// The models of the kind of work `key` in `setup`, in order.
pub(super) fn models_of(setup: &Value, key: &str) -> Vec<Value> {
    let mut models = vec![setup["work"][key].clone()];
    models.extend(setup["then"][key].as_array().into_iter().flatten().cloned());
    models.truncate(MODELS_MAX);
    models
}

impl CoordinatorsTab {
    /// Opens the picker that adds a model to a row, once "Add another model" was pressed.
    pub(super) fn open_added_picker(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        let Some(index) = self.add_model.take() else {
            return;
        };
        let count = self
            .view
            .as_ref()
            .map_or(1, |view| models_of(&view["setup"], KINDS[index].0).len());
        if let Some(picker) = self.work_pickers[index].get(count).cloned() {
            let params = json!({ "kind": KINDS[index].1, "at": count });
            picker.update(cx, |picker, cx| picker.open_now(params, window, cx));
        }
    }

    /// Puts the model at `from` of a row at `to`: shown at once, then saved.
    fn move_model(&mut self, index: usize, from: usize, to: usize, cx: &mut Context<Self>) {
        let (key, kind, _) = KINDS[index];
        if let Some(view) = self.view.as_mut() {
            let mut models = move_index(&models_of(&view["setup"], key), from, to);
            if !models.is_empty() {
                view["setup"]["work"][key] = models.remove(0);
                view["setup"]["then"][key] = json!(models);
            }
        }
        self.set(
            json!({ "work": { "kind": kind, "at": from, "moveTo": to } }),
            cx,
        );
    }

    /// The picker at place `at` of a row, showing `pick`, or asking for one that is added.
    fn work_model_button(
        &mut self,
        p: &SettingsPalette,
        index: usize,
        at: usize,
        pick: Option<&Value>,
        actions: Vec<PickerAction>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let icon = pick.and_then(|pick| {
            self.agents()
                .iter()
                .find(|agent| text(agent, "agentId") == text(pick, "agent"))
                .map(|agent| text(agent, "icon").to_string())
                .filter(|icon| !icon.is_empty())
                .or_else(|| Some(text(pick, "agent").to_string()).filter(|id| !id.is_empty()))
        });
        let label = pick.map_or_else(
            || ghostex_i18n::tr("Choose a model").to_string(),
            pick_label,
        );
        let kind = KINDS[index].1;
        let field = self.work_pickers[index][at].clone();
        field.update(cx, |field, _| {
            field.sync(p, label, icon, json!({ "kind": kind, "at": at }), false);
            field.set_actions(actions);
        });
        field.into_any_element()
    }

    /// One Thread models row: its title, and its models below each other, each a button that opens
    /// its picker.
    pub(super) fn work_pick_row(
        &mut self,
        p: &SettingsPalette,
        index: usize,
        spec: RowSpec,
        models: &[Value],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let kind = KINDS[index].1;
        let count = models.len();
        let several = count > 1;
        let adds = self.work_pickers[index]
            .get(count)
            .is_some_and(|picker| picker.read(cx).is_open());
        // Another computer's Ghostex can be from before lists.
        let takes_lists = self
            .view
            .as_ref()
            .is_some_and(|view| view["setup"]["then"].is_object());
        let mut actions = Vec::new();
        if count < MODELS_MAX && takes_lists {
            actions.push(ADD);
        }
        if several {
            actions.push(REMOVE);
        }
        let control = if !several && !adds {
            self.work_model_button(p, index, 0, models.first(), actions, cx)
        } else {
            let list = format!("coordinator-work-{kind}-models");
            let then = |slot: usize| {
                div()
                    .w(px(36.0))
                    .flex_shrink_0()
                    .text_size(px(12.0))
                    .text_color(hsla(p.muted))
                    .text_right()
                    .children((slot > 0).then(|| ghostex_i18n::tr("then")))
            };
            let mut stack = v_flex().gap(px(6.0)).items_end();
            for (slot, at) in reorder_order(self, &list, count, cx)
                .into_iter()
                .enumerate()
            {
                let Some(pick) = models.get(at) else {
                    continue;
                };
                let button = self.work_model_button(p, index, at, Some(pick), actions.clone(), cx);
                let hover = p.raised_hover;
                let grip = div()
                    .size(px(24.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(MODAL_RADIUS_CONTROL))
                    .cursor_grab()
                    .hover(move |this| this.bg(hsla(hover)))
                    .child(settings_icon(icon::GRIP_VERTICAL, 14.0, p.muted));
                let row = h_flex()
                    .gap(px(6.0))
                    .items_center()
                    .justify_end()
                    .child(then(slot))
                    .child(if several {
                        reorder_handle(p, &list, at, pick_label(pick), grip.into_any_element())
                    } else {
                        div().size(px(24.0)).flex_shrink_0().into_any_element()
                    })
                    .child(button);
                stack = stack.child(reorder_row(
                    self,
                    &list,
                    at,
                    slot,
                    row.into_any_element(),
                    move |page: &mut Self, from, to, _window, cx| {
                        page.move_model(index, from, to, cx);
                    },
                    cx,
                ));
            }
            if adds {
                let button = self.work_model_button(p, index, count, None, Vec::new(), cx);
                stack = stack.child(
                    h_flex()
                        .gap(px(6.0))
                        .items_center()
                        .justify_end()
                        .child(then(1))
                        .child(div().size(px(24.0)).flex_shrink_0())
                        .child(button),
                );
            } else if count < MODELS_MAX {
                stack = stack.child(settings_button(
                    p,
                    SharedString::from(format!("coordinator-work-{kind}-add")),
                    "Add model",
                    Some(icon::PLUS),
                    ButtonVariant::Ghost,
                    false,
                    None,
                    move |page: &mut Self, window, cx| {
                        page.add_model = Some(index);
                        page.open_added_picker(window, cx);
                        cx.notify();
                    },
                    cx,
                ));
            }
            stack.into_any_element()
        };
        setting_row(
            p,
            // Another computer's rows carry another id, so this computer's "From <main>" line
            // (fields/primary_line.rs) stays off them.
            SharedString::from(if self.machine.is_some() {
                format!("coordinatorWork-{kind}-remote")
            } else {
                format!("coordinatorWork-{kind}")
            }),
            spec,
            None,
            control,
            cx,
        )
    }
}
