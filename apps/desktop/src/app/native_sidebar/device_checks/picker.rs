//! Two-picker "Connect two computers" bar above the Devices graph (W593, Q1835).
//! Lets the user pick any two computers and connect them headlessly in one click.
use super::*;

impl GhostexGpuiApp {
    /// Opens or closes the Connect devices bar, picking a sensible default pair when opened.
    pub(super) fn toggle_connect_picker(&mut self, cx: &mut Context<Self>) {
        if self.native_sidebar.checks.picker_open {
            let c = &mut self.native_sidebar.checks;
            c.picker_open = false;
            c.picker_menu = None;
            cx.notify();
            return;
        }
        let pc = computers(&self.native_sidebar.checks);
        if pc.len() < 2 {
            return;
        }
        // Rank default pair on initial open:
        // 1. Remote-to-remote incomplete pair that can be linked right now
        // 2. Any incomplete pair that can be linked right now
        // 3. Any incomplete pair
        // 4. First two computers
        let is_incomplete = |a: &Computer, b: &Computer| {
            !matches!(
                (
                    known_direction_state(&self.native_sidebar.checks, &a.id, &b.id),
                    known_direction_state(&self.native_sidebar.checks, &b.id, &a.id),
                ),
                (DirectionState::Connected, DirectionState::Connected)
            )
        };
        let mut best: Option<(u8, String, String)> = None;
        for (i, a) in pc.iter().enumerate() {
            for b in pc.iter().skip(i + 1) {
                let incomplete = is_incomplete(a, b);
                let linkable = self.can_link_pair(&a.id, &b.id);
                let remote_pair = !local_id(&a.id) && !local_id(&b.id);
                let rank = if incomplete && linkable && remote_pair {
                    0
                } else if incomplete && linkable {
                    1
                } else if incomplete {
                    2
                } else {
                    3
                };
                if best
                    .as_ref()
                    .is_none_or(|(best_rank, _, _)| rank < *best_rank)
                {
                    best = Some((rank, a.id.clone(), b.id.clone()));
                }
            }
        }
        let (from, to) = best
            .map(|(_, a, b)| (a, b))
            .unwrap_or_else(|| (pc[0].id.clone(), pc[1].id.clone()));
        let slot_focus = [
            Some(cx.focus_handle().tab_stop(true)),
            Some(cx.focus_handle().tab_stop(true)),
        ];
        let c = &mut self.native_sidebar.checks;
        c.picker_open = true;
        c.picker_from = Some(from);
        c.picker_to = Some(to);
        c.picker_menu = None;
        c.picker_slot_focus = slot_focus;
        cx.notify();
    }

    pub(super) fn connect_picker_bar(&self, c: &Checks, cx: &mut Context<Self>) -> AnyElement {
        let pc = computers(c);
        if pc.len() < 2 {
            return div().into_any_element();
        }
        let ink = titlebar_active_text_color();
        let border = titlebar_popup_menu_border_color();
        // Keep disappeared selections unresolved instead of silently substituting another computer.
        let from = c
            .picker_from
            .as_deref()
            .and_then(|id| pc.iter().find(|m| m.id == id));
        let to = c
            .picker_to
            .as_deref()
            .filter(|id| from.is_none_or(|f| f.id != *id))
            .and_then(|id| pc.iter().find(|m| m.id == id));

        let picker_btn =
            |slot: u8, name: String, active: bool, focus: Option<&gpui::FocusHandle>| {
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
                    .when_some(focus, |v, f| v.track_focus(f))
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
                    .focus_visible(move |s| s.border_color(ink))
                    .on_key_down(|event: &gpui::KeyDownEvent, _window, cx| {
                        if matches!(event.keystroke.key.as_str(), "enter" | "space")
                            && !event.keystroke.modifiers.modified()
                        {
                            cx.stop_propagation();
                        }
                    })
                    .child(titlebar_svg_icon("titlebar/device-desktop.svg", 14., ink))
                    .child(div().font_weight(FontWeight::MEDIUM).child(name))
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

        let (badge_text, badge_color, action_el, footer_note): (
            &'static str,
            gpui::Hsla,
            AnyElement,
            Option<(String, Option<gpui::Hsla>)>,
        ) = if let (Some(from), Some(to)) = (from, to) {
            let ab = known_direction_state(c, &from.id, &to.id);
            let ba = known_direction_state(c, &to.id, &from.id);
            let both_connected = ab == DirectionState::Connected && ba == DirectionState::Connected;
            let can_link = self.can_link_pair(&from.id, &to.id);
            let job = c
                .link
                .as_ref()
                .filter(|job| link_pair::is_pair(job, &from.id, &to.id));
            let running = job.is_some_and(|job| !job.failed && !job.done);
            let other_job = c
                .link
                .as_ref()
                .filter(|j| !link_pair::is_pair(j, &from.id, &to.id) && !j.failed && !j.done);
            let other_running = other_job.is_some();

            let (badge_text, badge_color) = if running {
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
                ("Not connected", ink.opacity(0.65))
            } else {
                ("Not checked yet", ink.opacity(0.65))
            };

            let add_ab = ab == DirectionState::NotConnected;
            let add_ba = ba == DirectionState::NotConnected;
            let needs_check = !both_connected
                && !add_ab
                && !add_ba
                && (matches!(
                    ab,
                    DirectionState::NotChecked
                        | DirectionState::SavedUnchecked
                        | DirectionState::Failed
                ) || matches!(
                    ba,
                    DirectionState::NotChecked
                        | DirectionState::SavedUnchecked
                        | DirectionState::Failed
                ));

            let action_el = if needs_check && !running {
                let disabled = c.busy || c.running.is_some();
                button(
                    if c.busy { "Checking…" } else { "Check now" },
                    91,
                    Look::Primary,
                    Some("titlebar/refresh.svg"),
                )
                .when(!disabled, |btn| {
                    btn.on_click(cx.listener(|app, _, _, cx| {
                        app.native_sidebar.checks.picker_menu = None;
                        app.request_device_checks(true, cx);
                    }))
                })
                .when(disabled, |btn| btn.opacity(0.5).cursor_default())
                .into_any_element()
            } else {
                let from_clone = from.clone();
                let to_clone = to.clone();
                let action_disabled =
                    running || other_running || both_connected || (!add_ab && !add_ba) || !can_link;
                let action_label = if running {
                    "Connecting…"
                } else if both_connected {
                    "Connected"
                } else if job.is_some_and(|j| j.failed) {
                    "Try again"
                } else if !add_ab && !add_ba {
                    if ab == DirectionState::Paused || ba == DirectionState::Paused {
                        "Paused"
                    } else {
                        "Waiting"
                    }
                } else {
                    "Connect both ways"
                };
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
                    .when(action_disabled, |btn| btn.opacity(0.5).cursor_default())
                    .into_any_element()
            };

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
            } else if let Some(other) = other_job {
                Some((
                    format!(
                        "Still connecting {}. Wait until that finishes.",
                        other.names
                    ),
                    None,
                ))
            } else if needs_check {
                Some((
                    "Run Check now to confirm both directions before adding a new link."
                        .to_string(),
                    None,
                ))
            } else if !can_link && !both_connected && (add_ab || add_ba) {
                let offline: Vec<&str> = [from, to]
                    .into_iter()
                    .filter(|m| self.link_pair_target(&m.id).is_none())
                    .map(|m| m.name.as_str())
                    .collect();
                let line = match offline.as_slice() {
                    [one] => {
                        format!("Reconnect {one} first to link it with another computer from here.")
                    }
                    _ => format!(
                        "Reconnect {} and {} first to link them from here.",
                        from.name, to.name
                    ),
                };
                Some((line, None))
            } else if !both_connected && (add_ab || add_ba) {
                Some((
                    "Links both computers automatically with no approval popups when this computer manages both."
                        .to_string(),
                    None,
                ))
            } else if !both_connected
                && (ab == DirectionState::Paused || ba == DirectionState::Paused)
            {
                Some((
                    "One direction is paused. Turn it back on in that computer's card below."
                        .to_string(),
                    None,
                ))
            } else {
                None
            };
            (badge_text, badge_color, action_el, footer_note)
        } else {
            let action_el = button("Connect both ways", 91, Look::Primary, None)
                .opacity(0.5)
                .cursor_default()
                .into_any_element();
            (
                "Choose two computers",
                ink.opacity(0.65),
                action_el,
                Some((
                    "A previously selected computer is no longer available. Choose a replacement above."
                        .to_string(),
                    None,
                )),
            )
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
                    .child(picker_btn(
                        0,
                        from.map(|m| m.name.clone())
                            .unwrap_or_else(|| "Choose computer…".to_string()),
                        c.picker_menu == Some(0),
                        c.picker_slot_focus[0].as_ref(),
                    ))
                    .child(titlebar_svg_icon(
                        "titlebar/switch-horizontal.svg",
                        15.,
                        ink.opacity(0.65),
                    ))
                    .child(picker_btn(
                        1,
                        to.map(|m| m.name.clone())
                            .unwrap_or_else(|| "Choose computer…".to_string()),
                        c.picker_menu == Some(1),
                        c.picker_slot_focus[1].as_ref(),
                    ))
                    .child(div().flex_1())
                    .child(action_el),
            );

        if let Some(slot) = c.picker_menu {
            let current = if slot == 0 {
                from.map(|m| m.id.as_str())
            } else {
                to.map(|m| m.id.as_str())
            };
            let mut choices = h_flex().w_full().flex_wrap().gap(px(6.)).pt(px(2.));
            for (idx, m) in pc.iter().enumerate() {
                let picked = current == Some(m.id.as_str());
                let picked_id = m.id.clone();
                choices = choices.child(
                    h_flex()
                        .id(("picker-choice", slot as usize * 100 + idx))
                        .role(gpui::Role::Button)
                        .aria_label(m.name.clone())
                        .focusable()
                        .tab_stop(true)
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
                        .focus_visible(move |s| s.border_color(ink))
                        .on_key_down(|event: &gpui::KeyDownEvent, _window, cx| {
                            if matches!(event.keystroke.key.as_str(), "enter" | "space")
                                && !event.keystroke.modifiers.modified()
                            {
                                cx.stop_propagation();
                            }
                        })
                        .child(div().text_size(px(13.)).child(m.name.clone()))
                        .on_click(cx.listener(move |app, _, window, cx| {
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
                            if let Some(handle) = c.picker_slot_focus[slot as usize].clone() {
                                window.focus(&handle, cx);
                            }
                            cx.notify();
                        })),
                );
            }
            card = card.child(choices);
        }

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
