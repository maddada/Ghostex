//! The main computer, under the list of computers: Settings > Sync's Main computer of Gx Max.
//!
//! CDXC:GxAir 2026-12-26 DECISION:
//! User: "Also switch to set primary pc but make changing it hard and mention in subtitle that this pc should preferably be an always on one with good amount of ram 32gb minimum". Changing it takes Change, a pick and a second yes that says what moves.
//! That yes also shows which settings change on the other computers, with their list, before
//! anything does (CDXC:SettingsSync 2026-12-28 DECISION in tabs/sync/turn_on.rs).

use super::super::super::native_modal_kit::*;
use super::super::fields::primary_line::remember_followed_settings;
use super::super::fields::{ComputerDropdownLook, ComputerOption, computer_dropdown};
use super::super::palette::SettingsPalette;
use super::super::store::{SettingsStore, store_gxserver_rpc};
use super::super::tabs::sync::turn_on::WhatChanges;
use super::{PillKind, RowText, air_card, air_heading, air_pill, air_row, air_small};
use crate::app::gx_chat::session_directory::computer_icon;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, Div, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, SharedString, Stateful, Styled as _, Window, div, px,
};
use gpui_component::{h_flex, v_flex};
use serde_json::{Value, json};
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_secs(10);
/// Every category's values are read for it, on this computer.
const PREVIEW_TIMEOUT: Duration = Duration::from_secs(30);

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
    /// What the picked one changes on the others; none until that is read.
    changes: Option<WhatChanges>,
    show_list: bool,
    /// The newest pick: an answer about an older one shows nothing.
    picks: u64,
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
            changes: None,
            show_list: false,
            picks: 0,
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
                    // Something changed since the list was shown: the yes is asked again.
                    Ok(status) if status.get("lookAgain").is_some() => {
                        view.changes = Some(WhatChanges::of(&status["lookAgain"], |_| true));
                    }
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
        self.changes = None;
        self.show_list = false;
        self.picks += 1;
        self.error = None;
        cx.notify();
    }

    /// `id` is picked: reads what that changes, for the second yes.
    fn pick(&mut self, id: String, cx: &mut Context<Self>) {
        let params = json!({ "mainServerId": &id });
        self.go(Step::Sure(id), cx);
        let picked = self.picks;
        let view = cx.weak_entity();
        let reply = move |result: Result<Value, String>, cx: &mut gpui::App| {
            let _ = view.update(cx, |view, cx| {
                if view.picks != picked {
                    return;
                }
                match result {
                    Ok(answer) => view.changes = Some(WhatChanges::of(&answer, |_| true)),
                    // Without knowing what changes there is no yes: it stays as it is.
                    Err(error) => {
                        view.go(Step::Shown, cx);
                        view.error = Some(error);
                    }
                }
                cx.notify();
            });
        };
        store_gxserver_rpc(
            &self.store.clone(),
            "/api/previewSettingsSync",
            params,
            PREVIEW_TIMEOUT,
            reply,
            cx,
        );
    }

    /// The second yes: `id` becomes the main computer.
    fn say_yes(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(changes) = &self.changes else {
            return;
        };
        let to = json!({ "serverId": id, "seen": changes.marks });
        self.saving = true;
        self.error = None;
        self.ask("/api/setSettingsSyncPrimary", to, cx);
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
            title.about("Best is one that is always on, with at least 32 GB of memory"),
            Some(change),
        )
    }

    /// Change pressed: the computer dropdown in Change's place, which asks before it changes.
    fn picking(
        &self,
        p: &SettingsPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let options = self
            .computers
            .iter()
            .map(|computer| ComputerOption {
                id: computer.id.clone(),
                name: computer.name.clone(),
                icon: Some(computer_icon(&computer.id)),
                this_computer: computer.here,
                unavailable: None,
            })
            .collect();
        let picker = computer_dropdown(
            p,
            "air-main-computer",
            options,
            self.main.as_deref().unwrap_or_default(),
            ComputerDropdownLook {
                disabled: self.saving.into(),
                ..ComputerDropdownLook::default()
            },
            |view: &mut Self, id, _, cx| {
                if view.main.as_ref() != Some(&id) {
                    view.pick(id, cx);
                }
            },
            window,
            cx,
        );
        let cancel = self.pill(
            p,
            "air-main-cancel",
            "Cancel",
            PillKind::Plain,
            |view, cx| view.go(Step::Shown, cx),
            cx,
        );
        air_row(
            p,
            "air-main-stay",
            None,
            RowText::new("Pick your main computer")
                .about("Best is one that is always on, with at least 32 GB of memory"),
            Some(
                h_flex()
                    .gap(px(8.0))
                    .items_center()
                    .child(picker)
                    .child(cancel)
                    .into_any_element(),
            ),
        )
    }

    fn sure(&self, p: &SettingsPalette, id: &str, cx: &Context<Self>) -> Stateful<Div> {
        let name = self.name_of(id);
        let says = |text: SharedString| {
            h_flex()
                .items_start()
                .gap(px(9.0))
                .child(air_small(p, "•"))
                .child(air_small(p, text).flex_1().min_w_0())
        };
        let line = |text: &'static str| says(tr_text(text));
        let masked = |text: &str| crate::app::screenshot_mode::masked_string(text.to_string());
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
                if self.changes.is_some() {
                    PillKind::Danger
                } else {
                    PillKind::Off
                },
                move |view, cx| view.say_yes(&id, cx),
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
            .children(match &self.changes {
                None => vec![line("Checking…")],
                Some(changes) => [Some(&changes.says), changes.unknown.as_ref()]
                    .into_iter()
                    .flatten()
                    .filter(|text| !text.is_empty())
                    .map(|text| says(masked(text).into()))
                    .collect(),
            })
            .child(line(
                "Each computer keeps a copy of its own and can go back",
            ))
            .child(line("Work of theirs waits whenever it is off or asleep"))
            .when_some(
                self.changes.as_ref().filter(|changes| changes.count > 0),
                |card, changes| {
                    let press = bind_press(cx, |view: &mut Self, _, cx| {
                        view.show_list = !view.show_list;
                        cx.notify();
                    });
                    let label = changes.show_label(self.show_list);
                    let show = air_pill(p, "air-main-list", label, None, PillKind::Plain, press);
                    card.child(h_flex().pt(px(4.0)).child(show))
                        .when(self.show_list, |card| card.child(changes.list(p)))
                },
            )
            .child(buttons)
    }
}

impl Render for MainComputerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.store.read(cx).palette();
        // One computer is the main one by itself.
        if self.computers.len() < 2 {
            return v_flex();
        }
        let rows = match &self.step {
            Step::Shown => vec![self.shown(&p, cx)],
            Step::Picking => vec![self.picking(&p, window, cx)],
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

#[cfg(all(test, feature = "modal-demo-snapshot"))]
mod tests {
    use super::super::super::tabs::sync::tests::settings;
    use super::*;
    use gpui::{AppContext as _, TestAppContext};

    fn computers(main: &str) -> Value {
        json!({
            "primary": { "serverId": main, "name": "Atlas" },
            "computers": [
                { "serverId": "a", "name": "Atlas", "thisComputer": true },
                { "serverId": "b", "name": "Beta", "connected": true },
            ],
        })
    }

    #[gpui::test]
    fn the_second_yes_waits_for_what_changes(cx: &mut TestAppContext) {
        let (store, host) = settings(cx);
        let view = cx.update(|cx| cx.new(|cx| MainComputerView::new(store, cx)));
        cx.run_until_parked();
        let answer = |result: Result<Value, String>, cx: &mut TestAppContext| {
            let (path, reply) = host.borrow_mut().asked.remove(0);
            cx.update(|cx| reply(result, cx));
            cx.run_until_parked();
            path
        };
        assert_eq!(answer(Ok(computers("a")), cx), "/api/readSettingsSync");

        let pick = |cx: &mut TestAppContext| {
            view.update(cx, |view, cx| view.pick("b".to_string(), cx));
            cx.run_until_parked();
        };
        pick(cx);
        view.read_with(cx, |view, _| assert!(view.changes.is_none()));
        let change = json!({ "title": "Sound volume", "from": "100", "to": "40" });
        let changes = json!({
            "main": { "serverId": "b", "name": "Beta", "known": true },
            "categories": [{
                "settingKey": "syncSoundsAndNotifications", "mainKnown": true,
                "computers": [{ "serverId": "a", "name": "Atlas", "known": true, "changes": [change] }],
            }],
        });
        assert_eq!(answer(Ok(changes.clone()), cx), "/api/previewSettingsSync");
        view.read_with(cx, |view, _| {
            assert_eq!(view.changes.as_ref().map(|changes| changes.count), Some(1));
        });

        // Something changed before the yes arrived: it is asked again, about what changes now.
        view.update(cx, |view, cx| view.say_yes("b", cx));
        let mut now = changes.clone();
        now["categories"][0]["computers"][0]["changes"] = json!([change, change]);
        let again = json!({ "lookAgain": now });
        assert_eq!(answer(Ok(again), cx), "/api/setSettingsSyncPrimary");
        view.read_with(cx, |view, _| {
            assert!(view.step == Step::Sure("b".to_string()) && !view.saving);
            assert_eq!(view.changes.as_ref().map(|changes| changes.count), Some(2));
        });

        // An answer about a pick that was taken back shows nothing on the next one.
        view.update(cx, |view, cx| view.go(Step::Picking, cx));
        pick(cx);
        view.update(cx, |view, cx| view.go(Step::Picking, cx));
        pick(cx);
        answer(Ok(changes), cx);
        view.read_with(cx, |view, _| assert!(view.changes.is_none()));

        // It can't be read: nothing is picked, and the card says why.
        answer(Err("no answer".to_string()), cx);
        view.read_with(cx, |view, _| {
            assert!(view.step == Step::Shown);
            assert_eq!(view.error.as_deref(), Some("no answer"));
        });
        assert!(host.borrow().asked.is_empty());
    }
}
