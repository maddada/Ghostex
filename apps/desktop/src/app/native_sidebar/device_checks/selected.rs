//! Below the graph: the selected computer card with inline connection switches (W593, Q1833–Q1835),
//! or the clean pair card when the user drags one computer onto another or clicks an arrow.
use super::*;
#[cfg(not(ghostex_web))]
use crate::app::window::native_modal_kit::stopping_press;
use crate::app::window::native_modal_kit::{
    RowSwitchA11y, RowToggle, SwitchOff, SwitchRowExt as _, SwitchShape, bind_press, draw_switch,
    switch_row_wash,
};

impl GhostexGpuiApp {
    /// Quiet one-line hint right under the graph (replaces "Review missing connections" and
    /// "Display options", W593 Q1833 / Q1835).
    pub(super) fn graph_tools(&self, c: &Checks, _cx: &mut Context<Self>) -> AnyElement {
        let pc = computers(c);
        if pc.len() < 2 {
            return div().into_any_element();
        }
        muted("Drag any computer onto another to connect, or click one to manage its links.")
            .into_any_element()
    }

    /// Below the graph: either a focused pair card (from drag-and-drop or arrow click) or the
    /// selected computer card with inline connections to every other computer.
    pub(super) fn mesh_panel(
        &self,
        c: &Checks,
        caption: Option<String>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let pc = computers(c);
        let ink = titlebar_active_text_color();
        let quiet = ink.opacity(0.72);
        let border = titlebar_popup_menu_border_color();
        let mut panel = v_flex()
            .w_full()
            .flex_none()
            .gap(px(12.))
            .rounded(px(12.))
            .border_1()
            .border_color(border)
            .bg(card_fill())
            .p(px(16.));

        if let Some((a, b)) = &c.pair
            && let (Some(first), Some(second)) = (
                pc.iter().find(|m| &m.id == a),
                pc.iter().find(|m| &m.id == b),
            )
        {
            return self.render_pair_card(panel, c, first, second, cx);
        }

        let Some(selected) = selected_computer(c, &pc) else {
            return panel
                .child(muted(
                    "This device isn't saved on this computer. Manage incoming devices in Pairing & access.",
                ))
                .into_any_element();
        };

        let id = selected.id.clone();
        let name = selected.name.clone();
        let row = direct_row(c, &id);
        let paused = is_local_machine_paused(&id);
        let (status, color) = if local_id(&id) {
            ("This computer", quiet)
        } else if paused {
            ("Paused", quiet)
        } else if let Some(row) = row {
            state_label(row, c.stale)
        } else {
            ("Not checked yet", quiet)
        };
        let icon = self
            .sidebar_machine_icon_asset(&id)
            .or_else(|| {
                if local_id(&id) {
                    crate::app::gx_chat::session_directory::this_computer_icon()
                } else {
                    None
                }
            })
            .unwrap_or("titlebar/device-desktop.svg");

        // Header row: icon + name + plain status pill
        panel = panel.child(
            h_flex()
                .gap(px(12.))
                .items_center()
                .child(titlebar_svg_icon(icon, 22., ink))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap(px(2.))
                        .child(
                            h_flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(10.))
                                .child(
                                    div()
                                        .text_size(px(16.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(name.clone()),
                                )
                                .child(
                                    h_flex()
                                        .items_center()
                                        .gap(px(6.))
                                        .text_size(px(13.))
                                        .text_color(color)
                                        .child(div().size(px(7.)).rounded_full().bg(color))
                                        .child(crate::app::screenshot_mode::masked_string(status)),
                                ),
                        )
                        .when_some(caption, |col, caption| col.child(muted(caption))),
                ),
        );

        if local_id(&id) {
            panel = panel
                .child(muted(if pc.len() >= 2 {
                    "Choose which computers can connect with this one below, or add a phone or computer."
                } else {
                    "Connect a phone or add another computer to work across devices."
                }))
                .child(
                    h_flex()
                        .flex_wrap()
                        .gap(px(8.))
                        .child(button("Connect a phone", 0, Look::Primary, None).on_click(
                            cx.listener(|app, _, _, cx| {
                                app.open_app_modal_from_bridge(
                                    json!({"type":"open","modal":"remoteSetup","device":"phone"}),
                                    cx,
                                );
                            }),
                        ))
                        .child(button("Connect a computer", 0, Look::Secondary, None).on_click(
                            cx.listener(|app, _, _, cx| {
                                app.open_app_modal_from_bridge(
                                    json!({"type":"open","modal":"remoteSetup","device":"computer"}),
                                    cx,
                                );
                            }),
                        ))
                        .child(button("Pairing & access", 0, Look::Quiet, None).on_click(
                            cx.listener(|app, _, _, cx| app.show_controls("easyConnect", cx)),
                        )),
                );
            if pc.len() >= 2 {
                panel = panel.child(self.connections_list(c, selected, &pc, cx));
            }
            return panel.into_any_element();
        }

        if self.is_this_computer(&id) {
            return panel
                .child(muted(
                    "This saved entry points to this computer. It can't be removed here.",
                ))
                .into_any_element();
        }

        // Plain-English state summary — zero "Return direction unverified" or check jargon.
        let hint = if c.busy {
            "Checking connection status…"
        } else if paused {
            "This computer is paused. Turn its connection back on below to reconnect."
        } else if c.stale {
            "Status needs a quick refresh to confirm the latest state."
        } else {
            match row.and_then(|r| r["state"].as_str()) {
                Some("live") => "Connected and ready for chats and terminals.",
                Some("failed") => {
                    "Couldn't reach this computer. Check that it's awake and online, then try again."
                }
                Some("off") => "This computer is paused in Saved computers.",
                Some("waiting") => "Waiting for approval to finish connecting.",
                _ => "Connection status hasn't been checked yet.",
            }
        };
        panel = panel.child(muted(hint));

        if c.screen_help.as_deref() == Some(&id) {
            let mut steps = v_flex()
                .gap(px(6.))
                .p(px(12.))
                .rounded(px(9.))
                .bg(titlebar_active_segment_color());
            #[cfg(ghostex_web)]
            {
                steps = steps.child(muted(
                    "This browser cannot control the screen. Use the desktop app or a paired phone.",
                ));
            }
            steps = steps
                .child(muted(format!(
                    "1   On {name}, open Settings → Devices → Remote screen and turn on Allow remote screen."
                )))
                .child(muted(format!(
                    "2   Here, select {name} → Open screen (or on your phone, open Settings → Connection → {name} → Open screen)."
                )))
                .child(muted(format!(
                    "3   On {name}, approve screen sharing if asked. Stop sharing there when done."
                )));
            panel = panel.child(steps);
        }

        let screen = id.clone();
        let edit = id.clone();
        let forget = id.clone();
        let screen_ready = self.remote_screen_open_available(&id);
        let can_turn_on = self.remote_screen_can_turn_on(&id);
        if let Some(hint) =
            crate::app::remote_screen_state::remote_screen_permission_hint(&id, &name)
        {
            panel = panel.child(muted(hint));
        }
        if can_turn_on {
            panel = panel.child(muted(format!(
                "Remote screen is off on {name}. Turn it on from here; agent screen control stays off."
            )));
        }
        #[cfg(not(ghostex_web))]
        let turning_on = self.remote_screen_turning_on(&id);
        #[cfg(ghostex_web)]
        let turning_on = false;
        let turn_on = id.clone();

        panel = panel.child(
            h_flex()
                .w_full()
                .flex_wrap()
                .items_center()
                .gap(px(8.))
                .when(can_turn_on, |row| {
                    row.child(
                        button(
                            if turning_on {
                                "Turning on…"
                            } else {
                                "Turn on Remote screen"
                            },
                            0,
                            Look::Primary,
                            None,
                        )
                        .on_click(cx.listener(move |app, _, _, cx| {
                            #[cfg(not(ghostex_web))]
                            app.remote_screen_turn_on(turn_on.clone(), cx);
                            #[cfg(ghostex_web)]
                            let _ = (app, &turn_on, cx);
                        })),
                    )
                })
                .when(!can_turn_on, |row| {
                    row.child(
                        button("Open screen", 0, Look::Primary, None)
                            .aria_description(if screen_ready {
                                "Remote screen is on. The owner may need to approve."
                            } else {
                                "Shows the setup and approval steps."
                            })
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
                })
                .child(
                    action("Edit", 0)
                        .aria_label(format!("Edit {name}"))
                        .on_click(
                            cx.listener(move |app, _, _, cx| app.edit_remote_computer(&edit, cx)),
                        ),
                )
                .child(
                    button(
                        if c.busy { "Checking…" } else { "Check now" },
                        0,
                        Look::Quiet,
                        Some("titlebar/refresh.svg"),
                    )
                    .when(!c.busy && c.running.is_none(), |btn| {
                        btn.on_click(
                            cx.listener(|app, _, _, cx| app.request_device_checks(true, cx)),
                        )
                    })
                    .when(c.busy || c.running.is_some(), |btn| {
                        btn.opacity(0.6).cursor_default()
                    }),
                )
                .child(div().flex_1())
                .child(
                    button("Remove…", 0, Look::Danger, Some("titlebar/trash.svg"))
                        .aria_label(format!("Remove {name}"))
                        .on_click(
                            cx.listener(move |app, _, _, cx| {
                                app.review_remote_removal(&forget, cx)
                            }),
                        ),
                ),
        );

        if pc.len() >= 2 {
            panel = panel.child(self.connections_list(c, selected, &pc, cx));
        }

        panel.into_any_element()
    }

    /// Clean focused card when the user drags one computer onto another or clicks an arrow.
    fn render_pair_card(
        &self,
        mut panel: gpui::Div,
        c: &Checks,
        first: &Computer,
        second: &Computer,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ab = known_direction_state(c, &first.id, &second.id);
        let ba = known_direction_state(c, &second.id, &first.id);
        let both_connected = ab == DirectionState::Connected && ba == DirectionState::Connected;
        let can_link = self.can_link_pair(&first.id, &second.id);
        let job = c
            .link
            .as_ref()
            .filter(|job| link_pair::is_pair(job, &first.id, &second.id));
        let running = job.is_some_and(|job| !job.failed && !job.done);
        let other_job = c
            .link
            .as_ref()
            .filter(|j| !link_pair::is_pair(j, &first.id, &second.id) && !j.failed && !j.done);
        let add_ab = ab == DirectionState::NotConnected;
        let add_ba = ba == DirectionState::NotConnected;
        let needs_check = matches!(
            ab,
            DirectionState::NotChecked | DirectionState::SavedUnchecked | DirectionState::Failed
        ) || matches!(
            ba,
            DirectionState::NotChecked | DirectionState::SavedUnchecked | DirectionState::Failed
        );
        let ink = titlebar_active_text_color();
        let (pill, pill_color) = if running {
            ("Connecting…", ink.opacity(0.75))
        } else if both_connected {
            ("Connected both ways", channel_color(true))
        } else if ab == DirectionState::Failed || ba == DirectionState::Failed {
            ("Can't reach", channel_color(false))
        } else if ab == DirectionState::Paused || ba == DirectionState::Paused {
            ("Paused", ink.opacity(0.72))
        } else if ab == DirectionState::Waiting || ba == DirectionState::Waiting {
            ("Waiting for approval", ink.opacity(0.75))
        } else if ab == DirectionState::Connected || ba == DirectionState::Connected {
            ("One-way", ink.opacity(0.75))
        } else if ab == DirectionState::NotConnected && ba == DirectionState::NotConnected {
            ("Not connected", ink.opacity(0.72))
        } else {
            ("Not checked yet", ink.opacity(0.72))
        };

        panel = panel
            .child(
                h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(10.))
                    .child(
                        div()
                            .text_size(px(16.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(format!("{} ↔ {}", first.name, second.name)),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .gap(px(6.))
                            .text_size(px(13.))
                            .text_color(pill_color)
                            .child(div().size(px(7.)).rounded_full().bg(pill_color))
                            .child(pill),
                    ),
            )
            .child(muted(direction_label(c, first, second)))
            .child(muted(direction_label(c, second, first)));

        if let Some(job) = job {
            panel = panel.child(if job.failed {
                div()
                    .text_size(px(13.))
                    .text_color(channel_color(false))
                    .child(crate::app::screenshot_mode::masked_string(job.line.clone()))
            } else if job.done {
                div()
                    .text_size(px(13.))
                    .text_color(channel_color(true))
                    .child(crate::app::screenshot_mode::masked_string(job.line.clone()))
            } else {
                muted(job.line.clone())
            });
        } else if let Some(other) = other_job {
            panel = panel.child(muted(format!(
                "Still connecting {}. Connect these two once that is done.",
                other.names
            )));
        } else if both_connected {
            panel = panel.child(muted(
                "Both computers can open each other's chats and terminals. Remote screen is separate.",
            ));
        } else if !add_ab && !add_ba {
            panel = panel.child(muted(
                if ab == DirectionState::Paused || ba == DirectionState::Paused {
                    "One direction is paused. Turn it back on in that computer's card to reconnect."
                } else if needs_check {
                    "Run Check now to confirm both directions before making changes."
                } else {
                    "Waiting for approval to finish connecting."
                },
            ));
        } else if !can_link {
            let offline: Vec<&str> = [first, second]
                .into_iter()
                .filter(|m| self.link_pair_target(&m.id).is_none())
                .map(|m| m.name.as_str())
                .collect();
            let line = match offline.as_slice() {
                [one] => format!(
                    "Reconnect {one} first, then you can connect {} and {} from here.",
                    first.name, second.name
                ),
                _ => format!(
                    "Reconnect {} and {} first, then you can connect them from here.",
                    first.name, second.name
                ),
            };
            panel = panel.child(muted(line));
        } else {
            panel = panel.child(muted(format!(
                "Connect {} and {} headlessly from here with no approval popups when this computer manages both.",
                first.name, second.name
            )));
        }

        let mut actions = h_flex().flex_wrap().items_center().gap(px(8.));
        if !running && other_job.is_none() && !both_connected && (add_ab || add_ba) && can_link {
            let a = first.clone();
            let b = second.clone();
            actions = actions.child(
                button(
                    if job.is_some_and(|j| j.failed) {
                        "Try again"
                    } else {
                        "Connect both ways"
                    },
                    1,
                    Look::Primary,
                    None,
                )
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.start_link_pair_directions(
                        (a.id.clone(), b.id.clone()),
                        a.clone(),
                        b.clone(),
                        add_ab,
                        add_ba,
                        cx,
                    );
                })),
            );
        }
        if !running && needs_check {
            actions = actions.child(
                button(
                    if c.busy { "Checking…" } else { "Check now" },
                    2,
                    Look::Secondary,
                    Some("titlebar/refresh.svg"),
                )
                .when(!c.busy && c.running.is_none(), |btn| {
                    btn.on_click(cx.listener(|app, _, _, cx| app.request_device_checks(true, cx)))
                })
                .when(c.busy || c.running.is_some(), |btn| {
                    btn.opacity(0.6).cursor_default()
                }),
            );
        }
        actions = actions.child(button("Back", 0, Look::Quiet, None).on_click(cx.listener(
            |app, _, _, cx| {
                app.native_sidebar.checks.pair = None;
                cx.notify();
            },
        )));

        panel.child(actions).into_any_element()
    }

    /// Inline "Connections with other computers" rows inside the Selected Device Card (W593, Q1833–Q1835).
    fn connections_list(
        &self,
        c: &Checks,
        selected: &Computer,
        pc: &[Computer],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ink = titlebar_active_text_color();
        let border = titlebar_popup_menu_border_color();
        let light = chrome_uses_light_appearance();
        let wash = switch_row_wash(gpui::Rgba::from(ink));
        let switch_off = SwitchOff {
            track: gpui::Rgba::from(ink.opacity(0.16)),
            edge: Some(gpui::Rgba::from(border)),
            thumb: gpui::Rgba::from(card_fill()),
        };

        let mut list = v_flex()
            .w_full()
            .pt(px(12.))
            .border_t_1()
            .border_color(border)
            .gap(px(6.))
            .child(
                div()
                    .text_size(px(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(ink.opacity(0.65))
                    .child("Connections with other computers"),
            );

        for (idx, other) in pc.iter().enumerate() {
            if other.id == selected.id {
                continue;
            }
            let ab = known_direction_state(c, &selected.id, &other.id);
            let ba = known_direction_state(c, &other.id, &selected.id);
            let job = c
                .link
                .as_ref()
                .filter(|job| link_pair::is_pair(job, &selected.id, &other.id));
            let running = job.is_some_and(|j| !j.failed && !j.done);
            let other_running = c.link.as_ref().is_some_and(|j| {
                !link_pair::is_pair(j, &selected.id, &other.id) && !j.failed && !j.done
            });
            let can_link = self.can_link_pair(&selected.id, &other.id);
            let remote_if_local = if local_id(&selected.id) {
                Some(other.id.clone())
            } else if local_id(&other.id) {
                Some(selected.id.clone())
            } else {
                None
            };
            let local_paused = remote_if_local
                .as_deref()
                .is_some_and(is_local_machine_paused);
            let ab_live = ab == DirectionState::Connected;
            let ba_live = ba == DirectionState::Connected;
            let either_failed = ab == DirectionState::Failed || ba == DirectionState::Failed;
            let both_live = ab_live && ba_live && !local_paused;
            let needs_check = matches!(
                ab,
                DirectionState::NotChecked | DirectionState::SavedUnchecked
            ) || matches!(
                ba,
                DirectionState::NotChecked | DirectionState::SavedUnchecked
            );

            let (subtitle, sub_color) = if let Some(job) = job {
                let color = if job.failed {
                    channel_color(false)
                } else if job.done {
                    channel_color(true)
                } else {
                    ink.opacity(0.72)
                };
                (job.line.clone(), color)
            } else if local_paused {
                (
                    "Paused · turn on to reconnect".to_string(),
                    ink.opacity(0.68),
                )
            } else if both_live {
                ("Connected both ways".to_string(), channel_color(true))
            } else if either_failed {
                (
                    if ab_live || ba_live {
                        "One-way · return can't reach".to_string()
                    } else {
                        "Can't reach".to_string()
                    },
                    channel_color(false),
                )
            } else if ab == DirectionState::Paused || ba == DirectionState::Paused {
                ("Paused".to_string(), ink.opacity(0.68))
            } else if ab == DirectionState::Waiting || ba == DirectionState::Waiting {
                ("Waiting for approval".to_string(), ink.opacity(0.72))
            } else if ab_live && ba == DirectionState::NotChecked {
                (
                    format!(
                        "One-way · {} can open {} · return not checked yet",
                        selected.name, other.name
                    ),
                    ink.opacity(0.72),
                )
            } else if ba_live && ab == DirectionState::NotChecked {
                (
                    format!(
                        "One-way · {} can open {} · outbound not checked yet",
                        other.name, selected.name
                    ),
                    ink.opacity(0.72),
                )
            } else if ab_live && !ba_live {
                (
                    format!("One-way · {} can open {}", selected.name, other.name),
                    ink.opacity(0.72),
                )
            } else if ba_live && !ab_live {
                (
                    format!("One-way · {} can open {}", other.name, selected.name),
                    ink.opacity(0.72),
                )
            } else if ab == DirectionState::SavedUnchecked || ba == DirectionState::SavedUnchecked {
                ("Saved · not checked yet".to_string(), ink.opacity(0.68))
            } else if ab == DirectionState::NotConnected && ba == DirectionState::NotConnected {
                ("Not connected".to_string(), ink.opacity(0.68))
            } else {
                ("Not checked yet".to_string(), ink.opacity(0.68))
            };

            let icon = self
                .sidebar_machine_icon_asset(&other.id)
                .or_else(|| {
                    if local_id(&other.id) {
                        crate::app::gx_chat::session_directory::this_computer_icon()
                    } else {
                        None
                    }
                })
                .unwrap_or("titlebar/device-desktop.svg");

            let label_block = h_flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .gap(px(10.))
                .child(titlebar_svg_icon(icon, 16., ink.opacity(0.85)))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap(px(1.))
                        .child(
                            div()
                                .text_size(px(13.5))
                                .font_weight(FontWeight::MEDIUM)
                                .truncate()
                                .child(other.name.clone()),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(sub_color)
                                .child(crate::app::screenshot_mode::masked_string(subtitle)),
                        ),
                );

            let sel_clone = selected.clone();
            let other_clone = other.clone();
            let add_ab = ab == DirectionState::NotConnected;
            let add_ba = ba == DirectionState::NotConnected;

            // Decide row interaction:
            // 1. Local pair (This computer <-> B) when locally paused (takes precedence over any
            //    failed return check) or connected both ways: row-wide switch on desktop (Edit on web).
            // 2. Confirmed unlinked pair (`NotConnected` both ways) when both are reachable: row-wide switch.
            // 3. One-way / unchecked / failed / remote-to-remote connected: direct crisp buttons!
            let row_el: AnyElement = if running {
                h_flex()
                    .w_full()
                    .items_center()
                    .gap(px(10.))
                    .px(px(10.))
                    .py(px(8.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(border.opacity(0.7))
                    .child(label_block)
                    .child(muted("Connecting…"))
                    .into_any_element()
            } else if let Some(remote_id) = remote_if_local.clone()
                && (local_paused || (both_live && !either_failed))
                && !job.is_some_and(|j| j.failed)
            {
                #[cfg(not(ghostex_web))]
                {
                    let is_on = !local_paused;
                    let a11y_label = format!("Connection with {}", other.name);
                    h_flex()
                        .id(("device-conn-switch", idx))
                        .w_full()
                        .items_center()
                        .gap(px(10.))
                        .px(px(10.))
                        .py(px(8.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(border.opacity(0.7))
                        .switch_row_press(
                            wash,
                            false,
                            RowToggle {
                                press: bind_press(cx, move |app: &mut Self, _, cx| {
                                    app.toggle_local_machine_paused(&remote_id, is_on, cx);
                                }),
                                switch: Some(RowSwitchA11y {
                                    label: a11y_label.into(),
                                    checked: is_on,
                                    accessibility_id: None,
                                }),
                            },
                        )
                        .child(label_block)
                        .child(draw_switch(
                            SwitchShape::REGULAR,
                            switch_off,
                            light,
                            is_on,
                            false,
                        ))
                        .into_any_element()
                }
                #[cfg(ghostex_web)]
                {
                    h_flex()
                        .w_full()
                        .items_center()
                        .gap(px(10.))
                        .px(px(10.))
                        .py(px(8.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(border.opacity(0.7))
                        .child(label_block)
                        .child(action("Edit", 500 + idx).on_click(cx.listener(
                            move |app, _, _, cx| app.edit_remote_computer(&remote_id, cx),
                        )))
                        .into_any_element()
                }
            } else if add_ab
                && add_ba
                && !either_failed
                && can_link
                && !other_running
                && !job.is_some_and(|j| j.failed)
            {
                let a11y_label = format!("Connect {} and {}", selected.name, other.name);
                h_flex()
                    .id(("device-conn-link-switch", idx))
                    .w_full()
                    .items_center()
                    .gap(px(10.))
                    .px(px(10.))
                    .py(px(8.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(border.opacity(0.7))
                    .switch_row_press(
                        wash,
                        false,
                        RowToggle {
                            press: bind_press(cx, move |app: &mut Self, _, cx| {
                                app.start_link_pair_directions(
                                    (sel_clone.id.clone(), other_clone.id.clone()),
                                    sel_clone.clone(),
                                    other_clone.clone(),
                                    true,
                                    true,
                                    cx,
                                );
                            }),
                            switch: Some(RowSwitchA11y {
                                label: a11y_label.into(),
                                checked: false,
                                accessibility_id: None,
                            }),
                        },
                    )
                    .child(label_block)
                    .child(draw_switch(
                        SwitchShape::REGULAR,
                        switch_off,
                        light,
                        false,
                        false,
                    ))
                    .into_any_element()
            } else {
                let mut right = h_flex().flex_none().items_center().gap(px(6.));
                if both_live {
                    right = right.child(
                        h_flex()
                            .items_center()
                            .gap(px(5.))
                            .px(px(8.))
                            .py(px(3.))
                            .rounded_full()
                            .bg(channel_color(true).opacity(0.14))
                            .text_size(px(12.))
                            .text_color(channel_color(true))
                            .child(titlebar_svg_icon(
                                "titlebar/check.svg",
                                13.,
                                channel_color(true),
                            ))
                            .child("Both ways"),
                    );
                } else if either_failed {
                    right = right.child(button("Retry", 200 + idx, Look::Secondary, None).when(
                        !c.busy && c.running.is_none(),
                        |btn| {
                            btn.on_click(cx.listener(|app, _, _, cx| {
                                cx.stop_propagation();
                                app.request_device_checks(true, cx);
                            }))
                        },
                    ));
                } else {
                    if needs_check && !c.busy && c.running.is_none() {
                        right = right.child(
                            button("Check now", 300 + idx, Look::Quiet, None).on_click(
                                cx.listener(|app, _, _, cx| {
                                    cx.stop_propagation();
                                    app.request_device_checks(true, cx);
                                }),
                            ),
                        );
                    }
                    if (add_ab || add_ba) && can_link && !other_running {
                        let btn_label = if job.is_some_and(|j| j.failed) {
                            "Try again"
                        } else {
                            "Connect both ways"
                        };
                        right = right.child(
                            button(btn_label, 400 + idx, Look::Primary, None).on_click(
                                cx.listener(move |app, _, _, cx| {
                                    cx.stop_propagation();
                                    app.start_link_pair_directions(
                                        (sel_clone.id.clone(), other_clone.id.clone()),
                                        sel_clone.clone(),
                                        other_clone.clone(),
                                        add_ab,
                                        add_ba,
                                        cx,
                                    );
                                }),
                            ),
                        );
                    } else if (add_ab || add_ba) && !can_link {
                        let paused_name = if is_local_machine_paused(&other.id) {
                            Some(other.name.as_str())
                        } else if is_local_machine_paused(&selected.id) {
                            Some(selected.name.as_str())
                        } else {
                            None
                        };
                        if let Some(name) = paused_name {
                            right = right.child(muted(format!("Resume {name} first")));
                        } else if !needs_check {
                            let offline = if self.link_pair_target(&other.id).is_none() {
                                &other.name
                            } else {
                                &selected.name
                            };
                            right = right.child(muted(format!("Reconnect {offline} first")));
                        }
                    }
                }
                if !both_live && let Some(remote_id) = remote_if_local.clone() {
                    #[cfg(not(ghostex_web))]
                    {
                        let is_on = !local_paused;
                        let a11y_label = format!("Connection with {}", other.name);
                        right = right.child(
                            h_flex()
                                .id(("device-conn-local-switch", idx))
                                .rounded_full()
                                .p(px(2.))
                                .switch_row_press(
                                    wash,
                                    false,
                                    RowToggle {
                                        press: stopping_press(bind_press(
                                            cx,
                                            move |app: &mut Self, _, cx| {
                                                app.toggle_local_machine_paused(
                                                    &remote_id, is_on, cx,
                                                );
                                            },
                                        )),
                                        switch: Some(RowSwitchA11y {
                                            label: a11y_label.into(),
                                            checked: is_on,
                                            accessibility_id: None,
                                        }),
                                    },
                                )
                                .child(draw_switch(
                                    SwitchShape::REGULAR,
                                    switch_off,
                                    light,
                                    is_on,
                                    false,
                                )),
                        );
                    }
                    #[cfg(ghostex_web)]
                    {
                        right = right.child(action("Edit", 600 + idx).on_click(cx.listener(
                            move |app, _, _, cx| app.edit_remote_computer(&remote_id, cx),
                        )));
                    }
                }
                h_flex()
                    .w_full()
                    .items_center()
                    .gap(px(10.))
                    .px(px(10.))
                    .py(px(8.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(border.opacity(0.7))
                    .child(label_block)
                    .child(right)
                    .into_any_element()
            };

            list = list.child(row_el);
        }

        list.into_any_element()
    }
}
