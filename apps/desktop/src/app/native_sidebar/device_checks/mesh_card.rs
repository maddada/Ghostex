//! The "Your mesh" card on the Devices page.
use super::mesh::{Candidate, Operation};
use super::*;
use crate::app::window::native_modal_kit::{
    RowSwitchA11y, RowToggle, SwitchOff, SwitchRowExt as _, SwitchShape, bind_press, draw_switch,
    switch_row_wash,
};

/// How a member reads under its name.
fn state_line(member: &Value, hub_name: &str) -> String {
    if member["me"] == true {
        return "Online".into();
    }
    if member["online"] != true {
        return if member["lastHeardMs"].is_i64() {
            "Offline".into()
        } else {
            "Offline. It joins in when it connects.".into()
        };
    }
    if member["route"] == "hub" {
        format!("Online, through {hub_name}")
    } else {
        "Online, direct".into()
    }
}

/// What keeps agents from working with a computer whose switch is on.
fn agents_line(member: &Value, my_name: &str) -> Option<String> {
    match member["agents"].as_str()? {
        "vetoed" => Some(
            "Agent access for it is off in its saved connection or an approved pair on this computer.".into(),
        ),
        "checking" => Some("Checking the mesh before agents may use it…".into()),
        "unset" | "offHere" if member["access"] == "on" => {
            Some(format!("Turn on Agent access for {my_name} too."))
        }
        _ => None,
    }
}

impl GhostexGpuiApp {
    fn mesh_candidates(&self, c: &Checks, members: &[Value]) -> Vec<Candidate> {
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
            if members.iter().any(|m| m["serverId"] == json!(server))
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
        let Some(status) = &panel.status else {
            return div().into_any_element();
        };
        let mesh = &status["mesh"];
        let empty = vec![];
        let members = mesh["members"].as_array().unwrap_or(&empty);
        let candidates = self.mesh_candidates(c, members);
        let wanted = status["wanted"].as_array().unwrap_or(&empty);
        let blocked = status["blocked"].as_array().unwrap_or(&empty);
        let broken = status["broken"] == true;
        let was_removed = status["wasRemoved"] == true;
        if mesh.is_null() && candidates.is_empty() && blocked.is_empty() && !broken && !was_removed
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
        if !panel.notice.is_empty() {
            card = card.child(note(panel.notice.clone()));
        }
        if broken {
            return card
                .child(muted("The saved mesh on this computer can’t be read, so agents can’t use other computers. Start again, then add this computer to your mesh from another one."))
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
        let may_change = mesh.is_null()
            || panel.signer.as_ref().is_some_and(|key| {
                mesh["signers"]
                    .as_array()
                    .is_some_and(|keys| keys.iter().any(|k| k == key))
            });
        if !may_change && panel.signer.is_some() {
            card = card.child(muted("This computer can’t change the mesh. Use Settings › Devices on another computer in it."));
        }
        let name_of = |id: &Value| {
            members
                .iter()
                .find(|m| &m["serverId"] == id)
                .map(|m| text(m, "name").to_owned())
                .unwrap_or_default()
        };
        let hub_name = name_of(&mesh["hub"]);
        let my_name = name_of(&status["serverId"]);
        let hub_offline = members
            .iter()
            .any(|m| m["hub"] == true && m["online"] != true);
        if hub_offline && may_change && members.len() > 2 {
            card = card.child(
                note(format!("{hub_name} is the mesh hub and is offline. Computers that connect directly carry on."))
                    .child(h_flex().pt(px(8.)).child(press(
                        "Make this computer the hub",
                        Look::Secondary,
                        Operation::Hub(text(status, "serverId").to_owned()),
                        cx,
                    ))),
            );
        }
        for (n, member) in members.iter().enumerate() {
            let server = text(member, "serverId").to_owned();
            let name = text(member, "name").to_owned();
            let me = member["me"] == true;
            let on = member["access"] == "on";
            let mut tags = vec![];
            if me {
                tags.push("This computer");
            }
            if member["hub"] == true && members.len() > 1 {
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
                                .child(muted(state_line(member, &hub_name))),
                        )
                        .when(may_change, |row| {
                            let id = server.clone();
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
            if panel.removing.as_ref() == Some(&server) {
                let what = if me {
                    "Leave the mesh? The other computers cut this one off, and it needs a new approval to come back.".to_owned()
                } else {
                    format!(
                        "Remove {name}? Every computer in the mesh cuts it off, on older agent links too. Computers that are off do it when they wake. Its SSH and saved connections stay: remove those in Saved computers."
                    )
                };
                row = row.child(muted(what)).child(
                    h_flex()
                        .gap(px(8.))
                        .child(press(
                            if me { "Leave" } else { "Remove" },
                            Look::Danger,
                            Operation::Remove(server.clone()),
                            cx,
                        ))
                        .child(button("Keep", 9640 + n, Look::Secondary, None).on_click(
                            cx.listener(|app, _, _, cx| {
                                app.native_sidebar.checks.mesh.removing = None;
                                cx.notify();
                            }),
                        )),
                );
            } else if may_change {
                let id = server.clone();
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
            if let Some(why) = agents_line(member, &my_name) {
                row = row.child(muted(why));
            }
            card = card.child(row);
        }
        let behind: Vec<_> = members
            .iter()
            .filter(|m| m["upToDate"] != true)
            .map(|m| text(m, "name").to_owned())
            .collect();
        if !behind.is_empty() && members.len() > 1 {
            card = card.child(muted(format!(
                "Not heard about the latest change yet: {}. A removed computer can still reach a computer until it hears.",
                behind.join(", ")
            )));
        }
        if !members.is_empty() && members.iter().any(|m| m["access"] != "on") {
            card = card.child(muted("Agents work between two computers when Agent access is on for both. It lets them read, message and start chats there, and gives no files, terminal or screen access."));
        }

        for item in wanted {
            let old = candidates
                .iter()
                .any(|c| c.old_ghostex && item["serverId"] == json!(c.server));
            let when = if old {
                "joins once you update Ghostex on it."
            } else {
                "joins when it connects."
            };
            card = card.child(
                h_flex()
                    .gap(px(10.))
                    .items_center()
                    .child(muted(format!("{} {when}", text(item, "name"))).flex_1())
                    .child(press(
                        "Cancel",
                        Look::Quiet,
                        Operation::Local(json!({"action":"unwant","server":item["serverId"]})),
                        cx,
                    )),
            );
        }
        if let Some((new, on)) = &panel.adding {
            card = card.child(self.mesh_approval(new, *on, mesh, &my_name, &mut press, cx));
        } else if may_change {
            for (n, new) in candidates
                .into_iter()
                .filter(|new| !wanted.iter().any(|w| w["serverId"] == json!(new.server)))
                .enumerate()
            {
                let start_on = status["newComputersOn"] == true;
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
                                mesh.adding = Some((new.clone(), start_on));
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
                        muted(if item["why"] == "removed" {
                            format!("{name} was removed. Its agents stay off on every link to this computer.")
                        } else {
                            format!("{name}’s saved connection was removed here, so the mesh link between it and this computer is off.")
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
                for member in members.iter().filter(|m| m["hub"] != true) {
                    card = card.child(
                        h_flex()
                            .gap(px(10.))
                            .items_center()
                            .child(muted(text(member, "name").to_owned()).flex_1())
                            .child(press(
                                "Make it the hub",
                                Look::Secondary,
                                Operation::Hub(text(member, "serverId").to_owned()),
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
        mesh: &Value,
        my_name: &str,
        press: &mut impl FnMut(
            &'static str,
            Look,
            Operation,
            &mut Context<Self>,
        ) -> gpui::Stateful<gpui::Div>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut others: Vec<String> = mesh["members"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|m| text(m, "name").to_owned())
            .collect();
        if others.is_empty() {
            others.push(if my_name.is_empty() {
                "this computer".into()
            } else {
                my_name.to_owned()
            });
        }
        let first = mesh.is_null();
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
                "This is the only approval. It gets a link of its own with {}, and with every computer you add later.",
                others.join(", ")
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
            .child(
                h_flex()
                    .gap(px(8.))
                    .child(press(
                        "Add to mesh",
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
