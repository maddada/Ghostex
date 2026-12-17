//! Below the graph: the selected computer, a pair under review, and the missing directions.
use super::*;

impl GhostexGpuiApp {
    /// The row under the graph: review the missing directions and the display options.
    pub(super) fn graph_tools(&self, c: &Checks, cx: &mut Context<Self>) -> AnyElement {
        let pc = computers(c);
        let proposals = mesh_suggestions(c, &pc).len();
        let reviewing = c.all || c.connect_from.is_some() || c.pair.is_some();
        let mut row = h_flex().w_full().flex_wrap().items_center().gap(px(8.));
        if !reviewing && proposals > 0 {
            row = row.child(
                button("Review missing connections", 0, Look::Secondary, None)
                    .aria_label(format!("Review missing connections, {proposals}"))
                    .child(
                        div()
                            .px(px(7.))
                            .rounded_full()
                            .bg(titlebar_active_segment_color())
                            .text_size(px(12.))
                            .child(proposals.to_string()),
                    )
                    .on_click(cx.listener(|app, _, _, cx| {
                        let c = &mut app.native_sidebar.checks;
                        c.all = true;
                        c.pair = None;
                        c.connect_from = None;
                        c.expanded = None;
                        cx.notify();
                    })),
            );
            if !c.manual {
                row = row.child(muted("Nothing connects until you review it."));
            }
        }
        row = row.child(div().flex_1()).child(
            button(
                "Display options",
                0,
                Look::Quiet,
                Some("titlebar/adjustments-horizontal.svg"),
            )
            .aria_expanded(c.options)
            .on_click(cx.listener(|app, _, _, cx| {
                let c = &mut app.native_sidebar.checks;
                c.options = !c.options;
                cx.notify();
            })),
        );
        v_flex()
            .w_full()
            .flex_none()
            .gap(px(8.))
            .child(row)
            .when(c.options, |col| {
                col.child(
                    h_flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(10.))
                        .child(
                            action(
                                if c.manual {
                                    "Show suggestions · Off"
                                } else {
                                    "Show suggestions · On"
                                },
                                0,
                            )
                            .on_click(cx.listener(|app, _, _, cx| {
                                let c = &mut app.native_sidebar.checks;
                                c.manual = !c.manual;
                                cx.notify()
                            })),
                        )
                        .child(muted(
                            "Changes only the hint. Review opens a list and never pairs automatically.",
                        )),
                )
            })
            .into_any_element()
    }

    /// The selected computer, a pair under review, or the list of missing directions.
    pub(super) fn mesh_panel(
        &self,
        c: &Checks,
        caption: Option<String>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let pc = computers(c);
        let proposals = mesh_suggestions(c, &pc);
        let ink = titlebar_active_text_color();
        let quiet = ink.opacity(0.72);
        let mut panel = v_flex()
            .w_full()
            .flex_none()
            .gap(px(10.))
            .rounded(px(12.))
            .border_1()
            .border_color(titlebar_popup_menu_border_color())
            .bg(card_fill())
            .p(px(16.));
        if let Some((a, b)) = &c.pair
            && let (Some(first), Some(second)) = (
                pc.iter().find(|m| &m.id == a),
                pc.iter().find(|m| &m.id == b),
            )
        {
            let state = pair_state(c, a, b);
            let (from, to) = if state == PairState::Reverse {
                (second, first)
            } else {
                (first, second)
            };
            let mut line = h_flex().gap(px(8.)).flex_wrap();
            panel = panel
                .child(
                    div()
                        .text_size(px(16.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(pair_label(c, from, to)),
                )
                .child(muted(direction_label(c, from, to)))
                .child(muted(direction_label(c, to, from)));
            let gap = matches!(state, PairState::Forward | PairState::Reverse);
            // Connect both ways from here, when this app reaches both (link_pair.rs).
            let mut link = self.link_pair_controls(c, from, to, gap, cx);
            // A link started here keeps its line whatever the (possibly stale) checks say now.
            if Self::has_link_job(c, &from.id, &to.id)
                && let Some((status, button)) = link.take()
            {
                panel = panel.child(status);
                line = line.children(button);
            } else if gap {
                let blocked = evidence(c, &from.id, &to.id).is_none_or(|r| {
                    matches!(
                        r["state"].as_str(),
                        Some("waiting" | "off" | "failed" | "partial" | "stale")
                    )
                });
                panel = panel.child(format!(
                    "Add {} → {}. Keep {} → {}.",
                    to.name, from.name, from.name, to.name
                ));
                let owner_here = local_id(&from.id);
                let target = to.id.clone();
                let direct =
                    owner_here && self.gpui_remote_gxserver_request_target(&target).is_some();
                let unique = [from, to]
                    .iter()
                    .all(|m| pc.iter().filter(|p| p.name == m.name).count() == 1);
                if blocked || !unique {
                    panel = panel.child(muted(if !unique {
                        "Rename duplicate computers before choosing a direction."
                    } else {
                        "Resolve the failed check, disabled access or pending approval first. Then recheck."
                    }));
                } else if direct && connected_for_pairing(self, &target) {
                    panel = panel.child(muted("Review the return request on this computer. The existing link and agent and screen permissions stay as set."));
                    let generation = c.generation;
                    let review = button("Connect both ways", 1, Look::Primary, None);
                    line = line.child(review.on_click(cx.listener(move |app, _, _, cx| {
                        let c = &app.native_sidebar.checks;
                        let local = ghostex_gx_core::LOCAL_MACHINE_ID;
                        if generation == c.generation
                            && pair_state(c, local, &target) == PairState::Forward
                            && app.gpui_remote_gxserver_request_target(&target).is_some()
                            && connected_for_pairing(app, &target)
                        {
                            let params = json!({
                                "type":"open","modal":"remoteSetup","device":"computer",
                                "returnTo":target.clone()
                            });
                            app.open_app_modal_from_bridge(params, cx);
                        } else {
                            app.request_device_checks(true, cx)
                        }
                    })));
                } else if let Some((status, button)) = link.take() {
                    panel = panel.child(status);
                    line = line.children(button);
                } else if c.handoff {
                    panel = panel.child(muted(format!("On {}, open Settings → Devices. Select One-way · {} → {}, then Connect both ways. Or select that pair under Settings → Connection on a phone paired to both. Approve the return on {}.",from.name,from.name,to.name,from.name)));
                } else {
                    panel = panel.child(muted(format!("Continue on {} or a phone paired to both. This viewer can’t authorize that direction.",from.name)));
                    line = line.child(
                        button("Connect both ways…", 1, Look::Primary, None).on_click(cx.listener(
                            |app, _, _, cx| {
                                app.native_sidebar.checks.handoff = true;
                                cx.notify()
                            },
                        )),
                    );
                }
            } else if state == PairState::Unknown {
                panel = panel.child(muted("Reconnect or update Ghostex on any computer without a report. Missing information never authorizes pairing."));
            } else if state == PairState::Missing
                && let Some((status, button)) = link.take()
            {
                panel = panel.child(status);
                line = line.children(button);
            } else if state == PairState::Missing {
                panel = panel.child(muted(format!("Neither direction is saved. On a phone paired to both, open Settings → Connection and select {} and {}.",from.name,to.name)));
            } else {
                panel = panel.child(muted("Both directions are saved. Each check shows whether its agent channel answered. Remote screen is separate."));
            }
            return panel
                .child(
                    line.child(button("Back to graph", 0, Look::Quiet, None).on_click(
                        cx.listener(|app, _, _, cx| {
                            let c = &mut app.native_sidebar.checks;
                            c.pair = None;
                            c.expanded = None;
                            cx.notify();
                        }),
                    )),
                )
                .into_any_element();
        }
        if c.all || c.connect_from.is_some() {
            panel = panel.child(
                div()
                    .text_size(px(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(if c.all {
                        "Review missing connections"
                    } else {
                        "Choose another computer"
                    }),
            );
            let mut links = Vec::new();
            if let Some(id) = &c.connect_from
                && let Some(i) = pc.iter().position(|m| &m.id == id)
            {
                for j in 0..pc.len() {
                    if i != j {
                        links.push((i, j))
                    }
                }
            } else {
                links = proposals.clone()
            }
            panel = panel.child(muted(if links.is_empty() {
                "No new links to suggest. Connect each computer and check again to compare both directions."
            } else {
                "Each pair needs owner approval. Existing links and Agent access stay as set."
            }));
            for (i, j) in links {
                let a = pc[i].clone();
                let b = pc[j].clone();
                panel = panel.child(
                    h_flex().child(
                        action("Review", i * pc.len() + j)
                            .gap(px(10.))
                            .child(div().text_color(quiet).child(pair_label(c, &a, &b)))
                            .on_click(cx.listener(move |app, _, _, cx| {
                                app.review_mesh_pair(a.id.clone(), b.id.clone(), cx)
                            })),
                    ),
                );
            }
            return panel
                .child(
                    h_flex().child(button("Back", 0, Look::Quiet, None).on_click(cx.listener(
                        |app, _, _, cx| {
                            let c = &mut app.native_sidebar.checks;
                            c.all = false;
                            c.connect_from = None;
                            cx.notify();
                        },
                    ))),
                )
                .into_any_element();
        }
        let Some(selected) = selected_computer(c, &pc) else {
            return panel.child(muted("This device has no matching saved computer here. Review incoming access under Pairing & access.")).into_any_element();
        };
        let id = selected.id.clone();
        let name = selected.name.clone();
        let row = direct_row(c, &id);
        let (status, color) = if local_id(&id) {
            ("This computer", quiet)
        } else if let Some(row) = row {
            state_label(row, c.stale)
        } else {
            ("Direct connection", quiet)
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
        // CDXC:RemoteMachines 2026-12-13 DECISION: the selected computer's card reads as one unit (user: "this area is very ugly and disorganized"): its name and state, one line of advice, then its actions with the main one filled and removal set apart. Add computer and Check all sit in the top bar (Check all only while a connection has failed, Q1625 2026-12-15), and missing connections under the graph.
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
            return panel
                .child(muted(
                    "Manage who can reach this computer in Pairing & access.",
                ))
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
                        .child(self.connect_to(id, cx)),
                )
                .into_any_element();
        }
        if self.is_this_computer(&id) {
            return panel
                .child(muted(
                    "This saved entry points to this computer. It can’t be removed here.",
                ))
                .into_any_element();
        }
        // One line of advice, the most urgent first.
        let hint = if c.stale {
            "Refresh before relying on these results."
        } else {
            match row.and_then(|r| r["state"].as_str()) {
                _ if row.is_none() => "Check the saved entry before connecting.",
                Some("failed") => {
                    "The last check failed. Check power and network access, then recheck."
                }
                Some("off") => "Check the computer’s switch in Saved computers before retrying.",
                _ if report(c, &id).is_none() => {
                    "Return direction unverified. Check from both computers before setting up another connection."
                }
                Some("live") => {
                    "The channel is live. No agent was started by the connection check."
                }
                _ => "Not checked yet. Devices checks it each time it opens.",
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
                .child(muted(format!("1   On {name} itself, open Settings → Devices → Remote screen. Turn on Allow remote screen. Leave agent screen control off.")))
                .child(muted(format!("2   On the viewing computer, select {name} → Open screen in the desktop app. On a phone use Settings → Connection → {name} → More → Open screen.")))
                .child(muted(format!("3   On {name}, choose Allow once within a minute if asked. Unlock it and allow screen capture there. Stop sharing there when done.")));
            panel = panel.child(steps);
        }
        let screen = id.clone();
        let edit = id.clone();
        let forget = id.clone();
        let screen_ready = self.remote_screen_open_available(&id);
        // Remote screen off there: Turn on asks that computer to switch it on instead of showing
        // the steps to do it there (Q1513, CDXC:RemoteScreen 2026-12-14 in
        // app/remote_screen_state.rs).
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
        panel
            .child(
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
                            .on_click(cx.listener(
                                move |app, _, _, cx| {
                                    #[cfg(not(ghostex_web))]
                                    app.remote_screen_turn_on(turn_on.clone(), cx);
                                    #[cfg(ghostex_web)]
                                    let _ = (app, &turn_on, cx);
                                },
                            )),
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
                            .on_click(cx.listener(move |app, _, _, cx| {
                                app.edit_remote_computer(&edit, cx)
                            })),
                    )
                    .child(self.connect_to(id, cx))
                    .child(div().flex_1())
                    .child(
                        button("Remove…", 0, Look::Danger, Some("titlebar/trash.svg"))
                            .aria_label(format!("Remove {name}"))
                            .on_click(cx.listener(move |app, _, _, cx| {
                                app.review_remote_removal(&forget, cx)
                            })),
                    ),
            )
            .into_any_element()
    }
    fn connect_to(&self, id: String, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        action("Connect to…", 0).on_click(cx.listener(move |app, _, _, cx| {
            app.native_sidebar.checks.connect_from = Some(id.clone());
            cx.notify();
        }))
    }
}
