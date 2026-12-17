//! Two-picker "Connect two computers" bar above the Devices graph (W593, Q1835).
//! Lets the user pick any two computers and connect them headlessly in one click.
use super::*;

impl GhostexGpuiApp {
    /// Opens or closes the Connect devices bar, picking a sensible default pair when opened.
    pub(super) fn toggle_connect_picker(&mut self, cx: &mut Context<Self>) {
        let c = &mut self.native_sidebar.checks;
        if c.picker_open {
            c.picker_open = false;
            c.picker_menu = None;
            cx.notify();
            return;
        }
        let pc = computers(c);
        if pc.len() < 2 {
            return;
        }
        // Prefer the first pair that isn't already connected both ways (remote-to-remote first if 3+
        // computers so linking two remote computers from a 3rd is immediately one click away).
        let mut chosen: Option<(String, String)> = None;
        for (i, a) in pc.iter().enumerate() {
            for b in pc.iter().skip(i + 1) {
                if !local_id(&a.id)
                    && !local_id(&b.id)
                    && !matches!(
                        (
                            known_direction_state(c, &a.id, &b.id),
                            known_direction_state(c, &b.id, &a.id),
                        ),
                        (DirectionState::Connected, DirectionState::Connected)
                    )
                {
                    chosen = Some((a.id.clone(), b.id.clone()));
                    break;
                }
            }
            if chosen.is_some() {
                break;
            }
        }
        if chosen.is_none() {
            for (i, a) in pc.iter().enumerate() {
                for b in pc.iter().skip(i + 1) {
                    if !matches!(
                        (
                            known_direction_state(c, &a.id, &b.id),
                            known_direction_state(c, &b.id, &a.id),
                        ),
                        (DirectionState::Connected, DirectionState::Connected)
                    ) {
                        chosen = Some((a.id.clone(), b.id.clone()));
                        break;
                    }
                }
                if chosen.is_some() {
                    break;
                }
            }
        }
        let (from, to) = chosen.unwrap_or_else(|| (pc[0].id.clone(), pc[1].id.clone()));
        c.picker_open = true;
        c.picker_from = Some(from);
        c.picker_to = Some(to);
        c.picker_menu = None;
        cx.notify();
    }

    pub(super) fn connect_picker_bar(&self, c: &Checks, cx: &mut Context<Self>) -> AnyElement {
        let pc = computers(c);
        if pc.len() < 2 {
            return div().into_any_element();
        }
        let ink = titlebar_active_text_color();
        let border = titlebar_popup_menu_border_color();
        let from_id = c
            .picker_from
            .as_deref()
            .filter(|id| pc.iter().any(|m| m.id == *id))
            .unwrap_or(pc[0].id.as_str());
        let to_id = c
            .picker_to
            .as_deref()
            .filter(|id| *id != from_id && pc.iter().any(|m| m.id == *id))
            .or_else(|| pc.iter().find(|m| m.id != from_id).map(|m| m.id.as_str()))
            .unwrap_or(pc[1].id.as_str());
        let Some(from) = pc.iter().find(|m| m.id == from_id) else {
            return div().into_any_element();
        };
        let Some(to) = pc.iter().find(|m| m.id == to_id) else {
            return div().into_any_element();
        };
        let ab = known_direction_state(c, &from.id, &to.id);
        let ba = known_direction_state(c, &to.id, &from.id);
        let both_connected = ab.is_saved() && ba.is_saved() && ab != DirectionState::Failed && ba != DirectionState::Failed;
        let can_link = self.can_link_pair(&from.id, &to.id);
        let job = c
            .link
            .as_ref()
            .filter(|job| link_pair::is_pair(job, &from.id, &to.id));
        let running = job.is_some_and(|job| !job.failed && !job.done);
        let other_running = c
            .link
            .as_ref()
            .is_some_and(|j| !link_pair::is_pair(j, &from.id, &to.id) && !j.failed && !j.done);
        let (badge_text, badge_color) = if running {
            ("Connecting…", ink.opacity(0.75))
        } else if both_connected {
            ("Connected both ways", channel_color(true))
        } else if ab.is_saved() || ba.is_saved() {
            ("One-way", ink.opacity(0.75))
        } else {
            ("Not connected", ink.opacity(0.65))
        };

        let picker_btn = |slot: u8, name: String, active: bool| {
            let label = format!("{name}");
            h_flex()
                .id(("picker-slot", slot as usize))
                .role(gpui::Role::Button)
                .aria_label(if slot == 0 {
                    format!("First computer: {name}")
                } else {
                    format!("Second computer: {name}")
                })
                .aria_expanded(active)
                .focusable()
                .tab_stop(true)
                .cursor_pointer()
                .items_center()
                .gap(px(6.))
                .px(px(11.))
                .py(px(6.))
                .rounded(px(8.))
                .border_1()
                .border_color(if active { ink } else { border })
                .bg(card_fill())
                .hover(move |s| s.border_color(ink))
                .child(titlebar_svg_icon("titlebar/device-desktop.svg", 14., ink))
                .child(div().font_weight(FontWeight::MEDIUM).child(label))
                .child(titlebar_svg_icon(
                    if active {
                        "titlebar/chevron-up.svg"
                    } else {
                        "titlebar/chevron-down.svg"
                    },
                    13.,
                    ink.opacity(0.7),
                ))
                .on_click(cx.listener(move |app, _, _, cx| {
                    let c = &mut app.native_sidebar.checks;
                    c.picker_menu = if c.picker_menu == Some(slot) {
                        None
                    } else {
                        Some(slot)
                    };
                    cx.notify();
                }))
        };

        let from_clone = from.clone();
        let to_clone = to.clone();
        let add_ab = !ab.is_saved();
        let add_ba = !ba.is_saved();
        let action_disabled = running || other_running || both_connected || !can_link;
        let action_label = if running {
            "Connecting…"
        } else if both_connected {
            "Connected"
        } else if job.is_some_and(|j| j.failed) {
            "Try again"
        } else {
            "Connect both ways"
        };

        let mut card = v_flex()
            .id("connect-devices-picker")
            .w_full()
            .flex_none()
            .gap(px(10.))
            .rounded(px(12.))
            .border_1()
            .border_color(border)
            .bg(card_fill())
            .p(px(14.))
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Connect two computers"),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .gap(px(5.))
                            .text_size(px(12.))
                            .text_color(badge_color)
                            .child(div().size(px(6.)).rounded_full().bg(badge_color))
                            .child(badge_text),
                    )
                    .child(div().flex_1())
                    .child(
                        button("", 90, Look::Quiet, Some("titlebar/x.svg"))
                            .px(px(6.))
                            .aria_label("Close connect computers")
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.native_sidebar.checks.picker_open = false;
                                app.native_sidebar.checks.picker_menu = None;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.))
                    .child(picker_btn(0, from.name.clone(), c.picker_menu == Some(0)))
                    .child(titlebar_svg_icon(
                        "titlebar/switch-horizontal.svg",
                        15.,
                        ink.opacity(0.65),
                    ))
                    .child(picker_btn(1, to.name.clone(), c.picker_menu == Some(1)))
                    .child(div().flex_1())
                    .child(
                        button(action_label, 91, Look::Primary, None)
                            .when(!action_disabled, |btn| {
                                btn.on_click(cx.listener(move |app, _, _, cx| {
                                    app.native_sidebar.checks.picker_menu = None;
                                    app.start_link_pair_directions(
                                        (from_clone.id.clone(), to_clone.id.clone()),
                                        from_clone.clone(),
                                        to_clone.clone(),
                                        add_ab,
                                        add_ba,
                                        cx,
                                    );
                                }))
                            })
                            .when(action_disabled, |btn| btn.opacity(0.5).cursor_default()),
                    ),
            );

        if let Some(slot) = c.picker_menu {
            let current = if slot == 0 { &from.id } else { &to.id };
            let mut choices = h_flex().w_full().flex_wrap().gap(px(6.)).pt(px(2.));
            for (idx, m) in pc.iter().enumerate() {
                let picked = &m.id == current;
                let picked_id = m.id.clone();
                choices = choices.child(
                    h_flex()
                        .id(("picker-choice", slot as usize * 100 + idx))
                        .role(gpui::Role::Button)
                        .aria_label(m.name.clone())
                        .cursor_pointer()
                        .items_center()
                        .gap(px(6.))
                        .px(px(10.))
                        .py(px(5.))
                        .rounded(px(7.))
                        .border_1()
                        .border_color(if picked { ink } else { border })
                        .bg(if picked {
                            ink.opacity(0.12)
                        } else {
                            gpui::transparent_black()
                        })
                        .hover(move |s| s.border_color(ink))
                        .child(div().text_size(px(13.)).child(m.name.clone()))
                        .on_click(cx.listener(move |app, _, _, cx| {
                            let c = &mut app.native_sidebar.checks;
                            if slot == 0 {
                                if c.picker_to.as_deref() == Some(picked_id.as_str()) {
                                    c.picker_to = c.picker_from.clone();
                                }
                                c.picker_from = Some(picked_id.clone());
                            } else {
                                if c.picker_from.as_deref() == Some(picked_id.as_str()) {
                                    c.picker_from = c.picker_to.clone();
                                }
                                c.picker_to = Some(picked_id.clone());
                            }
                            c.picker_menu = None;
                            cx.notify();
                        })),
                );
            }
            card = card.child(choices);
        }

        let footer_note = if let Some(job) = job {
            Some((
                job.line.clone(),
                if job.failed {
                    Some(channel_color(false))
                } else if job.done {
                    Some(channel_color(true))
                } else {
                    None
                },
            ))
        } else if !can_link && !both_connected {
            let unchecked = ab == DirectionState::NotChecked || ba == DirectionState::NotChecked;
            let offline: Vec<&str> = [from, to]
                .into_iter()
                .filter(|m| self.link_pair_target(&m.id).is_none())
                .map(|m| m.name.as_str())
                .collect();
            let line = if unchecked {
                "Check connections first so Ghostex can reach both computers.".to_string()
            } else {
                match offline.as_slice() {
                    [one] => format!("Reconnect {one} first to link it with another computer from here."),
                    _ => format!(
                        "Reconnect {} and {} first to link them from here.",
                        from.name, to.name
                    ),
                }
            };
            Some((line, None))
        } else if !both_connected {
            Some((
                "Links both computers automatically with no approval popups when this computer manages both."
                    .to_string(),
                None,
            ))
        } else {
            None
        };

        if let Some((line, color)) = footer_note {
            card = card.child(match color {
                Some(color) => div()
                    .text_size(px(13.))
                    .text_color(color)
                    .child(crate::app::screenshot_mode::masked_string(line)),
                None => muted(line),
            });
        }
        card.into_any_element()
    }
}
