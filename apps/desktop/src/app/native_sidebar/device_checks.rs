//! The checks view is shared by the native and browser shells.
use super::appearance::SidebarAppearance;
use gpui_component::tooltip::{ManagedTooltipExt as _, ManagedTooltipPlacement};
use std::collections::BTreeMap;

use crate::{GhostexGpuiApp, app::helpers::*};
use futures::StreamExt;
use gpui::{AnyElement, Context, FontWeight, Window, div, prelude::*, px, rgb};
use gpui_component::{h_flex, v_flex};
use serde_json::{Value, json};

#[derive(Default)]
pub(crate) struct Checks {
    pub(crate) open: bool,
    generation: u64,
    displayed_generation: u64,
    pub(super) run_focus: Option<gpui::FocusHandle>,
    busy: bool,
    stale: bool,
    reports: Vec<(String, Result<Value, String>)>,
    confirm: Option<usize>,
    running: Option<usize>,
    outcomes: BTreeMap<usize, String>,
    sources: Vec<Option<String>>,
    expanded: Option<String>,
    screen_help: Option<String>,
    manual: bool,
    all: bool,
    connect_from: Option<String>,
    pair: Option<(String, String)>,
    scroll: gpui::ScrollHandle,
}

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or("Unknown")
}
fn rows(v: &Value) -> &[Value] {
    v["devices"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
}
fn device_name(row: &Value) -> &str {
    row["name"]
        .as_str()
        .map(str::trim)
        .filter(|name| {
            !name.is_empty()
                && ["id", "serverId", "machineId"]
                    .iter()
                    .all(|key| row[*key].as_str() != Some(*name))
        })
        .unwrap_or("Unnamed device")
}
fn stamp(v: &Value) -> String {
    let Some(s) = v.as_str() else {
        return "Unknown".into();
    };
    chrono::DateTime::parse_from_rfc3339(s)
        .map(|dt| {
            dt.with_timezone(&chrono::Utc)
                .format("%d %b %H:%M")
                .to_string()
        })
        .unwrap_or_else(|_| "Unknown".into())
}
fn muted(s: impl Into<gpui::SharedString>) -> gpui::Div {
    div()
        .text_size(px(13.))
        .text_color(titlebar_active_text_color().opacity(0.72))
        .child(s.into())
}
impl GhostexGpuiApp {
    // CDXC:RemoteMachines 2026-12-13 DECISION: keep this control visible even when
    // the project sidebar is hidden. The shared renderer also serves GPUI web.
    pub(crate) fn device_checks_entry(
        &self,
        a: &SidebarAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let active = self.native_sidebar.checks.open;
        let hover = a.hover;
        let ring = a.ring;
        div()
            .id("device-checks-open")
            .role(gpui::Role::Button)
            .aria_label("Remote")
            .focusable()
            .tab_stop(true)
            .focus_visible(move |v| {
                v.shadow(super::focus_order::sidebar_focus_ring(ring, 1., true))
            })
            .size(px(36.))
            .my(px(4.))
            .flex_none()
            .rounded(px(9.))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .when(active, |v| v.bg(a.selected))
            .hover(move |v| v.bg(hover))
            .child(titlebar_svg_icon(
                "titlebar/devices.svg",
                20.,
                a.chrome_icon,
            ))
            .managed_tooltip_with_placement(ManagedTooltipPlacement::Right, |window, cx| {
                super::link_chips::sidebar_style_tooltip("Remote".to_owned(), window, cx)
            })
            .on_click(cx.listener(|app, _, window, cx| {
                cx.stop_propagation();
                if app.native_sidebar.checks.open {
                    app.close_device_checks(cx);
                } else {
                    let run = cx.focus_handle().tab_stop(true).tab_index(0);
                    window.focus(&run, cx);
                    app.native_sidebar.checks.run_focus = Some(run);
                    app.native_sidebar.checks.open = true;
                    app.sync_device_checks_visibility(cx);
                    app.request_device_checks(false, cx);
                    app.notify_native_sidebar(cx);
                }
            }))
            .into_any_element()
    }

    // A detached panel has its own app instance. Its owner can still have
    // a web page taking over the main window's sessions column.
    #[cfg(not(ghostex_web))]
    pub(crate) fn device_checks_cover_workarea(&self) -> bool {
        self.native_sidebar.checks.open && !self.is_side_panel_instance()
    }

    fn sync_device_checks_visibility(&mut self, cx: &mut Context<Self>) {
        #[cfg(ghostex_web)]
        {
            self.web_report_shown_sessions(cx);
            // A draft can switch to a terminal while covered. Defer the
            // initial attachment until the session is visible again.
            if let Some(session) = self.web_visible_session().cloned()
                && self.web_shows_terminal(&session)
            {
                self.ensure_terminal(&session, cx);
            }
        }
        #[cfg(not(ghostex_web))]
        {
            self.update_active_mode_cef_child_visibility(cx);
            self.sync_agents_gpui_engine_terminal_zmx_visibility(cx);
            self.sync_agents_terminal_chat_claims(cx);
        }
    }

    pub(crate) fn close_device_checks(&mut self, cx: &mut Context<Self>) {
        if !self.native_sidebar.checks.open {
            return;
        }
        let generation = self.native_sidebar.checks.generation + 1;
        self.native_sidebar.checks = Checks {
            manual: self.native_sidebar.checks.manual,
            generation,
            ..Default::default()
        };
        self.sync_device_checks_visibility(cx);
        self.notify_native_sidebar(cx);
        cx.notify();
    }

    fn request_device_checks(&mut self, run: bool, cx: &mut Context<Self>) {
        self.check_from(run, None, cx);
    }

    fn check_from(&mut self, run: bool, only: Option<usize>, cx: &mut Context<Self>) {
        let mut sources = vec![("This computer".to_owned(), None)];
        let mut ids = vec![None];
        if let Some(snapshot) = &self.native_sidebar.snapshot {
            for machine in &snapshot.machines {
                if machine.id != ghostex_gx_core::LOCAL_MACHINE_ID
                    && let Some(target) = self.gpui_remote_gxserver_request_target(&machine.id)
                {
                    sources.push((machine.label.clone(), Some(target)));
                    ids.push(Some(machine.id.clone()));
                }
            }
        }
        let checks = &mut self.native_sidebar.checks;
        if checks.busy || checks.running.is_some() {
            return;
        }
        if let Some(i) = only {
            let Some(id) = checks.sources.get(i) else {
                return;
            };
            let Some(j) = ids.iter().position(|v| v == id) else {
                checks.confirm = None;
                checks.reports[i].1 =
                    Err("No active connection. Recheck all after reconnecting.".into());
                cx.notify();
                return;
            };
            sources = vec![sources.swap_remove(j)];
            checks.outcomes.remove(&i);
        } else {
            checks.outcomes.clear();
        }
        checks.busy = true;
        checks.confirm = None;
        checks.expanded = None;
        checks.screen_help = None;
        checks.pair = None;
        checks.connect_from = None;
        checks.all = false;
        checks.generation += 1;
        let generation = checks.generation;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let reports = futures::stream::iter(sources)
                .map(|(name, target)| async move {
                    let result = crate::app::gx_store::gx_rpc_with_timeout(
                        target,
                        "/api/deviceChecks",
                        json!({"check":run,"offerTrial":run}),
                        std::time::Duration::from_secs(18),
                    )
                    .await;
                    let result = result.map_err(|e| {
                        if e.message == "Checks already running. Try again shortly." {
                            e.message
                        } else if e.code.as_deref() == Some("requestTimeout") {
                            "The check timed out. Try again.".to_string()
                        } else {
                            "No report. Check the connection and Ghostex version on this computer."
                                .to_string()
                        }
                    });
                    (name, result)
                })
                .buffered(5)
                .collect::<Vec<_>>()
                .await;
            let _ = this.update(cx, |app, cx| {
                let checks = &mut app.native_sidebar.checks;
                if checks.generation != generation {
                    return;
                }
                checks.busy = false;
                if let Some(i) = only {
                    // A first check from one source also needs an expiry. Subsequent
                    // partial refreshes must never renew untouched reports.
                    if !checks
                        .reports
                        .iter()
                        .any(|(_, r)| r.as_ref().is_ok_and(|v| v["checked"] == true))
                    {
                        checks.displayed_generation = generation;
                    }
                    if let Some(report) = reports.into_iter().next() {
                        checks.reports[i] = report;
                    }
                    cx.notify();
                    return;
                }
                checks.stale = false;
                checks.sources = ids;
                // A recheck keeps the previous report on screen. Its expiry
                // still applies until the replacement actually arrives.
                checks.displayed_generation = generation;
                checks.reports = reports;
                cx.notify();
            });
            if run {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(300))
                    .await;
                let _ = this.update(cx, |app, cx| {
                    let checks = &mut app.native_sidebar.checks;
                    if checks.displayed_generation == generation {
                        checks.stale = true;
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }

    pub(crate) fn render_device_checks(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let checks = &self.native_sidebar.checks;
        let ink = titlebar_active_text_color();
        let hover = titlebar_popup_menu_hover_color();
        let border = titlebar_popup_menu_border_color();
        let compact = window.viewport_size().width < px(1150.);
        let checked = checks
            .reports
            .iter()
            .any(|(_, r)| r.as_ref().is_ok_and(|v| v["checked"] == true));
        let header = h_flex()
            .w_full()
            .gap(px(12.))
            .flex_none()
            .child(
                h_flex()
                    .id("checks-close")
                    .focusable()
                    .tab_stop(true)
                    .focus_visible(move |v| {
                        v.bg(hover)
                            .shadow(super::focus_order::sidebar_focus_ring(ink, 1., true))
                    })
                    .aria_label("Back")
                    .role(gpui::Role::Button)
                    .cursor_pointer()
                    .p(px(8.))
                    .rounded(px(6.))
                    .hover(|v| v.bg(hover))
                    .child(titlebar_svg_icon("titlebar/arrow-left.svg", 18., ink))
                    .on_click(cx.listener(|a, _, _, cx| a.close_device_checks(cx))),
            )
            .child(
                div()
                    .flex_1()
                    .text_size(px(22.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Remote"),
            )
            .child(
                h_flex()
                    .id("check-all")
                    .when_some(checks.run_focus.as_ref(), |v, focus| v.track_focus(focus))
                    .focus_visible(move |v| v.border_color(ink))
                    .role(gpui::Role::Button)
                    .aria_label("Check all")
                    .gap(px(7.))
                    .px(px(14.))
                    .py(px(8.))
                    .rounded(px(7.))
                    .border_1()
                    .border_color(border)
                    .bg(hover)
                    .child(titlebar_svg_icon("titlebar/refresh.svg", 16., ink))
                    .child(if checks.busy {
                        "Checking…"
                    } else if checked {
                        "Recheck all"
                    } else {
                        "Check all"
                    })
                    .when(!checks.busy && checks.running.is_none(), |v| {
                        v.cursor_pointer().hover(|v| v.border_color(ink)).on_click(
                            cx.listener(|app, _, _, cx| app.request_device_checks(true, cx)),
                        )
                    }),
            );
        let mut body = v_flex()
            .id("checks-report")
            .overflow_y_scroll()
            .track_scroll(&checks.scroll)
            .w_full()
            .min_h_0()
            .flex_1()
            .gap(px(15.))
            .pb(px(24.));
        let mut edges = Vec::new();
        let mut messages = Vec::new();
        let mut locals = Vec::new();
        for (i, (label, report)) in checks.reports.iter().enumerate() {
            let Ok(data) = report else {
                if let Err(reason) = report {
                    messages.push(format!("{label} · {reason}"))
                }
                continue;
            };
            let Some(local) = rows(data).first() else {
                messages.push(format!("{label} · No device information"));
                continue;
            };
            if data["schemaVersion"] != 1 || local["kind"] != "local" {
                messages.push(format!(
                    "{label} · Unrecognized report. Check the Ghostex version there."
                ));
                continue;
            }
            let source = device_name(local).to_owned();
            locals.push((i, local, data));
            if let Some(warnings) = data["warnings"].as_array() {
                messages.extend(
                    warnings
                        .iter()
                        .filter_map(Value::as_str)
                        .map(|w| format!("{source} · {w}")),
                );
            }
            for r in rows(data).iter().skip(1) {
                edges.push((i, source.clone(), r));
            }
        }
        body=body.child(muted(if checks.busy {"Reading saved connections…"}else if checks.stale {"These results are over five minutes old. Recheck before relying on them."}else if checked {"Select a computer to manage it. Each arrow is a separate connection."}else{"Select a computer or drag between two. Check all verifies access without starting an agent."}));
        if !locals.is_empty() {
            body = body.child(network(&edges, checks, self, cx));
        }
        body = body.child(self.mesh_panel(checks, cx));
        for line in messages {
            body = body.child(muted(line));
        }
        if !locals.is_empty() {
            body = body.child(
                h_flex()
                    .flex_wrap()
                    .gap(px(8.))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Connection results"),
                    )
                    .child(muted(format!(
                        "{} {} · {} {}",
                        edges.len(),
                        if edges.len() == 1 { "link" } else { "links" },
                        locals.len(),
                        if locals.len() == 1 {
                            "report"
                        } else {
                            "reports"
                        }
                    ))),
            );
        }
        for (i, source, r) in &edges {
            let id = format!("{i}:{}", text(r, "id"));
            let selected = checks.expanded.as_deref() == Some(&id);
            let (state, color) = state_label(r, checks.stale);
            let name = if r["kind"] == "paired" || r["kind"] == "phone" {
                format!("{} · Saved on {source}", device_name(r))
            } else {
                format!("{}  →  {}", source, device_name(r))
            };
            let mut item = v_flex()
                .id(format!("network-link-{id}"))
                .role(gpui::Role::Button)
                .aria_label(format!("{name} · {state}"))
                .focusable()
                .tab_stop(true)
                .focus_visible(move |v| v.border_color(ink))
                .w_full()
                .flex_none()
                .gap(px(7.))
                .p(px(13.))
                .rounded(px(9.))
                .border_1()
                .border_color(border)
                .when(selected, |v| v.bg(hover))
                .hover(move |v| v.bg(hover))
                .cursor_pointer()
                .child(
                    h_flex()
                        .flex_wrap()
                        .gap(px(9.))
                        .child(div().font_weight(FontWeight::SEMIBOLD).child(name))
                        .child(div().text_color(color).child(state.to_owned()))
                        .child(titlebar_svg_icon(
                            if selected {
                                "titlebar/chevron-down.svg"
                            } else {
                                "titlebar/chevron-right.svg"
                            },
                            14.,
                            ink,
                        )),
                )
                .child(muted(format!(
                    "{} · {}    /    Last seen {}",
                    text(r, "route"),
                    route_result(r),
                    if r["lastSeen"].as_str().is_some() {
                        format!("{} UTC", stamp(&r["lastSeen"]))
                    } else {
                        "unknown".to_string()
                    }
                )))
                .on_click(cx.listener(move |app, _, _, cx| {
                    let c = &mut app.native_sidebar.checks;
                    c.pair = None;
                    c.all = false;
                    c.connect_from = None;
                    c.screen_help = None;
                    c.expanded = (!selected).then(|| id.clone());
                    cx.notify();
                }));
            if selected && r["kind"] == "computer" {
                item = item.child(muted(format!(
                    "Session list {}   ·   Test message {}   ·   Read back {}",
                    proof(&r["sessionList"]),
                    proof(&r["probe"]["message"]),
                    proof(&r["probe"]["read"])
                )));
            }
            if selected {
                if let Some(detail) = r["detail"].as_str() {
                    item = item.child(detail.to_owned())
                }
                if r["kind"] == "computer" {
                    item=item.child(muted("A diagnostic inbox is separate from a real agent. No new SSH login was attempted."));
                }
            }
            if let Some(fix) = r["fix"].as_str() {
                item = item.child(fix.to_owned())
            }
            body = body.child(item);
        }
        for (i, local, data) in locals {
            if data["checked"] != true {
                body = body.child(
                    h_flex()
                        .flex_wrap()
                        .gap(px(10.))
                        .child(device_name(local).to_owned())
                        .child(muted("Services untested"))
                        .when(!checks.busy, |row| {
                            row.child(action("Check routes from here", i).on_click(
                                cx.listener(move |app, _, _, cx| app.check_from(true, Some(i), cx)),
                            ))
                        }),
                );
                continue;
            }
            let mut card = v_flex()
                .flex_none()
                .gap(px(7.))
                .p(px(12.))
                .rounded(px(9.))
                .border_1()
                .border_color(border)
                .child(
                    h_flex()
                        .flex_wrap()
                        .gap(px(8.))
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(device_name(local).to_owned()),
                        )
                        .child(muted(format!(
                            "Local services · {} UTC",
                            stamp(&data["checkedAt"])
                        ))),
                )
                .child(format!(
                    "Tailscale {} {}   ·   Easy Connect {}   ·   SSH {}",
                    text(local, "tailscale"),
                    local["address"].as_str().unwrap_or(""),
                    text(local, "easyConnect"),
                    text(local, "ssh")
                ))
                .child(muted(
                    "A listening port does not prove SSH login. Only the separate Codex test starts a model.",
                ));
            if let Some(fix) = local["fix"].as_str() {
                card = card.child(fix.to_owned())
            }
            if !checks.busy
                && !checks.stale
                && checks.running.is_none()
                && checks.confirm != Some(i)
            {
                card =
                    card.child(action("Check routes from here", i).on_click(
                        cx.listener(move |app, _, _, cx| app.check_from(true, Some(i), cx)),
                    ));
            }
            if data["agentTrial"] == true
                && data["confirmation"].is_string()
                && !checks.stale
                && !checks.busy
                && !checks.outcomes.contains_key(&i)
            {
                if checks.running == Some(i) {
                    card = card.child("Testing Codex…");
                } else if checks.confirm == Some(i) {
                    card=card.child("Run one temporary, read-only Codex turn on this computer? It may use account quota and leave logs. No existing chat is used.")
                       .child(h_flex().flex_wrap().gap(px(8.))
                       .child(action("Cancel",i).on_click(cx.listener(|app,_,_,cx|{app.native_sidebar.checks.confirm=None;cx.notify();})))
                       .child(action("Run once",i).on_click(cx.listener(move|app,_,_,cx|app.run_device_trial(i,cx)))));
                } else if checks.running.is_none() {
                    card = card.child(action("Test Codex…", i).on_click(cx.listener(
                        move |app, _, _, cx| {
                            app.native_sidebar.checks.confirm = Some(i);
                            cx.notify();
                        },
                    )));
                }
            } else if !checks.busy && !checks.outcomes.contains_key(&i) {
                card=card.child(muted("Real agent untested · requires a current report from a supported owner connection."))
            }
            if let Some(outcome) = checks.outcomes.get(&i) {
                card = card.child(format!("{outcome} · Recheck before another test."))
            }
            body = body.child(card);
        }

        v_flex()
            .id("device-checks-page")
            .on_key_down(cx.listener(|app, event: &gpui::KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" && !event.keystroke.modifiers.modified() {
                    app.close_device_checks(cx);
                    window.focus(&app.root_action_focus_handle, cx);
                    cx.stop_propagation();
                    window.prevent_default();
                }
            }))
            .size_full()
            .min_h_0()
            .gap(px(20.))
            .p(px(if compact { 16. } else { 28. }))
            .text_size(px(14.))
            .text_color(ink)
            .child(header)
            .child(body)
            .into_any_element()
    }
}

fn action(label: &'static str, index: usize) -> gpui::Stateful<gpui::Div> {
    let hover = titlebar_popup_menu_hover_color();
    h_flex()
        .id((label, index))
        .role(gpui::Role::Button)
        .aria_label(label)
        .focusable()
        .tab_stop(true)
        .focus_visible(|s| s.border_color(titlebar_active_text_color()))
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .rounded(px(6.))
        .border_1()
        .border_color(titlebar_popup_menu_border_color())
        .px(px(11.))
        .py(px(6.))
        .child(label)
}

impl GhostexGpuiApp {
    fn run_device_trial(&mut self, i: usize, cx: &mut Context<Self>) {
        let checks = &self.native_sidebar.checks;
        if checks.confirm != Some(i) || checks.stale || checks.busy || checks.running.is_some() {
            return;
        }
        let Some(Ok(report)) = checks.reports.get(i).map(|(_, r)| r) else {
            return;
        };
        let Some(origin) = report["origin"].as_str().map(str::to_owned) else {
            return;
        };
        let Some(confirmation) = report["confirmation"].as_str().map(str::to_owned) else {
            return;
        };
        let target = match checks.sources.get(i) {
            Some(Some(id)) => self.gpui_remote_gxserver_request_target(id).map(Some),
            Some(None) => Some(None),
            None => None,
        };
        let generation = checks.generation;
        let checks = &mut self.native_sidebar.checks;
        checks.confirm = None;
        checks.outcomes.remove(&i);
        let Some(target) = target else {
            checks
                .outcomes
                .insert(i, "Connection changed. Recheck before testing.".into());
            cx.notify();
            return;
        };
        checks.running = Some(i);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let answer = crate::app::gx_store::gx_rpc_with_timeout(
                target,
                "/api/deviceAgentTrial",
                json!({"confirmedAgentTrial":origin,"confirmation":confirmation}),
                std::time::Duration::from_secs(45),
            )
            .await;
            let outcome = answer
                .ok()
                .and_then(|v| v["trialResult"].as_str().map(str::to_owned))
                .unwrap_or_else(|| {
                    "No verified reply. Check the connection and server version.".into()
                });
            let _ = this.update(cx, |app, cx| {
                let checks = &mut app.native_sidebar.checks;
                if checks.generation == generation && checks.running == Some(i) {
                    checks.running = None;
                    checks.outcomes.insert(i, outcome);
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

// CDXC:RemoteMachines 2026-12-13 DECISION: a graph is a view of reports, never
// an authority. Only machine ids from this computer's own inventory or its
// actual direct transports can be used for local settings or screen commands.
#[derive(Clone)]
struct Computer {
    id: String,
    name: String,
}
fn computers(c: &Checks) -> Vec<Computer> {
    let mut result = vec![Computer {
        id: ghostex_gx_core::LOCAL_MACHINE_ID.to_owned(),
        name: "This computer".into(),
    }];
    if let Some(Ok(data)) = c.reports.first().map(|(_, v)| v) {
        for r in rows(data) {
            if r["kind"] != "computer" || r["routeOnly"] == true {
                continue;
            }
            let Some(id) = r["machineId"].as_str().filter(|v| !v.is_empty()) else {
                continue;
            };
            if result.iter().any(|m| m.id == id) {
                continue;
            }
            result.push(Computer {
                id: id.into(),
                name: device_name(r).to_owned(),
            });
        }
    }
    for (i, id) in c.sources.iter().enumerate() {
        if let Some(id) = id
            && !result.iter().any(|m| &m.id == id)
            && let Some((name, _)) = c.reports.get(i)
        {
            result.push(Computer {
                id: id.clone(),
                name: name.clone(),
            });
        }
    }
    result
}
fn local_id(id: &str) -> bool {
    id == ghostex_gx_core::LOCAL_MACHINE_ID
}
fn direct_row<'a>(c: &'a Checks, id: &str) -> Option<&'a Value> {
    let data = c.reports.first()?.1.as_ref().ok()?;
    rows(data)
        .iter()
        .find(|v| v["kind"] == "computer" && v["machineId"] == id && v["routeOnly"] != true)
}
fn server_id<'a>(c: &'a Checks, id: &str) -> Option<&'a str> {
    let index = if local_id(id) {
        0
    } else {
        c.sources.iter().position(|v| v.as_deref() == Some(id))?
    };
    let data = c.reports.get(index)?.1.as_ref().ok()?;
    rows(data).first()?["serverId"]
        .as_str()
        .or_else(|| data["origin"].as_str())
        .filter(|id| !id.is_empty())
}
// Only a current report from the actual source can rule out a saved link.
// A failed or absent report never means "grant access".
fn has_link(c: &Checks, from: &str, to: &str) -> Option<bool> {
    let index = if local_id(from) {
        0
    } else {
        c.sources.iter().position(|v| v.as_deref() == Some(from))?
    };
    let data = c.reports.get(index)?.1.as_ref().ok()?;
    if data["schemaVersion"] != 1 || rows(data).first()?["kind"] != "local" {
        return None;
    }
    let sid = server_id(c, to)?;
    if sid == server_id(c, from)? {
        return None;
    }
    Some(rows(data).iter().any(|r| {
        r["kind"] == "computer"
            && r["routeOnly"] != true
            && r["serverId"] == sid
            && r["machineId"].is_string()
    }))
}
fn mesh_suggestions(c: &Checks, pc: &[Computer]) -> Vec<(usize, usize)> {
    let mut pairs = Vec::new();
    if c.stale || c.busy {
        return pairs;
    }
    for (i, a) in pc.iter().enumerate() {
        for (j, b) in pc.iter().enumerate().skip(i + 1) {
            if [&a.id, &b.id].into_iter().any(|id| {
                direct_row(c, id).is_some_and(|r| r["state"] == "off" || r["state"] == "waiting")
            }) {
                continue;
            }
            if has_link(c, &a.id, &b.id) == Some(false) || has_link(c, &b.id, &a.id) == Some(false)
            {
                pairs.push((i, j));
            }
        }
    }
    pairs
}

impl GhostexGpuiApp {
    pub(crate) fn open_remote_graph(&mut self, cx: &mut Context<Self>) {
        if !self.native_sidebar.checks.open {
            self.native_sidebar.checks.open = true;
            self.sync_device_checks_visibility(cx);
            self.request_device_checks(false, cx);
        }
        self.notify_native_sidebar(cx);
        cx.notify();
    }
    fn review_mesh_pair(&mut self, from: String, to: String, cx: &mut Context<Self>) {
        let checks = &mut self.native_sidebar.checks;
        let pc = computers(checks);
        if from == to
            || ![&from, &to]
                .iter()
                .all(|id| pc.iter().any(|m| m.id.as_str() == id.as_str()))
        {
            return;
        }
        checks.pair = Some((from, to));
        checks.all = false;
        checks.connect_from = None;
        checks.screen_help = None;
        cx.notify();
    }
    fn mesh_panel(&self, c: &Checks, cx: &mut Context<Self>) -> AnyElement {
        let pc = computers(c);
        let proposals = mesh_suggestions(c, &pc);
        let mut panel = v_flex()
            .w_full()
            .flex_none()
            .gap(px(9.))
            .rounded(px(11.))
            .border_1()
            .border_color(titlebar_popup_menu_border_color())
            .p(px(14.));
        let auto = !c.manual;
        let top=h_flex().flex_wrap().gap(px(8.))
            .child(action(if auto{"Auto-mesh · On"}else{"Auto-mesh · Off"},0).on_click(cx.listener(move |app,_,_,cx|{
                let c=&mut app.native_sidebar.checks;c.manual=auto;c.all=false;cx.notify();
            })))
            .child(action("Connect all",0).on_click(cx.listener(|app,_,_,cx|{
                let c=&mut app.native_sidebar.checks;c.all=true;c.pair=None;c.connect_from=None;cx.notify();
            })))
            .child(action("Add computer",0).on_click(cx.listener(|app,_,_,cx|app.open_app_modal_from_bridge(json!({"type":"open","modal":"remoteSetup","device":"computer"}),cx))))
            .child(action("Advanced",0).on_click(cx.listener(|app,_,_,cx|app.open_app_modal_from_bridge(json!({"type":"open","modal":"settings","initialTab":"remote","initialRemoteSection":"advancedRemote"}),cx))));
        panel = panel.child(top);
        if let Some((a, b)) = &c.pair
            && let (Some(from), Some(to)) = (
                pc.iter().find(|m| &m.id == a),
                pc.iter().find(|m| &m.id == b),
            )
        {
            let mut line = h_flex().gap(px(8.)).flex_wrap();
            panel = panel.child(format!("{}  ↔  {}", from.name, to.name));
            let direction = |a: &Computer, b: &Computer| {
                format!(
                    "{} → {}  ·  {}",
                    a.name,
                    b.name,
                    match has_link(c, &a.id, &b.id) {
                        Some(true) => "Saved",
                        Some(false) => "No verified link",
                        None => "No report",
                    }
                )
            };
            panel = panel
                .child(muted(direction(from, to)))
                .child(muted(direction(to, from)));
            if local_id(a) || local_id(b) {
                let remote = if local_id(a) { to } else { from };
                let id = remote.id.clone();
                let saved = direct_row(c, &id).is_some();
                let review = id.clone();
                let direct = self.gpui_remote_gxserver_request_target(&id).is_some();
                let ready = direct
                    && saved
                    && has_link(c, &id, ghostex_gx_core::LOCAL_MACHINE_ID) != Some(true);
                if ready {
                    panel=panel.child(muted(format!("Review the return on {}. Each side keeps its approvals and Agent access settings.",remote.name)));
                } else if !direct {
                    panel=panel.child(muted(format!("Reconnect {} first. If it needs pairing, paste its code in Connect a computer.",remote.name)));
                } else {
                    panel=panel.child(muted("Both machines report a saved direction. Recheck all to verify current access."));
                }
                line = line
                    .when(!direct || ready,|v|v.child(action(if ready{"Connect both ways"}else{"Connect a computer"},1).on_click(cx.listener(
                        move |app,_,_,cx| {
                            app.open_app_modal_from_bridge(
                                json!({"type":"open","modal":"remoteSetup","device":"computer","returnTo":if ready{Some(review.clone())}else{None}}),
                                cx,
                            )
                        },
                    ))))
                    .child(action("Edit machine", 1).on_click(
                        cx.listener(move |app, _, _, cx| app.edit_remote_computer(&id, cx)),
                    ));
            } else {
                panel=panel.child(muted(format!("Use a phone paired to both. Open {} → Connect to another computer → {}. Approve the computers there. This viewer cannot approve on their behalf.",from.name,to.name)));
            }
            return panel
                .child(line.child(action("Back to graph", 0).on_click(cx.listener(
                    |app, _, _, cx| {
                        app.native_sidebar.checks.pair = None;
                        cx.notify();
                    },
                ))))
                .into_any_element();
        }
        if c.all || c.connect_from.is_some() {
            panel = panel.child(if c.all {
                "Review missing links"
            } else {
                "Choose another computer"
            });
            let mut links = Vec::new();
            if let Some(id) = &c.connect_from
                && let Some(i) = pc.iter().position(|m| &m.id == id)
            {
                for j in 0..pc.len() {
                    if i != j {
                        links.push((i, j))
                    }
                }
            } else {
                links = proposals.clone()
            }
            panel=panel.child(muted(if links.is_empty(){"No new links to suggest. Connect each computer and check again to compare both directions."}else{"Each pair needs owner approval. Existing links and Agent access stay as set."}));
            for (i, j) in links {
                let a = pc[i].clone();
                let b = pc[j].clone();
                panel = panel.child(
                    action("Review", i * pc.len() + j)
                        .gap(px(10.))
                        .child(format!("{}  ↔  {}", a.name, b.name))
                        .on_click(cx.listener(move |app, _, _, cx| {
                            app.review_mesh_pair(a.id.clone(), b.id.clone(), cx)
                        })),
                );
            }
            return panel
                .child(action("Back", 0).on_click(cx.listener(|app, _, _, cx| {
                    let c = &mut app.native_sidebar.checks;
                    c.all = false;
                    c.connect_from = None;
                    cx.notify();
                })))
                .into_any_element();
        }
        panel = panel.child(muted(if !auto {
            "Manual setup. Drag between computers or choose Connect to…".to_string()
        } else if proposals.is_empty() {
            "Auto-mesh suggests links from direct reports. Owners approve each direction.".into()
        } else {
            format!(
                "Suggested pairs · {}. Review in Connect all. Owners approve each direction.",
                proposals.len()
            )
        }));
        let target = c.expanded.as_deref();
        let mut selected = None;
        for (i, (_, r)) in c.reports.iter().enumerate() {
            if target == Some(format!("local:{i}").as_str()) {
                selected = pc.iter().find(|m| {
                    if i == 0 {
                        local_id(&m.id)
                    } else {
                        c.sources.get(i).and_then(Option::as_ref) == Some(&m.id)
                    }
                });
            }
            let Ok(d) = r else { continue };
            if let Some(row) = rows(d)
                .iter()
                .skip(1)
                .find(|v| target == Some(format!("{i}:{}", text(v, "id")).as_str()))
            {
                selected = pc.iter().find(|m| {
                    row["kind"] == "computer"
                        && row["routeOnly"] != true
                        && ((i == 0 && row["machineId"] == m.id)
                            || (row["serverId"].is_string()
                                && server_id(c, &m.id) == row["serverId"].as_str()))
                });
                if selected.is_none() {
                    return panel.child(device_name(row).to_owned()).child(muted(row["detail"].as_str().unwrap_or("This report has no matching saved computer here. Review the details below.").to_owned())).into_any_element();
                }
            }
        }
        let Some(selected) = selected.or_else(|| pc.get(1)).or_else(|| pc.first()) else {
            return panel.into_any_element();
        };
        let id = selected.id.clone();
        let name = &selected.name;
        let status = if local_id(&id) {
            "This computer"
        } else if let Some(row) = direct_row(c, &id) {
            state_label(row, c.stale).0
        } else {
            "Direct connection"
        };
        panel = panel.child(
            h_flex()
                .flex_wrap()
                .gap(px(12.))
                .child(div().font_weight(FontWeight::SEMIBOLD).child(name.clone()))
                .child(muted(status.to_owned())),
        );
        let mut tools = h_flex().gap(px(9.)).flex_wrap();
        if local_id(&id) {
            tools=tools.child(action("Screen sharing",0).on_click(cx.listener(|app,_,_,cx|app.open_app_modal_from_bridge(json!({"type":"open","modal":"settings","initialTab":"remote","initialRemoteSection":"remoteScreen"}),cx))))
            .child(action("Connect a phone",0).on_click(cx.listener(|app,_,_,cx|app.open_app_modal_from_bridge(json!({"type":"open","modal":"remoteSetup","device":"phone"}),cx))));
        } else {
            let screen = id.clone();
            let edit = id.clone();
            tools = tools
                .child(
                    action("Open screen", 0)
                        .bg(titlebar_popup_menu_hover_color())
                        .on_click(cx.listener(move |app, _, _, cx| {
                            #[cfg(not(ghostex_web))]
                            if app.remote_screen_open_available(&screen) {
                                app.remote_screen_open(screen.clone(), cx);
                                return;
                            }
                            app.native_sidebar.checks.screen_help = Some(screen.clone());
                            cx.notify();
                        })),
                )
                .child(action("Edit machine", 0).on_click(
                    cx.listener(move |app, _, _, cx| app.edit_remote_computer(&edit, cx)),
                ));
            if c.screen_help.as_deref() == Some(&id) {
                #[cfg(ghostex_web)]
                {
                    panel=panel.child(muted("This browser cannot control the screen. Use the desktop app or a paired phone."));
                }
                panel=panel.child(muted(format!("1   On {name} itself, open Settings → Remote → Remote screen. Turn on Allow remote screen. Leave agent screen control off.")))
                .child(muted(format!("2   On the viewing computer, select {name} → Open screen in the desktop app. On a phone use Settings → Connection → {name} → More → Open screen.")))
                .child(muted(format!("3   On {name}, choose Allow once within a minute if asked. Unlock it and allow screen capture there. Stop sharing there when done.")));
            } else {
                panel = panel.child(muted(if self.remote_screen_open_available(&id) {
                    "Screen sharing enabled · The owner may need to approve."
                } else {
                    "Screen control requires separate permission. Open screen shows the steps."
                }));
            }
        }
        panel
            .child(tools.child(action("Connect to…", 0).on_click(cx.listener(
                move |app, _, _, cx| {
                    app.native_sidebar.checks.connect_from = Some(id.clone());
                    cx.notify();
                },
            ))))
            .into_any_element()
    }
    fn edit_remote_computer(&mut self, id: &str, cx: &mut Context<Self>) {
        if local_id(id)
            || !computers(&self.native_sidebar.checks)
                .iter()
                .any(|m| m.id == id)
        {
            return;
        }
        self.open_app_modal_from_bridge(json!({"type":"open","modal":"settings","initialTab":"remote","initialRemoteMachineId":id}),cx);
    }
}

fn proof(v: &Value) -> &'static str {
    if v == true {
        "verified"
    } else if v == false {
        "failed"
    } else {
        "untested"
    }
}
fn route_result(r: &Value) -> &str {
    if r["kind"] == "phone" || r["kind"] == "paired" {
        return "Last contact only";
    }
    if let Some(v) = r["routeResult"].as_str() {
        return v;
    }
    if r["sessionList"] == true {
        "Reached"
    } else {
        "Untested"
    }
}
fn channel_color(live: bool) -> gpui::Hsla {
    rgb(match (titlebar_active_text_color().l > 0.5, live) {
        (true, true) => 0x4dd4a5,
        (true, false) => 0xff8970,
        (false, true) => 0x087053,
        (false, false) => 0xb53622,
    })
    .into()
}
fn state_label(r: &Value, stale: bool) -> (&str, gpui::Hsla) {
    let quiet = titlebar_active_text_color().opacity(0.72);
    if stale {
        return ("Stale", quiet);
    }
    match r["state"].as_str() {
        Some("live") => ("Channel live", channel_color(true)),
        Some("failed") => (text(r, "agents"), channel_color(false)),
        Some("off" | "partial" | "waiting") => (text(r, "agents"), quiet),
        Some("recent") => ("Recent contact", quiet),
        Some("stale") => ("Stale", quiet),
        Some("legacy") => ("Pair again", quiet),
        _ if r["routeOnly"] == true && r["routeResult"] == "Ghostex answered" => {
            ("Access untested", quiet)
        }
        _ if r["agents"] == "Check unavailable" => ("Update needed", quiet),
        _ => ("Untested", quiet),
    }
}

/// CDXC:RemoteMachines 2026-12-13 DECISION:
/// Use one mesh in Remote. Select a computer to inspect or edit it and drag one computer onto another to review a connection. This replaces the separate From and To columns in Device checks.
fn network(
    edges: &[(usize, String, &Value)],
    checks: &Checks,
    app: &GhostexGpuiApp,
    cx: &mut Context<GhostexGpuiApp>,
) -> AnyElement {
    let ink = titlebar_active_text_color();
    let quiet = ink.opacity(0.72);
    let selected = checks.expanded.as_deref();
    let mut nodes = Vec::<MeshNode>::new();
    let mut servers = BTreeMap::<String, usize>::new();
    let mut machines = BTreeMap::<String, usize>::new();
    let mut sources = BTreeMap::new();
    let mut identities = BTreeMap::new();

    // An outgoing machine id belongs to its reporter. Only the inventory on
    // this computer can map it to a sidebar machine or a pairing action.
    for (i, (label, report)) in checks.reports.iter().enumerate() {
        let local = report
            .as_ref()
            .ok()
            .filter(|v| v["schemaVersion"] == 1)
            .and_then(|v| rows(v).first())
            .filter(|r| r["kind"] == "local");
        let id = local
            .and_then(|r| r["id"].as_str())
            .filter(|id| !id.is_empty());
        let machine = if i == 0 {
            Some(ghostex_gx_core::LOCAL_MACHINE_ID.to_owned())
        } else {
            checks.sources.get(i).cloned().flatten()
        };
        let index = id
            .and_then(|id| servers.get(id).copied())
            .unwrap_or_else(|| {
                let index = nodes.len();
                nodes.push(MeshNode {
                    name: local.map(device_name).unwrap_or(label).to_owned(),
                    machine: machine.clone(),
                    selection: format!("local:{i}"),
                    status: if i == 0 {
                        "This computer"
                    } else if local.is_some() {
                        "Report received"
                    } else {
                        "No report"
                    }
                    .into(),
                    color: quiet,
                    highlighted: false,
                });
                if let Some(id) = id {
                    servers.insert(id.to_owned(), index);
                    identities.insert(index, id.to_owned());
                }
                index
            });
        if let Some(machine) = machine {
            machines.insert(machine, index);
        }
        sources.insert(i, index);
    }

    let mut lines = Vec::new();
    let mut lanes = BTreeMap::<(usize, usize), usize>::new();
    let mut caption = None;
    for (i, source, r) in edges {
        if r["kind"] != "computer" {
            continue;
        }
        let Some(&a) = sources.get(i) else { continue };
        let key = format!("{i}:{}", text(r, "id"));
        let machine = r["machineId"]
            .as_str()
            .filter(|s| *i == 0 && !s.is_empty() && *s != ghostex_gx_core::LOCAL_MACHINE_ID);
        // A backup tunnel can answer for an unverified identity. Keep its
        // saved machine separate. A "link-…" row is the independently saved
        // second route to a known server (connected_computers/checks.rs).
        let sid = if r["routeOnly"] == true && r["machineId"].is_string() {
            None
        } else {
            r["serverId"]
                .as_str()
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    r["id"]
                        .as_str()
                        .filter(|s| s.starts_with('S') && r["route"] == "Server link")
                })
        };
        let local_index = machine.and_then(|id| machines.get(id).copied());
        // During a reconnect the source report and the local inventory can
        // disagree. Keep that result separate until their identities match.
        let matches = local_index.filter(|index| {
            sid.is_none_or(|id| identities.get(index).is_none_or(|known| known == id))
        });
        let known = sid.and_then(|id| servers.get(id).copied());
        let (status, color) = state_label(r, checks.stale);
        let status =
            if !checks.stale && r["routeOnly"] == true && r["routeResult"] == "Ghostex answered" {
                "Route answered"
            } else {
                status
            };
        let b = known.or(matches).unwrap_or_else(|| {
            nodes.push(MeshNode {
                name: device_name(r).to_owned(),
                machine: None,
                selection: key.clone(),
                status: if *i == 0 {
                    status.to_owned()
                } else {
                    format!("From {}", nodes[a].name)
                },
                color: if *i == 0 { color } else { quiet },
                highlighted: false,
            });
            nodes.len() - 1
        });
        if let Some(id) = sid {
            servers.entry(id.to_owned()).or_insert(b);
            identities.entry(b).or_insert_with(|| id.to_owned());
        }
        if let Some(id) = machine
            && b != 0
            && local_index.is_none_or(|index| index == b)
        {
            machines.insert(id.to_owned(), b);
            let node = &mut nodes[b];
            node.machine = Some(id.to_owned());
            node.name = device_name(r).to_owned();
            node.selection = key.clone();
            node.status = status.to_owned();
            node.color = color;
        }
        let strong = selected == Some(key.as_str());
        if strong {
            nodes[b].highlighted = true;
            caption = Some(format!(
                "{source} → {} · {} · {status}",
                device_name(r),
                text(r, "route")
            ));
        }
        if a == b {
            continue;
        }
        let pair = (a.min(b), a.max(b));
        let count = lanes.entry(pair).or_default();
        lines.push(MeshLine {
            a,
            b,
            key,
            color,
            strong,
            lane: *count,
            dashed: checks.stale || (r["state"] != "live" && r["state"] != "failed"),
        });
        *count += 1;
    }
    let n = nodes.len();
    if n == 0 {
        return div().into_any_element();
    }
    let available = computers(checks);
    let can_drag = available.len() > 1 && !checks.busy;
    let eligible = |machine: &String| available.iter().any(|pc| &pc.id == machine);
    let link = if n == 3 && !lanes.contains_key(&(1, 2)) {
        nodes[1]
            .machine
            .clone()
            .filter(eligible)
            .zip(nodes[2].machine.clone().filter(eligible))
    } else {
        None
    };
    let height = match n {
        1 | 2 => MESH_H,
        3 => 2. * MESH_H + 58.,
        _ => (n.div_ceil(2) - 1) as f32 * MESH_STEP + MESH_H,
    };
    let mut graph = div().relative().w_full().flex_none().h(px(height));
    if !lines.is_empty() {
        graph = mesh_arrows(graph, n, lines, lanes, cx);
    }

    let mut names = BTreeMap::<String, usize>::new();
    for node in &nodes {
        *names.entry(node.name.clone()).or_default() += 1;
    }
    for (index, node) in nodes.into_iter().enumerate() {
        let (left, top) = mesh_position(index, n);
        let active = node.highlighted
            || selected == Some(node.selection.as_str())
            || (selected.is_none()
                && node.machine.as_deref()
                    == available
                        .get(1)
                        .or_else(|| available.first())
                        .map(|pc| pc.id.as_str()));
        let machine = node.machine;
        let key = node.selection;
        let label = if names[&node.name] > 1 {
            format!("{} · {}", node.name, index + 1)
        } else {
            node.name
        };
        let icon = machine
            .as_deref()
            .and_then(|id| app.sidebar_machine_icon_asset(id))
            .or_else(|| {
                if index == 0 {
                    crate::app::gx_chat::session_directory::this_computer_icon()
                } else {
                    None
                }
            })
            .unwrap_or("titlebar/device-desktop.svg");
        let drag = machine.filter(|id| can_drag && eligible(id));
        let mut tile = v_flex()
            .id(("mesh-node", index))
            .role(gpui::Role::Button)
            .aria_label(format!("{label} · {}", node.status))
            .focusable()
            .tab_stop(true)
            .absolute()
            .left(gpui::relative(left))
            .top(px(top))
            .w(gpui::relative(MESH_W))
            .h(px(MESH_H))
            .rounded(px(9.))
            .border_1()
            .border_color(if active {
                ink
            } else {
                titlebar_popup_menu_border_color()
            })
            .focus_visible(move |s| s.border_color(ink))
            .bg(if active {
                ink.opacity(0.10)
            } else {
                titlebar_popup_menu_hover_color()
            })
            .hover(move |s| s.border_color(quiet))
            .justify_center()
            .items_center()
            .gap(px(4.))
            .px(px(5.))
            .cursor_pointer()
            .child(super::computer_mark::with_here_dot(
                titlebar_svg_icon(icon, 19., ink),
                19.,
                1.,
                index == 0 && crate::app::gx_chat::session_directory::mark_this_computer(),
                quiet,
            ))
            .child(
                div()
                    .w_full()
                    .text_center()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(label.clone()),
            )
            .child(
                div()
                    .w_full()
                    .text_center()
                    .truncate()
                    .text_size(px(12.))
                    .text_color(node.color)
                    .child(node.status),
            )
            .on_click(cx.listener(move |app, _, _, cx| {
                cx.stop_propagation();
                select_mesh_result(app, key.clone(), cx);
            }));
        if let Some(id) = drag {
            let target = id.clone();
            let generation = checks.generation;
            tile = tile
                .on_drag(
                    MeshDrag {
                        id: id.clone(),
                        label,
                        generation,
                    },
                    |drag, _, _, cx| cx.new(|_| drag.clone()),
                )
                .drag_over::<MeshDrag>(move |s, drag, _, _| {
                    if drag.id != target && drag.generation == generation {
                        s.border_color(ink).bg(ink.opacity(0.14))
                    } else {
                        s
                    }
                })
                .on_drop(cx.listener(move |app, drag: &MeshDrag, _, cx| {
                    cx.stop_propagation();
                    if drag.id != id && drag.generation == app.native_sidebar.checks.generation {
                        app.review_mesh_pair(drag.id.clone(), id.clone(), cx);
                    }
                }));
        }
        graph = graph.child(tile);
    }
    if let Some((a, b)) = link
        && can_drag
    {
        graph =
            graph.child(
                h_flex()
                    .id("mesh-join")
                    .role(gpui::Role::Button)
                    .aria_label("Connect the two remote computers")
                    .focusable()
                    .tab_stop(true)
                    .focus_visible(move |s| s.border_color(ink))
                    .absolute()
                    .top(px(height - MESH_H / 2. - 18.))
                    .left(gpui::relative(0.5))
                    .ml(px(-18.))
                    .size(px(36.))
                    .justify_center()
                    .cursor_pointer()
                    .border_1()
                    .border_color(titlebar_popup_menu_border_color())
                    .rounded_full()
                    .hover(move |s| s.bg(titlebar_popup_menu_hover_color()))
                    .child(titlebar_svg_icon("titlebar/plus.svg", 18., ink))
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.review_mesh_pair(a.clone(), b.clone(), cx)
                    })),
            );
    }
    v_flex()
        .w_full()
        .flex_none()
        .border_1()
        .border_color(titlebar_popup_menu_border_color())
        .rounded(px(10.))
        .p(px(14.))
        .gap(px(10.))
        .child(graph)
        .when_some(caption, |v, c| {
            v.child(div().font_weight(FontWeight::SEMIBOLD).child(c))
        })
        .child(
            h_flex()
                .flex_wrap()
                .gap(px(12.))
                .text_size(px(13.))
                .child(div().text_color(channel_color(true)).child("Live"))
                .child(div().text_color(channel_color(false)).child("Failed"))
                .child(muted("Dashed · Channel unverified"))
                .when(can_drag, |row| {
                    row.child(muted("Drag between computers to review a link."))
                }),
        )
        .into_any_element()
}

fn select_mesh_result(app: &mut GhostexGpuiApp, key: String, cx: &mut Context<GhostexGpuiApp>) {
    let checks = &mut app.native_sidebar.checks;
    checks.expanded = Some(key);
    checks.pair = None;
    checks.all = false;
    checks.connect_from = None;
    checks.screen_help = None;
    cx.notify();
}

struct MeshNode {
    name: String,
    machine: Option<String>,
    selection: String,
    status: String,
    color: gpui::Hsla,
    highlighted: bool,
}

#[derive(Clone)]
struct MeshDrag {
    id: String,
    label: String,
    generation: u64,
}

impl gpui::Render for MeshDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        drag_ghost(self.label.clone(), None, None, 1.)
    }
}

struct MeshLine {
    a: usize,
    b: usize,
    key: String,
    color: gpui::Hsla,
    strong: bool,
    dashed: bool,
    lane: usize,
}

const MESH_H: f32 = 82.;
const MESH_STEP: f32 = 116.;
const MESH_W: f32 = 0.31;

fn mesh_position(index: usize, n: usize) -> (f32, f32) {
    if (n == 3 || n == 1) && index == 0 {
        return ((1. - MESH_W) / 2., 0.);
    }
    let slot = if n == 3 { index - 1 } else { index };
    (
        if slot.is_multiple_of(2) {
            0.
        } else {
            1. - MESH_W
        },
        if n == 3 {
            MESH_H + 58.
        } else {
            (slot / 2) as f32 * MESH_STEP
        },
    )
}

// Paint and hit-test the same curve using this frame's scrolled canvas
// bounds. Each arrow has its own lane, including both directions and backups.
fn mesh_arrows(
    graph: gpui::Div,
    count: usize,
    mut lines: Vec<MeshLine>,
    lanes: BTreeMap<(usize, usize), usize>,
    cx: &mut Context<GhostexGpuiApp>,
) -> gpui::Div {
    lines.sort_by_key(|l| l.strong);
    let focus = lines.iter().any(|l| l.strong);
    const MESH_SEGMENTS: usize = 20;
    let keys: Vec<_> = lines.iter().map(|l| l.key.clone()).collect();
    let hits = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let paint = hits.clone();
    let canvas = gpui::canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let w = f32::from(bounds.size.width);
            let mut segments = paint.borrow_mut();
            segments.clear();
            for line in &lines {
                let pair = (line.a.min(line.b), line.a.max(line.b));
                let total = lanes[&pair] as f32;
                let span = if count == 3 {
                    (w * 0.125).min(52.)
                } else {
                    52.
                };
                let offset = (line.lane as f32 - (total - 1.) / 2.) * (span / total).min(15.);
                let points = mesh_path(line.a, line.b, count, w, offset);
                let width = px(if line.strong { 3. } else { 1.8 });
                let color = if focus && !line.strong {
                    line.color.opacity(0.45)
                } else {
                    line.color
                };
                let mut path = gpui::PathBuilder::stroke(width);
                if line.dashed {
                    path = path.dash_array(&[px(6.), px(4.)]);
                }
                let [a, b, c, d] = points;
                let pos = |(x, y)| bounds.origin + gpui::point(px(x), px(y));
                path.move_to(pos(a));
                path.cubic_bezier_to(pos(d), pos(b), pos(c));
                if let Ok(path) = path.build() {
                    window.paint_path(path, color);
                }
                let dx = d.0 - c.0;
                let dy = d.1 - c.1;
                let len = dx.hypot(dy).max(0.001);
                let tail = pos(d) - gpui::point(px(dx / len * 7.), px(dy / len * 7.));
                let wing = gpui::point(px(dy / len * 4.), px(-dx / len * 4.));
                let mut head = gpui::PathBuilder::stroke(width);
                head.move_to(tail + wing);
                head.line_to(pos(d));
                head.line_to(tail - wing);
                if let Ok(path) = head.build() {
                    window.paint_path(path, color);
                }
                let mut prev = pos(a);
                for step in 1..=MESH_SEGMENTS {
                    let t = step as f32 / MESH_SEGMENTS as f32;
                    let s = 1. - t;
                    let bezier = |a: f32, b: f32, c: f32, d: f32| {
                        s * s * s * a + 3. * s * s * t * b + 3. * s * t * t * c + t * t * t * d
                    };
                    let next = pos((bezier(a.0, b.0, c.0, d.0), bezier(a.1, b.1, c.1, d.1)));
                    segments.push((
                        f32::from(prev.x),
                        f32::from(prev.y),
                        f32::from(next.x - prev.x),
                        f32::from(next.y - prev.y),
                    ));
                    prev = next;
                }
            }
        },
    )
    .absolute()
    .size_full();
    graph.child(canvas).on_mouse_down(
        gpui::MouseButton::Left,
        cx.listener(move |app, event: &gpui::MouseDownEvent, _, cx| {
            let mut best = 8.;
            let mut nearest = None;
            for (k, chunk) in hits.borrow().chunks(MESH_SEGMENTS).enumerate() {
                for &(x, y, dx, dy) in chunk {
                    let u = f32::from(event.position.x) - x;
                    let v = f32::from(event.position.y) - y;
                    let t = ((u * dx + v * dy) / (dx * dx + dy * dy).max(0.001)).clamp(0., 1.);
                    let d = (u - dx * t).hypot(v - dy * t);
                    if d < best {
                        best = d;
                        nearest = Some(k);
                    }
                }
            }
            if let Some(k) = nearest {
                select_mesh_result(app, keys[k].clone(), cx);
            }
        }),
    )
}

fn mesh_path(a: usize, b: usize, n: usize, w: f32, offset: f32) -> [(f32, f32); 4] {
    if n == 3 && (a == 0 || b == 0) {
        let side = if a.max(b) == 1 { -1. } else { 1. };
        let x = w * (0.5 + 0.068 * side) + offset;
        let u = w * (0.5 + (0.5 - MESH_W / 2.) * side) + offset;
        let mut pts = [
            (x, MESH_H),
            (x, MESH_H + 32.),
            (u, MESH_H + 26.),
            (u, MESH_H + 58.),
        ];
        if b == 0 {
            pts.reverse();
        }
        return pts;
    }
    let port = |i| {
        let (left, top) = mesh_position(i, n);
        (
            if left == 0. { MESH_W * w } else { left * w },
            top + MESH_H / 2. + offset,
        )
    };
    let (x, y) = port(a);
    let (u, v) = port(b);
    let bend = if x == u {
        let side = if x < w / 2. { 1. } else { -1. };
        side * (w * (0.075 + 0.035 * (a.abs_diff(b) / 2) as f32).min(0.20) + offset)
    } else {
        (u - x) * 0.45
    };
    [
        (x, y),
        (x + bend, y),
        (if x == u { u + bend } else { u - bend }, v),
        (u, v),
    ]
}
