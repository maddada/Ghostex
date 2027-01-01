//! Settings > Devices > Apps: the apps outside Ghostex that may use it (Claude, Grok Bot, …), what
//! each one may do, and the switch that closes the address for all of them. Connecting one has a
//! window of its own (window/connect_app_modal.rs).
//!
//! CDXC:OutsideApps 2026-12-30 DECISION: the PM for the user: the apps have their place on the Devices page with one list (CDXC:Settings 2026-12-28 in your_devices.rs). An app's row says what it may do and when it last did something; what it did is in the activity log.
//! SEE-ALSO: server/src/outside_apps/http.rs (`/api/outsideApps`, who may call what).

use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::{
    RowSpec, card_inset, setting_row, settings_checkbox, settings_icon, switch_control,
};
use super::super::super::model::SettingsTabId;
use super::RemoteTab;
use super::paired_devices::{device_row, row_name};
use super::style::*;
use ghostex_gx_core::outside_apps::Elsewhere;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use gpui_component::{h_flex, v_flex};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::time::Duration;

#[cfg(not(ghostex_web))]
use super::super::super::super::connect_app_modal::*;

const ENDPOINT: &str = "/api/outsideApps";
/// Opening the tunnel takes a while.
const TIMEOUT: Duration = Duration::from_secs(60);
const APP_ICON: &str = "modals/settings/plug-connected.svg";
const LEVELS: [Segment; 3] = [
    Segment {
        value: "look",
        label: "Only look",
        icon: None,
    },
    Segment {
        value: "send",
        label: "Send messages",
        icon: None,
    },
    Segment {
        value: "start",
        label: "Start chats",
        icon: None,
    },
];
const PROJECTS: [Segment; 2] = [
    Segment {
        value: "picked",
        label: "Projects I pick",
        icon: None,
    },
    Segment {
        value: "all",
        label: "All projects",
        icon: None,
    },
];

/// What an app may do, while it is being changed.
#[derive(Clone)]
struct Change {
    app: String,
    level: &'static str,
    all: bool,
    projects: BTreeSet<String>,
    elsewhere: Elsewhere,
}

#[derive(Default)]
pub(super) struct OutsideAppsView {
    /// gxserver's last answer; `None` until it came, and on one without outside apps.
    state: Option<Value>,
    /// It couldn't be asked, or doesn't know outside apps.
    unread: bool,
    /// Why the last press did nothing.
    error: Option<String>,
    /// The row a call is on its way for; `""` is the switch for all.
    busy: Option<String>,
    /// Counts the calls that change something, so an older read never undoes one.
    changes: u64,
    changing: Option<Change>,
    confirming: Option<String>,
    /// The user's other computers with their projects, asked for when a change begins.
    computers: Vec<Value>,
    /// Connecting an app, step by step, in the page's place.
    #[cfg(not(ghostex_web))]
    connecting: Option<gpui::Entity<GpuiConnectAppWindow>>,
}

fn text<'a>(row: &'a Value, key: &str) -> &'a str {
    row[key].as_str().unwrap_or_default()
}

fn level_of(app: &Value) -> &'static str {
    let level = text(app, "level");
    let known = LEVELS.iter().find(|one| one.value == level);
    known.map_or("look", |one| one.value)
}

fn projects_of(app: &Value) -> BTreeSet<String> {
    let ids = app["projects"].as_array().into_iter().flatten();
    ids.filter_map(|id| id.as_str().map(str::to_string))
        .collect()
}

fn ago(now: i64, at: i64) -> String {
    use ghostex_i18n::tr_args;
    let minutes = (now - at).max(0) / 60_000;
    match minutes {
        0 => ghostex_i18n::tr("Used just now").to_string(),
        1..=59 => tr_args("Used {n} min ago", &[("n", &minutes.to_string())]),
        60..=1439 => tr_args("Used {n} h ago", &[("n", &(minutes / 60).to_string())]),
        _ => tr_args("Used {n} d ago", &[("n", &(minutes / 1440).to_string())]),
    }
}

/// "Look and send messages · 2 projects · Used 2 min ago"
fn app_line(app: &Value, now: i64) -> String {
    let may = match level_of(app) {
        "send" => "Look and send messages",
        "start" => "Look, send messages and start chats",
        _ => "Only look",
    };
    let mut parts = vec![ghostex_i18n::tr(may).to_string()];
    parts.push(match projects_of(app).len() {
        _ if app["projects"] == "all" => ghostex_i18n::tr("All projects").to_string(),
        1 => ghostex_i18n::tr("1 project").to_string(),
        count => ghostex_i18n::tr_args("{n} projects", &[("n", &count.to_string())]),
    });
    let elsewhere = app["computers"].as_array().into_iter().flatten();
    parts
        .extend(elsewhere.map(|there| {
            ghostex_i18n::tr_args("also on {name}", &[("name", text(there, "name"))])
        }));
    if app["signedIn"] != true {
        // In front: a line that is too long loses its end, and many languages need more room.
        parts.insert(
            0,
            ghostex_i18n::tr("Signed out, connect it again").to_string(),
        );
    } else if let Some(at) = app["lastUsedAtMs"].as_i64().filter(|at| *at > 0) {
        parts.push(ago(now, at));
    }
    parts.join(" · ")
}

#[cfg(not(ghostex_web))]
impl RemoteTab {
    fn connect_app(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        use gpui::AppContext as _;
        // The app gives its calls with the Settings window; without them its own window opens.
        let Some(calls) = cx.try_global::<ConnectAppCallsInSettings>() else {
            return self.post(json!({ "type": "openConnectApp" }), cx);
        };
        let calls = calls.0.clone();
        let palette = self.tokens(cx).p.modal;
        let tab = cx.weak_entity();
        let host: ConnectAppHost = std::rc::Rc::new(move |command, cx| {
            let _ = tab.update(cx, |tab, cx| match command {
                ConnectAppCommand::Copied => {}
                ConnectAppCommand::OpenUrl(url) => tab.open_url(&url, cx),
                ConnectAppCommand::OpenSettings | ConnectAppCommand::Closed => {
                    tab.outside_apps.connecting = None;
                    tab.refresh_outside_apps(cx);
                    cx.notify();
                }
            });
        });
        let steps =
            cx.new(|cx| GpuiConnectAppWindow::new(palette, calls, host, window, cx).in_page());
        self.outside_apps.connecting = Some(steps);
        cx.notify();
    }
}

impl RemoteTab {
    pub(super) fn refresh_outside_apps(&mut self, cx: &mut Context<Self>) {
        let changes = self.outside_apps.changes;
        let read = json!({ "op": "read" });
        self.rpc(ENDPOINT, read, TIMEOUT, cx, move |tab, answer, cx| {
            let view = &mut tab.outside_apps;
            if view.changes != changes || view.busy.is_some() {
                return;
            }
            let unread = answer.is_err() && view.state.is_none();
            let state = answer
                .ok()
                .filter(|state| view.state.as_ref() != Some(state));
            if state.is_none() && unread == view.unread {
                return;
            }
            view.unread = unread;
            if state.is_some() {
                view.state = state;
            }
            cx.notify();
        });
    }

    /// The window preview's states (bin/native_modal_demo/settings_f2_remote.rs).
    pub(super) fn preview_outside_apps(
        &mut self,
        state: &str,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        #[cfg(not(ghostex_web))]
        if let Some(step) = state.strip_prefix("remote-apps-wizard-") {
            self.connect_app(window, cx);
            if let Some(steps) = &self.outside_apps.connecting {
                steps.update(cx, |_, cx| {
                    GpuiConnectAppWindow::preview_walk(step.to_string(), window, cx)
                });
            }
            return;
        }
        #[cfg(ghostex_web)]
        let _ = window;
        let view = &mut self.outside_apps;
        match state {
            "remote-apps-change" => {
                view.changing = Some(Change {
                    app: "claude".into(),
                    level: "send",
                    all: false,
                    projects: ["shop".to_string(), "docs".to_string()].into(),
                    elsewhere: Elsewhere::of(&json!([{ "id": "S2", "projects": ["api"] }])),
                });
                self.ask_computers(cx);
            }
            "remote-apps-remove" => view.confirming = Some("grok".into()),
            _ => {}
        }
    }

    /// Asked when a change begins, since every one of them has to answer first.
    fn ask_computers(&mut self, cx: &mut Context<Self>) {
        let ask = json!({ "op": "computers" });
        self.rpc(ENDPOINT, ask, TIMEOUT, cx, |tab, answer, cx| {
            let computers = answer.ok();
            let computers = computers.and_then(|answer| answer["computers"].as_array().cloned());
            tab.outside_apps.computers = computers.unwrap_or_default();
            cx.notify();
        });
    }

    /// Sends a change for `row`. Every answer is the whole state again.
    fn change_outside_apps(&mut self, row: &str, params: Value, cx: &mut Context<Self>) {
        let view = &mut self.outside_apps;
        if view.busy.is_some() {
            return;
        }
        view.busy = Some(row.to_string());
        view.changes += 1;
        view.error = None;
        self.rpc(ENDPOINT, params, TIMEOUT, cx, |tab, answer, cx| {
            let view = &mut tab.outside_apps;
            view.busy = None;
            match answer {
                Ok(state) => {
                    view.changing = None;
                    view.confirming = None;
                    // Taken away now, but back after a restart: that has to be read.
                    view.error = state["notSaved"].as_str().map(str::to_string);
                    if state["apps"].is_array() {
                        view.state = Some(state);
                    }
                }
                Err(error) => view.error = Some(error),
            }
            tab.refresh_outside_apps(cx);
            cx.notify();
        });
        cx.notify();
    }
}

pub(super) fn outside_apps_sections(
    tab: &mut RemoteTab,
    t: &RemoteTokens,
    cx: &mut Context<RemoteTab>,
) -> Vec<AnyElement> {
    #[cfg(not(ghostex_web))]
    if let Some(steps) = tab.outside_apps.connecting.clone() {
        steps.update(cx, |steps, _| steps.palette = t.p.modal);
        // As wide as in its own window: the lines are written for that.
        let steps = div()
            .w_full()
            .max_w(px(CONNECT_APP_MODAL_WIDTH))
            .mx_auto()
            .py(px(8.0))
            .child(steps);
        return devices_section(t, "", None, None, vec![card_inset(steps)])
            .into_iter()
            .collect();
    }
    let connect = row_button(
        t,
        "outside-apps-connect",
        "Connect an app",
        false,
        !tab.rpc_available(cx),
        None,
        |tab: &mut RemoteTab, window, cx| {
            #[cfg(not(ghostex_web))]
            tab.connect_app(window, cx);
            #[cfg(ghostex_web)]
            let _ = (tab, window, cx);
        },
        cx,
    );
    let state = tab.outside_apps.state.clone().unwrap_or(Value::Null);
    let apps = state["apps"].as_array().cloned().unwrap_or_default();
    let newer = state["fromNewer"].as_array().cloned().unwrap_or_default();
    // Above the apps: this list's length is unknown until the answer comes, the card on top is not.
    let mut rows: Vec<AnyElement> = way_notice(tab, t, &state, cx).into_iter().collect();
    for app in &apps {
        rows.push(app_row(tab, t, &state, app, cx));
    }
    for app in &newer {
        rows.push(newer_row(tab, t, app, cx));
    }
    let none = apps.is_empty() && newer.is_empty();
    if none {
        let line = if tab.outside_apps.unread {
            "Ghostex on this computer didn't answer. It may need an update."
        } else if state.is_null() {
            "Looking for your apps…"
        } else {
            "None yet. Connect Claude, ChatGPT, Grok Bot or another app to ask about your chats from there."
        };
        rows.push(card_inset(detail(
            t,
            ghostex_i18n::tr(line).to_string(),
            true,
        )));
    }
    // The window that connects one is the desktop app's.
    let connect = (!cfg!(ghostex_web)).then_some(connect);
    rows.extend(
        tab.outside_apps
            .error
            .clone()
            .map(|error| card_inset(error_line(t, ghostex_i18n::tr_sent(&error)))),
    );
    let way = way_rows(tab, t, &state, none, cx);
    let mut sections = Vec::new();
    sections.extend(devices_section(t, "", None, None, way));
    sections.extend(devices_section(t, "Your apps", None, connect, rows));
    sections.extend(visitor_section(tab, t, &state, cx));
    if let Some(command) = state["funnelOff"].as_str() {
        let id = SharedString::from("outside-apps-funnel-off");
        let copied = tab.copied.contains(&id);
        let (key, value) = (id.clone(), command.to_string());
        let copy = row_button(
            t,
            id,
            if copied { "Copied" } else { "Copy command" },
            false,
            false,
            None,
            move |tab: &mut RemoteTab, _, cx| tab.copy(key.clone(), value.clone(), cx),
            cx,
        );
        let help = ghostex_i18n::tr_args(
            "When no app needs Funnel any more, run this in a terminal: {command}",
            &[("command", command)],
        );
        let row = info_row(
            t,
            "outsideAppsFunnel",
            "Switch off Tailscale Funnel",
            help,
            copy,
        );
        sections.extend(devices_section(t, "", None, None, vec![row]));
    }
    if !none {
        let log = row_button(
            t,
            "outside-apps-log",
            "Open Permissions",
            false,
            false,
            None,
            |tab: &mut RemoteTab, window, cx| {
                let page = SettingsTabId::Permissions;
                match tab.open_page.clone() {
                    Some(open_page) => open_page(page, window, cx),
                    None => tab
                        .store
                        .update(cx, |store, cx| store.set_active_tab(page, cx)),
                }
            },
            cx,
        );
        let help = "Every message an app sent, every chat it started and every change to its access is in the activity log.";
        let row = info_row(t, "outsideAppsLog", "What apps did", help, log);
        sections.extend(devices_section(t, "", None, None, vec![row]));
    }
    sections
}

/// The switch for all of them, and how they come in.
///
/// CDXC:OutsideApps 2026-12-30 DECISION: user, 29 December, for every Settings page: "if loading finishes stuff doesn't shift". Both rows stand there from the first picture and in every state, locked while there is no answer or no app; only their values change, and what comes and goes is below them.
fn way_rows(
    tab: &RemoteTab,
    t: &RemoteTokens,
    state: &Value,
    none: bool,
    cx: &mut Context<RemoteTab>,
) -> Vec<AnyElement> {
    let on = state["on"] == true;
    let busy = tab.outside_apps.busy.is_some();
    let switch = switch_control(
        &t.p,
        "outside-apps-on",
        "Let other apps in",
        on,
        // Without an app there is nobody to let in; while its window is open it can be ended.
        busy || (none && !on),
        None,
        |tab: &mut RemoteTab, next, _, cx| {
            let op = if next { "switchOn" } else { "off" };
            tab.change_outside_apps("", json!({ "op": op }), cx);
        },
        cx,
    );
    let switch_row = setting_row(
        &t.p,
        "outsideAppsOn",
        RowSpec::new("Let other apps in").description(
            "Off closes the address for all of them. On again, they come back by themselves.",
        ),
        None,
        switch,
        cx,
    );
    let own = state["way"] == "own";
    let way = if tab.outside_apps.unread {
        "Unknown"
    } else if state.is_null() {
        "…"
    } else if state["opening"] == true {
        // Also the first time, before it counts as on.
        "Opening the address…"
    } else if !on {
        if none { "None yet" } else { "Closed" }
    } else if own {
        text(state, "ownAddress")
    } else {
        "Ghostex's tunnel"
    };
    let help = if own {
        "Apps reach this computer at your own address. Connect an app lets you change it."
    } else {
        "Apps reach this computer at an address from OpenTunnel, a service Ghostex doesn't run. Connect an app lets you use your own address."
    };
    let value = value_text(t, way.to_string()).into_any_element();
    vec![
        switch_row,
        info_row(t, "outsideAppsWay", "Address", help, value),
    ]
}

/// What is wrong with the address, while they may come in.
fn way_notice(
    tab: &RemoteTab,
    t: &RemoteTokens,
    state: &Value,
    cx: &mut Context<RemoteTab>,
) -> Option<AnyElement> {
    if state["on"] != true {
        return None;
    }
    if state["addressLost"] == true {
        let new_address = row_button(
            t,
            "outside-apps-new-address",
            "Get a new address",
            tab.outside_apps.busy.as_deref() == Some(""),
            tab.outside_apps.busy.is_some(),
            None,
            |tab: &mut RemoteTab, _, cx| {
                tab.change_outside_apps("", json!({ "op": "newAddress" }), cx)
            },
            cx,
        );
        let line = "The address is gone. With a new one, every app has to be connected again.";
        return Some(card_inset(
            h_flex()
                .w_full()
                .flex_wrap()
                .items_center()
                .justify_end()
                .gap(px(10.0))
                .child(
                    div()
                        .flex_1()
                        .flex_basis(px(240.0))
                        .min_w_0()
                        .child(error_line(t, ghostex_i18n::tr(line).to_string())),
                )
                .child(new_address),
        ));
    }
    let problem = state["problem"].as_str()?;
    Some(card_inset(error_line(t, ghostex_i18n::tr_sent(problem))))
}

fn glyph(t: &RemoteTokens, app: &Value) -> AnyElement {
    match text(app, "kind") {
        "" | "other" => settings_icon(APP_ICON, 18.0, t.foreground).into_any_element(),
        kind => gpui::img(SharedString::from(format!(
            "modals/connect-app/{kind}.webp"
        )))
        .size(px(22.0))
        .rounded(px(5.0))
        .into_any_element(),
    }
}

fn app_row(
    tab: &RemoteTab,
    t: &RemoteTokens,
    state: &Value,
    app: &Value,
    cx: &mut Context<RemoteTab>,
) -> AnyElement {
    let view = &tab.outside_apps;
    let (id, name) = (text(app, "id").to_string(), text(app, "name").to_string());
    let enabled = app["enabled"] == true;
    let locked = view.busy.is_some();
    let changing = view.changing.as_ref().filter(|change| change.app == id);
    let confirming = view.confirming.as_deref() == Some(id.as_str());
    let key = |what: &str| SharedString::from(format!("outside-app-{id}-{what}"));
    let (change_app, remove_app, switch_app) = (app.clone(), id.clone(), id.clone());
    let buttons = h_flex()
        .items_center()
        .gap(px(8.0))
        .child(row_button(
            t,
            key("change"),
            "Change…",
            false,
            locked || changing.is_some(),
            None,
            move |tab: &mut RemoteTab, _, cx| {
                tab.outside_apps.confirming = None;
                tab.outside_apps.changing = Some(Change {
                    app: text(&change_app, "id").to_string(),
                    level: level_of(&change_app),
                    all: change_app["projects"] == "all",
                    projects: projects_of(&change_app),
                    elsewhere: Elsewhere::of(&change_app["computers"]),
                });
                tab.ask_computers(cx);
                cx.notify();
            },
            cx,
        ))
        .child(row_button(
            t,
            key("remove"),
            "Remove…",
            false,
            locked || confirming,
            None,
            move |tab: &mut RemoteTab, _, cx| {
                tab.outside_apps.changing = None;
                tab.outside_apps.confirming = Some(remove_app.clone());
                cx.notify();
            },
            cx,
        ))
        .child(switch_control(
            &t.p,
            key("on"),
            name.clone(),
            enabled,
            locked,
            None,
            move |tab: &mut RemoteTab, next, _, cx| {
                let params = json!({ "op": "setApp", "appId": switch_app, "enabled": next });
                tab.change_outside_apps(&switch_app, params, cx);
            },
            cx,
        ));
    let row = device_row(
        t,
        glyph(t, app),
        row_name(t, on_screen(name.clone())),
        None,
        app_line(app, tab.now),
        buttons.into_any_element(),
    );
    v_flex()
        .w_full()
        .child(row)
        .children(changing.map(|change| change_part(tab, t, state, change, cx)))
        .children(confirming.then(|| remove_part(tab, t, &id, &name, cx)))
        .into_any_element()
}

/// An app a newer Ghostex connected: this one can only remove it.
fn newer_row(
    tab: &RemoteTab,
    t: &RemoteTokens,
    app: &Value,
    cx: &mut Context<RemoteTab>,
) -> AnyElement {
    let (id, name) = (text(app, "id").to_string(), text(app, "name").to_string());
    let confirming = tab.outside_apps.confirming.as_deref() == Some(id.as_str());
    let ask = id.clone();
    let remove = row_button(
        t,
        SharedString::from(format!("outside-app-{id}-remove")),
        "Remove…",
        false,
        tab.outside_apps.busy.is_some() || confirming,
        None,
        move |tab: &mut RemoteTab, _, cx| {
            tab.outside_apps.confirming = Some(ask.clone());
            cx.notify();
        },
        cx,
    );
    let line = "Connected by a newer Ghostex. Update Ghostex to change it.";
    let row = device_row(
        t,
        glyph(t, app),
        row_name(t, on_screen(name.clone())),
        None,
        ghostex_i18n::tr(line).to_string(),
        remove,
    );
    v_flex()
        .w_full()
        .child(row)
        .children(confirming.then(|| remove_part(tab, t, &id, &name, cx)))
        .into_any_element()
}

fn remove_part(
    tab: &RemoteTab,
    t: &RemoteTokens,
    id: &str,
    name: &str,
    cx: &mut Context<RemoteTab>,
) -> AnyElement {
    let busy = tab.outside_apps.busy.as_deref() == Some(id);
    let app = id.to_string();
    let line = ghostex_i18n::tr_args(
        "{name} loses its access, and what it still wanted to send is dropped. To come back, it has to be connected again.",
        &[("name", name)],
    );
    inset(
        h_flex()
            .w_full()
            .flex_wrap()
            .justify_end()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .flex_1()
                    .flex_basis(px(260.0))
                    .child(detail(t, line, true)),
            )
            // Together, so a long line never parts them.
            .child(
                h_flex()
                    .gap(px(8.0))
                    .child(row_button(
                        t,
                        SharedString::from(format!("outside-app-{id}-keep")),
                        "Keep",
                        false,
                        busy,
                        None,
                        |tab: &mut RemoteTab, _, cx| {
                            tab.outside_apps.confirming = None;
                            cx.notify();
                        },
                        cx,
                    ))
                    .child(compact_button(
                        &t.p,
                        SharedString::from(format!("outside-app-{id}-remove-yes")),
                        "Remove",
                        None,
                        Look::Destructive,
                        32.0,
                        14.0,
                        None,
                        busy,
                        None,
                        move |tab: &mut RemoteTab, _, cx| {
                            let params = json!({ "op": "remove", "appId": app });
                            tab.change_outside_apps(&app, params, cx);
                        },
                        cx,
                    )),
            ),
    )
}

/// The same choices as when it was connected.
fn change_part(
    tab: &RemoteTab,
    t: &RemoteTokens,
    state: &Value,
    change: &Change,
    cx: &mut Context<RemoteTab>,
) -> AnyElement {
    let busy = tab.outside_apps.busy.is_some();
    let pick = |pick: fn(&mut Change, &'static str)| {
        move |tab: &mut RemoteTab,
              value: &'static str,
              _: &mut gpui::Window,
              cx: &mut Context<RemoteTab>| {
            if let Some(change) = tab.outside_apps.changing.as_mut() {
                pick(change, value);
                cx.notify();
            }
        }
    };
    let level = raised_segmented(
        &t.p,
        "outside-app-level",
        &LEVELS,
        change.level,
        false,
        pick(|change, value| change.level = value),
        cx,
    );
    let all = raised_segmented(
        &t.p,
        "outside-app-projects",
        &PROJECTS,
        if change.all { "all" } else { "picked" },
        false,
        pick(|change, value| change.all = value == "all"),
        cx,
    );
    let may = ghostex_gx_core::outside_apps::what_it_may(change.level);
    let offered = state["projects"].as_array().cloned().unwrap_or_default();
    let picked: Vec<AnyElement> = offered
        .iter()
        .map(|project| project_row(t, change, project, cx))
        .collect();
    let (app, level_now, all_now) = (change.app.clone(), change.level, change.all);
    let projects_now = change.projects.clone();
    let elsewhere_now = change.elsewhere.params();
    let nothing = !change.all && change.projects.is_empty() && change.elsewhere.is_empty();
    let buttons = h_flex()
        .w_full()
        .justify_end()
        .gap(px(8.0))
        .child(row_button(
            t,
            "outside-app-change-cancel",
            "Cancel",
            false,
            busy,
            None,
            |tab: &mut RemoteTab, _, cx| {
                tab.outside_apps.changing = None;
                cx.notify();
            },
            cx,
        ))
        .child(row_button(
            t,
            "outside-app-change-save",
            "Save",
            busy,
            busy || nothing,
            None,
            move |tab: &mut RemoteTab, _, cx| {
                let projects = if all_now {
                    json!("all")
                } else {
                    json!(projects_now)
                };
                let params = json!({
                    "op": "setApp", "appId": app, "level": level_now, "projects": projects,
                    "computers": elsewhere_now,
                });
                tab.change_outside_apps(&app, params, cx);
            },
            cx,
        ));
    inset(
        v_flex()
            .w_full()
            .gap(px(10.0))
            .child(level)
            .child(detail(t, ghostex_i18n::tr(may).to_string(), true))
            .child(all)
            .when(!change.all && !picked.is_empty(), |part| {
                part.child(super::paired_devices::rows_frame(t, picked))
            })
            .children(computer_parts(tab, t, state, change, cx))
            .child(buttons),
    )
}

/// The user's other computers. One that isn't connected now keeps what was picked on it, and can
/// only be taken away.
fn computer_parts(
    tab: &RemoteTab,
    t: &RemoteTokens,
    state: &Value,
    change: &Change,
    cx: &mut Context<RemoteTab>,
) -> Vec<AnyElement> {
    let mut computers = tab.outside_apps.computers.clone();
    let apps = state["apps"].as_array().into_iter().flatten();
    let app = apps.filter(|app| text(app, "id") == change.app);
    for had in app.flat_map(|app| app["computers"].as_array().into_iter().flatten()) {
        if !computers.iter().any(|one| one["id"] == had["id"]) {
            computers.push(json!({ "id": had["id"], "name": had["name"], "why": "It isn't connected right now." }));
        }
    }
    let part = |computer: &Value| {
        let (id, name) = (text(computer, "id").to_string(), text(computer, "name"));
        let all = change.elsewhere.is_all(&id);
        let key = |what: &str| format!("outside-app-there-{id}-{what}");
        let title = ghostex_i18n::tr_args("On {name}", &[("name", name)]);
        let mut rows = Vec::new();
        if let Some(why) = computer["why"].as_str() {
            if change.elsewhere.names(&id) {
                let label = ghostex_i18n::tr("What you picked there before").to_string();
                let all_of_it = id.clone();
                let forget = move |change: &mut Change| {
                    if !change.elsewhere.is_all(&all_of_it) {
                        change.elsewhere.toggle_all(&all_of_it);
                    }
                    change.elsewhere.toggle_all(&all_of_it);
                };
                rows.push(tick_row(t, key("had"), label, true, forget, cx));
            }
            rows.push(card_inset(detail(t, ghostex_i18n::tr_sent(why), true)));
        } else {
            let label = ghostex_i18n::tr("All projects, also later ones").to_string();
            let there = id.clone();
            let toggle = move |change: &mut Change| change.elsewhere.toggle_all(&there);
            rows.push(tick_row(t, key("all"), label, all, toggle, cx));
            let projects = computer["projects"].as_array().into_iter().flatten();
            for project in projects.filter(|_| !all) {
                let (there, own) = (id.clone(), text(project, "id").to_string());
                let ticked = change.elsewhere.has(&id, &own);
                let row = key(&format!("project-{own}"));
                let toggle = move |change: &mut Change| change.elsewhere.toggle(&there, &own);
                let name = text(project, "name").to_string();
                rows.push(tick_row(t, row, name, ticked, toggle, cx));
            }
        }
        v_flex()
            .w_full()
            .gap(px(6.0))
            .child(detail(t, title, false))
            .child(super::paired_devices::rows_frame(t, rows))
            .into_any_element()
    };
    computers.iter().map(part).collect()
}

/// Apps that come over another computer of the user: which, from where, and a way to stop them here.
///
/// CDXC:OutsideApps 2026-12-30 DECISION: the security review for the user: what an app does here over another computer shows on this computer, by name and computer, and can be stopped on this one.
/// SEE-ALSO: server/src/outside_apps/visits.rs
fn visitor_section(
    tab: &RemoteTab,
    t: &RemoteTokens,
    state: &Value,
    cx: &mut Context<RemoteTab>,
) -> Vec<AnyElement> {
    let visitors = state["visitors"].as_array().cloned().unwrap_or_default();
    if visitors.is_empty() {
        return Vec::new();
    }
    let locked = tab.outside_apps.busy.is_some();
    let row = |visitor: &Value| {
        let (computer, app) = (
            text(visitor, "computerId").to_string(),
            text(visitor, "appId").to_string(),
        );
        let name = text(visitor, "name").to_string();
        let key = format!("{computer}/{app}");
        let button_key = key.clone();
        let switch = switch_control(
            &t.p,
            SharedString::from(format!("outside-app-visitor-{key}")),
            name.clone(),
            visitor["stopped"] != true,
            locked,
            None,
            move |tab: &mut RemoteTab, next, _, cx| {
                let op = if next { "letVisitor" } else { "stopVisitor" };
                let params = json!({ "op": op, "computerId": computer, "appId": app });
                tab.change_outside_apps(&button_key, params, cx);
            },
            cx,
        );
        let may = match level_of(visitor) {
            "send" => "Look and send messages",
            "start" => "Look, send messages and start chats",
            _ => "Only look",
        };
        let mut parts = vec![
            ghostex_i18n::tr_args("Over {name}", &[("name", text(visitor, "computer"))]),
            ghostex_i18n::tr(may).to_string(),
        ];
        let used = visitor["lastUsedAtMs"].as_i64().filter(|at| *at > 0);
        parts.extend(used.map(|at| ago(tab.now, at)));
        device_row(
            t,
            glyph(t, visitor),
            row_name(t, on_screen(name)),
            None,
            parts.join(" · "),
            switch.into_any_element(),
        )
        .into_any_element()
    };
    let rows = visitors.iter().map(row).collect();
    devices_section(t, "Apps of your other computers", None, None, rows)
        .into_iter()
        .collect()
}

fn project_row(
    t: &RemoteTokens,
    change: &Change,
    project: &Value,
    cx: &mut Context<RemoteTab>,
) -> AnyElement {
    let (id, name) = (
        text(project, "id").to_string(),
        text(project, "name").to_string(),
    );
    let ticked = change.projects.contains(&id);
    let row = format!("outside-app-project-{id}");
    let toggle = move |change: &mut Change| {
        if !change.projects.remove(&id) {
            change.projects.insert(id.clone());
        }
    };
    tick_row(t, row, name, ticked, toggle, cx)
}

/// One line to tick in what is being changed.
fn tick_row(
    t: &RemoteTokens,
    id: String,
    name: String,
    ticked: bool,
    toggle: impl Fn(&mut Change) + 'static,
    cx: &mut Context<RemoteTab>,
) -> AnyElement {
    h_flex()
        .id(SharedString::from(id))
        .role(gpui::Role::CheckBox)
        .aria_toggled(a11y_toggled(ticked))
        .aria_label(SharedString::from(name.clone()))
        .w_full()
        .items_center()
        .gap(px(10.0))
        .px(px(12.0))
        .py(px(7.0))
        .cursor_pointer()
        .hover(|row| row.bg(hsla(switch_row_wash(t.foreground))))
        .on_press(cx, move |tab: &mut RemoteTab, _, cx| {
            if let Some(change) = tab.outside_apps.changing.as_mut() {
                toggle(change);
                cx.notify();
            }
        })
        .child(settings_checkbox(&t.p, ticked, false))
        .child(detail(t, name, false).flex_1())
        .into_any_element()
}
