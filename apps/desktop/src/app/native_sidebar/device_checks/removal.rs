//! Remove, for a computer: one question that ends everything between it and this computer, and takes
//! it out of the user's group of computers. It says what stops, and does it in the order that closes
//! doors first: out of the group (every computer cuts its agents off), then its pairing here (it
//! can't open this computer), then the saved entry (this computer forgets it). A step that fails
//! stops there and says so; Try again does the rest.
//!
//! CDXC:Security 2026-12-28 WHY: a pairing here ends only when it is certain that it is the very
//! computer being removed: it has the key that computer proved to be its own
//! (packages/pair-route/src/computer_key.rs) or is pinned to its server (`serverId` of
//! `/api/pairedDevices`), or it is the one the user pressed Remove on. Two computers can have one
//! name, so any other is never matched by its name: it keeps a row of its own, and while it may be
//! this computer, the question and the notice after it say so.
#[cfg(not(ghostex_web))]
use super::mesh::Shown;
use super::*;
#[cfg(not(ghostex_web))]
use crate::app::owner_security::computer_keys::computer_keys;
use crate::app::window::settings_modal::tabs::remote::your_devices::LetIn;
use crate::app::window::settings_modal::{fields::settings_dialog_sheet, palette::SettingsPalette};
#[cfg(not(ghostex_web))]
use std::time::Duration;

pub(super) struct Remove {
    /// The saved entry, until it is forgotten.
    machine: Option<Value>,
    /// Its place in the user's group of computers, until it is taken out.
    member: Option<String>,
    /// Why it stays in the group: that can't be changed from here.
    stays: Option<&'static str>,
    /// The gxserver behind it, as far as it is known.
    server: Option<String>,
    /// The pairing the user pressed Remove on.
    pairing: Option<String>,
    name: String,
    focus: gpui::FocusHandle,
    focused: bool,
    working: bool,
    /// Why it stopped.
    error: Option<String>,
}

impl Remove {
    /// It runs or stopped halfway: closing the page must not drop it, or the computer would keep
    /// what the later steps end.
    pub(super) fn unfinished(&self) -> bool {
        self.working || self.error.is_some()
    }
}

/// What the user pressed Remove on.
pub(super) struct What {
    machine: Option<String>,
    member: Option<String>,
    pairing: Option<LetIn>,
}

impl What {
    #[cfg(not(ghostex_web))]
    pub(super) fn member(id: &str, machine: Option<&str>) -> Self {
        Self {
            machine: machine.map(str::to_owned),
            member: Some(id.to_owned()),
            pairing: None,
        }
    }

    #[cfg(not(ghostex_web))]
    pub(super) fn pairing(one: &LetIn) -> Self {
        Self {
            machine: None,
            member: None,
            pairing: Some(one.clone()),
        }
    }
}

/// Ending a pairing can wait on the Windows administrator's question.
#[cfg(not(ghostex_web))]
const PAIRING_TIMEOUT: Duration = Duration::from_secs(300);

fn saved() -> Vec<Value> {
    crate::shared_settings::shared_sidebar_settings_snapshot()
        .object()
        .get("remoteMachines")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

/// Whether the saved entry `id` keeps agents off that computer.
#[cfg(not(ghostex_web))]
pub(super) fn agents_off(id: &str) -> bool {
    saved()
        .iter()
        .any(|machine| machine["id"] == id && machine["agentAccess"] == false)
}

fn unique(machines: &[Value], id: &str) -> Option<usize> {
    if id.trim().is_empty() || local_id(id) {
        return None;
    }
    let mut found = machines.iter().enumerate().filter(|(_, v)| v["id"] == id);
    let idx = found.next()?.0;
    found.next().is_none().then_some(idx)
}

/// The server of the computer a pairing is, where that is certain: the one that proved to have its
/// `key`, else the one it is pinned to.
#[cfg(not(ghostex_web))]
pub(super) fn whose<'a>(
    keys: Option<&'a ComputerKeys>,
    key: Option<&str>,
    pinned: Option<&'a str>,
) -> Option<&'a str> {
    key.and_then(|key| keys?.server_of(key))
        .or(pinned)
        .filter(|server| !server.is_empty())
}

/// The pairings in `devices` (`/api/pairedDevices`) that a removal ends: the one that was pressed,
/// and those that are the computer behind `server`. Phones are never told to be one.
#[cfg(not(ghostex_web))]
fn pairings_to_end(
    devices: &Value,
    keys: &ComputerKeys,
    server: Option<&str>,
    pressed: Option<&str>,
) -> Vec<String> {
    let server = server.filter(|server| !server.is_empty());
    let ends = |one: &&Value| {
        let its = whose(
            Some(keys),
            one["deviceKeyId"].as_str(),
            one["serverId"].as_str(),
        );
        pressed.is_some_and(|id| !id.is_empty() && one["id"] == id)
            || (server.is_some() && its == server)
    };
    let devices = devices["devices"].as_array().into_iter().flatten();
    devices
        .filter(ends)
        .filter_map(|one| one["id"].as_str().map(str::to_owned))
        .collect()
}

/// The place of the computer behind `server` in the group, or why it stays there.
#[cfg(not(ghostex_web))]
fn place_in_group(shown: &Shown, server: Option<&str>) -> (Option<String>, Option<&'static str>) {
    if shown.unreadable {
        return (
            None,
            Some(
                "Your group of computers can’t be read here, so it may stay in it. Take it out on another one of yours, too.",
            ),
        );
    }
    let mut members = shown.mesh.iter().flat_map(|mesh| mesh.members());
    let place = server
        .and_then(|server| members.find(|one| one.member.end.server_id == server))
        .map(|one| one.id.clone());
    match place {
        Some(_) if !shown.may_change() => (
            None,
            Some(
                "Its agents and the ones here can’t reach each other any more. Your other computers still trust it, because they can’t be changed from here. Take it out on one of them, too.",
            ),
        ),
        place => (place, None),
    }
}

/// Says that `names` can still open this computer and that one of them may be the removed one.
#[cfg(not(ghostex_web))]
fn may_still_get_in(names: &[String]) -> Option<String> {
    let all = super::mesh_card::names(names);
    match names {
        [] => None,
        [_] => Some(format!(
            "{all} can still open this computer. Ghostex can’t tell whether that is the same one, so it has its own Remove."
        )),
        _ => Some(format!(
            "{all} can still open this computer. Ghostex can’t tell whether one of them is the same one, so each has its own Remove."
        )),
    }
}

impl GhostexGpuiApp {
    pub(super) fn is_this_computer(&self, id: &str) -> bool {
        if local_id(id) {
            return true;
        }
        #[cfg(not(ghostex_web))]
        if self
            .remote_gxserver_connections
            .get(id)
            .is_some_and(|c| c.this_computer)
        {
            return true;
        }
        let c = &self.native_sidebar.checks;
        let own = c
            .reports
            .first()
            .and_then(|(_, r)| r.as_ref().ok())
            .and_then(|r| r["origin"].as_str())
            .filter(|s| !s.is_empty());
        own.is_some() && direct_row(c, id).and_then(|r| r["serverId"].as_str()) == own
    }

    /// Asks about removing the saved computer `id`.
    pub(crate) fn review_remote_removal(&mut self, id: &str, cx: &mut Context<Self>) {
        #[cfg(not(ghostex_web))]
        let member = self
            .member_of(&self.native_sidebar.checks, id)
            .map(|member| member.id);
        #[cfg(ghostex_web)]
        let member = None;
        let what = What {
            machine: Some(id.to_owned()),
            member,
            pairing: None,
        };
        self.review_removal(what, cx);
    }

    pub(super) fn review_removal(&mut self, what: What, cx: &mut Context<Self>) {
        if !self.native_sidebar.checks.open || self.native_sidebar.checks.removal.is_some() {
            return;
        }
        let refuse = |app: &mut Self, why: &str, cx: &mut Context<Self>| {
            app.native_sidebar.checks.notice = Some(why.into());
            cx.notify();
        };
        let mut machine = None;
        if let Some(id) = what.machine.as_deref() {
            if self.is_this_computer(id) {
                return refuse(
                    self,
                    "This is the computer you’re on. It can’t be removed here.",
                    cx,
                );
            }
            let mut list = saved();
            let Some(idx) = unique(&list, id) else {
                return refuse(self, "That computer isn’t saved here any more.", cx);
            };
            machine = Some(list.swap_remove(idx));
        }
        #[cfg(not(ghostex_web))]
        let (server, name) = {
            let c = &self.native_sidebar.checks;
            let mesh = c.mesh.shown.as_ref().and_then(|shown| shown.mesh.as_ref());
            let end = what
                .member
                .as_deref()
                .and_then(|id| mesh?.member(id))
                .map(|listed| listed.member.end.clone());
            let server = end
                .as_ref()
                .map(|end| end.server_id.clone())
                .or_else(|| self.server_of(c, what.machine.as_deref()?));
            (server, end.map(|end| end.name))
        };
        #[cfg(ghostex_web)]
        let (server, name): (Option<String>, Option<String>) = (None, None);
        let name = machine
            .as_ref()
            .map(|machine| device_name(machine).to_owned())
            .or(name)
            .or_else(|| what.pairing.as_ref().map(|one| one.shown.clone()))
            .unwrap_or_default();
        #[cfg(not(ghostex_web))]
        let server = server.or_else(|| {
            let one = what.pairing.as_ref()?;
            let keys = self.native_sidebar.checks.keys.as_ref();
            whose(keys, one.key.as_deref(), one.server.as_deref()).map(str::to_owned)
        });
        #[cfg(not(ghostex_web))]
        let (member, stays) = match &self.native_sidebar.checks.mesh.shown {
            Some(shown) => place_in_group(shown, server.as_deref()),
            None => (what.member, None),
        };
        #[cfg(ghostex_web)]
        let (member, stays) = (what.member, None);
        let checks = &mut self.native_sidebar.checks;
        checks.notice = None;
        checks.removal = Some(Remove {
            machine,
            member,
            stays,
            server,
            pairing: what.pairing.map(|one| one.device),
            name,
            focus: cx.focus_handle(),
            focused: false,
            working: false,
            error: None,
        });
        cx.notify();
    }

    /// The computers that can open this one, and may be the one being removed for all Ghostex knows.
    /// None once that one has proved its own key: then none of the others is it.
    #[cfg(not(ghostex_web))]
    fn may_be_it(&self, remove: &Remove, cx: &Context<Self>) -> Vec<String> {
        let c = &self.native_sidebar.checks;
        let keys = c.keys.as_ref();
        let sure = |server: &String| keys.is_some_and(|keys| keys.key_of(server).is_some());
        if remove.pairing.is_some() || remove.server.as_ref().is_some_and(sure) {
            return vec![];
        }
        let view = c.controls.view.as_ref();
        view.and_then(|view| view.read(cx).computers_let_in())
            .into_iter()
            .flatten()
            .filter(|one| {
                !one.legacy && whose(keys, one.key.as_deref(), one.server.as_deref()).is_none()
            })
            .map(|one| one.shown)
            .collect()
    }

    /// What stops, a line each, and what stays.
    #[cfg(not(ghostex_web))]
    fn what_a_removal_ends(&self, remove: &Remove, cx: &Context<Self>) -> Vec<String> {
        let mut lines = vec![];
        let c = &self.native_sidebar.checks;
        let shown = c.mesh.shown.as_ref();
        if let Some(member) = remove.member.as_deref() {
            let who = shown.and_then(|shown| super::mesh_dialog::who_cuts_it_off(shown, member));
            lines.push(format!(
                "Its agents and yours can’t reach each other any more. {}",
                who.unwrap_or_default()
            ));
        } else if let Some(why) = remove.stays {
            lines.push(why.into());
        }
        let view = c.controls.view.as_ref();
        let let_in = view.and_then(|view| view.read(cx).computers_let_in());
        let its = |one: &LetIn| {
            let server = whose(c.keys.as_ref(), one.key.as_deref(), one.server.as_deref());
            Some(&one.device) == remove.pairing.as_ref()
                || (server.is_some() && server == remove.server.as_deref())
        };
        match &let_in {
            Some(all) if all.iter().any(its) => {
                lines.push("It can’t open this computer any more.".into())
            }
            Some(_) => {}
            None => lines.push("If it can open this computer, that ends too.".into()),
        }
        if remove.machine.is_some() {
            lines.push(
                "This computer can’t open it any more. Its projects and chats leave your sidebar."
                    .into(),
            );
        }
        lines.extend(may_still_get_in(&self.may_be_it(remove, cx)));
        let others = shown
            .and_then(|shown| shown.mesh.as_ref())
            .is_some_and(|mesh| mesh.members().count() > 2);
        if others && remove.member.is_some() {
            lines.push(
                "If you connected it to another of your computers by itself, remove it there too."
                    .into(),
            );
        }
        lines.push("Its own files and chats stay on it. So does an SSH password or key of its own that this computer accepts.".into());
        lines
    }

    pub(super) fn removal_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let remove = self.native_sidebar.checks.removal.as_mut()?;
        if !std::mem::replace(&mut remove.focused, true) {
            window.focus(&remove.focus.clone(), cx);
        }
        let remove = self.native_sidebar.checks.removal.as_ref()?;
        let line = |text: String| {
            div()
                .text_size(px(14.))
                .child(crate::app::screenshot_mode::masked_string(text))
                .into_any_element()
        };
        #[cfg(ghostex_web)]
        let lines = vec![
            "Computers are removed in the Ghostex app on the computer itself, not in the browser."
                .to_owned(),
        ];
        #[cfg(not(ghostex_web))]
        let lines = self.what_a_removal_ends(remove, cx);
        let mut body: Vec<AnyElement> = lines.into_iter().map(line).collect();
        if let Some(error) = &remove.error {
            body.push(
                div()
                    .text_size(px(13.))
                    .text_color(channel_color(false))
                    .child(crate::app::screenshot_mode::masked_string(error.clone()))
                    .into_any_element(),
            );
        }
        let go = match (remove.working, remove.error.is_some()) {
            (true, _) if cfg!(ghostex_web) => "Opening…",
            (true, _) => "Removing…",
            _ if cfg!(ghostex_web) => "Open on that computer",
            (_, true) => "Try again",
            _ => "Remove",
        };
        let look = if cfg!(ghostex_web) {
            Look::Primary
        } else {
            Look::Danger
        };
        let quiet = |b: gpui::Stateful<gpui::Div>| b.opacity(0.6).cursor_default();
        let stay = button("Keep", 9496, Look::Secondary, None);
        let go = button(go, 9497, look, None);
        let (stay, go) = if remove.working {
            (quiet(stay), quiet(go))
        } else {
            (
                stay.on_click(cx.listener(|app, _, _, cx| app.close_removal(cx))),
                go.on_click(cx.listener(|app, _, _, cx| app.remove_confirmed(cx))),
            )
        };
        let p = SettingsPalette::resolve(&self.gpui_native_panel_palette());
        Some(settings_dialog_sheet(
            &p,
            "remote-removal",
            &remove.focus,
            crate::app::screenshot_mode::masked_string(format!("Remove {}?", remove.name)),
            None,
            460.,
            None,
            20.,
            12.,
            false,
            body,
            Some(
                h_flex()
                    .w_full()
                    .justify_end()
                    .gap(px(8.))
                    .child(stay)
                    .child(go)
                    .into_any_element(),
            ),
            |app: &mut Self, _, cx| app.close_removal(cx),
            window,
            cx,
        ))
    }

    /// While it works the answer can't be taken back, so the question stays until it is done.
    fn close_removal(&mut self, cx: &mut Context<Self>) {
        let checks = &mut self.native_sidebar.checks;
        if checks
            .removal
            .as_ref()
            .is_some_and(|remove| !remove.working)
        {
            checks.removal = None;
            cx.notify();
        }
    }

    fn removal_stopped(&mut self, why: String, cx: &mut Context<Self>) {
        let checks = &mut self.native_sidebar.checks;
        let Some(remove) = checks.removal.as_mut() else {
            return;
        };
        remove.working = false;
        // Its question comes up again with the page.
        remove.focused = false;
        remove.error = Some(why.clone());
        // Your devices draws the question; anywhere else it has to be said another way.
        #[cfg(not(ghostex_web))]
        if !checks.open || !self.on_devices_overview() {
            let title = self
                .native_sidebar
                .checks
                .removal
                .as_ref()
                .map_or_else(String::new, |remove| {
                    format!("Removing {} didn’t finish", remove.name)
                });
            self.dispatch_gpui_workspace_action_toast_with_details(
                "warning",
                &title,
                "Open Settings → Devices and press Try again.",
                &why,
                cx,
            );
        }
        cx.notify();
    }

    fn remove_confirmed(&mut self, cx: &mut Context<Self>) {
        let checks = &self.native_sidebar.checks;
        let Some(remove) = checks.removal.as_ref().filter(|remove| !remove.working) else {
            return;
        };
        // The saved entry has to be the one the question was about.
        if let Some(machine) = &remove.machine {
            let id = machine["id"].as_str().unwrap_or_default();
            let list = saved();
            let same = unique(&list, id).is_some_and(|idx| list[idx] == *machine);
            if self.is_this_computer(id) || !same {
                self.native_sidebar.checks.removal = None;
                self.native_sidebar.checks.notice = Some(
                    "That computer changed meanwhile. Look at it again before you remove it."
                        .into(),
                );
                cx.notify();
                return;
            }
        }
        #[cfg(not(ghostex_web))]
        {
            if self.native_sidebar.checks.mesh.busy {
                return;
            }
            let Some(remove) = self.native_sidebar.checks.removal.as_mut() else {
                return;
            };
            remove.working = true;
            remove.error = None;
            self.look_up_the_group(cx);
            cx.notify();
        }
        #[cfg(ghostex_web)]
        self.show_on_desktop(cx);
    }

    /// Reads the group as it is now, so a computer is never called removed while it is still in it:
    /// the page may not have read it yet, or it changed since. What the question didn't say is said
    /// first.
    #[cfg(not(ghostex_web))]
    fn look_up_the_group(&mut self, cx: &mut Context<Self>) {
        let executor = cx.background_executor().clone();
        cx.spawn(async move |app, cx| {
            let now = super::mesh::look(&executor, false).await;
            let _ = app.update(cx, |app, cx| {
                let checks = &mut app.native_sidebar.checks;
                let Some(remove) = checks.removal.as_mut().filter(|remove| remove.working) else {
                    return;
                };
                let shown = match now {
                    Ok(shown) => shown,
                    Err(why) => {
                        let why = format!(
                            "Ghostex can’t tell whether it is one of your computers: {why}"
                        );
                        return app.removal_stopped(why, cx);
                    }
                };
                let (member, stays) = place_in_group(&shown, remove.server.as_deref());
                let unsaid = (member.is_some() && member != remove.member)
                    || (stays.is_some() && stays != remove.stays);
                (remove.member, remove.stays) = (member.clone(), stays);
                let busy = checks.mesh.busy;
                if !busy {
                    checks.mesh.shown = Some(shown);
                }
                if unsaid || (busy && member.is_some()) {
                    return app.removal_stopped(
                        "Your computers just changed. Read this again, then go on.".into(),
                        cx,
                    );
                }
                match member {
                    Some(member) => app.mesh_action(super::mesh::Operation::Remove(member), cx),
                    None => app.end_pairings(cx),
                }
            });
        })
        .detach();
    }

    /// The group answered: the computer is out of it, or `went` says why not.
    #[cfg(not(ghostex_web))]
    pub(super) fn left_the_group(&mut self, went: Result<(), String>, cx: &mut Context<Self>) {
        let checks = &mut self.native_sidebar.checks;
        let Some(remove) = checks
            .removal
            .as_mut()
            .filter(|remove| remove.working && remove.member.is_some())
        else {
            return;
        };
        match went {
            Ok(()) => {
                remove.member = None;
                self.end_pairings(cx);
            }
            Err(why) => {
                // The question says it.
                checks.mesh.notice.clear();
                self.removal_stopped(why, cx);
            }
        }
    }

    /// Ends the computer's pairing here, by what gxserver says now and not what the page last read.
    #[cfg(not(ghostex_web))]
    fn end_pairings(&mut self, cx: &mut Context<Self>) {
        let Some(remove) = self.native_sidebar.checks.removal.as_ref() else {
            return;
        };
        let (server, pressed) = (remove.server.clone(), remove.pairing.clone());
        let executor = cx.background_executor().clone();
        cx.spawn(async move |app, cx| {
            let keys = executor.spawn(async { computer_keys() }).await;
            let ended = async {
                // Without them a pairing of its own could stay behind unsaid.
                let keys = keys?;
                let ask = |path: &'static str, params: Value, timeout: Duration| {
                    let answer =
                        crate::app::gx_store::gx_rpc_with_timeout(None, path, params, timeout);
                    async move { answer.await.map_err(|error| error.message) }
                };
                let mut answer =
                    ask("/api/pairedDevices", json!({}), Duration::from_secs(20)).await?;
                let end = pairings_to_end(&answer, &keys, server.as_deref(), pressed.as_deref());
                for device in end {
                    let params = json!({ "deviceId": device });
                    answer = ask("/api/removePairedDevice", params, PAIRING_TIMEOUT).await?;
                }
                Ok::<Value, String>(answer)
            }
            .await;
            let _ = app.update(cx, |app, cx| match ended {
                Ok(answer) => {
                    if let Some(view) = app.native_sidebar.checks.controls.view.clone() {
                        view.update(cx, |view, cx| view.paired_devices_answered(&answer, cx));
                    }
                    app.forget_saved(cx);
                }
                Err(why) => app.removal_stopped(
                    format!("It may still be able to open this computer: {why}"),
                    cx,
                ),
            });
        })
        .detach();
    }

    /// Last, this computer forgets the saved entry.
    #[cfg(not(ghostex_web))]
    fn forget_saved(&mut self, cx: &mut Context<Self>) {
        let checks = &self.native_sidebar.checks;
        let Some(remove) = checks.removal.as_ref().filter(|remove| remove.working) else {
            return;
        };
        let mut done = match remove.stays {
            Some(_) => format!(
                "Removed {} from this computer. Take it out on another one of yours, too.",
                remove.name
            ),
            None => format!("Removed {}.", remove.name),
        };
        if let Some(line) = may_still_get_in(&self.may_be_it(remove, cx)) {
            done += " ";
            done += &line;
        }
        let server = remove.server.clone();
        let id = remove
            .machine
            .as_ref()
            .and_then(|machine| machine["id"].as_str())
            .map(str::to_owned);
        if let Some(id) = id {
            let mut list = saved();
            // Gone already is as good as forgotten.
            if let Some(idx) = unique(&list, &id) {
                list.remove(idx);
                self.handle_gpui_app_modal_update_settings_patch_message(
                    &json!({"type":"updateSettingsPatch","source":"settings:remoteMachines","patch":{"remoteMachines":list}}),
                    cx,
                );
                if saved().iter().any(|machine| machine["id"] == id.as_str()) {
                    self.removal_stopped("The saved entry could not be forgotten here.".into(), cx);
                    return;
                }
            }
            cx.background_executor()
                .spawn(async move {
                    let _ = crate::app::owner_security::mesh_sign::change_mesh_note(|note| {
                        note.wanted.retain(|w| w.machine.as_ref() != Some(&id));
                    });
                })
                .detach();
        }
        // Its pairing is gone; a new one proves its key again.
        if let Some(server) = server {
            cx.background_executor()
                .spawn(async move { note_computer_keys(vec![(server, None)]) })
                .detach();
        }
        let checks = &mut self.native_sidebar.checks;
        checks.removal = None;
        if !checks.open {
            return;
        }
        checks.notice = Some(done);
        checks.expanded = None;
        checks.pair = None;
        checks.stale = true;
        if checks.busy || checks.running.is_some() {
            checks.pending_refresh = true
        } else {
            checks.reports.clear();
            checks.sources.clear();
            self.request_device_checks(false, cx)
        }
        cx.notify()
    }

    /// The browser may ask the desktop to display the saved record. It cannot write remoteMachines
    /// via the settings API. No removal or consent travels in this request.
    #[cfg(ghostex_web)]
    fn show_on_desktop(&mut self, cx: &mut Context<Self>) {
        let Some(remove) = self.native_sidebar.checks.removal.as_mut() else {
            return;
        };
        remove.working = true;
        remove.error = None;
        let id = remove
            .machine
            .as_ref()
            .and_then(|machine| machine["id"].as_str())
            .map(str::to_owned);
        cx.notify();
        cx.spawn(async move |app, cx| {
            let answer = crate::app::gx_store::gx_rpc(
                None,
                "/api/dispatchRendererCommand",
                json!({"action":"openSettings","payload":{"tab":"remote","remoteMachineId":id}}),
            )
            .await;
            let _ = app.update(cx, |app, cx| {
                if answer.is_ok_and(|v| v["ok"] == true || v["accepted"] == true) {
                    let checks = &mut app.native_sidebar.checks;
                    if let Some(remove) = checks.removal.take() {
                        checks.notice = Some(format!(
                            "{} is open in Settings on that computer. Press Remove… there.",
                            remove.name
                        ));
                    }
                    cx.notify();
                } else {
                    app.removal_stopped(
                        "The Ghostex app there didn’t answer. Open Settings → Devices in it and press Remove… there.".into(),
                        cx,
                    );
                }
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Who is let in ends by id: a namesake, a phone and a pairing without an id all stay.
    #[test]
    fn a_removal_ends_only_the_pairings_that_carry_its_id() {
        let devices = json!({"devices": [
            {"id": "a", "name": "Studio", "serverId": "server-1"},
            {"id": "b", "name": "Studio"},
            {"id": "c", "name": "Studio", "serverId": "server-2"},
            {"id": "d", "name": "Phone", "platform": "ios", "deviceKeyId": "phone"},
            {"id": "e", "name": "Odd", "serverId": ""},
            {"id": "f", "name": "Studio", "deviceKeyId": "key-1"},
            {"id": "g", "name": "Studio", "deviceKeyId": "key-3"},
            {"id": "h", "name": "Studio", "deviceKeyId": "twice"},
            // Pinned to one computer, but another one proved to have its key.
            {"id": "i", "name": "Studio", "serverId": "server-1", "deviceKeyId": "key-2"},
        ]});
        let keys = ComputerKeys::of(&[
            ("server-1", "key-1"),
            ("server-2", "key-2"),
            ("server-4", "twice"),
            ("server-5", "twice"),
        ]);
        let ends = |server, pressed| pairings_to_end(&devices, &keys, server, pressed);
        assert_eq!(ends(Some("server-1"), None), ["a", "f"]);
        assert_eq!(ends(Some("server-2"), None), ["c", "i"]);
        assert!(ends(Some("server-4"), None).is_empty());
        assert_eq!(ends(None, Some("b")), ["b"]);
        assert!(ends(None, None).is_empty());
        assert!(ends(Some(""), Some("")).is_empty());
        assert!(pairings_to_end(&json!({}), &keys, Some("server-1"), Some("a")).is_empty());
    }
}
