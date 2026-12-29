//! "Your computers" on the Devices page: every computer once, with its status, its Agent access
//! switch and one menu.
//!
//! CDXC:RemoteMachines 2026-12-22 DECISION:
//! User, of the mesh card with its explanations: "this is not good writing here, it's long and not
//! needed. Simplify please", and of the add card: "so much text and also same issue, stuff isn't
//! aligned on the left". From the options they picked the map with this list under it (Q2265) and a
//! small dialog for adding and removing (Q2266): a title and at most one short line each, one left
//! edge, the switches and menus on one right edge, rare actions in ⋯ and what Agent access and a
//! removal mean behind the ⓘ. Don't add explaining lines to the list.
use super::menu::{ICON_INSET, MenuRow, item};
use super::mesh::{Ask, Candidate, Operation, Shown};
use super::*;
use crate::app::window::native_modal_kit::{
    RowSwitchA11y, RowToggle, SwitchOff, SwitchRowExt as _, SwitchShape, bind_press, draw_switch,
    switch_row_wash,
};
use crate::app::window::settings_modal::tabs::remote::YOUR_COMPUTERS;
use crate::app::window::{EASY_FALLBACK, easy_fallback_info};
use ghostex_pair_route::mesh::{Access, Listed, NEW_MEMBER_ACCESS_ON};

/// Everything about safety that the list itself doesn't say.
const ABOUT: &[(&str, &str)] = &[
    (
        "Agent access",
        "When it’s on for two computers, their agents can read, message and start chats on each other. It gives no direct access to files, terminal or screen. Phones that use all your computers can use a computer only while it’s on there.",
    ),
    (
        "Removing a computer",
        "Online computers cut it off right away. One that’s offline still trusts it until it’s back. Its SSH login and saved connection stay.",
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
        "Links you approved one by one before keep working until you turn Agent access off.",
    ),
];

/// What the switch under the list means while it is off.
const EASY_IS_OFF: &str = "Your computers need Tailscale to reach each other";

/// How a member reads under its name.
fn status_line(member: &Listed, about: &Value, my_name: &str, added_by: &[String]) -> String {
    let online = about["online"] == true;
    let is = if online { "Online" } else { "Offline" };
    // Two that look the same are told apart by who added them, and a switch that can't be used
    // here says where it can, online or not.
    if member.doubled && !added_by.is_empty() {
        return format!("{is} · added by {}", names(added_by));
    }
    if member.off_by_itself {
        return format!("{is} · turned off on {}", member.member.end.name);
    }
    if !online {
        return match about["lastHeardMs"].as_i64() {
            // Just added, or this computer hasn't reached it since Ghostex started here.
            None => "Not connected yet".into(),
            Some(_) if about["upToDate"] != true => {
                "Offline · gets your changes when it’s back".into()
            }
            Some(at) => format!(
                "Offline · last seen {}",
                crate::app::gx_store::security_notice::ago(
                    at,
                    crate::app::native_storage::format::now_ms()
                )
            ),
        };
    }
    if member.access != Access::On {
        return "Online".into();
    }
    match about["agents"].as_str() {
        Some("vetoed") => match about["blockedBy"].as_str() {
            Some(entry) => ghostex_i18n::tr_args(
                "Online · blocked by “{entry}” in Saved computers",
                &[("entry", entry)],
            ),
            None => "Online · off in its connection settings".into(),
        },
        Some("checking") => "Checking…".into(),
        Some("unset" | "offHere") => format!("Online · turn on {my_name} too"),
        _ => "Online".into(),
    }
}

/// "A", "A and B", "A, B and C".
pub(super) fn names(list: &[String]) -> String {
    match list {
        [] => String::new(),
        [one] => one.clone(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

/// The line of a computer that was removed, with who still trusts it.
fn removed_line(behind: &[String]) -> String {
    match behind {
        [] => "Removed".into(),
        [one] => format!("Removed · {one} doesn’t know yet"),
        [a, b, rest @ ..] if rest.len() > 1 => {
            format!("Removed · {a}, {b} and {} more don’t know yet", rest.len())
        }
        few => format!("Removed · {} don’t know yet", names(few)),
    }
}

/// The pill beside the main computer's name.
fn main_tag() -> gpui::Div {
    div()
        .flex_none()
        .px(px(8.))
        .py(px(2.))
        .rounded_full()
        .bg(titlebar_active_text_color().opacity(0.10))
        .text_size(px(12.))
        .text_color(quiet_ink())
        .child("Main")
}

/// A warning: what happened, one line on what to do, and its button on the right edge.
fn warning(
    title: impl Into<gpui::SharedString>,
    line: impl Into<gpui::SharedString>,
    action: Option<gpui::Stateful<gpui::Div>>,
) -> gpui::Div {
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
                            .child(crate::app::screenshot_mode::masked_string(title.into())),
                    )
                    .when(!line.is_empty(), |text| text.child(muted(line))),
            )
            .children(action),
    )
}

impl GhostexGpuiApp {
    /// The gxserver behind a saved computer, as far as it is known.
    fn server_of(&self, c: &Checks, id: &str) -> Option<String> {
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

    /// One computer of the mesh.
    fn member_row(
        &self,
        c: &Checks,
        shown: &Shown,
        members: &[&Listed],
        member: &Listed,
        machine: Option<&str>,
        off_here: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let (id, name) = (member.id.clone(), member.member.end.name.clone());
        let main = members.len() > 1 && shown.mesh.as_ref().is_some_and(|m| m.hub() == id);
        let my_name = shown.me().map_or("", |m| m.member.end.name.as_str());
        let me = shown.me().is_some_and(|m| m.id == id);
        let server = member.member.end.server_id.as_str();
        let on = member.access == Access::On;
        let may_change = shown.may_change();
        let line = if me {
            "This computer".to_owned()
        } else if off_here {
            "Off on this computer".to_owned()
        } else if shown.stale {
            "Can’t check right now".to_owned()
        } else {
            let by: Vec<String> = members
                .iter()
                .filter(|m| member.added_by.contains(&m.id))
                .map(|m| m.member.end.name.clone())
                .collect();
            status_line(member, shown.about(&id), my_name, &by)
        };

        let mut rows = self.saved_rows(
            c,
            if me {
                Some(ghostex_gx_core::LOCAL_MACHINE_ID)
            } else {
                machine
            },
        );
        if off_here {
            rows.push(allow_again(&member.member.end.server_id));
        }
        if may_change {
            if !rows.is_empty() {
                rows.push(MenuRow::Line);
            }
            let who = id.clone();
            rows.push(
                item(
                    if me {
                        "Take this computer out…"
                    } else {
                        "Remove…"
                    },
                    move |app, window, cx| app.ask_about_mesh(Ask::Remove(who.clone()), window, cx),
                )
                .danger(),
            );
        }
        let locked = !may_change || (member.off_by_itself && !me);
        let mut row = row_body(gpui::ElementId::Name(format!("mesh-member-{id}").into()));
        if !locked && !c.air {
            let who = id.clone();
            row = Self::agent_switch_row(
                row,
                format!("Agent access for {name}"),
                on,
                move |app, cx| app.mesh_action(Operation::Access(who.clone(), !on), cx),
                cx,
            );
        }
        row_frame()
            .child(
                row.child(self.name_and_use(c, Some(server), &name, line, cx))
                    // Gx Air has one main computer: the one its settings page names.
                    .when(!c.air, |row| {
                        row.when(main, |row| row.child(main_tag()))
                            .child(Self::agent_switch(on, locked))
                    })
                    .child(self.dots_menu(
                        format!("member-{id}"),
                        format!("More for {name}"),
                        rows,
                        cx,
                    )),
            )
            .children(self.readings(c, Some(server)))
    }

    /// "Fall back to Easy Connect" for all of them, under their list.
    fn easy_row(&self, shown: &Shown, cx: &mut Context<Self>) -> gpui::Div {
        let on = shown.easy_on();
        let locked = !shown.may_change();
        let mut row = row_body("mesh-easy");
        if !locked {
            row = Self::agent_switch_row(
                row,
                EASY_FALLBACK.into(),
                on,
                move |app, cx| app.mesh_action(Operation::Easy(!on), cx),
                cx,
            );
        }
        let title = h_flex()
            .items_center()
            .gap(px(4.))
            .child(div().font_weight(FontWeight::MEDIUM).child(EASY_FALLBACK))
            .child(easy_fallback_info(
                &self.gpui_native_dialog_palette(),
                "mesh-easy-info",
            ));
        row_frame().child(
            row.child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(title)
                    .when(!on, |text| text.child(muted(EASY_IS_OFF))),
            )
            .child(Self::agent_switch(on, locked))
            // Where the rows above have their ⋯.
            .child(self.dots_menu("easy", "", vec![], cx)),
        )
    }

    /// The menu rows that need a saved connection: the screen and the connections.
    fn saved_rows(&self, c: &Checks, machine: Option<&str>) -> Vec<MenuRow> {
        let Some(machine) = machine else {
            return vec![];
        };
        let mut rows = self.computer_menu(machine);
        if computers(c).len() >= 2 && !c.air {
            let id = machine.to_owned();
            rows.push(item("Connections…", move |app, _, cx| {
                app.show_connections(&id, cx)
            }));
        }
        rows
    }

    pub(super) fn computer_list(&self, c: &Checks, cx: &mut Context<Self>) -> AnyElement {
        let pc = computers(c);
        if c.reports.is_empty() {
            return div().into_any_element();
        }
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

        let about = shown.map(|_| self.info_note("about-mesh", "About your computers", ABOUT, cx));
        // One click changes it, and nobody is disconnected.
        let hub = shown
            .filter(|shown| members.len() > 1 && shown.may_change())
            .and_then(|shown| Some(shown.mesh.as_ref()?.hub().to_owned()));
        let frame = v_flex()
            .id("your-computers")
            .relative()
            .w_full()
            .flex_none()
            .px(px(20.))
            .when(!c.air, |frame| {
                frame
                    .rounded(px(12.))
                    .border_1()
                    .border_color(titlebar_popup_menu_border_color())
            });
        let mut card = if c.air {
            frame
        } else {
            frame.bg(card_fill()).child(
                h_flex()
                    .h(px(56.))
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(16.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Your computers"),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .children(hub.map(|hub| {
                                button("Change main computer", 9502, Look::Secondary, None)
                                    .mr(px(16.))
                                    .on_click(cx.listener(move |app, _, window, cx| {
                                        app.ask_about_mesh(Ask::Main(hub.clone()), window, cx)
                                    }))
                            }))
                            // Its icon ends where the switches do.
                            .when(!members.is_empty(), |v| {
                                v.mr(px(12. + 16. + ICON_INSET))
                                    .child(muted("Agent access"))
                            })
                            .children(about),
                    ),
            )
        };
        // While a dialog is open, what it has to say shows there.
        if !c.mesh.notice.is_empty() && self.mesh_question().is_none() {
            card = card.child(warning(c.mesh.notice.clone(), "", None));
        }
        if let Some(shown) = shown {
            card = card.children(self.mesh_warnings(shown, &members, pc.len() > 1, cx));
            for member in &members {
                let server = member.member.end.server_id.as_str();
                let machine = machines
                    .iter()
                    .find(|(_, s)| s.as_deref() == Some(server))
                    .map(|(m, _)| m.id.as_str());
                card = card.child(self.member_row(
                    c,
                    shown,
                    &members,
                    member,
                    machine,
                    block_of(server).is_some(),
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
            if let Some(server) = server {
                if in_mesh(server) || seen.contains(server) {
                    continue;
                }
                seen.push(server.clone());
            }
            let old = report(c, &computer.id).is_some_and(|r| r["meshVersion"] != 1);
            let new = server.as_ref().filter(|_| !this).map(|server| Candidate {
                server: server.clone(),
                machine: computer.id.clone(),
                name: computer.name.clone(),
                target: self.link_pair_target(&computer.id).flatten(),
            });
            let mut rows = self.saved_rows(c, Some(&computer.id));
            let block = server.as_deref().and_then(block_of);
            let wish = wanted.iter().any(|w| Some(&w.server) == server.as_ref());
            let mut add = None;
            let line = if this {
                "This computer".to_owned()
            } else if wish {
                rows.insert(0, dont_add(server.as_deref().unwrap_or_default()));
                joins_line(old)
            } else if let Some(block) = block {
                rows = vec![];
                if let Some(new) = new.filter(|_| may_add && !old) {
                    rows.push(item("Add back…", move |app, window, cx| {
                        app.ask_about_mesh(
                            Ask::Add(new.clone(), NEW_MEMBER_ACCESS_ON, None, easy),
                            window,
                            cx,
                        )
                    }));
                }
                rows.push(allow_again(server.as_deref().unwrap_or_default()));
                rows.push(MenuRow::Line);
                let id = computer.id.clone();
                rows.push(
                    item("Remove saved computer…", move |app, _, cx| {
                        app.review_remote_removal(&id, cx)
                    })
                    .danger(),
                );
                blocked_line(block, &behind)
            } else if shown.is_none() || new.is_none() || broken {
                direct_row(c, &computer.id)
                    .map_or("Not checked yet", |row| state_label(row, c.stale).0)
                    .to_owned()
            } else if old {
                super::computer_use::NEEDS_UPDATE.to_owned()
            } else {
                add = new.filter(|_| may_add);
                "Not connected to your others".to_owned()
            };
            let right = match add {
                Some(new) => button("Connect", 9700 + seen.len(), Look::Primary, None)
                    .on_click(cx.listener(move |app, _, window, cx| {
                        app.ask_about_mesh(
                            Ask::Add(new.clone(), NEW_MEMBER_ACCESS_ON, None, easy),
                            window,
                            cx,
                        )
                    }))
                    .into_any_element(),
                None => self.dots_menu(
                    format!("saved-{}", computer.id),
                    format!("More for {}", computer.name),
                    rows,
                    cx,
                ),
            };
            card = card.child(
                row_frame()
                    .child(
                        row_body(gpui::ElementId::Name(
                            format!("saved-computer-{}", computer.id).into(),
                        ))
                        .child(if block.is_some() {
                            name_and_status(&computer.name, line, quiet_ink(), true)
                        } else {
                            self.name_and_use(c, server.as_deref(), &computer.name, line, cx)
                        })
                        .child(right),
                    )
                    .children(self.readings(c, server.as_deref())),
            );
        }
        // Computers to add or removed ones without a saved connection here.
        let gone = |key: &str, name: &str, line: String, row: MenuRow, cx: &mut Context<Self>| {
            row_frame().child(
                row_body(gpui::ElementId::Name(
                    format!("other-computer-{key}").into(),
                ))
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
                let row = dont_add(&wish.server);
                card = card.child(gone(&wish.server, &wish.name, joins_line(false), row, cx));
            }
        }
        for block in blocked {
            let server = text(block, "serverId");
            if !seen.iter().any(|s| s == server) && !in_mesh(server) {
                let line = blocked_line(block, &behind);
                let row = allow_again(server);
                card = card.child(gone(server, text(block, "name"), line, row, cx));
            }
        }
        if let Some(shown) = shown.filter(|_| members.len() > 1 && !c.air) {
            card = card.child(self.easy_row(shown, cx));
        }
        if c.air {
            // The first row's line lies on the card's edge.
            return div()
                .w_full()
                .flex_none()
                .rounded(px(18.))
                .border_1()
                .border_color(titlebar_popup_menu_border_color())
                .child(card.mt(px(-1.)))
                .into_any_element();
        }
        let (flashed, count) = c.search_flash;
        card.children((flashed == Some(YOUR_COMPUTERS)).then(|| controls::search_flash(count)))
            .into_any_element()
    }
}

fn joins_line(old: bool) -> String {
    if old {
        super::computer_use::NEEDS_UPDATE.into()
    } else {
        "Comes in when it’s back".into()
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
