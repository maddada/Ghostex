//! Remove, for a computer: one question that ends everything between it and this computer, and takes
//! it out of the user's group of computers. It says what stops, and does it in the order that closes
//! doors first: out of the group (every computer cuts its agents off), then its pairing here (it
//! can't open this computer), then the saved entry (this computer forgets it). A step that fails
//! stops there and says so; Try again does the rest.
//!
//! CDXC:Security 2026-12-28 WHY: a pairing here ends only when it is certain that it is the very
//! computer being removed: it has the key that computer proved to be its own, or is pinned to its
//! server, which no other computer has (owner_security/computer_keys.rs), or it is the one the user
//! pressed Remove on. Two computers can have one name, so any other is never matched by its name: it
//! keeps a row of its own, and while it may be this computer, the question and the notice after it
//! say so. Nor does a computer's own word count: one that reports another's id would have that one
//! removed. Its server is the one its connection first registered with, and when it reports
//! another now, or another saved computer has the same, only its saved entry goes.
#[cfg(not(ghostex_web))]
use super::mesh::Shown;
#[cfg(not(ghostex_web))]
use super::mesh::{end_bringing_in, look, now_ms};
#[cfg(not(ghostex_web))]
use super::mesh_answer::No;
#[cfg(not(ghostex_web))]
use super::mesh_join::forget_approved;
#[cfg(not(ghostex_web))]
use super::mesh_saved::connected_since;
use super::*;
#[cfg(not(ghostex_web))]
use crate::app::owner_security::{
    computer_keys::ComputerKeys,
    re_added::{another_saved_with, others_saved},
};
use crate::app::window::settings_modal::tabs::remote::your_devices::LetIn;
use crate::app::window::settings_modal::{fields::settings_dialog_sheet, palette::SettingsPalette};
#[cfg(not(ghostex_web))]
use ghostex_pair_route::mesh::Listed;
#[cfg(not(ghostex_web))]
use std::time::{Duration, Instant};

pub(super) struct Remove {
    /// The saved entry, until it is forgotten.
    machine: Option<Value>,
    /// Its place in the user's group of computers, until it is taken out.
    member: Option<String>,
    /// Why it stays in the group.
    #[cfg(not(ghostex_web))]
    stays: Option<&'static str>,
    /// What else of it stays, and why.
    #[cfg(not(ghostex_web))]
    kept: Option<String>,
    /// The gxserver behind it, as far as it is known.
    server: Option<String>,
    /// Another saved computer has the same server id, so no pairing is told by it.
    #[cfg(not(ghostex_web))]
    shared: bool,
    /// The pairing the user pressed Remove on.
    pairing: Option<String>,
    name: String,
    focus: gpui::FocusHandle,
    focused: bool,
    working: bool,
    /// When the user confirmed it.
    #[cfg(not(ghostex_web))]
    pressed: Instant,
    /// Counts the steps, so an answer that comes after its time was up is dropped.
    #[cfg(not(ghostex_web))]
    step: u32,
    /// Why it stopped.
    error: Option<String>,
}

impl Remove {
    #[cfg(not(ghostex_web))]
    pub(super) fn saved_as(&self) -> Option<&str> {
        self.machine.as_ref()?["id"].as_str()
    }

    /// Whether it ends the pairing `one`.
    #[cfg(not(ghostex_web))]
    fn ends(&self, keys: &ComputerKeys, one: &LetIn) -> bool {
        let (key, pinned) = (one.key.as_deref(), one.server.as_deref());
        Some(&one.device) == self.pairing.as_ref()
            || keys.is(key, pinned, self.saved_as(), self.own_server())
    }

    /// Its server, where no other computer can have the same.
    #[cfg(not(ghostex_web))]
    fn own_server(&self) -> Option<&str> {
        self.server.as_deref().filter(|_| !self.shared)
    }

    /// The no this is. Taken out of the group, the whole computer goes; else other saved entries
    /// stay, and any of them may be the same computer.
    #[cfg(not(ghostex_web))]
    fn no(&self) -> No {
        let others = match self.member {
            Some(_) => vec![],
            None => others_saved(self.saved_as().unwrap_or_default()),
        };
        No::to_removed(self.server.as_deref(), self.saved_as(), others)
    }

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

pub(super) fn saved() -> Vec<Value> {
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
/// and those that are the computer being removed.
#[cfg(not(ghostex_web))]
fn pairings_to_end(
    devices: &Value,
    keys: &ComputerKeys,
    machine: Option<&str>,
    server: Option<&str>,
    pressed: Option<&str>,
) -> Vec<String> {
    let devices = devices["devices"].as_array().into_iter().flatten();
    devices
        .filter(|one| {
            let (key, pinned) = (one["deviceKeyId"].as_str(), one["serverId"].as_str());
            pressed.is_some_and(|id| !id.is_empty() && one["id"] == id)
                || keys.is(key, pinned, machine, server)
        })
        .filter_map(|one| one["id"].as_str().map(str::to_owned))
        .collect()
}

#[cfg(not(ghostex_web))]
const UNREADABLE: &str = "Your group of computers can’t be read here, so it may stay in it. Take it out on another one of yours, too.";
#[cfg(not(ghostex_web))]
const NOT_FROM_HERE: &str = "Its agents and the ones here can’t reach each other any more. Your other computers still trust it, because they can’t be changed from here. Take it out on one of them, too.";
#[cfg(not(ghostex_web))]
const SAME_ID: &str = "Two of your computers say they are this one, so both stay in your group. Remove the one you don’t know in the list.";
#[cfg(not(ghostex_web))]
const WHICH_ONE: &str = "Ghostex can’t tell which of your computers this is, so this only removes the saved entry. If it has another row in the list, remove that too.";
#[cfg(not(ghostex_web))]
const SAYS_ANOTHER: &str = "It says it is another computer than the one you saved, so this only removes the saved entry. Look at the list for what else it can do.";

#[cfg(not(ghostex_web))]
const CHANGED_PLACE: &str = "Your computers just changed, so nothing more was removed. Look at the list and press Remove… on what is still there.";

#[cfg(not(ghostex_web))]
const KNOWN_NOW: &str =
    "Ghostex now knows which of your computers this is. Read this again, then go on.";
#[cfg(not(ghostex_web))]
const JUST_CHANGED: &str = "Your computers just changed. Read this again, then go on.";
#[cfg(not(ghostex_web))]
const CAME_BACK: &str = "It was connected again meanwhile, so it is still one of your computers. Read this again, then go on.";

/// The place in the group of the member that was `pressed`, else of the computer behind `server`, or
/// why it stays there. Two members can say they are one server: only the pressed one is certain.
#[cfg(not(ghostex_web))]
fn place_in_group(
    shown: &Shown,
    server: Option<&str>,
    pressed: Option<&str>,
) -> (Option<String>, Option<&'static str>) {
    if shown.unreadable || (shown.status["broken"] == true && shown.mesh.is_none()) {
        return (None, Some(UNREADABLE));
    }
    let members = shown.mesh.as_ref().map_or(&[][..], |mesh| mesh.members());
    let place = match pressed {
        Some(id) => members.iter().find(|one| one.id == id),
        None => {
            let its = |one: &&Listed| Some(one.member.end.server_id.as_str()) == server;
            let place = members.iter().find(its);
            if place.is_some_and(|one| one.doubled) {
                return (None, Some(SAME_ID));
            }
            place
        }
    };
    let me = shown.me().map(|me| me.id.as_str());
    match place.filter(|one| Some(one.id.as_str()) != me) {
        Some(_) if !shown.may_change() => (None, Some(NOT_FROM_HERE)),
        place => (place.map(|one| one.id.clone()), None),
    }
}

#[cfg(not(ghostex_web))]
fn cant_tell(why: String) -> String {
    ghostex_i18n::tr_args(
        "Ghostex can’t tell whether it is one of your computers: {why}",
        &[("why", ghostex_i18n::tr(&why))],
    )
}

/// The server of the computer saved as `id`, or why it isn't certain.
#[cfg(not(ghostex_web))]
pub(super) fn sure_server(c: &Checks, id: &str) -> Result<String, &'static str> {
    let first = first_server_id(id).ok_or(WHICH_ONE)?;
    let says = server_id(c, id).or_else(|| direct_row(c, id)?["serverId"].as_str());
    match says {
        Some(says) if says != first => Err(SAYS_ANOTHER),
        _ => Ok(first),
    }
}

/// Says that `names` can still open this computer and that one of them may be the removed one.
#[cfg(not(ghostex_web))]
fn may_still_get_in(names: &[String]) -> Option<String> {
    let all = super::mesh_card::names(names);
    match names {
        [] => None,
        [_] => Some(ghostex_i18n::tr_args(
            "The list also has {name}, which can still open this computer. Ghostex can’t tell whether it is the same one, so it has its own Remove.",
            &[("name", &all)],
        )),
        _ => Some(ghostex_i18n::tr_args(
            "The list also has {names}, which can still open this computer. Ghostex can’t tell whether one of them is the same one, so each has its own Remove.",
            &[("names", &all)],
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

    /// Asks about removing the saved computer `id`. Its place in the group is looked up by what is
    /// certain about it, not by what it reports.
    pub(crate) fn review_remote_removal(&mut self, id: &str, cx: &mut Context<Self>) {
        let what = What {
            machine: Some(id.to_owned()),
            member: None,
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
        let (server, shared, member, stays, kept, name) = {
            let c = &self.native_sidebar.checks;
            let shown = c.mesh.shown.as_ref();
            let pressed = what
                .member
                .as_deref()
                .and_then(|id| shown?.mesh.as_ref()?.member(id));
            let id = machine
                .as_ref()
                .and_then(|machine| machine["id"].as_str())
                .map(str::to_owned);
            // Another saved entry with its id. Which of them it is isn't certain then.
            let twin = |server: &str, id: &str| {
                let other = another_saved_with(server, id)?;
                let named = saved().into_iter().find(|one| one["id"] == *other);
                Some(
                    named
                        .as_ref()
                        .map_or("Another computer", device_name)
                        .to_owned(),
                )
            };
            let mut kept = None;
            let mut shared = false;
            let mut server = match (pressed, &id, &what.pairing) {
                // Another one says it is this one, so only its place in the group is certain.
                (Some(pressed), _, _) if pressed.doubled => {
                    machine = None;
                    kept = Some("Another computer says it is this one, so this only takes it out of your group. Look at the list for what else it can do.".to_owned());
                    None
                }
                (Some(pressed), id, _) => {
                    let server = &pressed.member.end.server_id;
                    let its = |id: &String| sure_server(c, id).as_ref() == Ok(server);
                    let other = id.as_ref().and_then(|id| twin(server, id));
                    if other.is_some() || !id.as_ref().is_some_and(its) {
                        machine = None;
                    }
                    shared = other.is_some();
                    kept = other.map(|other| {
                        ghostex_i18n::tr_args("{name} is saved here with the same Ghostex id, so the saved entries stay, and so does what they can open here. Remove each one you don’t want.", &[("name", &other)])
                    });
                    Some(server.clone())
                }
                (None, Some(id), _) => match sure_server(c, id) {
                    Ok(server) => match twin(&server, id) {
                        Some(other) => {
                            kept = Some(ghostex_i18n::tr_args(
                                "{name} is saved here with the same Ghostex id, so this only removes this entry. Everything {name} can do stays.",
                                &[("name", &other)],
                            ));
                            None
                        }
                        None => Some(server),
                    },
                    Err(why) => {
                        kept = Some(why.to_owned());
                        None
                    }
                },
                (None, None, Some(one)) => ComputerKeys::now()
                    .server_of(one.key.as_deref(), one.server.as_deref())
                    .map(str::to_owned),
                (None, None, None) => None,
            };
            let pressed_id = pressed.map(|one| one.id.as_str());
            let (member, stays) = match shown {
                Some(shown) if server.is_some() || pressed.is_some() => {
                    place_in_group(shown, server.as_deref(), pressed_id)
                }
                _ => (None, None),
            };
            if stays == Some(SAME_ID) {
                server = None;
            }
            let name = pressed.map(|one| one.member.end.name.clone());
            (server, shared, member, stays, kept, name)
        };
        #[cfg(ghostex_web)]
        let (server, member, name): (Option<String>, _, Option<String>) = (None, what.member, None);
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
            member,
            #[cfg(not(ghostex_web))]
            stays,
            #[cfg(not(ghostex_web))]
            kept,
            #[cfg(not(ghostex_web))]
            shared,
            server,
            pairing: what.pairing.map(|one| one.device),
            name,
            focus: cx.focus_handle(),
            focused: false,
            working: false,
            #[cfg(not(ghostex_web))]
            pressed: Instant::now(),
            #[cfg(not(ghostex_web))]
            step: 0,
            error: None,
        });
        cx.notify();
    }

    /// The computers that can open this one still, and may be the one being removed for all Ghostex
    /// knows: those whose key no computer proved to have, also when this one proved another key,
    /// and copies of this one.
    #[cfg(not(ghostex_web))]
    fn may_be_it(&self, remove: &Remove, cx: &Context<Self>) -> Vec<String> {
        if remove.pairing.is_some() {
            return vec![];
        }
        let keys = ComputerKeys::now();
        let machine = remove.saved_as();
        let may = |one: &LetIn| {
            let (key, pinned) = (one.key.as_deref(), one.server.as_deref());
            let copy = key.is_some_and(|key| {
                keys.copied(key) && machine.is_some_and(|machine| keys.proved(machine, key))
            });
            copy || (keys.nobodys(key, pinned) && !remove.ends(&keys, one))
        };
        let view = self.native_sidebar.checks.controls.view.as_ref();
        view.and_then(|view| view.read(cx).computers_let_in_now())
            .into_iter()
            .flatten()
            .filter(|one| !one.legacy && may(one))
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
            // A computer says its own id, so the name shows which place in the group goes.
            let place = shown.and_then(|shown| shown.mesh.as_ref()?.member(member));
            if let Some(place) = place.filter(|one| one.member.end.name != remove.name) {
                lines.push(ghostex_i18n::tr_args(
                    "In your group of computers it’s called {name}. It’s taken out there.",
                    &[("name", &place.member.end.name)],
                ));
            }
            let who = shown.and_then(|shown| super::mesh_dialog::who_cuts_it_off(shown, member));
            let cut_off = ghostex_i18n::tr("Its agents and yours can’t reach each other any more.");
            lines.push(match who {
                Some(who) => format!("{cut_off} {who}"),
                None => cut_off.to_owned(),
            });
        } else if let Some(why) = remove.stays {
            lines.push(why.to_owned());
        }
        lines.extend(remove.kept.clone());
        let view = c.controls.view.as_ref();
        let let_in = view.and_then(|view| view.read(cx).computers_let_in_now());
        let keys = ComputerKeys::now();
        let its = |one: &LetIn| remove.ends(&keys, one);
        match &let_in {
            Some(all) if all.iter().any(its) => {
                lines.push("It can’t open this computer any more.".into())
            }
            Some(_) => {}
            None if remove.own_server().is_some()
                || remove.pairing.is_some()
                || remove.saved_as().is_some_and(|id| keys.has_own_key(id)) =>
            {
                lines.push("If it can open this computer, that ends too.".into())
            }
            None => {}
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
            .is_some_and(|mesh| mesh.members().len() > 2);
        if others && remove.member.is_some() {
            lines.push(
                "If you connected it to another of your computers by itself, remove it there too."
                    .into(),
            );
        }
        lines.push("Its own files and chats stay on it.".into());
        // Signed in that way it is this computer's user, whom Ghostex can't keep out, and its app
        // connects again by itself.
        // Out of the group, its agents stay out all the same.
        lines.push(if remove.member.is_some() {
            "If it signs in here over SSH with its own password or key, it can still open this computer until you take that away.".into()
        } else {
            "If it signs in here over SSH with its own password or key, it and its agents can still use this computer until you take that away.".into()
        });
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
        #[cfg(not(ghostex_web))]
        {
            remove.step += 1;
            let title =
                ghostex_i18n::tr_args("Removing {name} didn’t finish", &[("name", &remove.name)]);
            self.say_if_unseen(
                "warning",
                title,
                "Open Settings → Devices and press Try again.",
                why,
                cx,
            );
        }
        cx.notify();
    }

    /// Says it in a corner of the app when Your devices, which draws it, isn't on the screen: another
    /// page is open, or Settings is closed.
    #[cfg(not(ghostex_web))]
    fn say_if_unseen(
        &self,
        level: &'static str,
        title: String,
        line: &'static str,
        details: String,
        cx: &mut Context<Self>,
    ) {
        let drawn = self.native_sidebar.checks.drawn;
        cx.spawn(async move |app, cx| {
            let wait = cx.background_executor().timer(Duration::from_secs(1));
            wait.await;
            let _ = app.update(cx, |app, cx| {
                let checks = &app.native_sidebar.checks;
                if !checks.open || checks.drawn == drawn {
                    app.dispatch_gpui_workspace_action_toast_with_details(
                        level, &title, line, &details, cx,
                    );
                }
            });
        })
        .detach();
    }

    /// Stops the step that starts now when it takes longer than `limit`: the key store may never
    /// answer, and while it works the question can't be closed.
    #[cfg(not(ghostex_web))]
    fn limit_step(&mut self, limit: Duration, cx: &mut Context<Self>) -> u32 {
        let Some(remove) = self.native_sidebar.checks.removal.as_mut() else {
            return 0;
        };
        remove.step += 1;
        let step = remove.step;
        cx.spawn(async move |app, cx| {
            cx.background_executor().timer(limit).await;
            let _ = app.update(cx, |app, cx| {
                if app.removal_is_at(step) {
                    app.removal_stopped("It took too long. Try again.".into(), cx);
                }
            });
        })
        .detach();
        step
    }

    #[cfg(not(ghostex_web))]
    fn removal_is_at(&self, step: u32) -> bool {
        let remove = self.native_sidebar.checks.removal.as_ref();
        remove.is_some_and(|remove| remove.working && remove.step == step)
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
            // It registered while the question was open: more stops than the question said.
            if self.known_since() {
                return self.ask_anew(cx);
            }
            let Some(remove) = self.native_sidebar.checks.removal.as_mut() else {
                return;
            };
            remove.working = true;
            remove.pressed = Instant::now();
            remove.error = None;
            // Also to a click or an approval from a moment ago that still works on it.
            remove.no().say(cx);
            self.main_card_without_removed(cx);
            self.look_up_the_group(cx);
            cx.notify();
        }
        #[cfg(ghostex_web)]
        self.show_on_desktop(cx);
    }

    /// Whether the server of the computer being removed only became certain after the question.
    #[cfg(not(ghostex_web))]
    fn known_since(&self) -> bool {
        let checks = &self.native_sidebar.checks;
        let unknown =
            |remove: &&Remove| remove.server.is_none() && remove.kept.as_deref() == Some(WHICH_ONE);
        let remove = checks.removal.as_ref().filter(unknown);
        remove.and_then(Remove::saved_as).is_some_and(|id| {
            sure_server(checks, id).is_ok_and(|server| another_saved_with(&server, id).is_none())
        })
    }

    /// Asks again with what stops, now that it is certain which computer it is.
    #[cfg(not(ghostex_web))]
    fn ask_anew(&mut self, cx: &mut Context<Self>) {
        let checks = &mut self.native_sidebar.checks;
        // While the page is closed nobody can be asked: Try again asks once it is open.
        if let Some(removal) = checks.removal.take_if(|_| checks.open) {
            if let Some(id) = removal.saved_as() {
                self.review_remote_removal(id, cx);
            }
            // Not there any more to ask about: it stays as it was.
            let asked = &mut self.native_sidebar.checks.removal;
            if asked.is_none() {
                *asked = Some(removal);
            }
        }
        self.removal_stopped(KNOWN_NOW.into(), cx);
    }

    /// Reads the group as it is now, so a computer is never called removed while it is still in it:
    /// the page may not have read it yet, or it changed since. What the question didn't say is said
    /// first.
    #[cfg(not(ghostex_web))]
    fn look_up_the_group(&mut self, cx: &mut Context<Self>) {
        let step = self.limit_step(Duration::from_secs(60), cx);
        let Some(remove) = self.native_sidebar.checks.removal.as_ref() else {
            return;
        };
        let no = remove.no();
        let known = remove.server.is_some() || remove.member.is_some();
        let before = now_ms();
        let executor = cx.background_executor().clone();
        cx.spawn(async move |app, cx| {
            // First, so a connect that is still running can't bring it in after the look.
            let now = match end_bringing_in(&executor, no, before).await {
                Ok(()) if known => look(&executor, false).await.map(Some).map_err(cant_tell),
                Ok(()) => Ok(None),
                Err(why) => Err(ghostex_i18n::tr_args(
                    "A connect to it is still running and couldn’t be ended: {why}",
                    &[("why", ghostex_i18n::tr(&why))],
                )),
            };
            let _ = app.update(cx, |app, cx| {
                if !app.removal_is_at(step) {
                    return;
                }
                let shown = match now {
                    Ok(Some(shown)) => shown,
                    // Nothing in the group is certain to be one that is known by neither.
                    Ok(None) => return app.end_pairings(cx),
                    Err(why) => return app.removal_stopped(why, cx),
                };
                let checks = &mut app.native_sidebar.checks;
                let Some(remove) = checks.removal.as_ref() else {
                    return;
                };
                let (member, stays) =
                    place_in_group(&shown, remove.server.as_deref(), remove.member.as_deref());
                // Taken out meanwhile, or let in anew at another place. Which one is it now? The
                // list shows it, and the user presses Remove on what is still there.
                let there = |id: &str| shown.mesh.as_ref().is_some_and(|m| m.member(id).is_some());
                if stays.is_none() && remove.member.as_deref().is_some_and(|id| !there(id)) {
                    checks.removal = None;
                    checks.notice = Some(CHANGED_PLACE.into());
                    checks.mesh.shown = Some(shown);
                    app.say_if_unseen("warning", CHANGED_PLACE.into(), "", String::new(), cx);
                    return cx.notify();
                }
                let busy = checks.mesh.busy;
                if !busy {
                    checks.mesh.shown = Some(shown);
                }
                let Some(remove) = checks.removal.as_mut() else {
                    return;
                };
                let unsaid = (member.is_some() && member != remove.member)
                    || (stays.is_some() && stays != remove.stays);
                (remove.member, remove.stays) = (member.clone(), stays);
                if stays == Some(SAME_ID) {
                    remove.server = None;
                }
                match member {
                    _ if unsaid => app.removal_stopped(JUST_CHANGED.into(), cx),
                    Some(_) if busy => app.removal_stopped(
                        "Another change to your computers is still running. Try again.".into(),
                        cx,
                    ),
                    Some(member) => {
                        app.limit_step(Duration::from_secs(180), cx);
                        app.mesh_action(super::mesh::Operation::Remove(member), cx)
                    }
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

    /// Ends the computer's pairing here, by what gxserver says now and not what the page last read,
    /// and has its agents kept off here, which a saved entry may have done until now.
    #[cfg(not(ghostex_web))]
    fn end_pairings(&mut self, cx: &mut Context<Self>) {
        let Some(remove) = self.native_sidebar.checks.removal.as_mut() else {
            return;
        };
        // These calls have limits of their own.
        remove.step += 1;
        let mut step = remove.step;
        let (server, pressed) = (remove.server.clone(), remove.pairing.clone());
        let own_server = remove.own_server().map(str::to_owned);
        let machine = remove.saved_as().map(str::to_owned);
        let executor = cx.background_executor().clone();
        cx.spawn(async move |app, cx| {
            let ended = async {
                let ask = |path: &'static str, params: Value, timeout: Duration| {
                    let answer =
                        crate::app::gx_store::gx_rpc_with_timeout(None, path, params, timeout);
                    async move { answer.await.map_err(|error| error.message) }
                };
                let mut answer =
                    ask("/api/pairedDevices", json!({}), Duration::from_secs(20)).await?;
                let end = pairings_to_end(
                    &answer,
                    &ComputerKeys::now(),
                    machine.as_deref(),
                    own_server.as_deref(),
                    pressed.as_deref(),
                );
                // An Approve they didn't use yet ends with them.
                let ends = |one: &&Value| end.iter().any(|id| one["id"] == id.as_str());
                let devices = answer["devices"].as_array().into_iter().flatten();
                forget_approved(
                    devices
                        .filter(ends)
                        .filter_map(|one| one["deviceKeyId"].as_str()),
                );
                for device in end {
                    let params = json!({ "deviceId": device });
                    answer = ask("/api/removePairedDevice", params, PAIRING_TIMEOUT).await?;
                }
                if let Some(server) = &server {
                    let params = json!({ "serverId": server, "removed": true });
                    ask(
                        "/api/unregisterConnectedComputer",
                        params,
                        Duration::from_secs(20),
                    )
                    .await?;
                }
                Ok::<Value, String>(answer)
            }
            .await;
            // Its own app may have connected the two while the pairing was still there.
            let mut now = None;
            if server.is_some() && ended.is_ok() {
                let limit = Duration::from_secs(60);
                step = app
                    .update(cx, |app, cx| app.limit_step(limit, cx))
                    .unwrap_or(step);
                now = Some(look(&executor, false).await);
            }
            let _ = app.update(cx, |app, cx| match ended {
                Ok(answer) => {
                    if let Some(view) = app.native_sidebar.checks.controls.view.clone() {
                        view.update(cx, |view, cx| view.paired_devices_answered(&answer, cx));
                    }
                    if !app.removal_is_at(step) {
                        return;
                    }
                    if app.known_since() {
                        return app.ask_anew(cx);
                    }
                    match now.transpose() {
                        Ok(now) => match now.and_then(|now| app.changed_since(now)) {
                            Some(why) => app.removal_stopped(why.into(), cx),
                            None => app.forget_saved(cx),
                        },
                        Err(why) => app.removal_stopped(cant_tell(why), cx),
                    }
                }
                Err(why) => app.removal_stopped(
                    ghostex_i18n::tr_args(
                        "It may still be able to open this computer: {why}",
                        &[("why", ghostex_i18n::tr(&why))],
                    ),
                    cx,
                ),
            });
        })
        .detach();
    }

    /// What the question has to say first, where the group as it is `now` still has the computer or
    /// can't be told any more. Try again then takes it out.
    #[cfg(not(ghostex_web))]
    fn changed_since(&mut self, now: Shown) -> Option<&'static str> {
        let checks = &mut self.native_sidebar.checks;
        let remove = checks.removal.as_mut()?;
        let (member, stays) = place_in_group(&now, remove.server.as_deref(), None);
        if member.is_none() && (stays.is_none() || stays == remove.stays) {
            return None;
        }
        let why = member.as_ref().map_or(JUST_CHANGED, |_| CAME_BACK);
        if stays == Some(SAME_ID) {
            remove.server = None;
        }
        (remove.member, remove.stays) = (member, stays);
        if !checks.mesh.busy {
            checks.mesh.shown = Some(now);
        }
        Some(why)
    }

    /// Last, this computer forgets the saved entry.
    #[cfg(not(ghostex_web))]
    fn forget_saved(&mut self, cx: &mut Context<Self>) {
        let checks = &self.native_sidebar.checks;
        let Some(remove) = checks.removal.as_ref().filter(|remove| remove.working) else {
            return;
        };
        // The user connected it again while this still ran.
        let anew = |id: &str| connected_since(id, remove.pressed);
        if remove.saved_as().is_some_and(anew) {
            let stays = ghostex_i18n::tr_args(
                "{name} was connected again meanwhile, so it stays.",
                &[("name", &remove.name)],
            );
            self.say_if_unseen("info", stays.clone(), "", String::new(), cx);
            let checks = &mut self.native_sidebar.checks;
            checks.removal = None;
            checks.notice = Some(stays);
            return cx.notify();
        }
        let title = format!("Removed {}.", remove.name);
        let stays = remove.stays.map(str::to_owned);
        let mut more: Vec<String> = stays.into_iter().chain(remove.kept.clone()).collect();
        more.extend(may_still_get_in(&self.may_be_it(remove, cx)));
        let more = more.join(" ");
        let id = remove
            .machine
            .as_ref()
            .and_then(|machine| machine["id"].as_str())
            .map(str::to_owned);
        if let Some(id) = &id {
            let mut list = saved();
            // Gone already is as good as forgotten.
            if let Some(idx) = unique(&list, id) {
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
            let gone = id.clone();
            cx.background_executor()
                .spawn(async move {
                    let _ = crate::app::owner_security::mesh_sign::change_mesh_note(|note| {
                        note.wanted.retain(|w| w.machine.as_ref() != Some(&gone));
                    });
                })
                .detach();
        }
        self.say_if_unseen("info", title.clone(), "", more.clone(), cx);
        let checks = &mut self.native_sidebar.checks;
        checks.removal = None;
        if !checks.open {
            return;
        }
        checks.removed = true;
        checks.notice = Some(if more.is_empty() {
            title
        } else {
            format!("{title} {more}")
        });
        // What the list said last may be about the computer that is gone.
        checks.mesh.notice.clear();
        checks.expanded = None;
        checks.pair = None;
        checks.stale = true;
        if checks.busy || checks.running.is_some() {
            checks.pending_refresh = true
        } else {
            // The others stay on the page until the new reports arrive, and are checked again after
            // that, as on opening the page.
            if let Some(id) = &id {
                super::drop_saved(checks, id);
            }
            checks.quiet_followup = true;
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
                        checks.notice = Some(ghostex_i18n::tr_args("{name} is open in Settings on that computer. Press Remove… there.", &[("name", &remove.name)]));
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

#[cfg(all(test, not(ghostex_web)))]
mod tests {
    use super::*;

    /// Without a proof only the pressed pairing and those pinned to its server end: a namesake, a
    /// phone and one without an id all stay (computer_keys.rs tests the proofs).
    #[test]
    fn a_removal_ends_only_what_is_the_computers_own() {
        let devices = json!({"devices": [
            {"id": "a", "name": "Studio", "serverId": "server-1"},
            {"id": "b", "name": "Studio"},
            {"id": "c", "name": "Studio", "serverId": "server-2"},
            {"id": "d", "name": "Phone", "platform": "ios", "deviceKeyId": "phone"},
            {"id": "e", "name": "Studio", "serverId": ""},
        ]});
        let ends = |server, pressed| {
            pairings_to_end(
                &devices,
                &ComputerKeys::default(),
                Some("m"),
                server,
                pressed,
            )
        };
        assert_eq!(ends(Some("server-1"), None), ["a"]);
        assert_eq!(ends(None, Some("b")), ["b"]);
        assert!(ends(None, None).is_empty());
        assert!(ends(Some(""), Some("")).is_empty());
    }
}
