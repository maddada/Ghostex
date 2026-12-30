//! Two-picker "Connect two computers" bar above the Devices graph (W593, Q1835).
//! Lets the user pick any two computers and connect them headlessly in one click.
use super::*;
use crate::app::window::settings_modal::fields::{
    ComputerDropdownLook, ComputerOption, computer_dropdown,
};
use crate::app::window::settings_modal::palette::SettingsPalette;

impl GhostexGpuiApp {
    /// Opens or closes the Connect devices bar, picking a sensible default pair when opened.
    pub(super) fn toggle_connect_picker(&mut self, cx: &mut Context<Self>) {
        if self.native_sidebar.checks.picker_open {
            let c = &mut self.native_sidebar.checks;
            c.picker_open = false;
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
        let c = &mut self.native_sidebar.checks;
        c.picker_open = true;
        c.picker_from = Some(from);
        c.picker_to = Some(to);
        cx.notify();
    }

    pub(super) fn connect_picker_bar(
        &self,
        c: &Checks,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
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
                Some((format!("Still connecting {}.", other.names), None))
            } else if !can_link && !both_connected && (add_ab || add_ba) {
                let offline: Vec<&str> = [from, to]
                    .into_iter()
                    .filter(|m| self.link_pair_target(&m.id).is_none())
                    .map(|m| m.name.as_str())
                    .collect();
                let line = match offline.as_slice() {
                    [one] => {
                        format!("Reconnect {one} first.")
                    }
                    _ => format!("Reconnect {} and {} first.", from.name, to.name),
                };
                Some((line, None))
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
                    "A computer you chose is gone. Choose another one.".to_string(),
                    None,
                )),
            )
        };

        let from_picker = self.connect_picker(0, &pc, from, window, cx);
        let to_picker = self.connect_picker(1, &pc, to, window, cx);
        let mut card = v_flex()
            .id("connect-devices-picker")
            .w_full()
            .flex_none()
            .gap(px(10.))
            .rounded(px(12.))
            .border_1()
            .border_color(border)
            .bg(card_fill())
            .px(px(20.))
            .py(px(14.))
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .text_size(px(16.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(ghostex_i18n::tr("Connect two computers")),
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
                            // The drawn X ends on the card's edge.
                            .mr(px(-7.))
                            .aria_label("Close connect computers")
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.native_sidebar.checks.picker_open = false;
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
                    .child(from_picker)
                    .child(titlebar_svg_icon(
                        "titlebar/switch-horizontal.svg",
                        15.,
                        ink.opacity(0.65),
                    ))
                    .child(to_picker)
                    .child(div().flex_1())
                    .child(action_el),
            );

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

    /// One of the two computers. Picking the one the other side has swaps them.
    fn connect_picker(
        &self,
        slot: u8,
        computers: &[Computer],
        picked: Option<&Computer>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let options = computers
            .iter()
            .map(|computer| ComputerOption {
                id: computer.id.clone(),
                name: computer.name.clone(),
                icon: Some(crate::app::gx_chat::session_directory::machine_icon(
                    &computer.id,
                )),
                this_computer: local_id(&computer.id),
                unavailable: None,
            })
            .collect();
        computer_dropdown(
            &SettingsPalette::resolve(&self.gpui_native_dialog_palette()),
            if slot == 0 {
                "connect-first-computer"
            } else {
                "connect-second-computer"
            },
            options,
            picked
                .map(|computer| computer.id.as_str())
                .unwrap_or_default(),
            ComputerDropdownLook::default(),
            move |app: &mut Self, id, _, cx| {
                let c = &mut app.native_sidebar.checks;
                let (this, other) = if slot == 0 {
                    (&mut c.picker_from, &mut c.picker_to)
                } else {
                    (&mut c.picker_to, &mut c.picker_from)
                };
                if other.as_deref() == Some(id.as_str()) {
                    *other = this.take();
                }
                *this = Some(id);
                cx.notify();
            },
            window,
            cx,
        )
    }
}
