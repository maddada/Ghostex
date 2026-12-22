//! The "Your mesh" card on the Devices page.
use super::mesh::{Candidate, Operation, Shown, removal_effects};
use super::*;
use crate::app::window::native_modal_kit::{
    RowSwitchA11y, RowToggle, SwitchOff, SwitchRowExt as _, SwitchShape, bind_press, draw_switch,
    switch_row_wash,
};
use ghostex_pair_route::mesh::{Access, Listed, NEW_MEMBER_ACCESS_ON};

/// How a member reads under its name.
fn state_line(about: &Value, me: bool, hub_name: &str) -> String {
    if me {
        return "Online".into();
    }
    if about["online"] != true {
        return if about["lastHeardMs"].is_i64() {
            "Offline".into()
        } else {
            "Offline. It joins in when it connects.".into()
        };
    }
    if about["route"] == "hub" {
        format!("Online, through {hub_name}")
    } else {
        "Online, direct".into()
    }
}

/// What keeps agents from working with a computer whose switch is on.
fn agents_line(member: &Listed, about: &Value, my_name: &str) -> Option<String> {
    if member.access != Access::On {
        return None;
    }
    match about["agents"].as_str()? {
        "vetoed" => Some(
            "Agent access for it is off in its saved connection or an approved pair on this computer.".into(),
        ),
        "checking" => Some("Checking the mesh before agents may use it…".into()),
        "unset" | "offHere" => Some(format!("Turn on Agent access for {my_name} too.")),
        _ => None,
    }
}

/// "A", "A and B", "A, B and C".
fn names(list: &[String]) -> String {
    match list {
        [] => String::new(),
        [one] => one.clone(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

/// The question before a computer goes.
fn removal_question(shown: &Shown, member: &Listed, me: bool) -> String {
    if me {
        return "Leave the mesh? The other computers cut this one off, and it needs a new approval to come back. Agent access you turned on from here goes off there.".into();
    }
    let name = &member.member.end.name;
    let mut question = format!(
        "Remove {name}? Every computer in the mesh cuts it off, on older agent links too. Computers that are off do it when they wake. Its SSH and saved connections stay: remove those in Saved computers."
    );
    if let (Some(mesh), Some(mine)) = (&shown.mesh, shown.me()) {
        let (stay, go) = removal_effects(mesh, &mine.id, &member.id);
        if !stay.is_empty() {
            question += &format!(
                " {} came in through it and stay in your mesh.",
                names(&stay)
            );
            if stay.len() == 1 {
                question = question.replace(" and stay in", " and stays in");
            }
        }
        if !go.is_empty() {
            question += &format!(" It also takes out {}.", names(&go));
        }
    }
    question
}

impl GhostexGpuiApp {
    fn mesh_candidates(&self, c: &Checks, members: &[&Listed]) -> Vec<Candidate> {
        let mut out: Vec<Candidate> = vec![];
        for computer in computers(c) {
            if self.is_this_computer(&computer.id) {
                continue;
            }
            let Some(server) = server_id(c, &computer.id)
                .or_else(|| direct_row(c, &computer.id).and_then(|r| r["serverId"].as_str()))
                .map(str::to_owned)
                .or_else(|| crate::app::owner_security::re_added::first_server_id(&computer.id))
            else {
                continue;
            };
            if members.iter().any(|m| m.member.end.server_id == server)
                || out.iter().any(|o| o.server == server)
            {
                continue;
            }
            out.push(Candidate {
                old_ghostex: report(c, &computer.id).is_some_and(|r| r["meshVersion"] != 1),
                target: self.link_pair_target(&computer.id).flatten(),
                name: computer.name,
                server,
            });
        }
        out
    }

    fn mesh_switch(
        &self,
        id: usize,
        label: String,
        on: bool,
        press: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let ink = titlebar_active_text_color();
        h_flex()
            .id(("mesh-switch", id))
            .w_full()
            .items_center()
            .gap(px(10.))
            .rounded(px(8.))
            .px(px(8.))
            .py(px(6.))
            .switch_row_press(
                switch_row_wash(gpui::Rgba::from(ink)),
                false,
                RowToggle {
                    press: bind_press(cx, move |app: &mut Self, _, cx| press(app, cx)),
                    switch: Some(RowSwitchA11y {
                        label: label.clone().into(),
                        checked: on,
                        accessibility_id: None,
                    }),
                },
            )
            .child(muted(label).flex_1().min_w_0())
            .child(draw_switch(
                SwitchShape::REGULAR,
                SwitchOff {
                    track: gpui::Rgba::from(ink.opacity(0.16)),
                    edge: Some(gpui::Rgba::from(titlebar_popup_menu_border_color())),
                    thumb: gpui::Rgba::from(card_fill()),
                },
                chrome_uses_light_appearance(),
                on,
                false,
            ))
    }

    pub(super) fn mesh_card(&self, c: &Checks, cx: &mut Context<Self>) -> AnyElement {
        let panel = &c.mesh;
        let Some(shown) = &panel.shown else {
            return div().into_any_element();
        };
        let status = &shown.status;
        let me = shown.me().map(|m| m.id.as_str()).unwrap_or_default();
        // This computer first, then by name.
        let mut members: Vec<&Listed> = shown.mesh.iter().flat_map(|m| m.members()).collect();
        members.sort_by_key(|m| (m.id != me, m.member.end.name.to_lowercase(), m.id.clone()));
        let candidates = self.mesh_candidates(c, &members);
        let empty = vec![];
        let blocked = status["blocked"].as_array().unwrap_or(&empty);
        let broken = status["broken"] == true && status["mesh"].is_null();
        let was_removed = status["wasRemoved"] == true;
        if status["mesh"].is_null()
            && candidates.is_empty()
            && blocked.is_empty()
            && !broken
            && !was_removed
        {
            return div().into_any_element();
        }
        let ink = titlebar_active_text_color();
        let mut index = 9500;
        let mut press = |label: &'static str, look, op: Operation, cx: &mut Context<Self>| {
            index += 1;
            button(label, index, look, None)
                .when(panel.busy, |b| b.opacity(0.6).cursor_default())
                .when(!panel.busy, |b| {
                    b.on_click(cx.listener(move |app, _, _, cx| app.mesh_action(op.clone(), cx)))
                })
        };
        let line = titlebar_popup_menu_border_color();
        let mut card = v_flex()
            .id("computer-mesh")
            .w_full()
            .flex_none()
            .gap(px(12.))
            .rounded(px(12.))
            .border_1()
            .border_color(line)
            .bg(card_fill())
            .p(px(16.))
            .child(
                v_flex()
                    .gap(px(3.))
                    .child(
                        div()
                            .text_size(px(16.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Your mesh"),
                    )
                    .child(muted(
                        "Add a computer once and it reaches every other one here, with no approval on each. They connect directly when they can.",
                    )),
            );
        // While the approval card is open its answer shows there, beside its buttons.
        if !panel.notice.is_empty() && panel.adding.is_none() {
            card = card.child(note(panel.notice.clone()));
        }
        if broken {
            return card
                .child(muted("The saved mesh on this computer can’t be read, so agents can’t use other computers. Start again, then add this computer to your mesh from another one. Starting again also forgets which computers were removed or turned off here: older links to them work again."))
                .child(h_flex().child(press(
                    "Start again",
                    Look::Danger,
                    Operation::Local(json!({"action":"forget"})),
                    cx,
                )))
                .into_any_element();
        }
        if was_removed {
            card = card.child(
                h_flex()
                    .flex_wrap()
                    .gap(px(10.))
                    .items_center()
                    .child(muted("This computer was removed from the mesh.").flex_1())
                    .child(press(
                        "OK",
                        Look::Secondary,
                        Operation::Local(json!({"action":"seenRemoval"})),
                        cx,
                    )),
            );
        }
        let may_change = shown.may_change();
        if shown.unreadable {
            card = card.child(note("The mesh on this computer doesn’t check out, so it isn’t shown and can’t be changed here. Check your mesh in Settings › Devices on another computer.".to_owned()));
        } else if status["broken"] == true {
            card = card.child(note("The mesh can’t be saved on this computer, so agents can’t use other computers. Free up space on its disk.".to_owned()));
        } else if let Some(mesh) = shown.mesh.as_ref().filter(|_| shown.unconfirmed()) {
            let mesh_id = mesh.id().to_owned();
            card = card.child(
                note(format!(
                    "{} To change it from here, check that every computer below is yours.",
                    if shown.knows_another() {
                        "This is a different mesh than the one you used here before."
                    } else {
                        "This computer was added to this mesh from another one."
                    }
                ))
                .child(h_flex().gap(px(8.)).pt(px(8.)).child(press(
                    "Use this mesh",
                    Look::Secondary,
                    Operation::UseThisMesh(mesh_id.clone()),
                    cx,
                ))),
            );
        } else if let Some(problem) = shown.key_problem() {
            card = card.child(muted(format!("Ghostex can’t open its keys on this computer, so it can’t change the mesh here. ({problem})")));
        } else if !may_change {
            card = card.child(muted("This computer can’t change the mesh. Use Settings › Devices on another computer in it."));
        }
        let name_of = |id: &str| {
            members
                .iter()
                .find(|m| m.id == id)
                .map(|m| m.member.end.name.clone())
                .unwrap_or_default()
        };
        let hub = shown.mesh.as_ref().map_or("", |m| m.hub());
        let hub_name = name_of(hub);
        let my_name = name_of(me);
        let online = |id: &str| id == me || shown.about(id)["online"] == true;
        if !online(hub) && may_change && members.len() > 2 {
            card = card.child(
                note(format!("{hub_name} is the mesh hub and is offline. Computers that connect directly carry on."))
                    .child(h_flex().pt(px(8.)).child(press(
                        "Make this computer the hub",
                        Look::Secondary,
                        Operation::Hub(me.to_owned()),
                        cx,
                    ))),
            );
        }
        if shown.mesh.as_ref().is_some_and(|m| m.full()) {
            card = card.child(
                note("This mesh was changed too often to keep track of, so agents are off for every computer in it. Start again on each of your computers, then add them to a new mesh. They stay off for each other until you choose Allow again.".to_owned())
                    .child(h_flex().pt(px(8.)).child(press(
                        "Start again",
                        Look::Danger,
                        Operation::Local(json!({"action":"forget"})),
                        cx,
                    ))),
            );
        } else if shown.mesh.as_ref().is_some_and(|m| m.crowded()) {
            card = card.child(note("There are more computers in your mesh than one person has, so agents are off for all of them. Remove the ones you don’t know.".to_owned()));
        }
        let mine_id = me.to_owned();
        for (n, member) in members.iter().enumerate() {
            let id = member.id.clone();
            let name = member.member.end.name.clone();
            let me = id == mine_id;
            let about = shown.about(&id);
            let on = member.access == Access::On;
            let mut tags = vec![];
            if me {
                tags.push("This computer");
            }
            if id == hub && members.len() > 1 {
                tags.push("Mesh hub");
            }
            let mut row = v_flex()
                .id(("mesh-member", n))
                .gap(px(4.))
                .pt(px(10.))
                .border_t_1()
                .border_color(line.opacity(0.6))
                .child(
                    h_flex()
                        .gap(px(10.))
                        .items_center()
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    h_flex()
                                        .gap(px(8.))
                                        .items_center()
                                        .child(div().font_weight(FontWeight::SEMIBOLD).child(
                                            crate::app::screenshot_mode::masked_string(
                                                name.clone(),
                                            ),
                                        ))
                                        .children(tags.into_iter().map(|t| {
                                            muted(t)
                                                .px(px(7.))
                                                .rounded(px(6.))
                                                .bg(ink.opacity(0.08))
                                        })),
                                )
                                .child(muted(state_line(about, me, &hub_name))),
                        )
                        .when(may_change, |row| {
                            let id = id.clone();
                            row.child(
                                button(
                                    if me { "Leave mesh" } else { "Remove from mesh" },
                                    9600 + n,
                                    Look::Quiet,
                                    None,
                                )
                                .on_click(cx.listener(
                                    move |app, _, _, cx| {
                                        app.native_sidebar.checks.mesh.removing = Some(id.clone());
                                        cx.notify();
                                    },
                                )),
                            )
                        }),
                );
            if member.doubled {
                let by: Vec<_> = member.added_by.iter().map(|id| name_of(id)).collect();
                let by = by
                    .iter()
                    .filter(|n| !n.is_empty())
                    .cloned()
                    .collect::<Vec<_>>();
                row = row.child(note(format!(
                    "Two computers in your mesh say they are {name}, so agents use neither.{} Remove the one you don’t know.",
                    if by.is_empty() {
                        String::new()
                    } else {
                        format!(" This one was added by {}.", names(&by))
                    }
                )));
            }
            if panel.removing.as_ref() == Some(&id) {
                row = row.child(muted(removal_question(shown, member, me))).child(
                    h_flex()
                        .gap(px(8.))
                        .child(press(
                            if me { "Leave" } else { "Remove" },
                            Look::Danger,
                            Operation::Remove(id.clone()),
                            cx,
                        ))
                        .child(button("Keep", 9640 + n, Look::Secondary, None).on_click(
                            cx.listener(|app, _, _, cx| {
                                app.native_sidebar.checks.mesh.removing = None;
                                cx.notify();
                            }),
                        )),
                );
            } else if member.off_by_itself && !me {
                row = row.child(muted(format!(
                    "Agent access was turned off on {name}. Turn it on there."
                )));
            } else if may_change {
                let id = id.clone();
                row = row.child(self.mesh_switch(
                    n,
                    format!("Agent access for {name}"),
                    on,
                    move |app, cx| app.mesh_action(Operation::Access(id.clone(), !on), cx),
                    cx,
                ));
            } else {
                row = row.child(muted(if on {
                    "Agent access is on"
                } else {
                    "Agent access is off"
                }));
            }
            if let Some(why) = agents_line(member, about, &my_name) {
                row = row.child(muted(why));
            }
            card = card.child(row);
        }
        let behind: Vec<_> = members
            .iter()
            .filter(|m| m.id != mine_id && shown.about(&m.id)["upToDate"] != true)
            .map(|m| m.member.end.name.clone())
            .collect();
        if !behind.is_empty() && members.len() > 1 {
            card = card.child(muted(format!(
                "Not heard about the latest change yet: {}. A removed computer can still reach a computer until it hears.",
                names(&behind)
            )));
        }
        if members.iter().any(|m| m.access != Access::On) {
            let older = if members.iter().any(|m| m.access == Access::Unset) {
                " Links you approved before the mesh keep working until you turn a computer off."
            } else {
                ""
            };
            card = card.child(muted(format!("Agents work between two computers when Agent access is on for both. It lets them read, message and start chats there, and gives no files, terminal or screen access.{older}")));
        }

        let wanted = shown.wanted();
        for item in &wanted {
            let old = candidates
                .iter()
                .any(|c| c.old_ghostex && item.server == c.server);
            let when = if old {
                "joins once you update Ghostex on it."
            } else {
                "joins when it connects."
            };
            card = card.child(
                h_flex()
                    .gap(px(10.))
                    .items_center()
                    .child(muted(format!("{} {when}", item.name)).flex_1())
                    .child(press(
                        "Cancel",
                        Look::Quiet,
                        Operation::Forget(item.server.clone()),
                        cx,
                    )),
            );
        }
        if let Some((new, on)) = &panel.adding {
            card = card.child(self.mesh_approval(new, *on, &members, &mut press, cx));
        } else if may_change {
            for (n, new) in candidates
                .into_iter()
                .filter(|new| !wanted.iter().any(|w| w.server == new.server))
                .enumerate()
            {
                let mut row = h_flex()
                    .id(("mesh-candidate", n))
                    .gap(px(10.))
                    .items_center()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(div().child(crate::app::screenshot_mode::masked_string(
                                new.name.clone(),
                            )))
                            .child(muted(if new.old_ghostex {
                                "Update Ghostex on it to add it"
                            } else {
                                "Not in your mesh"
                            })),
                    );
                if !new.old_ghostex {
                    row = row.child(
                        button("Add to mesh", 9700 + n, Look::Primary, None).on_click(cx.listener(
                            move |app, _, _, cx| {
                                let mesh = &mut app.native_sidebar.checks.mesh;
                                mesh.adding = Some((new.clone(), NEW_MEMBER_ACCESS_ON));
                                mesh.notice.clear();
                                cx.notify();
                            },
                        )),
                    );
                }
                card = card.child(row);
            }
        }
        for item in blocked {
            let name = text(item, "name");
            card = card.child(
                h_flex()
                    .gap(px(10.))
                    .items_center()
                    .child(
                        muted(match item["why"].as_str() {
                            Some("removed") => format!("{name} was removed. Its agents stay off on every link to this computer."),
                            Some("off") => format!("Agent access with {name} was off when it or this computer left the mesh, so it stays off on every link."),
                            _ => format!("{name}’s saved connection was removed here, so the mesh link between it and this computer is off."),
                        })
                        .flex_1(),
                    )
                    .child(press(
                        "Allow again",
                        Look::Quiet,
                        Operation::Local(json!({"action":"allowAgain","server":item["serverId"]})),
                        cx,
                    )),
            );
        }
        if members.len() > 1 && may_change {
            let open = panel.advanced;
            card = card.child(
                h_flex().child(
                    button(
                        "Advanced",
                        9499,
                        Look::Quiet,
                        Some(if open {
                            "titlebar/chevron-up.svg"
                        } else {
                            "titlebar/chevron-down.svg"
                        }),
                    )
                    .aria_expanded(open)
                    .on_click(cx.listener(|app, _, _, cx| {
                        let mesh = &mut app.native_sidebar.checks.mesh;
                        mesh.advanced = !mesh.advanced;
                        cx.notify();
                    })),
                ),
            );
            if open {
                card = card.child(muted(format!("Mesh hub: {hub_name}. When two computers can’t connect directly, it passes their encrypted traffic on and can’t read it. Pick one that is usually on.")));
                for member in members.iter().filter(|m| m.id != hub) {
                    card = card.child(
                        h_flex()
                            .gap(px(10.))
                            .items_center()
                            .child(muted(member.member.end.name.clone()).flex_1())
                            .child(press(
                                "Make it the hub",
                                Look::Secondary,
                                Operation::Hub(member.id.clone()),
                                cx,
                            )),
                    );
                }
            }
        }
        card.into_any_element()
    }

    /// The one approval: who it will reach, and whether agents may use it.
    fn mesh_approval(
        &self,
        new: &Candidate,
        on: bool,
        members: &[&Listed],
        press: &mut impl FnMut(
            &'static str,
            Look,
            Operation,
            &mut Context<Self>,
        ) -> gpui::Stateful<gpui::Div>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let first = members.is_empty();
        let others = if first {
            "this computer".to_owned()
        } else {
            let all: Vec<_> = members.iter().map(|m| m.member.end.name.clone()).collect();
            names(&all)
        };
        v_flex()
            .id("mesh-approval")
            .gap(px(10.))
            .rounded(px(12.))
            .border_1()
            .border_color(titlebar_active_text_color().opacity(0.3))
            .p(px(14.))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(crate::app::screenshot_mode::masked_string(format!(
                        "Add {} to your mesh?",
                        new.name
                    ))),
            )
            .child(muted(format!(
                "You add it once. It gets a link of its own with {others}, and with every computer you add later."
            )))
            .when(new.target.is_none(), |card| {
                card.child(muted("It isn’t connected now, so it joins the next time it connects."))
            })
            .child(self.mesh_switch(
                499,
                if first {
                    "Let agents on both read, message and start chats on the other".into()
                } else {
                    "Let agents read, message and start chats on it, and its agents on the others"
                        .to_owned()
                },
                on,
                move |app, cx| {
                    if let Some((_, on)) = &mut app.native_sidebar.checks.mesh.adding {
                        *on = !*on;
                    }
                    cx.notify();
                },
                cx,
            ))
            .child(muted("Tailscale is needed on each computer. Any computer in the mesh with Ghostex open can add or remove others."))
            .when(!self.native_sidebar.checks.mesh.notice.is_empty(), |card| {
                card.child(note(self.native_sidebar.checks.mesh.notice.clone()))
            })
            .child(
                h_flex()
                    .gap(px(8.))
                    .child(press(
                        // The first time it can wait on that computer's own SSH login.
                        if self.native_sidebar.checks.mesh.busy {
                            "Adding…"
                        } else {
                            "Add to mesh"
                        },
                        Look::Primary,
                        Operation::Add(new.clone(), on),
                        cx,
                    ))
                    .child(button("Cancel", 9498, Look::Secondary, None).on_click(cx.listener(
                        |app, _, _, cx| {
                            app.native_sidebar.checks.mesh.adding = None;
                            cx.notify();
                        },
                    ))),
            )
            .into_any_element()
    }
}
