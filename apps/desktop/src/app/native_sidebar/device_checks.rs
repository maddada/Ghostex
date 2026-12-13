//! The checks view is shared by the native and browser shells.
use gpui_component::tooltip::{ManagedTooltipExt as _, ManagedTooltipPlacement};
use std::collections::BTreeMap;

use crate::{GhostexGpuiApp, app::helpers::*};
use futures::StreamExt;
use gpui::{AnyElement, Context, FontWeight, Window, div, prelude::*, px, rgb};
use gpui_component::{h_flex, v_flex};
use serde_json::{Value, json};

mod controls;
mod removal;
#[derive(Default)]
pub(crate) struct Checks {
    controls: controls::Controls,
    removal: Option<removal::Remove>,
    notice: Option<String>,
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
    options: bool,
    legend: bool,
    details: bool,
    handoff: bool,
    pending_refresh: bool,
    legend_focus: Option<gpui::FocusHandle>,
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
    pub(crate) fn toggle_remote_from_rail(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.native_sidebar.checks.open {
            self.close_device_checks(cx);
            return;
        }
        let run = cx.focus_handle().tab_stop(true).tab_index(0);
        window.focus(&run, cx);
        self.native_sidebar.checks.run_focus = Some(run);
        self.open_remote_graph(cx);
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
        self.flush_remote_controls(cx);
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

    #[cfg(not(ghostex_web))]
    pub(crate) fn recheck_remote_after_pairing(&mut self, cx: &mut Context<Self>) {
        if self.native_sidebar.checks.open {
            self.native_sidebar.checks.stale = true;
            if self.native_sidebar.checks.busy || self.native_sidebar.checks.running.is_some() {
                self.native_sidebar.checks.pending_refresh = true;
                return;
            }
            self.request_device_checks(true, cx);
        }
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
        // A filtered sidebar can omit an open computer. Ask the already
        // connected, locally saved targets too. Never follow another report.
        #[cfg(not(ghostex_web))]
        for id in self.remote_gxserver_connections.keys() {
            if !ids.iter().any(|v| v.as_ref() == Some(id))
                && connected_for_pairing(self, id)
                && let Some(name) = gpui_remote_machine_name_from_settings(id)
                && let Some(target) = self.gpui_remote_gxserver_request_target(id)
            {
                sources.push((name, Some(target)));
                ids.push(Some(id.clone()));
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
        checks.details = false;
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
                if std::mem::take(&mut checks.pending_refresh) {
                    app.request_device_checks(true, cx);
                    return;
                }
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
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if let Some(panel) = self.removal_panel(cx) {
            return panel;
        }
        if let Some(panel) = self.remote_panel(window, cx) {
            return panel;
        }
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
            .bg(card_fill())
            .rounded(px(10.))
            .p(px(6.))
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
                action("", 0)
                    .when_some(checks.legend_focus.as_ref(), |v, f| v.track_focus(f))
                    .aria_label("Connection key")
                    .child(titlebar_svg_icon("titlebar/info-circle.svg", 18., ink))
                    .managed_tooltip_with_placement(ManagedTooltipPlacement::Right, |window, cx| {
                        super::link_chips::sidebar_style_tooltip(MESH_KEY.to_owned(), window, cx)
                    })
                    .on_click(cx.listener(|app, _, _, cx| {
                        let c = &mut app.native_sidebar.checks;
                        c.legend = !c.legend;
                        cx.notify();
                    })),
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
        body = body.child(controls::navigation(cx));
        if let Some(notice) = &checks.notice {
            body = body.child(
                muted(notice.clone())
                    .bg(card_fill())
                    .p(px(12.))
                    .rounded(px(9.)),
            )
        }
        if checks.legend
            || checks
                .legend_focus
                .as_ref()
                .is_some_and(|f| f.is_focused(window))
        {
            body = body.child(muted(MESH_KEY).p(px(12.)).bg(card_fill()).rounded(px(9.)))
        }
        let expired = locals
            .iter()
            .any(|(_, _, r)| r["checked"] == true && expired_report(r));
        if checks.busy || checks.stale || expired || !checked || !messages.is_empty() {
            body = body.child(muted(if checks.busy {
                "Checking connections…"
            } else if checks.stale || expired {
                "Stale checks. Recheck before reviewing connections."
            } else if !checked {
                "Check all to compare saved directions. No agent starts."
            } else {
                "Some reports are incomplete. Reconnect or update those computers, then recheck."
            }).bg(card_fill()).rounded(px(9.)).p(px(9.)));
        }
        if checked && !checks.busy && !checks.stale {
            let pcs = computers(checks);
            let unknown = pcs
                .iter()
                .skip(1)
                .filter(|p| report(checks, &p.id).is_none())
                .map(|p| p.name.as_str())
                .collect::<Vec<_>>();
            if !unknown.is_empty() {
                let next = if cfg!(ghostex_web) {
                    "Open Remote in the desktop app or a paired phone to check both directions."
                } else {
                    "Reconnect or update Ghostex there and recheck."
                };
                body = body.child(
                    muted(format!(
                        "No current report from {}. {next}",
                        unknown.join(", ")
                    ))
                    .bg(card_fill())
                    .rounded(px(9.))
                    .p(px(10.)),
                );
            }
        }
        if !locals.is_empty() {
            body = body.child(network(&edges, checks, self, cx));
        }
        body = body.child(self.mesh_panel(checks, cx));
        if !locals.is_empty() || !messages.is_empty() {
            body = body.child(
                h_flex().child(
                    action(
                        if checks.details {
                            "Hide details"
                        } else {
                            "Connection details"
                        },
                        0,
                    )
                    .on_click(cx.listener(|app, _, _, cx| {
                        let c = &mut app.native_sidebar.checks;
                        c.details = !c.details;
                        cx.notify();
                    })),
                ),
            );
        }
        if checks.details {
            let pc = computers(checks);
            let mut selected = Vec::new();
            if let Some((a, b)) = &checks.pair {
                selected.extend([a, b]);
            } else if let Some(m) = selected_computer(checks, &pc) {
                selected.push(&m.id)
            }
            if !messages.is_empty() {
                body=body.child(muted("Some checks were unavailable. Reconnect the computer and run Check all again.").bg(card_fill()).rounded(px(9.)).p(px(12.)));
            }
            for (n, (i, source, r)) in edges.iter().enumerate() {
                let key = format!("{i}:{}", text(r, "id"));
                let paired = matches!(r["kind"].as_str(), Some("phone" | "paired"));
                let relevant = if selected.len() == 2 {
                    [(selected[0], selected[1]), (selected[1], selected[0])]
                        .into_iter()
                        .any(|(a, b)| {
                            evidence(checks, a, b).is_some_and(|v| std::ptr::eq(v, *r))
                                || (local_id(a) && *i == 0 && r["machineId"] == b.as_str())
                        })
                } else {
                    checks.expanded.as_ref() == Some(&key)
                        || selected.first().is_some_and(|id| {
                            (*i == 0 && r["machineId"] == id.as_str())
                                || (paired
                                    && (checks.sources.get(*i).and_then(Option::as_ref)
                                        == Some(*id)
                                        || (*i == 0 && local_id(id))))
                                || evidence(checks, id, ghostex_gx_core::LOCAL_MACHINE_ID)
                                    .is_some_and(|v| std::ptr::eq(v, *r))
                        })
                };
                if !relevant {
                    continue;
                }
                let stale = checks.stale || checks.reports[*i].1.as_ref().is_ok_and(expired_report);
                let (state, color) = state_label(r, stale);
                let title = if paired {
                    format!("{} · Paired on {source}", device_name(r))
                } else {
                    format!("{source}  →  {}", device_name(r))
                };
                let seen = if r["lastSeen"].is_string() {
                    format!("{} UTC", stamp(&r["lastSeen"]))
                } else {
                    "No recorded contact".into()
                };
                let mut item = v_flex()
                    .w_full()
                    .flex_none()
                    .bg(card_fill())
                    .rounded(px(11.))
                    .p(px(15.))
                    .gap(px(8.))
                    .child(
                        h_flex()
                            .flex_wrap()
                            .gap(px(10.))
                            .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                            .child(div().text_color(color).child(state.to_owned())),
                    )
                    .child(muted(format!("Last contact   {seen}")));
                if !paired {
                    let session = proof(&r["sessionList"]);
                    let send = proof(&r["probe"]["message"]);
                    let read = proof(&r["probe"]["read"]);
                    let verdict = if stale {
                        "Out of date"
                    } else if r["state"] == "failed" {
                        "Failed"
                    } else if r["state"] == "live" {
                        "Channel live"
                    } else {
                        "Unverified"
                    };
                    let summary = format!(
                        "Ghostex connection: {verdict}\nLast contact: {seen}\nSession list: {session}\nDiagnostic send: {send}\nDiagnostic read: {read}"
                    );
                    item=item.child(format!("Route   {}   ·   {}",text(r,"route"),route_result(r)))
                        .child(format!("Session list   {session}"))
                        .child(format!("Diagnostic message   Send {send}   ·   Read {read}"))
                        .child(muted("This checks the channel. It does not run an agent or sign in over SSH."))
                        .child(h_flex().child(action("Copy check results",n).on_click(cx.listener(move|app,_,_,cx|{
                            gpui_copy_to_clipboard(gpui::ClipboardItem::new_string(summary.clone()),cx);
                            app.native_sidebar.checks.notice=Some("Copied results without names, addresses or keys.".into());
                            cx.notify();
                        }))));
                }
                body = body.child(item);
            }
            for (i, local, data) in locals {
                let id = checks
                    .sources
                    .get(i)
                    .and_then(Option::as_deref)
                    .unwrap_or(ghostex_gx_core::LOCAL_MACHINE_ID);
                if !selected.iter().any(|v| v.as_str() == id) {
                    continue;
                }
                if data["checked"] != true {
                    body = body.child(
                        h_flex()
                            .bg(card_fill())
                            .rounded(px(10.))
                            .p(px(12.))
                            .flex_wrap()
                            .gap(px(10.))
                            .child(device_name(local).to_owned())
                            .child(muted("Services untested"))
                            .when(!checks.busy, |row| {
                                row.child(action("Check routes from here", i).on_click(
                                    cx.listener(move |app, _, _, cx| {
                                        app.check_from(true, Some(i), cx)
                                    }),
                                ))
                            }),
                    );
                    continue;
                }
                let mut card = v_flex().bg(card_fill())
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
                    "Tailscale {}   ·   Easy Connect {}   ·   SSH {}",
                    text(local, "tailscale"),
                    text(local, "easyConnect"),
                    text(local, "ssh")
                ))
                .child(muted(
                    "A listening port does not prove SSH login. Only the separate Codex test starts a model.",
                ));

                if !checks.busy
                    && !checks.stale
                    && checks.running.is_none()
                    && checks.confirm != Some(i)
                {
                    card = card.child(action("Check routes from here", i).on_click(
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
    h_flex()
        .id((label, index))
        .role(gpui::Role::Button)
        .aria_label(label)
        .focusable()
        .tab_stop(true)
        .focus_visible(|s| s.border_color(titlebar_active_text_color()))
        .cursor_pointer()
        .bg(card_fill())
        .hover(|s| s.border_color(titlebar_active_text_color()))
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
                    if std::mem::take(&mut checks.pending_refresh) {
                        app.request_device_checks(true, cx);
                    }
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
        if let Some(local) = rows(data).first() {
            result[0].name = device_name(local).into();
        }
        for r in rows(data) {
            if !saved_machine(r) {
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
fn saved_machine(row: &Value) -> bool {
    row["kind"] == "computer"
        && row["routeOnly"] != true
        && row["machineId"].as_str().is_some_and(|s| !s.is_empty())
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
// CDXC:RemoteMachines 2026-12-13: the user wants to upgrade a one-way
// connection. A saved desktop machine, an agent channel, and a successful
// diagnostic are independent. Neither a peer grant nor silence is a missing
// desktop link. Never choose a pairing target by its display name.
fn expired_report(r: &Value) -> bool {
    r["checkedAt"]
        .as_str()
        .and_then(|v| chrono::DateTime::parse_from_rfc3339(v).ok())
        .is_none_or(|d| {
            chrono::Utc::now()
                .signed_duration_since(d)
                .num_seconds()
                .abs()
                >= 300
        })
}
fn report<'a>(c: &'a Checks, id: &str) -> Option<&'a Value> {
    let i = if local_id(id) {
        0
    } else {
        c.sources.iter().position(|s| s.as_deref() == Some(id))?
    };
    let r = c.reports.get(i)?.1.as_ref().ok()?;
    let sid = server_id(c, id)?;
    let local = rows(r).first()?;
    if c.stale
        || expired_report(r)
        || c.busy
        || r["schemaVersion"] != 1
        || r["checked"] != true
        || local["kind"] != "local"
        || local["id"] != sid
        || r["origin"] != sid
        || c.reports
            .iter()
            .filter(|(_, v)| v.as_ref().is_ok_and(|data| data["origin"] == sid))
            .count()
            != 1
    {
        return None;
    }
    if !local_id(id)
        && direct_row(c, id).is_some_and(|d| d["serverId"].is_string() && d["serverId"] != sid)
    {
        return None;
    }
    Some(r)
}
fn evidence<'a>(c: &'a Checks, from: &str, to: &str) -> Option<&'a Value> {
    let r = report(c, from)?;
    let sid = server_id(c, to)?;
    report(c, to)?;
    if sid == server_id(c, from)? {
        return None;
    }
    let mut found = rows(r)
        .iter()
        .skip(1)
        .filter(|d| saved_machine(d) && d["serverId"] == sid);
    let row = found.next()?;
    if found.next().is_some() || (local_id(from) && row["machineId"] != to) {
        return None;
    }
    Some(row)
}
fn has_link(c: &Checks, from: &str, to: &str) -> Option<bool> {
    let r = report(c, from)?;
    report(c, to)?;
    let sid = server_id(c, to)?;
    if sid == server_id(c, from)? {
        return None;
    }
    if evidence(c, from, to).is_some() {
        return Some(true);
    }
    if !r["warnings"].as_array().is_some_and(Vec::is_empty) {
        return None;
    }
    for d in rows(r).iter().skip(1) {
        match d["kind"].as_str() {
            Some("paired" | "phone") => continue,
            Some("computer") => {
                if d["routeOnly"] == true && d["machineId"].is_null() && d["serverId"].is_string() {
                    continue;
                }
                if d["serverId"].as_str().is_none_or(str::is_empty)
                    || d["routeOnly"] == true
                    || (d["serverId"] == sid
                        && (d["machineId"].is_string()
                            || d["state"] == "waiting"
                            || d["state"] == "off"))
                    || (local_id(from) && d["machineId"] == to)
                {
                    return None;
                }
            }
            _ => return None,
        }
    }
    Some(false)
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum PairState {
    Both,
    Forward,
    Reverse,
    Missing,
    Unknown,
}
fn pair_state(c: &Checks, a: &str, b: &str) -> PairState {
    match (has_link(c, a, b), has_link(c, b, a)) {
        (Some(true), Some(true)) => PairState::Both,
        (Some(true), Some(false)) => PairState::Forward,
        (Some(false), Some(true)) => PairState::Reverse,
        (Some(false), Some(false)) => PairState::Missing,
        _ => PairState::Unknown,
    }
}
fn direction_label(c: &Checks, a: &Computer, b: &Computer) -> String {
    let label = match has_link(c, &a.id, &b.id) {
        Some(true) => match evidence(c, &a.id, &b.id).and_then(|r| r["state"].as_str()) {
            Some("live") => "Saved · Channel live",
            Some("failed") => "Saved · Check failed",
            Some("off") => "Saved · Agent access off",
            Some("waiting") => "Saved · Awaiting approval",
            _ => "Saved · Reachability unverified",
        },
        Some(false) => "Not set up",
        None if c.stale => "Stale · Recheck",
        None => "Unknown · Incomplete report",
    };
    format!("{} → {}   ·   {label}", a.name, b.name)
}
fn pair_label(c: &Checks, a: &Computer, b: &Computer) -> String {
    let state = pair_state(c, &a.id, &b.id);
    let (a, b) = if state == PairState::Reverse {
        (b, a)
    } else {
        (a, b)
    };
    let label = match state {
        PairState::Both => "Both ways",
        PairState::Forward | PairState::Reverse => "One-way",
        PairState::Missing => "Not connected",
        PairState::Unknown => "Unverified",
    };
    let arrow = match state {
        PairState::Both => "↔",
        PairState::Forward | PairState::Reverse => "→",
        _ => "·",
    };
    format!("{label}   {} {arrow} {}", a.name, b.name)
}
fn mesh_suggestions(c: &Checks, pc: &[Computer]) -> Vec<(usize, usize)> {
    let mut pairs = Vec::new();
    for (i, a) in pc.iter().enumerate() {
        for (j, b) in pc.iter().enumerate().skip(i + 1) {
            if matches!(
                pair_state(c, &a.id, &b.id),
                PairState::Forward | PairState::Reverse | PairState::Missing
            ) {
                pairs.push((i, j))
            }
        }
    }
    pairs
}
#[cfg(not(ghostex_web))]
fn connected_for_pairing(app: &GhostexGpuiApp, id: &str) -> bool {
    app.remote_machine_connect_states
        .get(id)
        .is_some_and(|s| s == "connected")
}
#[cfg(ghostex_web)]
fn connected_for_pairing(_: &GhostexGpuiApp, _: &str) -> bool {
    false
}
const MESH_KEY: &str = "Arrow = direction. Solid = checked. Dashed = unverified. Red = failed. One-way and Both ways describe saved links. Select an arrow for details.";
fn card_fill() -> gpui::Hsla {
    // Remote lives in the workspace. Use the same glass and Chat box role as
    // the inline composer, including any alpha supplied by the user's theme.
    crate::app::native_chat::appearance::ChatAppearance::current_with_glass(
        &Value::Null,
        crate::app::helpers::window_glass_active(),
    )
    .composer_background
}

impl GhostexGpuiApp {
    pub(crate) fn open_remote_graph(&mut self, cx: &mut Context<Self>) {
        if !self.native_sidebar.checks.open {
            self.native_sidebar.checks.open = true;
            self.native_sidebar.checks.legend_focus = Some(cx.focus_handle().tab_stop(true));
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
        checks.expanded = None;
        checks.handoff = false;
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
        let mut top = h_flex()
            .flex_wrap()
            .gap(px(8.))
            .child(
                action("Add computer", 0).on_click(cx.listener(|app, _, _, cx| {
                    app.open_app_modal_from_bridge(
                        json!({"type":"open","modal":"remoteSetup","device":"computer"}),
                        cx,
                    )
                })),
            )
            .child(
                action("Display options", 0).on_click(cx.listener(|app, _, _, cx| {
                    let c = &mut app.native_sidebar.checks;
                    c.options = !c.options;
                    cx.notify();
                })),
            )
            .child(
                action("Review missing connections", 0)
                    .child(format!("  {}", proposals.len()))
                    .on_click(cx.listener(|app, _, _, cx| {
                        let c = &mut app.native_sidebar.checks;
                        c.all = true;
                        c.pair = None;
                        c.connect_from = None;
                        c.expanded = None;
                        cx.notify();
                    })),
            );
        if c.options {
            let hint = if c.manual {
                "Show suggestions · Off"
            } else {
                "Show suggestions · On"
            };
            top = top.child(action(hint, 0).on_click(cx.listener(|app, _, _, cx| {
                let c = &mut app.native_sidebar.checks;
                c.manual = !c.manual;
                cx.notify()
            })));
        }
        panel = panel.bg(card_fill()).child(top);
        if c.options {
            panel = panel.child(muted("Show suggestions changes only the hint. Review opens a list and never pairs automatically."))
        }
        if let Some((a, b)) = &c.pair
            && let (Some(first), Some(second)) = (
                pc.iter().find(|m| &m.id == a),
                pc.iter().find(|m| &m.id == b),
            )
        {
            let state = pair_state(c, a, b);
            let (from, to) = if state == PairState::Reverse {
                (second, first)
            } else {
                (first, second)
            };
            let mut line = h_flex().gap(px(8.)).flex_wrap();
            panel = panel
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(pair_label(c, from, to)),
                )
                .child(muted(direction_label(c, from, to)))
                .child(muted(direction_label(c, to, from)));
            let gap = matches!(state, PairState::Forward | PairState::Reverse);
            if gap {
                let blocked = evidence(c, &from.id, &to.id).is_none_or(|r| {
                    matches!(
                        r["state"].as_str(),
                        Some("waiting" | "off" | "failed" | "partial" | "stale")
                    )
                });
                panel = panel.child(format!(
                    "Add {} → {}. Keep {} → {}.",
                    to.name, from.name, from.name, to.name
                ));
                let owner_here = local_id(&from.id);
                let target = to.id.clone();
                let direct =
                    owner_here && self.gpui_remote_gxserver_request_target(&target).is_some();
                let unique = [from, to]
                    .iter()
                    .all(|m| pc.iter().filter(|p| p.name == m.name).count() == 1);
                if blocked || !unique {
                    panel = panel.child(muted(if !unique {
"Rename duplicate computers before choosing a direction."
} else {
"Resolve the failed check, disabled access or pending approval first. Then recheck."}));
                } else if direct && connected_for_pairing(self, &target) {
                    panel = panel.child(muted("Review the return request on this computer. The existing link and agent and screen permissions stay as set."));
                    let generation = c.generation;
                    let review =
                        action("Connect both ways", 1).bg(titlebar_popup_menu_hover_color());
                    line = line.child(review.on_click(cx.listener(move |app, _, _, cx| {
                        let c = &app.native_sidebar.checks;
                        let local = ghostex_gx_core::LOCAL_MACHINE_ID;
                        if generation == c.generation
                            && pair_state(c, local, &target) == PairState::Forward
                            && app.gpui_remote_gxserver_request_target(&target).is_some()
                            && connected_for_pairing(app, &target)
                        {
                            let params = json!({
                                "type":"open","modal":"remoteSetup","device":"computer",
                                "returnTo":target.clone()
                            });
                            app.open_app_modal_from_bridge(params, cx);
                        } else {
                            app.request_device_checks(true, cx)
                        }
                    })));
                } else {
                    if c.handoff {
                        panel = panel.child(muted(format!("On {}, open Remote → Check all. Select One-way · {} → {}, then Connect both ways. Or select that pair in Remote on a phone paired to both. Approve the return on {}.",from.name,from.name,to.name,from.name)));
                    } else {
                        panel = panel.child(muted(format!("Continue on {} or a phone paired to both. This viewer can’t authorize that direction.",from.name)));
                        line = line.child(action("Connect both ways…", 1).on_click(cx.listener(
                            |app, _, _, cx| {
                                app.native_sidebar.checks.handoff = true;
                                cx.notify()
                            },
                        )));
                    }
                }
            } else if state == PairState::Unknown {
                panel = panel.child(muted("Check all for fresh reports. Reconnect or update Ghostex on any computer without a report. Missing information never authorizes pairing."));
            } else if state == PairState::Missing {
                panel = panel.child(muted(format!("Neither direction is saved. On a phone paired to both, open Remote → Review missing connections and select {} and {}.",from.name,to.name)));
            } else {
                panel = panel.child(muted("Both directions are saved. Each check shows whether its agent channel answered. Screen sharing is separate."));
            }
            return panel
                .child(line.child(action("Back to graph", 0).on_click(cx.listener(
                    |app, _, _, cx| {
                        let c = &mut app.native_sidebar.checks;
                        c.pair = None;
                        c.expanded = None;
                        cx.notify();
                    },
                ))))
                .into_any_element();
        }
        if c.all || c.connect_from.is_some() {
            panel = panel.child(if c.all {
                "Review missing connections"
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
            panel = panel.child(muted(if links.is_empty() {
"No new links to suggest. Connect each computer and check again to compare both directions."
} else {
"Each pair needs owner approval. Existing links and Agent access stay as set."}));
            for (i, j) in links {
                let a = pc[i].clone();
                let b = pc[j].clone();
                panel = panel.child(
                    action("Review", i * pc.len() + j)
                        .gap(px(10.))
                        .child(pair_label(c, &a, &b))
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
        if !c.manual && !proposals.is_empty() {
            panel = panel.child(muted(
                "Review a missing direction before connecting. Nothing pairs automatically.",
            ));
        }
        let Some(selected) = selected_computer(c, &pc) else {
            return panel.child(muted("This device has no matching saved computer here. Review incoming access under Pairing & access.")).into_any_element();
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
        if !self.is_this_computer(&id) && report(c, &id).is_none() {
            panel = panel.child(muted("Return direction unverified. Check from both computers before setting up another connection."));
        }
        let mut tools = h_flex().gap(px(9.)).flex_wrap();
        if local_id(&id) {
            panel = panel.child(muted(
                "This is your computer. Use Pairing & access to manage who can reach it.",
            ));
            tools = tools.child(action("Connect a phone", 0).on_click(cx.listener(
                |app, _, _, cx| {
                    app.open_app_modal_from_bridge(
                        json!({"type":"open","modal":"remoteSetup","device":"phone"}),
                        cx,
                    );
                },
            )));
        } else if self.is_this_computer(&id) {
            return panel
                .child(muted(
                    "This saved entry points to this computer. It can’t be removed here.",
                ))
                .into_any_element();
        } else {
            let screen = id.clone();
            let edit = id.clone();
            let forget = id.clone();
            panel=panel.child(muted(if c.stale{"Refresh before relying on these results."}else if let Some(r)=direct_row(c,&id){match r["state"].as_str(){
                Some("live")=>"The channel is live. No agent was started by the connection check.",
                Some("failed")=>"The last check failed. Check power and network access, then retry with Check all.",
                Some("off")=>"Check the computer’s switch in Saved computers before retrying.",
                _=>"Run Check all to test the saved connection."
            }}else{"Check the saved entry before connecting."}));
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
                .child(action("Edit computer", 0).on_click(
                    cx.listener(move |app, _, _, cx| app.edit_remote_computer(&edit, cx)),
                ))
                .child(action("Remove computer", 0).on_click(
                    cx.listener(move |app, _, _, cx| app.review_remote_removal(&forget, cx)),
                ));
            if c.screen_help.as_deref() == Some(&id) {
                #[cfg(ghostex_web)]
                {
                    panel = panel.child(muted("This browser cannot control the screen. Use the desktop app or a paired phone."));
                }
                panel = panel.child(muted(format!("1   On {name} itself, open Remote → Screen sharing. Turn on Allow remote screen. Leave agent screen control off.")))
                .child(muted(format!("2   On the viewing computer, select {name} → Open screen in the desktop app. On a phone use Settings → Connection → {name} → More → Open screen.")))
                .child(muted(format!("3   On {name}, choose Allow once within a minute if asked. Unlock it and allow screen capture there. Stop sharing there when done.")));
            } else {
                panel = panel.child(muted(if self.remote_screen_open_available(&id) {
                    "Screen sharing enabled · The owner may need to approve."
                } else {
                    "Choose Open screen for setup and approval steps."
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
        self.route_remote(
            crate::app::window::settings_modal::SettingsOpenRequest {
                initial_remote_machine_id: Some(id.into()),
                ..Default::default()
            },
            cx,
        );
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

mod network;
use network::network;

fn selected_computer<'a>(c: &Checks, pc: &'a [Computer]) -> Option<&'a Computer> {
    let Some(target) = c.expanded.as_deref() else {
        return pc.get(1).or_else(|| pc.first());
    };
    for (i, (_, data)) in c.reports.iter().enumerate() {
        if target == format!("local:{i}") {
            return pc.iter().find(|m| {
                if i == 0 {
                    local_id(&m.id)
                } else {
                    c.sources.get(i).and_then(Option::as_ref) == Some(&m.id)
                }
            });
        }
        let Ok(data) = data else { continue };
        if let Some(row) = rows(data)
            .iter()
            .skip(1)
            .find(|v| target == format!("{i}:{}", text(v, "id")))
        {
            if !saved_machine(row) {
                return None;
            }
            if i == 0 {
                return pc.iter().find(|m| row["machineId"] == m.id);
            }
            let sid = row["serverId"].as_str()?;
            let mut found = pc.iter().filter(|m| server_id(c, &m.id) == Some(sid));
            let m = found.next()?;
            return found.next().is_none().then_some(m);
        }
    }
    None
}
