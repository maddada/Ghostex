//! The checks view is shared by the native and browser shells.
use std::collections::BTreeMap;

#[cfg(not(ghostex_web))]
use crate::app::owner_security::re_added::{first_server_id, note_key};
use crate::app::window::settings_modal::{
    fields::steady::unread_line,
    model::SettingsTabId,
    page::{CONTENT_GUTTER, CONTENT_MAX_WIDTH},
    palette::SettingsPalette,
    shell::BODY_PADDING,
};
use crate::{GhostexGpuiApp, app::helpers::*};
use futures::StreamExt;
#[cfg(not(ghostex_web))]
use ghostex_pair_route::computer_key::ComputerKey;
use gpui::{AnyElement, Context, FontWeight, Window, div, prelude::*, px, rgb};
use gpui_component::{h_flex, v_flex};
use serde_json::{Value, json};

#[cfg(not(ghostex_web))]
mod air;
#[cfg(not(ghostex_web))]
mod approved_pairs;
#[cfg(not(ghostex_web))]
mod computer_use;
mod controls;
mod evidence;
mod link_pair;
mod look;
#[cfg(not(ghostex_web))]
pub(crate) mod main_card;
mod menu;
#[cfg(not(ghostex_web))]
mod mesh;
#[cfg(not(ghostex_web))]
mod mesh_answer;
#[cfg(not(ghostex_web))]
pub(crate) mod mesh_asked;
#[cfg(not(ghostex_web))]
mod mesh_card;
#[cfg(not(ghostex_web))]
mod mesh_dialog;
#[cfg(not(ghostex_web))]
mod mesh_easy;
#[cfg(not(ghostex_web))]
pub(crate) mod mesh_join;
#[cfg(not(ghostex_web))]
pub(crate) mod mesh_phones;
#[cfg(not(ghostex_web))]
pub(crate) mod mesh_saved;
#[cfg(not(ghostex_web))]
pub(crate) mod phone_check;
mod picker;
mod removal;
mod selected;
use look::{
    Look, action, button, detail_card, fact, name_and_status, note, quiet_ink, row_body, row_frame,
    scroll_down,
};
#[derive(Default)]
pub(crate) struct Checks {
    #[cfg(not(ghostex_web))]
    pairs: approved_pairs::Panel,
    #[cfg(not(ghostex_web))]
    mesh: mesh::Panel,
    #[cfg(not(ghostex_web))]
    uses: computer_use::Panel,
    /// How often Your devices was drawn.
    drawn: u64,
    popover: menu::Popover,
    controls: controls::Controls,
    /// The tab a search last flashed, and how many flashes so far (each flash a new animation).
    search_flash: (Option<&'static str>, u64),
    /// A search found the "Your computers" card: scroll to it once it is drawn.
    show_card: bool,
    removal: Option<removal::Remove>,
    notice: Option<String>,
    pub(crate) open: bool,
    /// The pages of Gx Air's simple settings show (settings_modal/air/).
    pub(crate) air: bool,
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
    pair: Option<(String, String)>,
    /// The "Connect two computers" two-picker bar above the graph (W593, Q1835).
    picker_open: bool,
    picker_from: Option<String>,
    picker_to: Option<String>,
    /// A link this page started between the computers of a pair (link_pair.rs).
    link: Option<link_pair::LinkJob>,
    scroll: gpui::ScrollHandle,
    /// Opening Devices reads the saved computers first, then checks them quietly.
    quiet_followup: bool,
    /// Connection cards whose four checks are shown (Show the 4 checks).
    steps: std::collections::BTreeSet<String>,
    /// The last finished check found a failure.
    trouble: bool,
    /// The rows of the list and the tiles of the map in the order they were first drawn. Nothing
    /// changes places while the page is open: what goes wrong moves up when it opens again.
    row_order: std::cell::RefCell<Vec<String>>,
    tile_order: std::cell::RefCell<Vec<String>>,
    /// The map, or its empty tiles, was drawn since the page opened (network.rs `held_back`).
    map_stands: std::cell::Cell<bool>,
    /// The computers on the map that only another one knows, by their key and name. Their tiles stay
    /// when that one stops naming them or doesn't answer.
    from_others: std::cell::RefCell<Vec<(String, String)>>,
    /// One was removed since the page opened, so the map may get smaller.
    removed: bool,
    /// Whether the list had warnings when it was first drawn. Later ones come at its end.
    warned: std::cell::Cell<Option<bool>>,
    /// Devices opened then and knew nothing yet; none once the page is drawn.
    waits_since: Option<web_time::Instant>,
    /// The list was drawn from an answer since the page opened. Until then it is a skeleton.
    list_stands: std::cell::Cell<bool>,
}

impl Checks {
    /// Whether the computer-removal confirmation question is currently open.
    #[cfg(not(ghostex_web))]
    pub(crate) fn has_open_removal(&self) -> bool {
        self.open && self.removal.is_some()
    }
}

/// What of the page is still to come.
#[derive(Clone, Copy)]
#[cfg_attr(ghostex_web, allow(dead_code))]
struct Waits {
    /// The map and the list.
    page: bool,
    /// The list's last rows.
    rows: bool,
    /// Everything answered, so the list has all its rows.
    whole: bool,
}

/// The place of `key` in `order`, a new one at its end.
fn place_in(order: &std::cell::RefCell<Vec<String>>, key: &str) -> usize {
    let mut order = order.borrow_mut();
    order.iter().position(|one| one == key).unwrap_or_else(|| {
        order.push(key.to_owned());
        order.len() - 1
    })
}

/// How long the page waits for what this computer knows before it draws what is there.
const WAITS_FOR: std::time::Duration = std::time::Duration::from_secs(3);

/// How long the list of computers keeps the room of its last rows: a removed computer and one that is
/// let in come with later answers, and would push what stands under the list down.
const LIST_GROWS_FOR: std::time::Duration = std::time::Duration::from_secs(10);

/// What still waits, `waited` after the page opened: the map and the list, and the list's last rows.
/// `any`: something is known of the computers; `all`: everything is; `failed`: a read did.
fn still_waits(any: bool, all: bool, failed: bool, waited: std::time::Duration) -> (bool, bool) {
    let page = !any || (!all && waited < WAITS_FOR);
    (page, page || (!all && !failed && waited < LIST_GROWS_FOR))
}

/// Why this computer's own report can't be drawn; none while it can, or is still to come.
fn no_own_report(c: &Checks) -> Option<&str> {
    match &c.reports.first()?.1 {
        Err(reason) => Some(reason),
        Ok(data) => {
            let own = rows(data).first().filter(|own| own["kind"] == "local");
            (data["schemaVersion"] != 1 || own.is_none()).then_some(NO_REPORT)
        }
    }
}

const NO_REPORT: &str = "No report. Check the connection and Ghostex version on this computer.";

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

/// Notes the keys the connected computers proved in `reports`. A computer speaks for itself alone:
/// for the server its connection first registered with.
#[cfg(not(ghostex_web))]
fn note_proven_keys(asked: &[Option<String>], reports: &[(String, Result<Value, String>)]) {
    for (machine, (_, report)) in asked.iter().zip(reports) {
        let proved = || {
            let machine = machine.as_deref()?;
            let server = first_server_id(machine)?;
            let report = report.as_ref().ok()?;
            let key: ComputerKey = serde_json::from_value(report["computerKey"].clone()).ok()?;
            let own = report["origin"] == server.as_str();
            Some((machine, key.id_for(&server).filter(|_| own)?, server))
        };
        if let Some((machine, key, server)) = proved() {
            note_key(machine, &server, &key);
        }
    }
}

/// The reports as the page may remember them: a computer's proof of its key is noted when it comes
/// in ([`note_proven_keys`]), and nothing draws it.
fn without_proofs(
    mut reports: Vec<(String, Result<Value, String>)>,
) -> Vec<(String, Result<Value, String>)> {
    for (_, report) in &mut reports {
        if let Ok(Value::Object(report)) = report {
            report.remove("computerKey");
        }
    }
    reports
}

impl Checks {
    /// After a check: the evidence folds away once nothing fails (W593, Q1833).
    fn note_failures(&mut self) {
        self.trouble = !failures(self).is_empty();
        self.details &= self.trouble;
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
            crate::app::helpers::clock::moment(&dt.with_timezone(&chrono::Utc), "%d %b {time}")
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
    let s: gpui::SharedString = s.into();
    // A line that is translated already stays as it is.
    let s = ghostex_i18n::tr(&s).to_owned();
    div()
        .text_size(px(13.))
        .text_color(titlebar_active_text_color().opacity(0.72))
        .child(crate::app::screenshot_mode::masked_string(s))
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
        // A removal that runs goes on to its end, and one that stopped is still there to go on with.
        let last = std::mem::take(&mut self.native_sidebar.checks);
        // What the page knew stays, so it opens with it the next time.
        self.native_sidebar.checks = Checks {
            generation,
            removal: last.removal.filter(|remove| remove.unfinished()),
            #[cfg(not(ghostex_web))]
            mesh: last.mesh.known(),
            #[cfg(not(ghostex_web))]
            uses: last.uses.known(),
            sources: last.sources,
            reports: without_proofs(last.reports),
            trouble: last.trouble,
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
    /// Whether the page still waits for what this computer knows by itself: its saved computers,
    /// the group and its phones. So all of it is drawn in one go, and in its place ([`still_waits`]).
    /// A first read that failed leaves the skeletons.
    fn waits_for_this_computer(&mut self, cx: &mut Context<Self>) -> Waits {
        let checks = &mut self.native_sidebar.checks;
        #[cfg(not(ghostex_web))]
        let group = checks.mesh.shown.is_some();
        #[cfg(ghostex_web)]
        let group = true;
        let view = checks.controls.view.as_ref();
        let all = group && view.is_none_or(|view| view.read(cx).knows_its_devices(cx));
        let failed = view.is_some_and(|view| view.read(cx).could_not_ask());
        let unread = no_own_report(checks).is_some();
        let any = !checks.reports.is_empty();
        let (page, rows) = checks.waits_since.map_or((false, false), |since| {
            still_waits(any, all, failed, since.elapsed())
        });
        if !rows {
            checks.waits_since = None;
        }
        Waits {
            page: page || !any || (unread && !checks.list_stands.get()),
            rows,
            whole: any && all && !failed && !unread,
        }
    }

    /// The computers the app knows by itself, before anything answers: this one, then the saved ones.
    fn known_computers(&self) -> Vec<Computer> {
        let mut known = vec![Computer {
            id: ghostex_gx_core::LOCAL_MACHINE_ID.to_owned(),
            name: crate::host_name::local_computer_name(),
        }];
        for one in removal::saved() {
            let id = one["id"].as_str().filter(|id| !id.is_empty());
            if let Some(id) = id.filter(|id| !self.is_this_computer(id)) {
                known.push(Computer {
                    id: id.to_owned(),
                    name: device_name(&one).to_owned(),
                });
            }
        }
        known
    }

    /// Why the page couldn't be read, with Try again, for the room of the grey line under its title.
    /// What it would have brought stays a skeleton.
    fn page_unread(
        &self,
        of_the_phones: Option<AnyElement>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let checks = &self.native_sidebar.checks;
        // A page that is there already says nothing of a check that only came too early.
        let too_early = |why: &str| why == BUSY_ELSEWHERE && checks.list_stands.get();
        let Some(why) = no_own_report(checks).filter(|why| !too_early(why)) else {
            return of_the_phones;
        };
        let p = SettingsPalette::resolve(&self.gpui_native_panel_palette());
        Some(unread_line(
            &p,
            "devices-page-unread",
            why,
            checks.busy,
            |app: &mut Self, _, cx| {
                app.native_sidebar.checks.quiet_followup = true;
                app.request_device_checks(false, cx);
            },
            cx,
        ))
    }

    /// Says what came of a click over the window, where it moves nothing on the page.
    fn say_what_came_of_it(&mut self, cx: &mut Context<Self>) {
        let click = self.native_sidebar.checks.notice.take();
        #[cfg(not(ghostex_web))]
        let group = {
            // An open dialog says it itself.
            let asking = self.mesh_question().is_some();
            let checks = &mut self.native_sidebar.checks;
            let asking = asking || checks.removal.is_some();
            (!asking).then(|| checks.mesh.take_new_notice()).flatten()
        };
        #[cfg(ghostex_web)]
        let group: Option<String> = None;
        let lines: Vec<String> = click.into_iter().chain(group).collect();
        if lines.is_empty() {
            return;
        }
        let app = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = app.update(cx, |app, cx| {
                for line in lines {
                    let line = ghostex_i18n::tr(&line).to_string();
                    // A computer that was just added says the same in its own notice.
                    app.dispatch_gpui_workspace_action_toast_once(&line, "info", &line, "", cx);
                }
            });
        });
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
        #[cfg(not(ghostex_web))]
        let mut asked = ids.clone();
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
            #[cfg(not(ghostex_web))]
            {
                asked = vec![asked.swap_remove(j)];
            }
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
            let mut answers = futures::stream::iter(sources)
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
                            NO_REPORT.to_string()
                        }
                    });
                    (name, result)
                })
                .buffered(5);
            let mut reports = vec![];
            while let Some(answer) = answers.next().await {
                // This computer knows all saved ones: the page doesn't wait for the others.
                if reports.is_empty() && only.is_none() {
                    let own = answer.clone();
                    let _ = this.update(cx, |app, cx| {
                        let checks = &mut app.native_sidebar.checks;
                        if checks.generation == generation && checks.reports.is_empty() {
                            checks.sources = vec![None];
                            checks.reports = vec![own];
                            cx.notify();
                        }
                    });
                }
                reports.push(answer);
            }
            #[cfg(not(ghostex_web))]
            let reports = {
                let noted = async move {
                    note_proven_keys(&asked, &reports);
                    reports
                };
                cx.background_executor().spawn(noted).await
            };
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

    /// What stands beside the title of Your devices: the two ways to add one, and ⋯.
    fn devices_actions(&self, cx: &mut Context<Self>) -> AnyElement {
        let connect = |device: &'static str| {
            cx.listener(move |app, _: &gpui::ClickEvent, _, cx| {
                app.open_app_modal_from_bridge(
                    json!({"type":"open","modal":"remoteSetup","device":device}),
                    cx,
                )
            })
        };
        let phone = button(
            "Connect a phone",
            0,
            Look::Primary,
            Some("modals/settings/qrcode.svg"),
        )
        .on_click(connect("phone"));
        let computer = button(
            "Connect a computer",
            0,
            Look::Secondary,
            Some("modals/settings/device-desktop.svg"),
        )
        .on_click(connect("computer"));
        h_flex()
            .flex_none()
            .flex_wrap()
            .gap(px(8.))
            .items_center()
            .child(phone)
            .child(computer)
            .child(self.page_menu(&self.native_sidebar.checks, cx))
            .into_any_element()
    }

    pub(crate) fn render_device_checks(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if let Some(panel) = self.remote_panel(window, cx) {
            return panel;
        }
        self.native_sidebar.checks.drawn += 1;
        let view = self.native_sidebar.checks.controls.view.clone();
        let mut parts = view
            .map(|view| view.update(cx, |view, cx| view.your_devices(window, cx)))
            .unwrap_or_default();
        parts.dialogs.extend(self.removal_dialog(window, cx));
        self.say_what_came_of_it(cx);
        let waits = self.waits_for_this_computer(cx);
        #[cfg(not(ghostex_web))]
        if self.native_sidebar.checks.air {
            return self.air_computers(waits, parts.dialogs, window, cx);
        }
        let checks = &mut self.native_sidebar.checks;
        let show_card = !checks.reports.is_empty() && std::mem::take(&mut checks.show_card);
        let checks = &self.native_sidebar.checks;
        let ink = titlebar_active_text_color();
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
        let trouble = !failures(checks).is_empty();
        let unread = self.page_unread(parts.unread, cx);
        // What needs the user, then the map with the computers under it.
        let mut top = vec![
            controls::page_head(
                &SettingsPalette::resolve(&self.gpui_native_panel_palette()),
                SettingsTabId::Remote,
                Some(self.devices_actions(cx)),
                unread,
            )
            .into_any_element(),
        ];
        top.extend(parts.above);
        if checks.legend {
            top.push(note(MESH_KEY).into_any_element())
        }
        if checks.picker_open && computers(checks).len() >= 2 {
            top.push(
                self.connect_picker_bar(checks, window, cx)
                    .into_any_element(),
            );
        }
        top.push(if waits.page || locals.is_empty() {
            network::waiting_map(checks, self)
        } else {
            network(&edges, checks, self, cx).into_any_element()
        });
        if show_card {
            checks.scroll.scroll_to_top_of_item(top.len());
        }
        let mut body = v_flex().w_full().gap(px(24.));
        #[cfg(not(ghostex_web))]
        {
            body = body.child(self.computer_list(checks, waits, cx));
            parts.dialogs.extend(self.mesh_dialog(window, cx));
        }
        // What a click on the map or in ⋯ adds comes last: the page scrolls to its end for it.
        body = body
            .children(parts.below)
            .children(self.connections_card(checks, cx));
        #[cfg(not(ghostex_web))]
        {
            body = body.children(self.approved_pair_panel(checks, cx));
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
                    "Some checks were unavailable. Reconnect the computer and check again.",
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
                let (state, color) = self.state_of(*i, r, stale);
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
                        card = card.child(ghostex_i18n::tr("Testing Codex…"));
                    } else if checks.confirm == Some(i) {
                        card = card
                            .child(ghostex_i18n::tr("Run one temporary, read-only Codex turn on this computer? It may use account quota and leave logs. No existing chat is used."))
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
        // As wide as every other Settings page (settings_modal/page.rs).
        let column = |part: AnyElement| {
            div()
                .w_full()
                .max_w(px(CONTENT_MAX_WIDTH))
                .flex_none()
                .child(part)
        };
        let report = v_flex()
            .id("checks-report")
            .overflow_y_scroll()
            .track_scroll(&checks.scroll)
            .size_full()
            .items_center()
            .pt(px(16.))
            .pl(px(CONTENT_GUTTER))
            .pr(px(CONTENT_GUTTER + BODY_PADDING))
            .pb(px(80.))
            .gap(px(24.))
            .children(top.into_iter().map(column))
            .child(column(body.into_any_element()));
        div()
            .size_full()
            .text_color(ink)
            .text_size(px(14.))
            .child(report)
            .children(parts.dialogs)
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
/// Takes a saved entry that is forgotten now off the page, so nothing still lists it while the page
/// asks the others again.
#[cfg(not(ghostex_web))]
fn drop_saved(c: &mut Checks, id: &str) {
    if let Some(i) = c.sources.iter().position(|v| v.as_deref() == Some(id)) {
        c.sources.remove(i);
        if i < c.reports.len() {
            drop(c.reports.remove(i));
        }
    }
    if let Some((_, Ok(data))) = c.reports.first_mut()
        && let Some(devices) = data.get_mut("devices").and_then(Value::as_array_mut)
    {
        devices.retain(|row| row["kind"] != "computer" || row["machineId"] != id);
    }
}
/// Takes what is remembered of computers that aren't `saved` any more off the page.
#[cfg(not(ghostex_web))]
fn drop_forgotten(c: &mut Checks, saved: &[Value]) {
    let mut known: Vec<String> = c.sources.iter().flatten().cloned().collect();
    // One that wasn't connected, or that `add_new` gave its row, stands only in this computer's list.
    if let Some((_, Ok(data))) = c.reports.first() {
        let listed = rows(data).iter().filter(|row| row["kind"] == "computer");
        known.extend(listed.filter_map(|row| Some(row["machineId"].as_str()?.to_owned())));
    }
    for id in known {
        if !saved.iter().any(|one| one["id"] == id.as_str()) {
            drop_saved(c, &id);
        }
    }
}
/// Gives each of the `saved` computers a row that has none yet: one added since the page was last open
/// stands in the list and on the map from the first frame.
#[cfg(not(ghostex_web))]
fn add_new(c: &mut Checks, saved: Vec<Computer>) {
    let there = computers(c);
    let Some((_, Ok(data))) = c.reports.first_mut() else {
        return;
    };
    let Some(devices) = data.get_mut("devices").and_then(Value::as_array_mut) else {
        return;
    };
    for one in saved {
        if !there.iter().any(|known| known.id == one.id) {
            devices.push(json!({
                "kind": "computer",
                "id": one.id,
                "machineId": one.id,
                "name": one.name,
            }));
        }
    }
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

/// How this app's own connection to a saved computer stands. The web app has none of its own.
#[cfg(not(ghostex_web))]
fn own_connection<'a>(app: &'a GhostexGpuiApp, id: &str) -> Option<&'a str> {
    app.remote_machine_connect_states
        .get(id)
        .map(String::as_str)
}
#[cfg(ghostex_web)]
fn own_connection<'a>(_: &'a GhostexGpuiApp, _: &str) -> Option<&'a str> {
    None
}
const MESH_KEY: &str = "Arrows show which computer can open which. Green is connected, red can’t be reached, dashed isn’t checked yet.";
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
            // CDXC:RemoteMachines 2026-12-15 DECISION: the user picked "Hide checks until something is wrong" (Q1625): Devices shows the computers and their settings, checks them quietly when it opens, and shows Check now and the evidence only when a connection fails. The saved computers are read first so the graph draws at once.
            let checks = &mut self.native_sidebar.checks;
            #[cfg(not(ghostex_web))]
            drop_forgotten(checks, &removal::saved());
            // What it knew the last time is drawn at once, and checked right away.
            let known = !checks.reports.is_empty() && {
                let there = computers(checks);
                removal::saved()
                    .iter()
                    .all(|one| there.iter().any(|m| one["id"] == m.id.as_str()))
            };
            checks.quiet_followup = !known;
            #[cfg(not(ghostex_web))]
            if !known {
                let saved = self.known_computers();
                add_new(&mut self.native_sidebar.checks, saved);
            }
            let checks = &mut self.native_sidebar.checks;
            if checks.reports.is_empty() {
                checks.waits_since = Some(web_time::Instant::now());
                cx.spawn(async move |this, cx| {
                    for wait in [WAITS_FOR, LIST_GROWS_FOR - WAITS_FOR] {
                        cx.background_executor().timer(wait).await;
                        let _ = this.update(cx, |_, cx| cx.notify());
                    }
                })
                .detach();
            }
            self.request_device_checks(known, cx);
            #[cfg(not(ghostex_web))]
            {
                self.refresh_approved_pairs_quietly(cx);
                self.poll_mesh(cx);
                self.poll_computer_use(cx);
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
        scroll_down(&checks.scroll);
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
    /// Opens the window of a computer on the list, the one you're on included.
    fn edit_remote_computer(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.is_this_computer(id) {
            self.show_controls("currentMachine", cx);
            return;
        }
        if !computers(&self.native_sidebar.checks)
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
            (NOT_CHECKED, quiet)
        }
        _ if r["agents"] == "Check unavailable" => ("Update needed", quiet),
        _ => (NOT_CHECKED, quiet),
    }
}
const NOT_CHECKED: &str = "Not checked yet";

/// [`state_label`], and for a saved computer nothing is known of yet how this app's own connection
/// to it stands (`connection`): one that was just added is still connecting.
fn state_here<'a>(r: &'a Value, stale: bool, connection: Option<&str>) -> (&'a str, gpui::Hsla) {
    let (known, quiet) = state_label(r, false);
    let Some(state) = connection.filter(|_| known == NOT_CHECKED) else {
        return state_label(r, stale);
    };
    let color = if state == "connected" {
        channel_color(true)
    } else if ghostex_gx_core::machine_state_is_failure(state) {
        channel_color(false)
    } else {
        quiet
    };
    (ghostex_gx_core::machine_state_short_word(state), color)
}

impl GhostexGpuiApp {
    /// How the computer of row `r` stands, in the report `from`: 0 is this computer's own.
    fn state_of<'a>(&self, from: usize, r: &'a Value, stale: bool) -> (&'a str, gpui::Hsla) {
        let machine = r["machineId"].as_str().filter(|_| from == 0);
        let connection = machine.and_then(|id| own_connection(self, id));
        state_here(r, stale, connection)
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
    let target = c.expanded.as_deref()?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn the_list_keeps_room_for_its_last_rows_but_not_for_ever() {
        let after = Duration::from_secs;
        // Nothing is known yet, then all of it at once.
        assert_eq!(still_waits(false, false, false, after(60)), (true, true));
        assert_eq!(still_waits(true, true, false, after(0)), (false, false));
        // The group takes longer than the page waits: the list is there, with room at its end.
        assert_eq!(still_waits(true, false, false, after(1)), (true, true));
        assert_eq!(still_waits(true, false, false, after(4)), (false, true));
        assert_eq!(still_waits(true, false, false, after(10)), (false, false));
        // After a read that failed there may be nothing to wait for.
        assert_eq!(still_waits(true, false, true, after(4)), (false, false));
    }

    #[test]
    fn a_computer_just_added_says_how_its_connection_stands() {
        let new = json!({ "kind": "computer", "id": "m1", "machineId": "m1", "name": "Mini" });
        let word = |r, stale, connection| state_here(r, stale, connection).0.to_owned();
        assert_eq!(word(&new, false, None), "Not checked yet");
        assert_eq!(word(&new, false, Some("connecting")), "Connecting…");
        assert_eq!(word(&new, false, Some("connected")), "Connected");
        assert_eq!(word(&new, false, Some("sshFailed")), "Can't reach");
        // Nothing known can't be old either.
        assert_eq!(word(&new, true, Some("connecting")), "Connecting…");
        assert_eq!(word(&new, true, None), "Needs refresh");
        // What a check found counts more.
        let paused = json!({ "kind": "computer", "machineId": "m1", "state": "off" });
        assert_eq!(word(&paused, false, Some("connecting")), "Paused");
    }

    #[cfg(not(ghostex_web))]
    #[test]
    fn a_computer_added_since_the_last_visit_has_its_row_at_once() {
        let computer = |id: &str, name: &str| Computer {
            id: id.to_owned(),
            name: name.to_owned(),
        };
        let saved = || {
            vec![
                computer(ghostex_gx_core::LOCAL_MACHINE_ID, "Laptop"),
                computer("m1", "Studio"),
                computer("m2", "Mini"),
            ]
        };
        let names = |c: &Checks| {
            let all = computers(c).into_iter().map(|one| one.name);
            all.collect::<Vec<_>>()
        };
        let mut checks = Checks {
            reports: vec![(
                "This computer".to_owned(),
                Ok(json!({ "schemaVersion": 1, "devices": [
                    { "kind": "local", "id": "Slaptop", "name": "Laptop" },
                    { "kind": "computer", "id": "a", "machineId": "m1", "name": "Studio", "state": "live" },
                ]})),
            )],
            ..Default::default()
        };
        add_new(&mut checks, saved());
        assert_eq!(names(&checks), ["Laptop", "Studio", "Mini"]);
        assert_eq!(direct_row(&checks, "m1").unwrap()["state"], "live");
        assert!(direct_row(&checks, "m2").unwrap()["state"].is_null());
        // Once only, and gone again with its saved entry.
        add_new(&mut checks, saved());
        assert_eq!(names(&checks).len(), 3);
        drop_saved(&mut checks, "m2");
        assert_eq!(names(&checks), ["Laptop", "Studio"]);
        // Nothing answered here yet: the skeletons stand for all of them.
        let mut first = Checks::default();
        add_new(&mut first, saved());
        assert!(first.reports.is_empty());
    }
}
