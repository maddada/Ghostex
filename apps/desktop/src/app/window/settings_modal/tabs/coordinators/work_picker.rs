//! Settings > Coordinators' Thread models rows: each kind of work opens the new session's model
//! picker (fields/model_picker.rs) to pick the agent, model and effort its threads start on.
//! gxserver projects the picker over the agents that can start threads and saves a pick into the
//! shared setup (`/api/coordinatorWorkMenu`, server/src/server/coordinator_work_menu.rs); its
//! answer carries the page, so the buttons read the new pick at once.
//!
//! See CDXC:Coordinators 2026-12-08 DECISION in server/src/server/coordinator_work_menu.rs.
//!
//! CDXC:Coordinators 2027-01-01 DECISION:
//! User, of the row with several models: "i dont like the ui here for one that has multiple models please make this look better", then picked "Title on top, models across the full width" (Q4261) and "Grey, with No room" (Q4262). Every kind of work has Add model at the right of its title and its models below it as the lines of one full-width list, also with a single model; the grip and the x show when a line is pointed at, and a model with no room is grey and says until when. Supersedes the look picked for GitHub discussion #3600 the same day (buttons below each other with "then" between them, a single model as a button beside its title, Add another model in the picker). Kept from it: the models stand below each other, in the order they are used in (server/src/coordinators/setup_lineup.rs).

use super::super::super::fields::model_picker::{
    ModelPickerConfig, ModelPickerEvent, ModelPickerField, PickerAction, PickerLine,
};
use super::super::super::fields::reorder::{
    move_index, reorder_handle, reorder_is_dragging, reorder_order, reorder_row,
};
use super::super::super::fields::row::{RowSpec, setting_row_with_aside};
use super::super::super::fields::{
    ButtonSize, ButtonVariant, icon, settings_button_sized, settings_icon,
};
use super::super::super::palette::SettingsPalette;
use super::super::super::store::SettingsStore;
use super::{CoordinatorsTab, KINDS, agent_name, text};
use crate::app::helpers::clock;
use crate::app::window::native_modal_kit::{MODAL_RADIUS_CONTROL, hsla};
use chrono::{DateTime, Local};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, Styled as _, div, px,
};
use gpui_component::{h_flex, v_flex};
use serde_json::{Value, json};

const ENDPOINT: &str = "/api/coordinatorWorkMenu";

/// How many models a kind of work can name (server/src/coordinators/setup_lineup.rs).
const MODELS_MAX: usize = 6;
/// Where a line's grip stands, in the row's own side padding, so the list keeps the title's edges.
const GRIP_WIDTH: f32 = 20.0;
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
                        page.take_view(answer["page"].clone());
                        page.error = None;
                        // Whether the new one has room.
                        page.reload(cx);
                    }
                }
                ModelPickerEvent::Failed(error) => page.error = Some(error.clone()),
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

/// What a line says of a model that new threads skip now: `noRoom` of the page's answer
/// (server/src/ghostex_cli/coordinator/work_pick.rs `models_without_room`), `None` with room.
fn no_room(view: &Value, pick: &Value) -> Option<SharedString> {
    let row = view["noRoom"]
        .as_array()?
        .iter()
        .find(|row| row["agent"] == pick["agent"] && row["model"] == pick["model"])?;
    if row["signedOut"] == true {
        return Some(ghostex_i18n::tr("Signed out").to_string().into());
    }
    let Ok(until) = DateTime::parse_from_rfc3339(text(row, "until")) else {
        return Some(ghostex_i18n::tr("No room").to_string().into());
    };
    let (until, now) = (until.with_timezone(&Local), Local::now());
    if until <= now {
        // An answer from before its usage was reset.
        return None;
    }
    let days = (until.date_naive() - now.date_naive()).num_days();
    let pattern = match days {
        0 => "{time}",
        1..=6 => "%a, {time}",
        _ => "%b %-d, {time}",
    };
    let time = clock::moment(&until, pattern);
    Some(ghostex_i18n::tr_args("No room until {time}", &[("time", &time)]).into())
}

impl CoordinatorsTab {
    /// Opens the picker that adds a model to a row, once "Add model" was pressed.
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

    /// The picker at place `at` of a row as a line of its list, showing `pick`, or asking for one
    /// that is added.
    fn work_model_line(
        &mut self,
        p: &SettingsPalette,
        index: usize,
        at: usize,
        pick: Option<&Value>,
        mut line: PickerLine,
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
        line.no_room = pick
            .zip(self.view.as_ref())
            .and_then(|(pick, view)| no_room(view, pick));
        let kind = KINDS[index].1;
        let field = self.work_pickers[index][at].clone();
        field.update(cx, |field, _| {
            field.sync(p, label, icon, json!({ "kind": kind, "at": at }), false);
            field.set_actions(if line.removes {
                vec![REMOVE]
            } else {
                Vec::new()
            });
            field.set_line(line);
        });
        field.into_any_element()
    }

    /// One Thread models row: its title with Add model, and its models below as the lines of one
    /// list, each a button that opens its picker.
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
            .is_none_or(|view| view["setup"]["then"].is_object());
        let add = (count < MODELS_MAX && takes_lists).then(|| {
            settings_button_sized(
                p,
                SharedString::from(format!("coordinator-work-{kind}-add")),
                "Add model",
                Some(icon::PLUS),
                ButtonVariant::Ghost,
                ButtonSize::Sm,
                adds,
                None,
                move |page: &mut Self, window, cx| {
                    page.add_model = Some(index);
                    page.open_added_picker(window, cx);
                    cx.notify();
                },
                cx,
            )
        });

        let list = format!("coordinator-work-{kind}-models");
        let lines = count + usize::from(adds);
        let order = reorder_order(self, &list, count, cx);
        let places = order.into_iter().map(Some).chain(adds.then_some(None));
        // A list with grips reaches into the row's side padding, where they stand.
        let mut stack = v_flex()
            .flex_1()
            .min_w_0()
            .when(several, |stack| stack.ml(px(-GRIP_WIDTH)));
        for (slot, at) in places.enumerate() {
            let pick = at.map(|at| models.get(at));
            if pick == Some(None) {
                continue;
            }
            let pick = pick.flatten();
            let at = at.unwrap_or(count);
            let lifted = reorder_is_dragging(self, &list, at);
            let (first, last) = (slot == 0 || lifted, slot + 1 == lines || lifted);
            let group = SharedString::from(format!("{list}-line-{at}"));
            let line = PickerLine {
                group: group.clone(),
                no_room: None,
                removes: several && pick.is_some(),
                first,
                last,
            };
            let button = self.work_model_line(p, index, at, pick, line, cx);
            let body = div()
                .flex_1()
                .min_w_0()
                .border_x_1()
                .border_b_1()
                .when(first, |body| {
                    body.border_t_1().rounded_t(px(MODAL_RADIUS_CONTROL))
                })
                .when(last, |body| body.rounded_b(px(MODAL_RADIUS_CONTROL)))
                .border_color(hsla(p.hairline))
                // Over the others while it is dragged, so they don't show through.
                .when(lifted, |body| body.bg(hsla(p.popup_background)).shadow_lg())
                .child(button);
            let Some(pick) = pick.filter(|_| several) else {
                stack = stack.child(
                    h_flex()
                        .w_full()
                        .when(several, |line| line.pl(px(GRIP_WIDTH)))
                        .child(body),
                );
                continue;
            };
            let hover = p.raised_hover;
            let grip = div()
                .w(px(GRIP_WIDTH))
                .h(px(24.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(MODAL_RADIUS_CONTROL))
                .cursor_grab()
                .opacity(if lifted { 1.0 } else { 0.0 })
                .group_hover(group.clone(), |this| this.opacity(1.0))
                .hover(move |this| this.bg(hsla(hover)))
                .child(settings_icon(icon::GRIP_VERTICAL, 14.0, p.muted));
            let row = h_flex()
                .group(group)
                .w_full()
                .items_center()
                .child(reorder_handle(
                    p,
                    &list,
                    at,
                    pick_label(pick),
                    grip.into_any_element(),
                ))
                .child(body);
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
        setting_row_with_aside(
            p,
            // Another computer's rows carry another id, so this computer's "From <main>" line
            // (fields/primary_line.rs) stays off them.
            SharedString::from(if self.machine.is_some() {
                format!("coordinatorWork-{kind}-remote")
            } else {
                format!("coordinatorWork-{kind}")
            }),
            spec.wide(),
            None,
            add,
            stack.into_any_element(),
            cx,
        )
    }
}
