//! The checks view is shared by the native and browser shells.
use gpui_component::tooltip::{ManagedTooltipExt as _, ManagedTooltipPlacement};
use std::collections::BTreeMap;

use crate::{GhostexGpuiApp, app::helpers::*};
use futures::StreamExt;
use gpui::{AnyElement, Context, FontWeight, Window, div, prelude::*, px, rgb};
use gpui_component::{h_flex, v_flex};
use serde_json::{Value, json};

#[cfg(not(ghostex_web))]
mod approved_pairs;
mod controls;
mod evidence;
mod link_pair;
mod look;
#[cfg(not(ghostex_web))]
mod mesh;
#[cfg(not(ghostex_web))]
mod mesh_card;
mod picker;
mod removal;
mod selected;
use look::{Look, action, button, detail_card, fact, note};
#[derive(Default)]
pub(crate) struct Checks {
    #[cfg(not(ghostex_web))]
    pairs: approved_pairs::Panel,
    #[cfg(not(ghostex_web))]
    mesh: mesh::Panel,
    controls: controls::Controls,
    /// The tab a search last flashed, and how many flashes so far (each flash a new animation).
    search_flash: (Option<&'static str>, u64),
    removal: Option<removal::Remove>,
    notice: Option<String>,
    pub(crate) open: bool,
    generation: u64,
    displayed_generation: u64,
    busy: bool,
    stale: bool,
    reports: Vec<(String, Result<Value, String>)>,
    confirm: Option<usize>,
    running: Option<usize>,
    outcomes: BTreeMap<usize, String>,
    sources: Vec<Option<String>>,
    expanded: Option<String>,
    screen_help: Option<String>,
    legend: bool,
    details: bool,
    pending_refresh: bool,
    legend_focus: Option<gpui::FocusHandle>,
    pair: Option<(String, String)>,
    /// The "Connect two computers" two-picker bar above the graph (W593, Q1835).
    picker_open: bool,
    picker_from: Option<String>,
    picker_to: Option<String>,
    picker_menu: Option<u8>,
    picker_slot_focus: [Option<gpui::FocusHandle>; 2],
    /// A link this page started between the computers of a pair (link_pair.rs).
    link: Option<link_pair::LinkJob>,
    scroll: gpui::ScrollHandle,
    /// Opening Devices reads the saved computers first, then checks them quietly.
    quiet_followup: bool,
    /// Connection cards whose four checks are shown (Show the 4 checks).
    steps: std::collections::BTreeSet<String>,
    /// The last finished check found a failure (selects it once when one appears).
    trouble: bool,
}

/// The message a computer sends while another check is still running there: not a failure.
const BUSY_ELSEWHERE: &str = "Checks already running. Try again shortly.";

/// Computers whose last check failed or that sent no report, by name.
fn failures(c: &Checks) -> Vec<String> {
    let mut names = Vec::new();
    for (label, report) in &c.reports {
        match report {
            Err(reason) if reason != BUSY_ELSEWHERE => names.push(label.clone()),
            Ok(data) if data["checked"] == true => {
                for row in rows(data).iter().filter(|r| r["state"] == "failed") {
                    names.push(device_name(row).to_owned());
                }
            }
            _ => {}
        }
    }
    let mut seen = std::collections::BTreeSet::new();
    names.retain(|name| seen.insert(name.clone()));
    names
}

/// The first failing computer, as the selection key the graph and details use.
fn first_failure(c: &Checks) -> Option<String> {
    for (i, (_, report)) in c.reports.iter().enumerate() {
        let Ok(data) = report else { continue };
        if data["checked"] != true {
            continue;
        }
        for (n, row) in rows(data).iter().enumerate() {
            if row["state"] != "failed" {
                continue;
            }
            if n == 0 {
                return Some(format!("local:{i}"));
            }
            if saved_machine(row) {
                return Some(format!("{i}:{}", text(row, "id")));
            }
        }
    }
    None
}

impl Checks {
    /// After a check: keep technical diagnostics folded behind Connection details (W593, Q1833),
    /// and select the first failing computer once when a new problem appears.
    fn note_failures(&mut self) {
        let trouble = !failures(self).is_empty();
        if !trouble {
            self.details = false;
        }
        if trouble
            && !self.trouble
            && self.pair.is_none()
            && self.expanded.is_none()
            && let Some(key) = first_failure(self)
        {
            self.expanded = Some(key);
        }
        self.trouble = trouble;
    }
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
/// A Devices line of quiet text: every status line, hint, error and caption of the page goes
/// through here, so it is masked while Broadcast mode is on.
///
/// CDXC:ScreenshotMode 2026-12-19 WHY: these lines carry gxserver's own words (link errors, route
/// and check details, removal notices) next to computer names; masking the one builder covers them
/// all. A computer's name only changes if it contains a private value itself.
fn muted(s: impl Into<gpui::SharedString>) -> gpui::Div {
    div()
        .text_size(px(13.))
        .text_color(titlebar_active_text_color().opacity(0.72))
        .child(crate::app::screenshot_mode::masked_string(s.into()))
}
impl GhostexGpuiApp {
    /// The rail's Devices button (and older saved pins named Remote) opens Settings > Devices.
    pub(crate) fn toggle_remote_from_rail(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.route_remote(Default::default(), cx);
    }

    pub(crate) fn close_device_checks(&mut self, cx: &mut Context<Self>) {
        if !self.native_sidebar.checks.open {
            return;
        }
        self.flush_remote_controls(cx);
        let generation = self.native_sidebar.checks.generation + 1;
        self.native_sidebar.checks = Checks {
            generation,
            ..Default::default()
        };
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
        checks.screen_help = None;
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
                    checks.note_failures();
                    cx.notify();
                    return;
                }
                // Preserve computer selection by stable computer ID across full refreshes so
                // removing or reordering a source never reassigns `local:N` to another computer.
                let prev_selected_id = if checks.expanded.is_some() {
                    selected_computer(checks, &computers(checks)).map(|m| m.id.clone())
                } else {
                    None
                };
                checks.stale = false;
                checks.sources = ids;
                // A recheck keeps the previous report on screen. Its expiry
                // still applies until the replacement actually arrives.
                checks.displayed_generation = generation;
                checks.reports = reports;
                if checks.expanded.is_some() {
                    checks.expanded =
                        prev_selected_id.and_then(|id| selection_key_for_computer(checks, &id));
                }
                checks.note_failures();
                if std::mem::take(&mut checks.quiet_followup) {
                    app.request_device_checks(true, cx);
                }
                #[cfg(not(ghostex_web))]
                app.refresh_approved_pairs_quietly(cx);
                cx.notify();
            });
            if run {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(300))
                    .await;
                let _ = this.update(cx, |app, cx| {
                    let checks = &mut app.native_sidebar.checks;
                    if checks.displayed_generation == generation {
                        // While nothing has failed the page never asks for a recheck: it checks again by itself.
                        if checks.open && !checks.trouble {
                            app.request_device_checks(true, cx);
                            return;
                        }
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
        let border = titlebar_popup_menu_border_color();
        let compact = window.viewport_size().width < px(1150.);
        let checked = checks
            .reports
            .iter()
            .any(|(_, r)| r.as_ref().is_ok_and(|v| v["checked"] == true));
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
        let expired = locals
            .iter()
            .any(|(_, _, r)| r["checked"] == true && expired_report(r));
        let failing = failures(checks);
        let trouble = !failing.is_empty();
        // One status line under the title replaces the separate status card.
        // CDXC:RemoteMachines 2026-12-14 DECISION: User, on the "Check all to compare saved directions. No agent starts." line under Devices: "i don't need this". Before any check the title stands alone. Since Q1625 (2026-12-15) the line, like Check all, shows only while a connection has failed.
        let status = if !trouble {
            None
        } else if checks.busy {
            Some("Checking connections…".to_owned())
        } else if checks.stale || expired {
            Some("Connection status needs a refresh.".to_owned())
        } else {
            Some(format!(
                "Can't reach {}. Open Connection details below to troubleshoot.",
                failing.join(", ")
            ))
        };
        let can_connect_two = computers(checks).len() >= 2;
        let actions = h_flex()
            .flex_none()
            .gap(px(8.))
            .items_center()
            .child(
                button("", 0, Look::Quiet, Some("titlebar/info-circle.svg"))
                    .px(px(8.))
                    .when_some(checks.legend_focus.as_ref(), |v, f| v.track_focus(f))
                    .aria_label("Connection key")
                    .managed_tooltip_with_placement(ManagedTooltipPlacement::Auto, |window, cx| {
                        super::link_chips::sidebar_style_tooltip(MESH_KEY.to_owned(), window, cx)
                    })
                    .on_click(cx.listener(|app, _, _, cx| {
                        let c = &mut app.native_sidebar.checks;
                        c.legend = !c.legend;
                        cx.notify();
                    })),
            )
            .when(can_connect_two, |actions| {
                actions.child(
                    button(
                        "Connect devices",
                        0,
                        if checks.picker_open {
                            Look::Primary
                        } else {
                            Look::Secondary
                        },
                        Some("titlebar/link.svg"),
                    )
                    .aria_expanded(checks.picker_open)
                    .on_click(cx.listener(|app, _, _, cx| app.toggle_connect_picker(cx))),
                )
            })
            .child(
                button(
                    "Add computer",
                    0,
                    Look::Secondary,
                    Some("titlebar/plus.svg"),
                )
                .on_click(cx.listener(|app, _, _, cx| {
                    app.open_app_modal_from_bridge(
                        json!({"type":"open","modal":"remoteSetup","device":"computer"}),
                        cx,
                    )
                })),
            )
            .when(trouble, |actions| {
                actions.child(
                    button(
                        if checks.busy {
                            "Checking…"
                        } else if checked {
                            "Check now"
                        } else {
                            "Check all"
                        },
                        0,
                        Look::Primary,
                        Some("titlebar/refresh.svg"),
                    )
                    .aria_label("Check all")
                    .when(!checks.busy && checks.running.is_none(), |v| {
                        v.on_click(cx.listener(|app, _, _, cx| app.request_device_checks(true, cx)))
                    })
                    .when(checks.busy || checks.running.is_some(), |v| {
                        v.opacity(0.6).cursor_default()
                    }),
                )
            })
            .into_any_element();
        let header = controls::top_bar(
            controls::Back::None,
            None,
            status.map(Into::into),
            Some(actions),
            Some("overview"),
            cx,
        );
        let mut body = v_flex()
            .id("checks-report")
            .overflow_y_scroll()
            .track_scroll(&checks.scroll)
            .w_full()
            .min_h_0()
            .flex_1()
            .gap(px(14.))
            .pb(px(24.));
        if let Some(notice) = &checks.notice {
            body = body.child(note(notice.clone()))
        }
        if checks.legend
            || checks
                .legend_focus
                .as_ref()
                .is_some_and(|f| f.is_focused(window))
        {
            body = body.child(note(MESH_KEY.replace('\n', " ")))
        }
        if checks.picker_open && can_connect_two {
            body = body.child(self.connect_picker_bar(checks, cx));
        }
        let mut caption = None;
        if !locals.is_empty() {
            let (graph, route) = network(&edges, checks, self, cx);
            caption = route;
            body = body.child(graph);
        }
        body = body.child(self.graph_tools(checks, cx));
        #[cfg(not(ghostex_web))]
        {
            body = body.child(self.mesh_card(checks, cx));
        }
        body = body.child(self.mesh_panel(checks, caption, cx));
        #[cfg(not(ghostex_web))]
        {
            body = body.child(self.approved_pair_panel(checks, cx));
        }
        if trouble {
            body = body.child(
                h_flex().child(
                    button(
                        if checks.details {
                            "Hide connection details"
                        } else {
                            "Connection details"
                        },
                        0,
                        Look::Quiet,
                        Some(if checks.details {
                            "titlebar/chevron-up.svg"
                        } else {
                            "titlebar/chevron-down.svg"
                        }),
                    )
                    .aria_expanded(checks.details)
                    .on_click(cx.listener(|app, _, _, cx| {
                        let c = &mut app.native_sidebar.checks;
                        c.details = !c.details;
                        cx.notify();
                    })),
                ),
            );
        }
        if trouble && checks.details {
            let pc = computers(checks);
            let mut selected = Vec::new();
            if let Some((a, b)) = &checks.pair {
                selected.extend([a, b]);
            } else if let Some(m) = selected_computer(checks, &pc) {
                selected.push(&m.id)
            }
            if !messages.is_empty() {
                body = body.child(note(
                    "Some checks were unavailable. Reconnect the computer and run Check all again.",
                ));
            }
            for (n, (i, source, r)) in edges.iter().enumerate() {
                let key = format!("{i}:{}", text(r, "id"));
                let paired = matches!(r["kind"].as_str(), Some("phone" | "paired"));
                let relevant = r["state"] == "failed"
                    || if selected.len() == 2 {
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
                if !paired {
                    body = body.child(self.link_evidence(
                        n,
                        key.clone(),
                        title,
                        (state, color),
                        r,
                        stale,
                        seen,
                        cx,
                    ));
                    continue;
                }
                let item = detail_card()
                    .child(
                        h_flex()
                            .flex_wrap()
                            .gap(px(10.))
                            .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                            .child(
                                div()
                                    .text_color(color)
                                    .child(crate::app::screenshot_mode::masked_string(state)),
                            ),
                    )
                    .child(fact("Last contact", seen.clone()));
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
                        detail_card()
                            .child(
                                h_flex()
                                    .flex_wrap()
                                    .gap(px(10.))
                                    .child(
                                        div()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(device_name(local).to_owned()),
                                    )
                                    .child(muted("Services untested")),
                            )
                            .when(!checks.busy, |card| {
                                card.child(h_flex().child(
                                    action("Check routes from here", i).on_click(cx.listener(
                                        move |app, _, _, cx| app.check_from(true, Some(i), cx),
                                    )),
                                ))
                            }),
                    );
                    continue;
                }
                let mut card = detail_card()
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
                    .child(fact("Tailscale", text(local, "tailscale").to_owned()))
                    .child(fact("Easy Connect", text(local, "easyConnect").to_owned()))
                    .child(fact("SSH", text(local, "ssh").to_owned()))
                    .child(muted(
                        "A listening port does not prove SSH login. Only the separate Codex test starts a model.",
                    ));
                let mut tools = h_flex().flex_wrap().gap(px(8.));
                let mut has_tools = false;
                if !checks.busy
                    && !checks.stale
                    && checks.running.is_none()
                    && checks.confirm != Some(i)
                {
                    has_tools = true;
                    tools = tools.child(action("Check routes from here", i).on_click(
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
                        card = card
                            .child("Run one temporary, read-only Codex turn on this computer? It may use account quota and leave logs. No existing chat is used.")
                            .child(
                                h_flex()
                                    .flex_wrap()
                                    .gap(px(8.))
                                    .child(action("Cancel", i).on_click(cx.listener(
                                        |app, _, _, cx| {
                                            app.native_sidebar.checks.confirm = None;
                                            cx.notify();
                                        },
                                    )))
                                    .child(button("Run once", i, Look::Primary, None).on_click(
                                        cx.listener(move |app, _, _, cx| {
                                            app.run_device_trial(i, cx)
                                        }),
                                    )),
                            );
                    } else if checks.running.is_none() {
                        has_tools = true;
                        tools = tools.child(action("Test Codex…", i).on_click(cx.listener(
                            move |app, _, _, cx| {
                                app.native_sidebar.checks.confirm = Some(i);
                                cx.notify();
                            },
                        )));
                    }
                } else if !checks.busy && !checks.outcomes.contains_key(&i) {
                    card = card.child(muted(
                        "Real agent untested · requires a current report from a supported owner connection.",
                    ))
                }
                if let Some(outcome) = checks.outcomes.get(&i) {
                    card = card.child(crate::app::screenshot_mode::masked_string(format!(
                        "{outcome} · Recheck before another test."
                    )))
                }
                body = body.child(card.when(has_tools, |card| card.child(tools)));
            }
        }
        v_flex()
            .id("device-checks-page")
            .size_full()
            .min_h_0()
            .gap(px(16.))
            .p(px(if compact { 16. } else { 28. }))
            .text_size(px(14.))
            .text_color(ink)
            .child(header)
            .child(body)
            .into_any_element()
    }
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
enum DirectionState {
    Connected,
    Failed,
    Paused,
    Waiting,
    SavedUnchecked,
    NotConnected,
    NotChecked,
}

impl DirectionState {
    fn label(self) -> &'static str {
        match self {
            Self::Connected => "Connected",
            Self::Failed => "Can't reach",
            Self::Paused => "Paused",
            Self::Waiting => "Waiting for approval",
            Self::SavedUnchecked => "Saved · not checked yet",
            Self::NotConnected => "Not connected",
            Self::NotChecked => "Not checked yet",
        }
    }
}

fn row_direction_state(row: &Value) -> DirectionState {
    match row["state"].as_str() {
        Some("live") => DirectionState::Connected,
        Some("failed") => DirectionState::Failed,
        Some("off") => DirectionState::Paused,
        Some("waiting") => DirectionState::Waiting,
        _ => DirectionState::SavedUnchecked,
    }
}

/// Reads the best known state of `from → to` without hiding known links behind "Unverified"
/// when the other computer hasn't reported back yet (W593, Q1834).
/// Expired or stale reports preserve saved-link knowledge (`SavedUnchecked`/`Paused`/`Waiting`)
/// but never assert current reachability (`Connected`) or confirmed absence (`NotConnected`).
fn known_direction_state(c: &Checks, from: &str, to: &str) -> DirectionState {
    if from == to {
        return DirectionState::NotConnected;
    }
    if let Some(row) = evidence(c, from, to) {
        return row_direction_state(row);
    }
    if let Some(fresh_from) = report(c, from) {
        let row = if local_id(from) {
            rows(fresh_from)
                .iter()
                .skip(1)
                .find(|d| saved_machine(d) && d["machineId"] == to)
        } else {
            server_id(c, to).and_then(|to_sid| {
                rows(fresh_from)
                    .iter()
                    .skip(1)
                    .find(|d| saved_machine(d) && d["serverId"] == to_sid)
            })
        };
        if let Some(row) = row {
            return row_direction_state(row);
        }
        if has_link(c, from, to) == Some(false) {
            return DirectionState::NotConnected;
        }
        if fresh_from["warnings"].as_array().is_some_and(Vec::is_empty)
            && (local_id(from) || server_id(c, to).is_some())
        {
            let complete = rows(fresh_from)
                .iter()
                .skip(1)
                .all(|d| match d["kind"].as_str() {
                    Some("paired" | "phone") => true,
                    Some("computer") => {
                        (d["routeOnly"] == true
                            && d["machineId"].is_null()
                            && d["serverId"].is_string())
                            || (d["routeOnly"] != true
                                && d["serverId"].as_str().is_some_and(|s| !s.is_empty()))
                    }
                    _ => false,
                });
            if complete {
                return DirectionState::NotConnected;
            }
        }
        return DirectionState::NotChecked;
    }
    let raw_row = if local_id(from) {
        direct_row(c, to)
    } else {
        c.sources
            .iter()
            .position(|s| s.as_deref() == Some(from))
            .and_then(|idx| c.reports.get(idx)?.1.as_ref().ok())
            .and_then(|data| {
                let to_sid = server_id(c, to)?;
                rows(data)
                    .iter()
                    .skip(1)
                    .find(|d| saved_machine(d) && d["serverId"] == to_sid)
            })
    };
    if let Some(row) = raw_row {
        return match row["state"].as_str() {
            Some("off") => DirectionState::Paused,
            Some("waiting") => DirectionState::Waiting,
            _ => DirectionState::SavedUnchecked,
        };
    }
    DirectionState::NotChecked
}

fn direction_label(c: &Checks, a: &Computer, b: &Computer) -> String {
    let state = known_direction_state(c, &a.id, &b.id);
    format!("{} → {}   ·   {}", a.name, b.name, state.label())
}

fn is_local_machine_paused(id: &str) -> bool {
    if local_id(id) {
        return false;
    }
    crate::shared_settings::shared_sidebar_settings_snapshot()
        .object()
        .get("remoteMachines")
        .and_then(Value::as_array)
        .and_then(|machines| machines.iter().find(|m| m["id"] == id))
        .is_some_and(|m| m["disabled"] == true)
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
// The sidebar tooltip truncates each line at 320 px. Keep the key readable on hover.
const MESH_KEY: &str = "Arrows show which computer can open which.\nGreen means connected. Red means can't reach.\nDashed means not checked yet.\nDrag a computer onto another to connect them.";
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
            // CDXC:RemoteMachines 2026-12-15 DECISION: the user picked "Hide checks until something is wrong" (Q1625): Devices shows the computers and their settings, checks them quietly when it opens, and shows Check all and the evidence only when a connection fails. The saved computers are read first so the graph draws at once.
            self.native_sidebar.checks.quiet_followup = true;
            self.request_device_checks(false, cx);
            #[cfg(not(ghostex_web))]
            {
                self.refresh_approved_pairs_quietly(cx);
                self.poll_mesh(cx);
            }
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
        checks.pair = Some((from, to));
        checks.screen_help = None;
        cx.notify();
    }

    fn toggle_local_machine_paused(&mut self, id: &str, paused: bool, cx: &mut Context<Self>) {
        #[cfg(not(ghostex_web))]
        {
            if local_id(id) {
                return;
            }
            let mut machines: Vec<Value> =
                crate::shared_settings::shared_sidebar_settings_snapshot()
                    .object()
                    .get("remoteMachines")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
            let Some(machine) = machines
                .iter_mut()
                .find(|m| m.get("id").and_then(Value::as_str) == Some(id))
            else {
                return;
            };
            if let Some(obj) = machine.as_object_mut() {
                obj.insert("disabled".to_string(), json!(paused));
            }
            let normalized =
                ghostex_gx_core::normalize_remote_machine_settings(Some(&Value::Array(machines)));
            self.handle_gpui_app_modal_update_settings_patch_message(
                &json!({
                    "type": "updateSettingsPatch",
                    "source": "settings:remoteMachines",
                    "patch": { "remoteMachines": normalized },
                }),
                cx,
            );
            if is_local_machine_paused(id) != paused {
                self.native_sidebar.checks.notice =
                    Some("Could not save that connection change. Try again.".into());
                cx.notify();
                return;
            }
            self.native_sidebar.checks.notice = None;
            self.native_sidebar.checks.stale = true;
            if self.native_sidebar.checks.busy || self.native_sidebar.checks.running.is_some() {
                self.native_sidebar.checks.pending_refresh = true;
            } else {
                self.request_device_checks(true, cx);
            }
            cx.notify();
        }
        #[cfg(ghostex_web)]
        {
            self.edit_remote_computer(id, cx);
            let _ = paused;
        }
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
        return ("Needs refresh", quiet);
    }
    match r["state"].as_str() {
        Some("live") => ("Connected", channel_color(true)),
        Some("failed") => {
            if text(r, "agents") == "Access denied" {
                ("Access blocked", channel_color(false))
            } else {
                ("Can't reach", channel_color(false))
            }
        }
        Some("off") => ("Paused", quiet),
        Some("waiting") => ("Waiting for approval", quiet),
        Some("partial") => ("Needs setup", quiet),
        Some("recent") => ("Connected recently", quiet),
        Some("stale") => ("Needs refresh", quiet),
        Some("legacy") => ("Pair again", quiet),
        _ if r["routeOnly"] == true && r["routeResult"] == "Ghostex answered" => {
            ("Not checked yet", quiet)
        }
        _ if r["agents"] == "Check unavailable" => ("Update needed", quiet),
        _ => ("Not checked yet", quiet),
    }
}

mod network;
use network::network;

fn selection_key_for_computer(c: &Checks, id: &str) -> Option<String> {
    if local_id(id) {
        return (!c.reports.is_empty()).then(|| "local:0".to_string());
    }
    if let Some(row) = direct_row(c, id) {
        return Some(format!("0:{}", text(row, "id")));
    }
    c.sources
        .iter()
        .position(|s| s.as_deref() == Some(id))
        .map(|idx| format!("local:{idx}"))
}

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
