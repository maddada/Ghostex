//! The main computer, under the list of computers: Settings > Sync's Main computer of Gx Max.
//!
//! CDXC:GxAir 2026-12-26 DECISION:
//! User: "Also switch to set primary pc but make changing it hard and mention in subtitle that this pc should preferably be an always on one with good amount of ram 32gb minimum". Changing it takes Change, a pick and a second yes that says what moves.

use super::super::super::native_modal_kit::*;
use super::super::fields::primary_line::remember_followed_settings;
use super::super::fields::settings_icon;
use super::super::palette::SettingsPalette;
use super::super::store::{SettingsStore, store_gxserver_rpc};
use super::{PillKind, RowText, air_card, air_heading, air_pill, air_row, air_small};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, Div, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, Role, Stateful, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_component::{h_flex, v_flex};
use serde_json::{Value, json};
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Default, PartialEq)]
enum Step {
    #[default]
    Shown,
    /// Picking another one.
    Picking,
    /// Picked: what it means, and the second yes.
    Sure(String),
}

pub(crate) struct MainComputerView {
    store: Entity<SettingsStore>,
    computers: Vec<Named>,
    main: Option<String>,
    step: Step,
    saving: bool,
    error: Option<String>,
}

#[derive(Clone)]
struct Named {
    id: String,
    name: String,
    here: bool,
}

impl Named {
    fn read(computer: &Value) -> Option<Self> {
        let is = |key: &str| computer[key] == Value::Bool(true);
        if is("phone") || is("removed") {
            return None;
        }
        Some(Self {
            id: computer["serverId"].as_str()?.to_string(),
            name: computer["name"].as_str().unwrap_or_default().to_string(),
            here: is("thisComputer"),
        })
    }
}

impl MainComputerView {
    pub(crate) fn new(store: Entity<SettingsStore>, cx: &mut Context<Self>) -> Self {
        cx.observe(&store, |_, _, cx| cx.notify()).detach();
        let mut view = Self {
            store,
            computers: Vec::new(),
            main: None,
            step: Step::Shown,
            saving: false,
            error: None,
        };
        view.ask("/api/readSettingsSync", json!({}), cx);
        view
    }

    fn ask(&mut self, path: &'static str, params: Value, cx: &mut Context<Self>) {
        if !self.store.read(cx).request().gxserver_rpc_available {
            return;
        }
        let view = cx.weak_entity();
        let reply = move |result: Result<Value, String>, cx: &mut gpui::App| {
            let _ = view.update(cx, |view, cx| {
                view.saving = false;
                match result {
                    Ok(status) => {
                        remember_followed_settings(&status, cx);
                        view.read(&status);
                    }
                    Err(error) => view.error = Some(error),
                }
                cx.notify();
            });
        };
        store_gxserver_rpc(&self.store.clone(), path, params, TIMEOUT, reply, cx);
    }

    fn read(&mut self, status: &Value) {
        let computers = status["computers"].as_array();
        self.computers = computers
            .into_iter()
            .flatten()
            .filter_map(Named::read)
            .collect();
        self.main = status["primary"]["serverId"].as_str().map(str::to_string);
        self.step = Step::Shown;
        self.error = None;
    }

    fn name_of(&self, id: &str) -> String {
        let found = self.computers.iter().find(|computer| computer.id == id);
        crate::app::screenshot_mode::masked_string(
            found
                .map(|computer| computer.name.clone())
                .unwrap_or_default(),
        )
        .to_string()
    }

    fn go(&mut self, step: Step, cx: &mut Context<Self>) {
        self.step = step;
        self.error = None;
        cx.notify();
    }

    fn pill(
        &self,
        p: &SettingsPalette,
        id: &'static str,
        label: &'static str,
        kind: PillKind,
        press: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        cx: &Context<Self>,
    ) -> AnyElement {
        let kind = if self.saving { PillKind::Off } else { kind };
        let press = bind_press(cx, move |view: &mut Self, _, cx| press(view, cx));
        air_pill(p, id, label, None, kind, press)
    }

    fn shown(&self, p: &SettingsPalette, cx: &Context<Self>) -> Stateful<Div> {
        let title = match self.main.as_deref().map(|main| self.name_of(main)) {
            Some(name) if !name.is_empty() => RowText::plain(name),
            _ => RowText::new("Not picked yet"),
        };
        let change = self.pill(
            p,
            "air-main-change",
            "Change…",
            PillKind::Plain,
            |view, cx| view.go(Step::Picking, cx),
            cx,
        );
        air_row(
            p,
            "air-main",
            None,
            title.line("Best is one that is always on, with at least 32 GB of memory"),
            Some(change),
        )
    }

    fn picking(&self, p: &SettingsPalette, cx: &Context<Self>) -> Vec<Stateful<Div>> {
        let wash = ui_hover_wash(p.foreground);
        let ring = ui_focus_ring_inset(p.ring);
        let mut rows: Vec<_> = self
            .computers
            .iter()
            .map(|computer| {
                let is_main = self.main.as_ref() == Some(&computer.id);
                let id = computer.id.clone();
                let press = bind_press(cx, move |view: &mut Self, _, cx| {
                    view.go(Step::Sure(id.clone()), cx)
                });
                let name = self.name_of(&computer.id);
                let text = RowText::plain(name.clone());
                let text = match (is_main, computer.here) {
                    (true, _) => text.line("Your main computer now"),
                    (false, true) => text.line("This computer"),
                    _ => text,
                };
                let end = if is_main {
                    settings_icon("modals/settings/check.svg", 17.0, p.foreground)
                } else {
                    settings_icon("modals/settings/chevron-right.svg", 17.0, p.muted)
                };
                let ring = ring.clone();
                air_row(
                    p,
                    format!("air-main-{}", computer.id),
                    None,
                    text,
                    Some(end.into_any_element()),
                )
                .when(!is_main, |row| {
                    row.role(Role::Button)
                        .aria_label(name)
                        .cursor_pointer()
                        .hover(move |row| row.bg(hsla(wash)))
                        .focusable()
                        .tab_stop(true)
                        .focus_visible(move |row| row.shadow(ring))
                        .on_bound_press(press)
                })
            })
            .collect();
        let cancel = self.pill(
            p,
            "air-main-cancel",
            "Cancel",
            PillKind::Plain,
            |view, cx| view.go(Step::Shown, cx),
            cx,
        );
        rows.push(air_row(
            p,
            "air-main-stay",
            None,
            RowText::new("Pick your main computer")
                .line("Best is one that is always on, with at least 32 GB of memory"),
            Some(cancel),
        ));
        rows.rotate_right(1);
        rows
    }

    fn sure(&self, p: &SettingsPalette, id: &str, cx: &Context<Self>) -> Stateful<Div> {
        let name = self.name_of(id);
        let line = |text: &'static str| {
            h_flex()
                .items_start()
                .gap(px(9.0))
                .child(air_small(p, "•"))
                .child(air_small(p, tr_text(text)).flex_1().min_w_0())
        };
        let id = id.to_string();
        let buttons = h_flex()
            .pt(px(6.0))
            .gap(px(8.0))
            .child(self.pill(
                p,
                "air-main-keep",
                "Keep it as it is",
                PillKind::Main,
                |view, cx| view.go(Step::Shown, cx),
                cx,
            ))
            .child(self.pill(
                p,
                "air-main-yes",
                if self.saving {
                    "Changing…"
                } else {
                    "Yes, change it"
                },
                PillKind::Danger,
                move |view, cx| {
                    view.saving = true;
                    view.error = None;
                    let to = json!({ "serverId": id });
                    view.ask("/api/setSettingsSyncPrimary", to, cx);
                    cx.notify();
                },
                cx,
            ));
        v_flex()
            .id("air-main-sure")
            .w_full()
            .p(px(18.0))
            .gap(px(6.0))
            .child(
                div()
                    .text_size(px(14.5))
                    .line_height(px(20.0))
                    .child(ghostex_i18n::tr_args(
                        "Make {name} your main computer?",
                        &[("name", &name)],
                    )),
            )
            .child(line("Your GBots move there and run there"))
            .child(line("Your other computers and phones use its settings"))
            .child(line("Work of theirs waits whenever it is off or asleep"))
            .child(buttons)
    }
}

impl Render for MainComputerView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.store.read(cx).palette();
        // One computer is the main one by itself.
        if self.computers.len() < 2 {
            return v_flex();
        }
        let rows = match &self.step {
            Step::Shown => vec![self.shown(&p, cx)],
            Step::Picking => self.picking(&p, cx),
            Step::Sure(id) => vec![self.sure(&p, id, cx)],
        };
        v_flex()
            .w_full()
            .pt(px(18.0))
            .gap(px(10.0))
            .child(air_heading(&p, "Main computer"))
            .child(air_card(&p, rows))
            .children(
                self.error
                    .clone()
                    .map(|error| air_small(&p, error).text_color(hsla(p.destructive))),
            )
    }
}
