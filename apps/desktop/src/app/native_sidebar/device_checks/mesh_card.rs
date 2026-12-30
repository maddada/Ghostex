//! "Your computers" on Settings > Devices > Your devices: every computer once, with its icon, its
//! name, one quiet line, the one button it needs now and a menu. A click on it opens its window.
//!
//! CDXC:RemoteMachines 2026-12-22 DECISION:
//! User, of the mesh card with its explanations: "this is not good writing here, it's long and not
//! needed. Simplify please", and of the add card: "so much text and also same issue, stuff isn't
//! aligned on the left". From the options they picked the map with this list under it (Q2265) and a
//! small dialog for adding and removing (Q2266): a title and at most one short line each, one left
//! edge, the menus on one right edge, rare actions in ⋯ and what agents may do and a removal mean
//! behind the ⓘ. Don't add explaining lines to the list. Since 2026-12-28 the switch for agents is
//! in the computer's window and one Remove ends everything (Q4 and Q5 of the Devices layout page,
//! your_devices.rs).
use super::look::icon_tile;
use super::menu::{MenuRow, item};
use super::mesh::{Ask, Candidate, Operation, Shown};
use super::*;
use crate::app::gx_chat::session_directory::{computer_icon, this_computer_icon};
use crate::app::owner_security::computer_keys::ComputerKeys;
use crate::app::owner_security::{HeldBack, held_back, own_ask_words};
use crate::app::window::native_modal_kit::ComputerGlyph;
use crate::app::window::native_modal_kit::{
    RowSwitchA11y, RowToggle, SwitchOff, SwitchRowExt as _, SwitchShape, bind_press, draw_switch,
    own_ask_is_pin, switch_row_wash,
};
use crate::app::window::settings_modal::fields::steady::{
    skeleton, unseen, waiting_name, waiting_words,
};
use crate::app::window::settings_modal::palette::SettingsPalette;
use crate::app::window::settings_modal::tabs::remote::YOUR_COMPUTERS;
use crate::app::window::settings_modal::tabs::remote::your_devices::{
    AgentsSwitch, EasyFallback, FromApp, LetIn,
};
use ghostex_gx_chat_core::transcript::message_time::age_label;
use ghostex_pair_route::mesh::{Access, Listed, NEW_MEMBER_ACCESS_ON};

/// Everything about safety that the list itself doesn't say.
const ABOUT: &[(&str, &str)] = &[
    (
        "Agents",
        "Click a computer to say whether agents can use it. When it’s on for two computers, their agents can read, message and start chats on each other. It gives no direct access to files, terminal or screen. Phones that use all your computers can use a computer only while it’s on there.",
    ),
    (
        "Removing a computer",
        "It ends everything between that computer and this one, and its agents can’t reach any of your computers any more. One that’s offline still trusts it until it’s back. If you connected it to another of your computers by itself, remove it there too. One that signs in over SSH with its own password or key can still open this computer until you take that away.",
    ),
    (
        "Who can change this",
        "Any of your computers can connect or remove others.",
    ),
    (
        "Main computer",
        "Passes encrypted traffic on when two computers can’t connect directly. It can’t read it. When it’s off, the others go on.",
    ),
    (
        "Older links",
        "Links you approved one by one before keep working until you turn agents off for that computer.",
    ),
];

/// How a member reads under its name: whether it is there, and what else counts now.
struct Status {
    online: bool,
    word: &'static str,
    more: String,
}

impl Status {
    /// The line, with what is wrong with the connection from here in place of the first word.
    fn line(&self, wrong: Option<&str>) -> String {
        let word = wrong.unwrap_or(self.word);
        if self.more.is_empty() {
            word.to_owned()
        } else {
            and_also(word, &self.more)
        }
    }
}

/// `own_off`: its own saved entry is switched off or keeps agents off it, so its window has the
/// switch. Otherwise the line names the entry that does.
fn status_of(
    member: &Listed,
    about: &Value,
    my_name: &str,
    added_by: &[String],
    own_off: bool,
) -> Status {
    let online = about["online"] == true;
    let word = if online { "Online" } else { "Offline" };
    let says = |word, more: String| Status { online, word, more };
    // Two that look the same are told apart by who added them, and agents that can't be let in
    // from here say where they can, online or not.
    if member.doubled && !added_by.is_empty() {
        let by = names(added_by);
        return says(
            word,
            ghostex_i18n::tr_args("added by {names}", &[("names", &by)]),
        );
    }
    if member.off_by_itself {
        return says(
            word,
            ghostex_i18n::tr_args(
                "agents turned off on {name}",
                &[("name", &member.member.end.name)],
            ),
        );
    }
    let off = member.access != Access::On;
    let agents = if off {
        ghostex_i18n::tr("agents off")
    } else {
        ""
    };
    if !online {
        return match about["lastHeardMs"].as_i64() {
            // Just added, or this computer hasn't reached it since Ghostex started here.
            None => says("Not connected yet", agents.into()),
            Some(_) if about["upToDate"] != true => says(
                word,
                ghostex_i18n::tr("gets your changes when it’s back").into(),
            ),
            Some(at) => says(word, last_seen(at)),
        };
    }
    if off {
        return says(word, agents.into());
    }
    match about["agents"].as_str() {
        Some("vetoed") => {
            let more = match about["blockedBy"].as_str().filter(|_| !own_off) {
                Some(entry) => {
                    ghostex_i18n::tr_args("agents off because of “{entry}”", &[("entry", entry)])
                }
                None => ghostex_i18n::tr("agents off in its connection settings").into(),
            };
            says(word, more)
        }
        Some("checking") => says("Checking…", String::new()),
        Some("unset" | "offHere") => says(
            word,
            ghostex_i18n::tr_args("agents off on {name}", &[("name", my_name)]),
        ),
        _ => says(word, String::new()),
    }
}

/// `line` with `more`, which is translated already, after it.
fn and_also(line: &str, more: &str) -> String {
    format!("{} · {more}", ghostex_i18n::tr(line))
}

/// "last seen 5m ago", as a chat says it of its computer.
fn last_seen(at: i64) -> String {
    let now = crate::app::native_storage::format::now_ms();
    ghostex_i18n::tr_sent(&match age_label(now, at).as_str() {
        "now" => "last seen just now".to_owned(),
        age => format!("last seen {age} ago"),
    })
}

/// "A", "A and B", "A, B and C".
pub(super) fn names(list: &[String]) -> String {
    match list {
        [] => String::new(),
        [one] => one.clone(),
        [first @ .., last] => {
            ghostex_i18n::tr_args("{a} and {b}", &[("a", &first.join(", ")), ("b", last)])
        }
    }
}

/// The line of a computer that was removed, with who still trusts it.
fn removed_line(behind: &[String]) -> String {
    match behind {
        [] => "Removed".into(),
        [one] => ghostex_i18n::tr_args("Removed · {name} doesn’t know yet", &[("name", one)]),
        [a, b, rest @ ..] if rest.len() > 1 => ghostex_i18n::tr_args(
            "Removed · {names} and {count} more don’t know yet",
            &[
                ("names", &format!("{a}, {b}")),
                ("count", &rest.len().to_string()),
            ],
        ),
        few => ghostex_i18n::tr_args(
            "Removed · {names} don’t know yet",
            &[("names", &names(few))],
        ),
    }
}

/// The pill beside the main computer's name.
pub(super) fn main_tag() -> gpui::Div {
    div()
        .flex_none()
        .px(px(8.))
        .py(px(1.))
        .rounded_full()
        .border_1()
        .border_color(titlebar_popup_menu_border_color())
        .text_size(px(12.))
        .text_color(quiet_ink())
        .child(ghostex_i18n::tr("Main computer"))
}

/// Where a computer stands in the list: what is wrong first, then this one, hidden ones last.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Place {
    Wrong,
    Here,
    Usual,
    Hidden,
}

/// A computer as its row draws it.
struct Row {
    place: Place,
    key: String,
    glyph: ComputerGlyph,
    server: Option<String>,
    name: String,
    line: String,
    dot: Option<gpui::Hsla>,
    main: bool,
    /// The saved computer whose window a click opens.
    opens: Option<String>,
    button: Option<AnyElement>,
    menu: Vec<MenuRow>,
}

/// A warning: what happened, one line on what to do, and its button on the right edge.
fn warning(
    title: impl Into<gpui::SharedString>,
    line: impl Into<gpui::SharedString>,
    action: Option<gpui::Stateful<gpui::Div>>,
) -> gpui::Div {
    let title: gpui::SharedString = title.into();
    let title = ghostex_i18n::tr(&title).to_owned();
    let line: gpui::SharedString = line.into();
    row_frame().child(
        h_flex()
            .min_h(px(56.))
            .py(px(8.))
            .gap(px(16.))
            .items_center()
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(1.))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(crate::app::screenshot_mode::masked_string(title)),
                    )
                    .when(!line.is_empty(), |text| text.child(muted(line))),
            )
            .children(action),
    )
}

impl GhostexGpuiApp {
    /// The gxserver behind a saved computer, as far as it is known.
    pub(super) fn server_of(&self, c: &Checks, id: &str) -> Option<String> {
        server_id(c, id)
            .or_else(|| direct_row(c, id).and_then(|r| r["serverId"].as_str()))
            .map(str::to_owned)
            .or_else(|| crate::app::owner_security::re_added::first_server_id(id))
    }

    /// The switch as the list and the add dialog draw it.
    pub(super) fn agent_switch(on: bool, disabled: bool) -> gpui::Div {
        draw_switch(
            SwitchShape::REGULAR,
            SwitchOff {
                track: gpui::Rgba::from(titlebar_active_text_color().opacity(0.16)),
                edge: Some(gpui::Rgba::from(titlebar_popup_menu_border_color())),
                thumb: gpui::Rgba::from(card_fill()),
            },
            chrome_uses_light_appearance(),
            on,
            disabled,
        )
    }

    /// Makes `row` the switch of `label`.
    pub(super) fn agent_switch_row(
        row: gpui::Stateful<gpui::Div>,
        label: String,
        on: bool,
        press: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        row.switch_row_press(
            switch_row_wash(gpui::Rgba::from(titlebar_active_text_color())),
            false,
            RowToggle {
                press: bind_press(cx, move |app: &mut Self, _, cx| press(app, cx)),
                switch: Some(RowSwitchA11y {
                    label: label.into(),
                    checked: on,
                    accessibility_id: None,
                }),
            },
        )
    }

    fn mesh_press(
        &self,
        label: &'static str,
        index: usize,
        look: Look,
        op: Operation,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let busy = self.native_sidebar.checks.mesh.busy;
        button(label, 9500 + index, look, None)
            .when(busy, |b| b.opacity(0.6).cursor_default())
            .when(!busy, |b| {
                b.on_click(cx.listener(move |app, _, _, cx| app.mesh_action(op.clone(), cx)))
            })
    }

    /// What needs the user before the list can be trusted or changed.
    fn mesh_warnings(
        &self,
        shown: &Shown,
        members: &[&Listed],
        others: bool,
        cx: &mut Context<Self>,
    ) -> Vec<gpui::Div> {
        let status = &shown.status;
        let mut out = vec![];
        let start_again = |cx: &mut Context<Self>| {
            button("Start again…", 9501, Look::Danger, None).on_click(
                cx.listener(|app, _, window, cx| app.ask_about_mesh(Ask::StartAgain, window, cx)),
            )
        };
        if status["wasRemoved"] == true {
            let ok = Operation::Local(json!({"action":"seenRemoval"}));
            out.push(warning(
                "This computer was taken out of your computers",
                "",
                Some(self.mesh_press("OK", 2, Look::Secondary, ok, cx)),
            ));
        }
        if let Some(phone) = shown.phones_that_left().first() {
            let here = Operation::Local(json!({"action":"phoneHere","phone":"left"}));
            out.push(warning(
                ghostex_i18n::tr_args(
                    "{name} is out, but its key is still here",
                    &[("name", phone)],
                ),
                "It can still sign in over SSH until you delete the key.",
                Some(self.mesh_press("Delete the key", 19, Look::Secondary, here, cx)),
            ));
        }
        if status["broken"] == true && status["mesh"].is_null() {
            out.push(warning(
                "Your computers can’t be read here",
                "Agents are off. Start again, then connect this computer from another one.",
                Some(start_again(cx)),
            ));
            return out;
        }
        if shown.unreadable {
            out.push(warning(
                "Your computers can’t be verified here",
                "Check it on another computer.",
                None,
            ));
        } else if status["broken"] == true {
            out.push(warning(
                "Your computers can’t be saved",
                "Agents are off. Free up disk space.",
                None,
            ));
        } else if let Some(mesh) = shown.mesh.as_ref().filter(|_| shown.unconfirmed()) {
            let mine = Operation::UseThisMesh(mesh.id().to_owned());
            out.push(warning(
                "Are these all your computers?",
                if shown.knows_another() {
                    "These are not the ones you had before."
                } else {
                    "Another computer connected this one."
                },
                Some(self.mesh_press("Yes, all mine", 3, Look::Secondary, mine, cx)),
            ));
        } else if let Some(problem) = shown
            .key_problem()
            .filter(|_| others || shown.mesh.is_some())
        {
            log::debug!("this computer can't change the mesh: {problem}");
            out.push(warning(
                "Ghostex can’t read its key here",
                "Your computers can’t be changed from here.",
                None,
            ));
        } else if shown.mesh.is_some() && !shown.may_change() {
            out.push(warning(
                "You can’t change your computers here",
                "Use another one of them.",
                None,
            ));
        }
        let Some(mesh) = &shown.mesh else {
            return out;
        };
        if mesh.full() {
            out.push(warning(
                "Too many changes over time",
                "Agents are off. Start again on each computer.",
                Some(start_again(cx)),
            ));
        } else if mesh.crowded() {
            out.push(warning(
                "Too many computers",
                "Agents are off. Remove the ones you don’t know.",
                None,
            ));
        }
        if let Some(twice) = members.iter().find(|m| m.doubled) {
            out.push(warning(
                format!("Two computers say they are {}", twice.member.end.name),
                "Agents use neither. Remove the one you don’t know.",
                None,
            ));
        }
        // Windows asks for an administrator before a phone gets in, or its key goes.
        for (index, (phone, approval)) in shown.phones_that_wait().into_iter().enumerate() {
            let here = Operation::Local(json!({"action":"phoneHere","phone":approval}));
            out.push(warning(
                ghostex_i18n::tr_args("{name} can’t use this computer yet", &[("name", &phone)]),
                "Windows asks you first.",
                Some(self.mesh_press("Let it in", 20 + index, Look::Secondary, here, cx)),
            ));
        }
        let hub = members.iter().find(|m| m.id == mesh.hub());
        if let (Some(hub), Some(me)) = (hub, shown.me())
            && hub.id != me.id
            && shown.about(&hub.id)["online"] != true
            && shown.may_change()
            && members.len() > 2
        {
            out.push(warning(
                ghostex_i18n::tr_args(
                    "{name}, your main computer, is offline",
                    &[("name", &hub.member.end.name)],
                ),
                "Some of the others may not reach each other until it’s back.",
                Some(self.mesh_press(
                    "Use this one",
                    4,
                    Look::Secondary,
                    Operation::Hub(me.id.clone()),
                    cx,
                )),
            ));
        }
        out
    }

    /// The main computer, where it can be changed from here: one click does it, and nobody is
    /// disconnected.
    pub(super) fn main_to_change(shown: &Shown) -> Option<String> {
        let mesh = shown.mesh.as_ref().filter(|_| shown.may_change())?;
        (mesh.members().len() > 1).then(|| mesh.hub().to_owned())
    }

    /// The saved computer `machine`, or the one you're on, as the user's group of computers has it,
    /// where that is certain: its window changes what agents may do there.
    pub(super) fn member_of(&self, c: &Checks, machine: &str) -> Option<Listed> {
        let shown = c.mesh.shown.as_ref()?;
        if local_id(machine) {
            return shown.me().cloned();
        }
        let server = super::removal::sure_server(c, machine).ok()?;
        let members = shown.mesh.as_ref()?.members();
        members
            .iter()
            .find(|one| one.member.end.server_id == server && !one.doubled)
            .filter(|_| !ComputerKeys::now().has_twin(machine, &server))
            .cloned()
    }

    /// What a computer's window and Ways to connect need to know and can't ask the settings store.
    pub(super) fn for_devices_view(&self, cx: &mut Context<Self>) -> FromApp {
        let c = &self.native_sidebar.checks;
        let connected = self.remote_gxserver_connections.keys().cloned().collect();
        let Some(shown) = c.mesh.shown.as_ref().filter(|shown| shown.mesh.is_some()) else {
            let since = c.waits_since.filter(|_| c.mesh.shown.is_none());
            return FromApp {
                connected,
                waits: since.is_some_and(|since| since.elapsed() < super::WAITS_FOR),
                ..Default::default()
            };
        };
        let may_change = shown.may_change();
        let me = shown.me().map(|me| me.id.clone());
        let agents = computers(c)
            .into_iter()
            .filter_map(|computer| {
                let Some(member) = self.member_of(c, &computer.id) else {
                    // One of the group by what it says: its switch is there, but not to press.
                    let says = self.server_of(c, &computer.id)?;
                    let mut members = shown.mesh.as_ref()?.members().iter();
                    members.find(|one| one.member.end.server_id == says)?;
                    let unsure = AgentsSwitch {
                        on: false,
                        locked: true,
                        unsure: true,
                    };
                    return Some((computer.id, unsure));
                };
                let here = Some(&member.id) == me.as_ref();
                let switch = AgentsSwitch {
                    on: member.access == Access::On,
                    locked: !may_change || (member.off_by_itself && !here),
                    unsure: false,
                };
                Some((computer.id, switch))
            })
            .collect();
        let several = shown
            .mesh
            .as_ref()
            .is_some_and(|mesh| mesh.members().len() > 1);
        let fallback = several.then(|| EasyFallback {
            on: shown.easy_on(),
            locked: !may_change,
            error: if self.on_devices_overview() {
                String::new()
            } else {
                c.mesh.notice.clone()
            },
        });
        let (for_agents, for_easy) = (cx.weak_entity(), cx.weak_entity());
        FromApp {
            connected,
            agents,
            set_agents: Some(std::rc::Rc::new(move |machine, on, cx| {
                let _ = for_agents.update(cx, |app, cx| {
                    let member = app.member_of(&app.native_sidebar.checks, &machine);
                    if let Some(member) = member {
                        app.mesh_action(Operation::Access(member.id, on), cx)
                    }
                });
            })),
            fallback,
            set_fallback: Some(std::rc::Rc::new(move |on, cx| {
                let _ = for_easy.update(cx, |app, cx| app.mesh_action(Operation::Easy(on), cx));
            })),
            waits: false,
        }
    }

    /// What is wrong with the connection to a saved computer, in a word or two.
    fn wrong_with(&self, machine: Option<&str>) -> Option<&'static str> {
        let machine = machine.filter(|id| !is_local_machine_paused(id))?;
        let state = self.remote_machine_connect_states.get(machine)?;
        ghostex_gx_core::machine_state_is_failure(state)
            .then(|| ghostex_gx_core::machine_state_short_word(state))
    }

    /// The button a saved computer needs now: Reconnect while something is wrong, else its screen.
    fn button_for(
        &self,
        c: &Checks,
        machine: Option<&str>,
        index: usize,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let id = machine?.to_owned();
        if self.is_this_computer(&id) {
            return None;
        }
        if is_local_machine_paused(&id) {
            return Some(
                button("Connect", 9700 + index, Look::Secondary, None)
                    .on_click(cx.listener(move |app, _, _, cx| {
                        cx.stop_propagation();
                        app.toggle_local_machine_paused(&id, false, cx)
                    }))
                    .into_any_element(),
            );
        }
        if self.wrong_with(Some(&id)).is_some() {
            let icon = Some("titlebar/refresh.svg");
            return Some(
                button("Reconnect", 9700 + index, Look::Secondary, icon)
                    .on_click(cx.listener(move |app, _, _, cx| {
                        cx.stop_propagation();
                        app.reconnect_saved_machine(&id, cx)
                    }))
                    .into_any_element(),
            );
        }
        if c.air || !self.remote_screen_open_available(&id) {
            return None;
        }
        let icon = Some("modals/settings/device-desktop.svg");
        Some(
            button("Open screen", 9700 + index, Look::Secondary, icon)
                .on_click(cx.listener(move |app, _, _, cx| {
                    cx.stop_propagation();
                    app.remote_screen_open(id.clone(), cx)
                }))
                .into_any_element(),
        )
    }

    /// One computer of the mesh.
    #[allow(clippy::too_many_arguments)]
    fn member_row(
        &self,
        c: &Checks,
        shown: &Shown,
        members: &[&Listed],
        member: &Listed,
        machine: Option<&str>,
        off_here: bool,
        index: usize,
        cx: &mut Context<Self>,
    ) -> Row {
        let (id, name) = (member.id.clone(), member.member.end.name.clone());
        let my_name = shown.me().map_or("", |m| m.member.end.name.as_str());
        let me = shown.me().is_some_and(|m| m.id == id);
        let server = member.member.end.server_id.clone();
        let machine = if me {
            Some(ghostex_gx_core::LOCAL_MACHINE_ID)
        } else {
            machine
        };
        let wrong = self.wrong_with(machine);
        let hidden = !me && machine.is_some_and(is_local_machine_paused);
        let mut there = false;
        let mut line = if me {
            let off = member.access != Access::On && !c.air;
            if off {
                "This computer · agents off".to_owned()
            } else {
                "This computer".to_owned()
            }
        } else if off_here {
            "Agents off on this computer".to_owned()
        } else if shown.stale {
            wrong.unwrap_or("Can’t check right now").to_owned()
        } else {
            let by: Vec<String> = members
                .iter()
                .filter(|m| member.added_by.contains(&m.id))
                .map(|m| m.member.end.name.clone())
                .collect();
            let own_off = hidden || machine.is_some_and(super::removal::agents_off);
            let status = status_of(member, shown.about(&id), my_name, &by, own_off);
            there = status.online;
            status.line(wrong)
        };
        if hidden {
            line = and_also(&line, ghostex_i18n::tr("hidden from the sidebar"));
        }
        let mut menu = self.saved_rows(c, machine);
        if off_here {
            menu.push(allow_again(&server));
        }
        // Where the group can't be changed, this computer can still forget one it saved.
        if shown.may_change() || (!me && machine.is_some() && !member.doubled) {
            if !menu.is_empty() {
                menu.push(MenuRow::Line);
            }
            let who = id.clone();
            menu.push(if me {
                item("Take this computer out…", move |app, window, cx| {
                    app.ask_about_mesh(Ask::Remove(who.clone()), window, cx)
                })
                .danger()
            } else {
                let saved = machine.map(str::to_owned);
                item("Remove…", move |app, _, cx| {
                    app.review_removal(super::removal::What::member(&who, saved.as_deref()), cx)
                })
                .danger()
            });
        }
        Row {
            place: if me {
                Place::Here
            } else if hidden {
                Place::Hidden
            } else if wrong.is_some() {
                Place::Wrong
            } else {
                Place::Usual
            },
            key: format!("member-{id}"),
            glyph: if me {
                this_computer_icon().unwrap_or(ComputerGlyph::PLAIN)
            } else {
                self.glyph_of(machine, Some(&server))
            },
            server: Some(server),
            name,
            line,
            dot: if wrong.is_some() {
                Some(channel_color(false))
            } else {
                (there && !hidden).then(|| channel_color(true))
            },
            main: members.len() > 1
                && !c.air
                && shown.mesh.as_ref().is_some_and(|mesh| mesh.hub() == id),
            opens: machine.map(str::to_owned),
            button: self.button_for(c, machine, index, cx),
            menu,
        }
    }

    fn glyph_of(&self, machine: Option<&str>, server: Option<&str>) -> ComputerGlyph {
        machine
            .and_then(|id| self.sidebar_machine_icon_asset(id))
            .or_else(|| server.map(computer_icon))
            .unwrap_or(ComputerGlyph::PLAIN)
    }

    fn draw_row(&self, c: &Checks, row: Row, cx: &mut Context<Self>) -> gpui::Div {
        let ink = titlebar_active_text_color();
        let hidden = row.place == Place::Hidden;
        let server = row.server.as_deref();
        let menu_label = format!("More for {}", row.name);
        let opens = row.opens.filter(|_| !c.air);
        let body = row_body(gpui::ElementId::Name(
            format!("computer-{}", row.key).into(),
        ))
        .py(px(6.))
        .when_some(opens, |body, id| {
            body.cursor_pointer()
                .hover(move |s| s.bg(ink.opacity(0.05)))
                .on_click(cx.listener(move |app, _, _, cx| app.edit_remote_computer(&id, cx)))
        })
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .gap(px(12.))
                .items_center()
                .when(hidden, |faded| faded.opacity(0.55))
                .child(icon_tile(
                    row.glyph.element(18., 1., ink).into_any_element(),
                ))
                .child(self.name_and_use(c, server, &row.name, row.line, row.dot, row.main, cx)),
        )
        .children(row.button)
        .child(self.dots_menu(row.key, menu_label, row.menu, cx));
        row_frame().child(body).children(self.readings(c, server))
    }

    /// A computer that can open this one and that nothing here shows to be one of the others in the
    /// list, so it stands by itself with its own Remove.
    fn let_in_row(
        &self,
        one: LetIn,
        connect_back: bool,
        index: usize,
        cx: &mut Context<Self>,
    ) -> Row {
        let line = if one.legacy {
            "Has to be paired again before it can open this computer"
        } else if one.server.is_some() {
            "Can open this computer, but not the other way yet"
        } else {
            "Can open this computer"
        };
        let remove = one.clone();
        Row {
            place: Place::Usual,
            key: format!("let-in-{}", one.device),
            glyph: self.glyph_of(None, one.server.as_deref()),
            server: one.server,
            name: one.shown,
            line: line.to_owned(),
            dot: None,
            main: false,
            opens: None,
            button: connect_back.then(|| {
                button("Connect back", 9700 + index, Look::Secondary, None)
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.open_app_modal_from_bridge(
                            json!({"type":"open","modal":"remoteSetup","device":"computer"}),
                            cx,
                        )
                    }))
                    .into_any_element()
            }),
            menu: vec![
                item("Remove…", move |app, _, cx| {
                    app.review_removal(super::removal::What::pairing(&remove), cx)
                })
                .danger(),
            ],
        }
    }

    /// The menu rows that need a saved connection: the screen, where no button opens it, and the
    /// connections.
    fn saved_rows(&self, c: &Checks, machine: Option<&str>) -> Vec<MenuRow> {
        let Some(machine) = machine else {
            return vec![];
        };
        let button = !c.air && self.remote_screen_open_available(machine);
        let mut rows = if button {
            vec![]
        } else {
            self.computer_menu(machine)
        };
        if computers(c).len() >= 2 && !c.air {
            let id = machine.to_owned();
            rows.push(item("Connections…", move |app, _, cx| {
                app.show_connections(&id, cx)
            }));
        }
        rows
    }

    pub(super) fn computer_list(
        &self,
        c: &Checks,
        waits: Waits,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if waits.page {
            return self.waiting_list(c, cx);
        }
        c.list_stands.set(true);
        let pc = computers(c);
        let shown = c.mesh.shown.as_ref();
        let me = shown.and_then(Shown::me).map(|m| m.id.as_str());
        // This computer first, then by name.
        let mut members: Vec<&Listed> = shown
            .and_then(|s| s.mesh.as_ref())
            .into_iter()
            .flat_map(|m| m.members())
            .collect();
        members.sort_by_key(|m| {
            (
                Some(m.id.as_str()) != me,
                m.member.end.name.to_lowercase(),
                m.id.clone(),
            )
        });
        let machines: Vec<(&Computer, Option<String>)> =
            pc.iter().map(|m| (m, self.server_of(c, &m.id))).collect();
        let empty = vec![];
        let blocked = shown
            .and_then(|s| s.status["blocked"].as_array())
            .unwrap_or(&empty);
        let block_of = |server: &str| blocked.iter().find(|b| b["serverId"] == server);
        let wanted = shown.map(Shown::wanted).unwrap_or_default();
        let broken =
            shown.is_some_and(|s| s.status["broken"] == true && s.status["mesh"].is_null());
        let easy = shown.map(Shown::easy_pick).unwrap_or_default();
        let may_add = shown.is_some_and(Shown::may_change) && !broken;
        let behind: Vec<String> = members
            .iter()
            .filter(|m| {
                Some(m.id.as_str()) != me
                    && shown.is_some_and(|s| s.about(&m.id)["upToDate"] != true)
            })
            .map(|m| m.member.end.name.clone())
            .collect();

        let mut list = list_frame();
        let mut late = vec![];
        let mut drawn: Vec<Row> = vec![];
        // The other computers with a row whose Remove ends their pairing too: the saved entry that
        // certainly is it, and its server.
        let mut listed: Vec<(Option<&str>, Option<&str>)> = vec![];
        let sure = |machine: &str, server: &str| {
            super::removal::sure_server(c, machine).is_ok_and(|sure| sure == server)
        };
        // The saved entries that open from the row of a computer in the mesh.
        let mut used: Vec<&str> = vec![];
        if let Some(shown) = shown {
            let warnings = self.mesh_warnings(shown, &members, pc.len() > 1, cx);
            // One that comes while the page is open stands at the list's end: no row moves.
            let on_top = c.warned.get().unwrap_or(!warnings.is_empty());
            c.warned.set(Some(on_top));
            if on_top {
                list = list.children(warnings);
            } else {
                late = warnings;
            }
            for (index, member) in members.iter().enumerate() {
                let server = member.member.end.server_id.as_str();
                let its: Vec<&str> = machines
                    .iter()
                    .filter(|(_, s)| s.as_deref() == Some(server))
                    .map(|(m, _)| m.id.as_str())
                    .collect();
                let certain = its.iter().find(|machine| sure(machine, server)).copied();
                let machine = certain.or(its.first().copied());
                used.extend(machine);
                let removes = !member.doubled && (shown.may_change() || machine.is_some());
                if Some(member.id.as_str()) != me && removes {
                    listed.push((certain, Some(server)));
                }
                drawn.push(self.member_row(
                    c,
                    shown,
                    &members,
                    member,
                    machine,
                    block_of(server).is_some(),
                    index,
                    cx,
                ));
            }
        }

        let in_mesh = |server: &str| members.iter().any(|m| m.member.end.server_id == server);
        // Saved computers that aren't in the mesh, each once.
        let mut seen: Vec<String> = vec![];
        for (computer, server) in &machines {
            let this = self.is_this_computer(&computer.id);
            if this && (!local_id(&computer.id) || me.is_some()) {
                continue;
            }
            // Another computer in the list has its id: it is saved twice, or says it is that one.
            let mut twin = None;
            if let Some(server) = server {
                if in_mesh(server) || seen.contains(server) {
                    if this || used.contains(&computer.id.as_str()) {
                        continue;
                    }
                    let member = members.iter().find(|m| &m.member.end.server_id == server);
                    twin = member.map(|m| m.member.end.name.clone()).or_else(|| {
                        let first = machines.iter().find(|(_, s)| s.as_ref() == Some(server));
                        first.map(|(first, _)| first.name.clone())
                    });
                } else {
                    seen.push(server.clone());
                }
            }
            if !this {
                let server = server
                    .as_deref()
                    .filter(|server| sure(&computer.id, server));
                listed.push((Some(&computer.id), server));
            }
            let index = drawn.len();
            let old = report(c, &computer.id).is_some_and(|r| r["meshVersion"] != 1);
            let addable = !this && twin.is_none();
            let new = server.as_ref().filter(|_| addable).map(|server| Candidate {
                server: server.clone(),
                machine: computer.id.clone(),
                name: computer.name.clone(),
                target: self.link_pair_target(&computer.id).flatten(),
            });
            let mut menu = self.saved_rows(c, Some(&computer.id));
            let block = server.as_deref().and_then(block_of);
            let wish = wanted.iter().any(|w| Some(&w.server) == server.as_ref());
            let wrong = self.wrong_with(Some(&computer.id));
            let hidden = !this && is_local_machine_paused(&computer.id);
            let up = !this && connected_for_pairing(self, &computer.id);
            let mut add = None;
            let mut line = if this {
                "This computer".to_owned()
            } else if let Some(twin) = &twin {
                ghostex_i18n::tr_args("Has the same Ghostex id as {name}", &[("name", twin)])
            } else if wish {
                menu.insert(0, dont_add(server.as_deref().unwrap_or_default()));
                // It doesn't come in by itself after a no: the user has to press again.
                let target = new.as_ref().and_then(|new| new.target.as_ref());
                match target.filter(|_| !old).and_then(held_back) {
                    // Nothing to press here: it comes in once somebody presses Approve there.
                    Some(HeldBack::Waiting) => {
                        let waits = held_back_line(HeldBack::Waiting);
                        let shows = |pin: &String| {
                            own_ask_is_pin(pin)
                                && !crate::app::screenshot_mode::screenshot_mode_on()
                        };
                        match target.and_then(own_ask_words).filter(shows) {
                            Some(pin) => and_also(waits, &format!("PIN {pin}")),
                            None => waits.to_owned(),
                        }
                    }
                    Some(why) => {
                        add = new.filter(|_| may_add);
                        held_back_line(why).to_owned()
                    }
                    None => joins_line(old),
                }
            } else if let Some(block) = block {
                menu.clear();
                if let Some(new) = new.filter(|_| may_add && !old) {
                    menu.push(item("Add back…", move |app, window, cx| {
                        app.ask_about_mesh(
                            Ask::Add(new.clone(), NEW_MEMBER_ACCESS_ON, None, easy),
                            window,
                            cx,
                        )
                    }));
                }
                menu.push(allow_again(server.as_deref().unwrap_or_default()));
                blocked_line(block, &behind)
            } else if let Some(wrong) = wrong {
                wrong.to_owned()
            } else if shown.is_none() || new.is_none() || broken {
                direct_row(c, &computer.id)
                    .map_or(NOT_CHECKED, |row| self.state_of(0, row, c.stale).0)
                    .to_owned()
            } else if old {
                super::computer_use::NEEDS_UPDATE.to_owned()
            } else {
                add = new.filter(|_| may_add);
                "Not connected to your others".to_owned()
            };
            if !this && !c.air && super::removal::agents_off(&computer.id) {
                line = and_also(&line, ghostex_i18n::tr("agents off"));
            }
            if hidden {
                line = and_also(&line, ghostex_i18n::tr("hidden from the sidebar"));
            }
            if !this {
                if !menu.is_empty() {
                    menu.push(MenuRow::Line);
                }
                let id = computer.id.clone();
                menu.push(
                    item("Remove…", move |app, _, cx| {
                        app.review_remote_removal(&id, cx)
                    })
                    .danger(),
                );
            }
            let button = match add {
                Some(new) => Some(
                    button("Connect", 9700 + index, Look::Primary, None)
                        .when(c.mesh.old, |b| b.opacity(0.6).cursor_default())
                        .on_click(cx.listener(move |app, _, window, cx| {
                            cx.stop_propagation();
                            app.ask_about_mesh(
                                Ask::Add(new.clone(), NEW_MEMBER_ACCESS_ON, None, easy),
                                window,
                                cx,
                            )
                        }))
                        .into_any_element(),
                ),
                None if block.is_some() => None,
                None => self.button_for(c, Some(&computer.id), index, cx),
            };
            drawn.push(Row {
                place: if this {
                    Place::Here
                } else if hidden || block.is_some() {
                    Place::Hidden
                } else if wrong.is_some() {
                    Place::Wrong
                } else {
                    Place::Usual
                },
                key: format!("saved-{}", computer.id),
                glyph: if this {
                    this_computer_icon().unwrap_or(ComputerGlyph::PLAIN)
                } else {
                    self.glyph_of(Some(&computer.id), server.as_deref())
                },
                server: server.clone(),
                name: computer.name.clone(),
                line,
                dot: if wrong.is_some() && block.is_none() {
                    Some(channel_color(false))
                } else {
                    (up && !hidden && block.is_none()).then(|| channel_color(true))
                },
                main: false,
                opens: Some(computer.id.clone()),
                button,
                menu,
            });
        }
        // Computers that can get in here and are none of those, for all Ghostex knows.
        let view = c.controls.view.as_ref();
        let let_in = view.and_then(|view| view.read(cx).computers_let_in());
        let let_in: Vec<LetIn> = let_in.into_iter().flatten().filter(|_| !c.air).collect();
        let keys = if let_in.is_empty() {
            ComputerKeys::default()
        } else {
            ComputerKeys::now()
        };
        // One above that never proved its key may be any of these: nothing to connect back then.
        let all_proved = listed
            .iter()
            .all(|(machine, _)| machine.is_some_and(|machine| keys.has_proved(machine)));
        for mut one in let_in {
            let (key, pinned) = (one.key.as_deref(), one.server.as_deref());
            if (listed.iter()).any(|(machine, server)| keys.is(key, pinned, *machine, *server)) {
                continue;
            }
            let known = keys.server_of(key, pinned).map(str::to_owned);
            // One in the list has its id, so it may be that one.
            let above = known.as_deref().is_some_and(|known| {
                in_mesh(known) || machines.iter().any(|(_, s)| s.as_deref() == Some(known))
            });
            let known = known.filter(|_| !above);
            let connect_back = !one.legacy && !above && (known.is_some() || all_proved);
            one.server = known;
            let row = self.let_in_row(one, connect_back, drawn.len(), cx);
            drawn.push(row);
        }
        // Each kind in the order it came: this computer first, then by name.
        drawn.sort_by_key(|row| row.place);
        let who = |row: &Row| row.opens.clone().or_else(|| row.server.clone());
        drawn.sort_by_cached_key(|row| {
            place_in(&c.row_order, &who(row).unwrap_or_else(|| row.key.clone()))
        });
        let mut count = drawn.len();
        for row in drawn {
            list = list.child(self.draw_row(c, row, cx));
        }
        // Computers to add or removed ones without a saved connection here.
        let gone = |key: &str, name: &str, line: String, row: MenuRow, cx: &mut Context<Self>| {
            row_frame().child(
                row_body(gpui::ElementId::Name(
                    format!("other-computer-{key}").into(),
                ))
                .py(px(6.))
                .child(
                    icon_tile(
                        self.glyph_of(None, Some(key))
                            .element(18., 1., quiet_ink())
                            .into_any_element(),
                    )
                    .opacity(0.55),
                )
                .child(name_and_status(name, line, quiet_ink(), true))
                .child(self.dots_menu(
                    format!("other-{key}"),
                    format!("More for {name}"),
                    vec![row],
                    cx,
                )),
            )
        };
        for wish in &wanted {
            if !seen.contains(&wish.server) && !in_mesh(&wish.server) {
                seen.push(wish.server.clone());
                count += 1;
                let row = dont_add(&wish.server);
                list = list.child(gone(&wish.server, &wish.name, joins_line(false), row, cx));
            }
        }
        for block in blocked {
            let server = text(block, "serverId");
            if !seen.iter().any(|s| s == server) && !in_mesh(server) {
                let line = blocked_line(block, &behind);
                count += 1;
                let row = allow_again(server);
                list = list.child(gone(server, text(block, "name"), line, row, cx));
            }
        }
        if waits.rows {
            for index in count..self.rows_the_last_time(count, cx) {
                list = list.child(self.row_to_come(c, index, None, cx));
            }
        } else if waits.whole && !c.air {
            self.remember_rows(count, cx);
        }
        self.on_its_card(c, list.children(late), cx)
    }

    fn on_its_card(&self, c: &Checks, list: gpui::Div, cx: &mut Context<Self>) -> AnyElement {
        let (flashed, count) = c.search_flash;
        // The same card as the ones under it (settings_modal/tabs/remote/your_devices.rs).
        let palette = SettingsPalette::resolve(&self.gpui_native_panel_palette());
        let card = v_flex()
            .id("your-computers")
            .relative()
            .w_full()
            .flex_none()
            .rounded(px(if c.air { 18. } else { 12. }))
            .border_1()
            .border_color(titlebar_popup_menu_border_color())
            .when(!c.air, |card| card.bg(palette.raised))
            .child(list)
            .children((flashed == Some(YOUR_COMPUTERS)).then(|| controls::search_flash(count)));
        if c.air {
            return card.into_any_element();
        }
        self.under_its_heading(&palette, card, cx)
    }

    fn under_its_heading(
        &self,
        palette: &SettingsPalette,
        card: impl IntoElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        v_flex()
            .w_full()
            .flex_none()
            .gap(px(8.))
            .child(
                h_flex()
                    .px(px(4.))
                    .gap(px(4.))
                    .items_center()
                    .child(
                        div()
                            .text_size(px(16.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(palette.foreground)
                            .child(ghostex_i18n::tr("Your computers")),
                    )
                    .child(self.info_note("about-mesh", "About your computers", ABOUT, cx)),
            )
            .child(card)
            .into_any_element()
    }

    /// The list while this computer's answer is still to come: every computer the app knows by itself
    /// with its icon, its name, what is wrong with its connection and its button. The rest of each is
    /// a skeleton, and so are the rows of those only the answer knows.
    fn waiting_list(&self, c: &Checks, cx: &mut Context<Self>) -> AnyElement {
        // Warnings come with the answer. On top they would push the rows down.
        if c.warned.get().is_none() {
            c.warned.set(Some(false));
        }
        let mut known = self.known_computers();
        known.sort_by_cached_key(|one| (self.place_by_itself(&one.id), one.name.to_lowercase()));
        known.sort_by_cached_key(|one| place_in(&c.row_order, &one.id));
        let several = known.len() > 1;
        let mut list = list_frame();
        for index in 0..self.rows_the_last_time(known.len(), cx) {
            let one = known.get(index).map(|one| (one, several));
            list = list.child(self.row_to_come(c, index, one, cx));
        }
        self.on_its_card(c, list, cx)
    }

    /// How many rows the list had the last time, but at least `now`.
    fn rows_the_last_time(&self, now: usize, cx: &gpui::App) -> usize {
        let store = self.remote_store();
        store.map_or(now, |store| {
            store.read(cx).skeleton_rows(ROWS, now).max(now)
        })
    }

    fn remember_rows(&self, count: usize, cx: &mut Context<Self>) {
        if let Some(store) = self.remote_store() {
            store.update(cx, |store, cx| store.remember_rows(ROWS, count, cx));
        }
    }

    /// Where the computer `id` stands in the list as far as the app knows by itself.
    fn place_by_itself(&self, id: &str) -> Place {
        if self.is_this_computer(id) {
            Place::Here
        } else if is_local_machine_paused(id) {
            Place::Hidden
        } else if self.wrong_with(Some(id)).is_some() {
            Place::Wrong
        } else {
            Place::Usual
        }
    }

    /// A row of the list before the answer, with the parts of [`Self::draw_row`], so it is as high.
    /// `known`: the computer in it, and whether there are others.
    fn row_to_come(
        &self,
        c: &Checks,
        index: usize,
        known: Option<(&Computer, bool)>,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let p = SettingsPalette::resolve(&self.gpui_native_panel_palette());
        let ink = titlebar_active_text_color();
        let title = |name: String| {
            div()
                .min_w_0()
                .truncate()
                .font_weight(FontWeight::MEDIUM)
                .child(crate::app::screenshot_mode::masked_string(name))
        };
        let line = |text: &str| muted(text.to_owned()).text_color(quiet_ink()).truncate();
        let line_to_come = || waiting_words(&p, line("Connected"), 120., 20.).into_any_element();
        let place = known.map(|(one, _)| self.place_by_itself(&one.id));
        let (icon, name, under, button) = match known {
            Some((one, _)) => {
                let glyph = if place == Some(Place::Here) {
                    this_computer_icon().unwrap_or(ComputerGlyph::PLAIN)
                } else {
                    self.glyph_of(Some(&one.id), None)
                };
                let under = match (place, self.wrong_with(Some(&one.id))) {
                    (Some(Place::Here), _) => line("This computer").into_any_element(),
                    (_, Some(wrong)) => h_flex()
                        .min_w_0()
                        .items_center()
                        .gap(px(6.))
                        .child(look::dot(channel_color(false)))
                        .child(line(wrong))
                        .into_any_element(),
                    _ => line_to_come(),
                };
                (
                    icon_tile(glyph.element(18., 1., ink).into_any_element()),
                    title(one.name.clone()),
                    under,
                    self.button_for(c, Some(&one.id), index, cx),
                )
            }
            None => (
                skeleton(&p, icon_tile(div().into_any_element())).flex_none(),
                // As high as a real name, which is laid out for it and never drawn.
                div()
                    .relative()
                    .child(unseen(title("Computer".to_owned())))
                    .child(waiting_name(&p, index, 20.).absolute().top_0().left_0()),
                line_to_come(),
                None,
            ),
        };
        // This computer alone has nothing in its ⋯.
        let menu = match known {
            Some((_, false)) => vec![],
            _ => vec![item("Remove…", |_, _, _| {})],
        };
        let empty = menu.is_empty();
        let dots = self.dots_menu(format!("to-come-{index}"), "", menu, cx);
        let dots = if empty {
            dots
        } else {
            skeleton(&p, dots).flex_none().into_any_element()
        };
        let body = row_body(("computer-to-come", index))
            .py(px(6.))
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(12.))
                    .items_center()
                    .when(place == Some(Place::Hidden), |faded| faded.opacity(0.55))
                    .child(icon)
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(1.))
                            .child(name)
                            .child(under),
                    ),
            )
            .children(button)
            .child(dots);
        row_frame().child(body)
    }
}

/// This list's name for how many rows it had (`SettingsStore::skeleton_rows`).
const ROWS: &str = "devices/computers";

/// The first row's line lies on the card's edge.
fn list_frame() -> gpui::Div {
    v_flex().w_full().px(px(20.)).mt(px(-1.))
}

fn joins_line(old: bool) -> String {
    if old {
        super::computer_use::NEEDS_UPDATE.into()
    } else {
        "Comes in when it’s back".into()
    }
}

/// Why a computer the user wants here doesn't come in by itself.
fn held_back_line(why: HeldBack) -> &'static str {
    match why {
        HeldBack::Waiting => "Waiting for approval",
        HeldBack::TooMany => "Takes no more requests for now",
        HeldBack::Denied => "Your request was denied",
        HeldBack::Lapsed => "Nobody pressed Approve there",
        HeldBack::NotAsked => "Press Connect to finish",
    }
}

fn blocked_line(block: &Value, behind: &[String]) -> String {
    match block["why"].as_str() {
        Some("removed") => removed_line(behind),
        Some("off") => "Taken out · agents stay off".into(),
        _ => "Off on this computer".into(),
    }
}

fn allow_again(server: &str) -> MenuRow {
    let server = server.to_owned();
    item("Allow again here", move |app, _, cx| {
        app.mesh_action(
            Operation::Local(json!({"action":"allowAgain","server":server})),
            cx,
        )
    })
}

fn dont_add(server: &str) -> MenuRow {
    let server = server.to_owned();
    item("Don’t connect", move |app, _, cx| {
        app.mesh_action(Operation::Forget(server.clone()), cx)
    })
}
