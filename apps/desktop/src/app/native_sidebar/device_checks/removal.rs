//! Remove, for a computer: one question that ends everything between it and the user's computers. It
//! says what stops, and does it in the order that closes doors first: out of the group (every
//! computer cuts it off), then its pairing here (it can't open this computer), then the saved entry
//! (this computer forgets it). A step that fails stops there and says so; Try again does the rest.
//!
//! CDXC:Security 2026-12-28 WHY: a pairing here ends only when it carries the id of the very
//! computer being removed (`serverId` of `/api/pairedDevices`, from the pin kept with the pairing),
//! or is the one the user pressed Remove on. Two computers can have one name, so a pairing without
//! an id is never matched by its name: the question says it stays, and it keeps a row of its own.
use super::*;
use crate::app::window::settings_modal::tabs::remote::your_devices::LetIn;
use crate::app::window::settings_modal::{fields::settings_dialog_sheet, palette::SettingsPalette};
#[cfg(not(ghostex_web))]
use std::time::Duration;

pub(super) struct Remove {
    /// The saved entry, until it is forgotten.
    machine: Option<Value>,
    /// Its place in the user's group of computers, until it is taken out.
    member: Option<String>,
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

/// The pairings in `devices` (`/api/pairedDevices`) that a removal ends: the one that was pressed,
/// and those that carry the computer's own id. Phones never carry one.
#[cfg(not(ghostex_web))]
fn pairings_to_end(devices: &Value, server: Option<&str>, pressed: Option<&str>) -> Vec<String> {
    let devices = devices["devices"].as_array().into_iter().flatten();
    devices
        .filter(|one| {
            let its = |key: &str, wanted: Option<&str>| {
                wanted.is_some_and(|wanted| !wanted.is_empty() && one[key].as_str() == Some(wanted))
            };
            its("id", pressed) || its("serverId", server)
        })
        .filter_map(|one| one["id"].as_str().map(str::to_owned))
        .collect()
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
        let checks = &mut self.native_sidebar.checks;
        checks.notice = None;
        checks.removal = Some(Remove {
            machine,
            member: what.member,
            server: server.or_else(|| what.pairing.as_ref()?.server.clone()),
            pairing: what.pairing.map(|one| one.device),
            name,
            focus: cx.focus_handle(),
            focused: false,
            working: false,
            error: None,
        });
        cx.notify();
    }

    /// What stops, a line each, and what stays.
    fn what_a_removal_ends(&self, remove: &Remove, cx: &Context<Self>) -> Vec<String> {
        let mut lines = vec![];
        #[cfg(not(ghostex_web))]
        if let Some(member) = remove.member.as_deref() {
            let shown = self.native_sidebar.checks.mesh.shown.as_ref();
            let who = shown.and_then(|shown| super::mesh_dialog::who_cuts_it_off(shown, member));
            lines.push(format!(
                "Its agents and yours can’t reach each other any more. {}",
                who.unwrap_or_default()
            ));
        }
        let view = self.native_sidebar.checks.controls.view.as_ref();
        let let_in = view.and_then(|view| view.read(cx).computers_let_in());
        let its = |one: &LetIn| {
            Some(&one.device) == remove.pairing.as_ref()
                || (one.server.is_some() && one.server == remove.server)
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
        let namesake = |one: &LetIn| {
            one.server.is_none()
                && !its(one)
                && one.name.trim().eq_ignore_ascii_case(remove.name.trim())
        };
        if let_in.iter().flatten().any(namesake) {
            lines.push(format!(
                "Another entry called {} can open this computer and stays on your list. Ghostex can’t tell whether it is the same one, so it has its own Remove.",
                remove.name
            ));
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
        let mut body: Vec<AnyElement> = vec![];
        if cfg!(ghostex_web) {
            body.push(line("Computers are removed in the Ghostex app on the computer itself, not in the browser.".into()));
        } else {
            body.extend(self.what_a_removal_ends(remove, cx).into_iter().map(line));
        }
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
        #[cfg(not(ghostex_web))]
        if !checks.open {
            let title = format!("Removing {} didn’t finish", remove.name);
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
            match remove.member.clone() {
                Some(member) => self.mesh_action(super::mesh::Operation::Remove(member), cx),
                None => self.end_pairings(cx),
            }
            cx.notify();
        }
        #[cfg(ghostex_web)]
        self.show_on_desktop(cx);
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
        cx.spawn(async move |app, cx| {
            let ended = async {
                let ask = |path: &'static str, params: Value, timeout: Duration| {
                    crate::app::gx_store::gx_rpc_with_timeout(None, path, params, timeout)
                };
                let mut answer =
                    ask("/api/pairedDevices", json!({}), Duration::from_secs(20)).await?;
                for device in pairings_to_end(&answer, server.as_deref(), pressed.as_deref()) {
                    let params = json!({ "deviceId": device });
                    answer = ask("/api/removePairedDevice", params, PAIRING_TIMEOUT).await?;
                }
                Ok::<Value, crate::app::gx_store::GxRpcError>(answer)
            }
            .await;
            let _ = app.update(cx, |app, cx| match ended {
                Ok(answer) => {
                    if let Some(view) = app.native_sidebar.checks.controls.view.clone() {
                        view.update(cx, |view, cx| view.paired_devices_answered(&answer, cx));
                    }
                    app.forget_saved(cx);
                }
                Err(error) => app.removal_stopped(
                    format!(
                        "It may still be able to open this computer: {}",
                        error.message
                    ),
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
        let name = remove.name.clone();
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
        let checks = &mut self.native_sidebar.checks;
        checks.removal = None;
        if !checks.open {
            return;
        }
        checks.notice = Some(format!("Removed {name}."));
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
            {"id": "d", "name": "Phone", "platform": "ios"},
            {"id": "e", "name": "Odd", "serverId": ""},
        ]});
        assert_eq!(pairings_to_end(&devices, Some("server-1"), None), ["a"]);
        assert_eq!(pairings_to_end(&devices, None, Some("b")), ["b"]);
        assert!(pairings_to_end(&devices, None, None).is_empty());
        assert!(pairings_to_end(&devices, Some(""), Some("")).is_empty());
        assert!(pairings_to_end(&json!({}), Some("server-1"), Some("a")).is_empty());
    }
}
