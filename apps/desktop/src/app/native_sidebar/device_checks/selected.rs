//! Under the list: the connections of the computer chosen in the map, each with its switch (W593,
//! Q1833–Q1835), or the pair after one computer is dropped onto another or an arrow is clicked.
use super::menu::{MenuRow, item};
use super::*;
#[cfg(not(ghostex_web))]
use crate::app::window::native_modal_kit::stopping_press;
use crate::app::window::native_modal_kit::{
    RowSwitchA11y, RowToggle, SwitchOff, SwitchRowExt as _, SwitchShape, bind_press, draw_switch,
    switch_row_wash,
};

impl GhostexGpuiApp {
    /// The card under the list, while a computer or a pair is chosen.
    pub(super) fn connections_card(
        &self,
        c: &Checks,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if c.expanded.is_none() && c.pair.is_none() {
            return None;
        }
        let pc = computers(c);
        let panel = v_flex()
            .id("device-connections")
            .w_full()
            .flex_none()
            .rounded(px(12.))
            .border_1()
            .border_color(titlebar_popup_menu_border_color())
            .bg(card_fill())
            .px(px(20.));
        if let Some((a, b)) = &c.pair
            && let (Some(first), Some(second)) = (
                pc.iter().find(|m| &m.id == a),
                pc.iter().find(|m| &m.id == b),
            )
        {
            return Some(self.render_pair_card(panel, c, first, second, cx));
        }
        let Some(selected) = selected_computer(c, &pc) else {
            return Some(
                panel
                    .child(self.card_title("Not saved on this computer".into(), None, cx))
                    .child(card_line(muted(
                        "This one is known only to another of your computers.",
                    )))
                    .into_any_element(),
            );
        };

        let (id, name) = (selected.id.as_str(), selected.name.as_str());
        let this = self.is_this_computer(id);
        let edit = (!this).then(|| {
            let id = id.to_owned();
            h_flex()
                .gap(px(8.))
                .items_center()
                .child(self.saved_computer_menu(c, &id, name, cx))
                .child(
                    action("Settings", 0)
                        .aria_label(format!("Settings of {name}"))
                        .on_click(
                            cx.listener(move |app, _, _, cx| app.edit_remote_computer(&id, cx)),
                        ),
                )
                .into_any_element()
        });
        let mut panel = panel.child(self.card_title(format!("{name}’s connections"), edit, cx));
        if !local_id(id) && this {
            return Some(
                panel
                    .child(card_line(muted("This saved entry is this computer.")))
                    .into_any_element(),
            );
        }
        if !this {
            let line = if is_local_machine_paused(id) {
                Some("Paused")
            } else if c.busy || c.stale {
                None
            } else {
                match direct_row(c, id).and_then(|r| r["state"].as_str()) {
                    Some("failed") => Some("Can’t reach it. Check that it’s awake and online."),
                    Some("waiting") => Some("Waiting for approval"),
                    _ => None,
                }
            };
            panel = panel
                .children(line.map(|line| card_line(muted(line))))
                .children(
                    crate::app::remote_screen_state::remote_screen_permission_hint(id, name)
                        .map(|hint| card_line(muted(hint))),
                );
            if c.screen_help.as_deref() == Some(id) {
                #[cfg(ghostex_web)]
                let steps =
                    "A browser can’t show the screen. Use the desktop app or a paired phone.";
                #[cfg(not(ghostex_web))]
                let steps = ghostex_i18n::tr_args(
                    "On {name}, open Settings › Devices and turn on “Show this screen on my other devices”. Then choose Open screen here again.",
                    &[("name", name)],
                );
                panel = panel.child(card_line(muted(steps)));
            }
        }
        if pc.len() < 2 {
            panel = panel.child(card_line(muted(
                "Connect a computer to see its connections here.",
            )));
        }
        Some(
            panel
                .child(self.connections_list(c, selected, &pc, cx))
                .into_any_element(),
        )
    }

    /// A card's title with its buttons and Done on the right edge.
    fn card_title(
        &self,
        title: String,
        actions: Option<AnyElement>,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        h_flex()
            .min_h(px(56.))
            .gap(px(16.))
            .items_center()
            .justify_between()
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(crate::app::screenshot_mode::masked_string(title)),
            )
            .child(
                h_flex()
                    .flex_none()
                    .gap(px(8.))
                    .items_center()
                    .children(actions)
                    .child(button("Done", 0, Look::Primary, None).on_click(cx.listener(
                        |app, _, _, cx| {
                            let c = &mut app.native_sidebar.checks;
                            c.expanded = None;
                            c.pair = None;
                            c.screen_help = None;
                            cx.notify();
                        },
                    ))),
            )
    }

    /// The ⋯ of a saved computer's connections. The list on the desktop has the same rows; the
    /// browser has no list.
    fn saved_computer_menu(
        &self,
        c: &Checks,
        id: &str,
        name: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut rows = self.computer_menu(id);
        if !c.busy && c.running.is_none() {
            rows.push(item("Check now", |app, _, cx| {
                app.request_device_checks(true, cx)
            }));
        }
        rows.push(MenuRow::Line);
        let forget = id.to_owned();
        rows.push(
            item("Remove…", move |app, _, cx| {
                app.review_remote_removal(&forget, cx)
            })
            .danger(),
        );
        // Beside a button it doesn't end on the card's edge.
        div()
            .mr(px(super::menu::ICON_INSET))
            .child(self.dots_menu("connections", format!("More for {name}"), rows, cx))
            .into_any_element()
    }

    /// Clean focused card when the user drags one computer onto another or clicks an arrow.
    fn render_pair_card(
        &self,
        mut panel: gpui::Stateful<gpui::Div>,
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
            .child(self.card_title(format!("{} ↔ {}", first.name, second.name), None, cx))
            .child(card_line(
                muted(pill).text_color(pill_color).text_size(px(13.)),
            ));
        // The two ways only when they differ.
        if ab != ba {
            panel = panel
                .child(card_line(muted(direction_label(c, first, second))))
                .child(card_line(muted(direction_label(c, second, first))));
        }

        if let Some(job) = job {
            panel = panel.child(card_line(if job.failed || job.done {
                muted(job.line.clone()).text_color(channel_color(job.done))
            } else {
                muted(job.line.clone())
            }));
        } else if let Some(other) = other_job {
            panel = panel.child(card_line(muted(format!(
                "Still connecting {}.",
                other.names
            ))));
        } else if (add_ab || add_ba) && !can_link {
            let offline: Vec<&str> = [first, second]
                .into_iter()
                .filter(|m| self.link_pair_target(&m.id).is_none())
                .map(|m| m.name.as_str())
                .collect();
            let first_do = match offline.as_slice() {
                [one] => format!("Reconnect {one} first."),
                _ => format!("Reconnect {} and {} first.", first.name, second.name),
            };
            panel = panel.child(card_line(muted(first_do)));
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
        panel
            .child(actions.pt(px(8.)).pb(px(20.)))
            .into_any_element()
    }

    /// One row for every other computer, with what the two can do.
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

        let mut list = v_flex().w_full();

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

            let label_block = name_and_status(&other.name, subtitle, sub_color, false);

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
                row_body(("device-conn", idx))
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
                    row_body(("device-conn-switch", idx))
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
                    row_body(("device-conn", idx))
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
                row_body(("device-conn-link-switch", idx))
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
                if either_failed {
                    right = right.child(button("Retry", 200 + idx, Look::Secondary, None).when(
                        !c.busy && c.running.is_none(),
                        |btn| {
                            btn.on_click(cx.listener(|app, _, _, cx| {
                                cx.stop_propagation();
                                app.request_device_checks(true, cx);
                            }))
                        },
                    ));
                } else if !both_live {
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
                                .mr(px(-2.))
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
                row_body(("device-conn", idx))
                    .child(label_block)
                    .child(right)
                    .into_any_element()
            };

            list = list.child(row_frame().child(row_el));
        }

        list.into_any_element()
    }
}

/// A line under a card's title.
fn card_line(line: gpui::Div) -> gpui::Div {
    line.pb(px(12.))
}
