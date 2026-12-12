//! The checks view is shared by the native and browser shells.
use super::appearance::SidebarAppearance;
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
    origin: usize,
    expanded: Option<String>,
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
fn display(v: &Value) -> String {
    let name = text(v, "name");
    match v["platform"].as_str() {
        Some("windows" | "Windows") => format!("{name} · Windows"),
        Some(p) if p.starts_with("WSL") => format!("{name} · {p}"),
        _ => name.to_owned(),
    }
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
fn cell(label: impl Into<gpui::SharedString>, secondary: Option<String>, width: f32) -> gpui::Div {
    let label = label.into();
    v_flex()
        .when(label.as_ref() == "Unknown", |v| {
            v.text_color(titlebar_active_text_color().opacity(0.62))
        })
        .w(px(width))
        .flex_grow(1.)
        .min_w_0()
        .gap(px(3.))
        .child(div().child(label))
        .children(secondary.map(muted))
}

impl GhostexGpuiApp {
    /// CDXC:RemoteMachines 2026-12-12 DECISION:
    /// User on device checks (Q6): put this page in the main sidebar, outside Remote, so it has more width.
    pub(super) fn device_checks_entry(
        &self,
        a: &SidebarAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let active = self.native_sidebar.checks.open;
        let scale = a.scale;
        h_flex()
            .id("device-checks-open")
            .role(gpui::Role::Button)
            .aria_label("Device checks")
            .mx(px(8. * scale))
            .my(px(3. * scale))
            .px(px(10. * scale))
            .py(px(6. * scale))
            .rounded(px(6.))
            .gap(px(9. * scale))
            .cursor_pointer()
            .flex_none()
            .when(active, |v| v.bg(a.selected))
            .hover(|v| v.bg(a.hover))
            .text_color(a.foreground)
            .text_size(px(14. * scale))
            .font_weight(FontWeight::MEDIUM)
            .child(titlebar_svg_icon(
                "titlebar/devices.svg",
                17. * scale,
                a.chrome_icon,
            ))
            .child(div().flex_1().min_w_0().truncate().child("Device checks"))
            .child(titlebar_svg_icon(
                "titlebar/chevron-right.svg",
                14. * scale,
                a.muted,
            ))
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
            .map(|entry| {
                self.sidebar_focus_stop(
                    entry,
                    "device-checks",
                    super::focus_order::SidebarStopPlace::Fixed,
                    a,
                    cx,
                )
            })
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
            generation,
            ..Default::default()
        };
        self.sync_device_checks_visibility(cx);
        self.notify_native_sidebar(cx);
        cx.notify();
    }

    fn request_device_checks(&mut self, run: bool, cx: &mut Context<Self>) {
        let mut sources = vec![("This computer".to_owned(), None)];
        if run && let Some(snapshot) = &self.native_sidebar.snapshot {
            for machine in &snapshot.machines {
                if machine.id != ghostex_gx_core::LOCAL_MACHINE_ID
                    && let Some(target) = self.gpui_remote_gxserver_request_target(&machine.id)
                {
                    sources.push((machine.label.clone(), Some(target)));
                }
            }
        }
        let checks = &mut self.native_sidebar.checks;
        if checks.busy {
            return;
        }
        checks.busy = true;
        checks.generation += 1;
        let generation = checks.generation;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let reports = futures::stream::iter(sources)
                .map(|(name, target)| async move {
                    let result = crate::app::gx_store::gx_rpc_with_timeout(
                        target,
                        "/api/deviceChecks",
                        json!({"check": run}),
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
                checks.stale = false;
                let current = checks
                    .reports
                    .get(checks.origin)
                    .and_then(|(_, r)| r.as_ref().ok())
                    .map(|r| &r["origin"]);
                checks.origin = reports
                    .iter()
                    .position(|(_, r)| r.as_ref().is_ok_and(|v| Some(&v["origin"]) == current))
                    .unwrap_or(0);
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
        let active = checks.reports.get(checks.origin).map(|(_, r)| r);
        let data = active.and_then(|r| r.as_ref().ok());
        let checked = data.is_some_and(|v| v["checked"] == true);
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
                    .child("Device checks"),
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
                    .when(!checks.busy, |v| {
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
        if checks.reports.len() > 1 {
            let mut origins = h_flex().flex_wrap().gap(px(6.)).child(muted("Check from"));
            for (idx, (name, result)) in checks.reports.iter().enumerate() {
                let label = result
                    .as_ref()
                    .ok()
                    .and_then(|v| rows(v).first())
                    .map(display)
                    .unwrap_or_else(|| format!("{name} · No report"));
                origins = origins.child(
                    div()
                        .id(("check-origin", idx))
                        .role(gpui::Role::Button)
                        .aria_label(format!("Check from {label}"))
                        .focusable()
                        .tab_stop(true)
                        .focus_visible(move |v| {
                            v.bg(hover)
                                .shadow(super::focus_order::sidebar_focus_ring(ink, 1., true))
                        })
                        .px(px(10.))
                        .py(px(6.))
                        .rounded(px(6.))
                        .border_1()
                        .border_color(if idx == checks.origin { ink } else { border })
                        .cursor_pointer()
                        .hover(|v| v.bg(hover))
                        .child(label)
                        .on_click(cx.listener(move |app, _, _, cx| {
                            app.native_sidebar.checks.origin = idx;
                            app.native_sidebar.checks.expanded = None;
                            cx.notify();
                        })),
                );
            }
            body = body.child(origins);
        }
        if let Some(Err(message)) = active {
            body = body.child(muted(message.clone()))
        }
        if let Some(report) = data {
            let devices = rows(report);
            let failed = devices.iter().filter(|r| r["state"] == "failed").count();
            let live = devices.iter().filter(|r| r["state"] == "live").count();
            let title = if checks.stale {
                "Stale report · These results are over five minutes old. Recheck to see current access.".to_string()
            } else if checked {
                let devices_label = if devices.len() == 1 {
                    "device"
                } else {
                    "devices"
                };
                let channels = if live == 1 { "channel" } else { "channels" };
                format!(
                    "From {}   ·   {} {devices_label}   ·   {live} live agent {channels}   ·   {failed} failed   ·   {} UTC",
                    devices.first().map(display).unwrap_or_default(),
                    devices.len(),
                    stamp(&report["checkedAt"])
                )
            } else {
                "Check saved connections without opening a chat or changing any settings.".into()
            };
            body = body.child(muted(title));
            for warning in report["warnings"].as_array().into_iter().flatten() {
                if let Some(s) = warning.as_str() {
                    body = body.child(muted(s.to_owned()))
                }
            }
            let mut table = v_flex()
                .w_full()
                .flex_none()
                .rounded(px(10.))
                .border_1()
                .border_color(border);
            if !compact {
                table = table.child(
                    h_flex()
                        .px(px(16.))
                        .py(px(12.))
                        .gap(px(12.))
                        .bg(hover)
                        .children(
                            [
                                ("Device", 182.),
                                ("Tailscale", 108.),
                                ("Easy Connect", 112.),
                                ("SSH", 94.),
                                ("Agent access", 135.),
                                ("Last seen · UTC", 120.),
                            ]
                            .into_iter()
                            .map(|(t, w)| cell(t, None, w)),
                        )
                        .child(div().w(px(16.))),
                );
            }
            for (idx, r) in devices.iter().enumerate() {
                let mut facts = r;
                if idx > 0
                    && r["kind"] == "computer"
                    && let Some(own) = checks
                        .reports
                        .iter()
                        .filter_map(|(_, r)| r.as_ref().ok())
                        .find(|report| report["origin"] == r["id"])
                        .and_then(|v| rows(v).first())
                {
                    facts = own;
                }
                let key = text(r, "id").to_owned();
                let selected = checks.expanded.as_ref() == Some(&key);
                let state = text(r, "state");
                let (mark, tint) = match if checks.stale { "stale" } else { state } {
                    "live" => ("titlebar/circle-check.svg", rgb(0x29ad77).into()),
                    "failed" => ("titlebar/circle-x.svg", rgb(0xe96c60).into()),
                    _ => (
                        "titlebar/circle-dashed.svg",
                        titlebar_active_text_color().opacity(0.72),
                    ),
                };
                let name = display(r);
                let mut info = if r["platform"].is_string() {
                    format!("{} · {}", text(r, "platform"), key)
                } else {
                    key.clone()
                };
                if r["kind"] == "phone" || r["kind"] == "paired" {
                    info = text(r, "platform").to_owned();
                }
                let route = match state {
                    "local" => format!("{} · {}", text(r, "platform"), text(r, "id")),
                    "unknown" if !checked => text(r, "route").to_owned(),
                    "live" | "failed" => format!("{} · {}", text(r, "route"), key),
                    _ => format!("{} · {}", text(r, "route"), state),
                };
                let heading = h_flex()
                    .gap(px(8.))
                    .min_w_0()
                    .child(titlebar_svg_icon(mark, 16., tint))
                    .child(
                        v_flex()
                            .min_w_0()
                            .child(div().font_weight(FontWeight::SEMIBOLD).child(name))
                            .child(muted(route)),
                    );
                let ts = text(facts, "tailscale");
                let ssh = if r["ssh"].is_string() {
                    text(r, "ssh")
                } else {
                    text(facts, "ssh")
                };
                let easy = if r["easyConnect"].is_string() {
                    text(r, "easyConnect")
                } else {
                    text(facts, "easyConnect")
                };
                let agent = text(r, "agents");
                let seen = stamp(&r["lastSeen"]);
                let line = if compact {
                    v_flex()
                        .flex_1()
                        .gap(px(6.))
                        .child(heading)
                        .child(muted(format!(
                            "Tailscale {ts} {} · Easy Connect {easy} · SSH {ssh}",
                            facts["address"].as_str().unwrap_or("")
                        )))
                        .child(format!("Agents · {agent}    Last seen · {seen} UTC"))
                        .into_any_element()
                } else {
                    h_flex()
                        .flex_1()
                        .gap(px(12.))
                        .child(div().w(px(182.)).flex_grow(1.).min_w_0().child(heading))
                        .child(cell(
                            ts.to_string(),
                            facts["address"].as_str().map(String::from),
                            108.,
                        ))
                        .child(cell(easy.to_string(), None, 112.))
                        .child(cell(
                            ssh.to_string(),
                            facts["sshPort"].as_u64().map(|p| format!("Port {p}")),
                            94.,
                        ))
                        .child(
                            cell(agent.to_string(), None, 135.)
                                .when(matches!(state, "live" | "failed"), |v| {
                                    v.text_color(tint).font_weight(FontWeight::SEMIBOLD)
                                }),
                        )
                        .child(cell(seen, None, 120.))
                        .into_any_element()
                };
                let mut row = v_flex()
                    .id(("check-device", idx))
                    .role(gpui::Role::Button)
                    .aria_label(format!("{} details, {state}", display(r)))
                    .focusable()
                    .tab_stop(true)
                    .focus_visible(move |v| {
                        v.bg(hover)
                            .shadow(super::focus_order::sidebar_focus_ring(ink, 1., true))
                    })
                    .w_full()
                    .gap(px(8.))
                    .px(px(16.))
                    .py(px(15.))
                    .when(idx > 0, |v| v.border_t_1().border_color(border))
                    .cursor_pointer()
                    .hover(|v| v.bg(hover))
                    .child(h_flex().gap(px(12.)).child(line).child(titlebar_svg_icon(
                        if selected {
                            "titlebar/chevron-down.svg"
                        } else {
                            "titlebar/chevron-right.svg"
                        },
                        16.,
                        ink,
                    )))
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.native_sidebar.checks.expanded = (!selected).then(|| key.clone());
                        cx.notify();
                    }));
                if let Some(fix) = r["fix"].as_str() {
                    row = row.child(div().pl(px(24.)).child(fix.to_owned()))
                }
                if selected {
                    row = row.child(muted(info));
                    if let Some(detail) = r["detail"].as_str() {
                        row = row.child(detail.to_string())
                    }
                    if let Some(registered) = r.get("lastRegistration") {
                        row = row.child(muted(format!(
                            "Last registration · {} UTC. Registration alone does not prove access.",
                            stamp(registered)
                        )))
                    }
                    if !std::ptr::eq(facts, r) {
                        row = row.child(muted(format!(
                            "Reported on {} · Easy Connect {} · SSH {}. The agent check runs from the selected computer.",
                            display(facts), text(facts, "easyConnect"), text(facts, "ssh")
                        )));
                    }
                    if r["kind"] == "computer" && r["sessionList"] == true {
                        let steps = ["start", "message", "read"].map(|s| {
                            format!(
                                "{s} {}",
                                if r["probe"][s] == true {
                                    "verified"
                                } else {
                                    "unconfirmed"
                                }
                            )
                        });
                        row = row.child(muted(format!(
                            "Diagnostic inbox · {}",
                            steps.join("   /   ")
                        )));
                    }
                }
                table = table.child(row);
            }
            body = body.child(table)
                .child(muted("Select a device for details. Unknown means there is no current measurement. Last seen can be an earlier contact."))
                .child(muted("Channel live confirms a session-list read and a diagnostic message exchange. No model starts and no chat is changed."));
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
