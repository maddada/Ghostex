//! A computer's dialog: its header, the Identity and Connection groups, Advanced and the
//! footer (the rows are in machine_dialog_list.rs).
use super::*;

pub(in super::super) fn machine_dialog(
    tab: &mut RemoteTab,
    t: &RemoteTokens,
    window: &mut Window,
    cx: &mut Context<RemoteTab>,
) -> Option<AnyElement> {
    let dialog = tab.machine_dialog.as_ref()?;
    dialog.inputs.sync_broadcast_mask(window, cx);
    let colors = dialog_colors(t);
    let p = t.p.nested_dialog();
    let is_new = dialog.machine_id.is_none();
    let draft = dialog.draft.clone();
    let advanced_open = dialog.advanced_open;
    let focus = dialog.focus.clone();
    let machine_id = dialog.machine_id.clone();
    let title = if is_new {
        "Add a computer".to_string()
    } else {
        dialog.machine_name.clone()
    };
    let inputs = (
        dialog.inputs.code.clone(),
        dialog.inputs.name.clone(),
        dialog.inputs.host.clone(),
        dialog.inputs.user.clone(),
        dialog.inputs.password.clone(),
        dialog.inputs.port.clone(),
        dialog.inputs.identity.clone(),
        dialog.inputs.wsl.clone(),
    );
    let (
        code_input,
        name_input,
        host_input,
        user_input,
        password_input,
        port_input,
        identity_input,
        wsl_input,
    ) = inputs;
    let input = |state: &Entity<InputState>, window: &Window, cx: &gpui::App| {
        remote_input(&p, state, 32.0, 10.0, None, false, false, window, cx)
    };
    let easy_connect = draft.easy_connect;
    let code_reading = if easy_connect {
        Some(if !draft.easy_connect_code.trim().is_empty() {
            read_easy_connect_code_input(&draft.easy_connect_code)
        } else if !draft.easy_connect_address.is_empty() {
            CodeReading::Accepted {
                address: draft.easy_connect_address.clone(),
                name: None,
                user: None,
                ssh_port: None,
                summary: "Paired through Easy Connect.".to_string(),
            }
        } else {
            CodeReading::Empty
        })
    } else {
        None
    };
    let (can_save, save_reason) = save_check(&draft);
    let has_endpoint = if easy_connect {
        !draft.easy_connect_address.is_empty()
    } else {
        !draft.ssh_host.trim().is_empty()
    };
    let install = machine_id
        .as_ref()
        .and_then(|id| tab.installs.get(id).cloned());

    use super::super::machine_dialog_list::{
        list_group, list_row, list_switch_row, text_with_action,
    };
    // Identity: icon, name, short name, Show in sidebar.
    let mut identity: Vec<AnyElement> = Vec::new();
    // CDXC:RemoteMachines 2026-11-12: the computer's icon (gx-core computer_icons.rs), which
    // replaced its short name; a saved computer's, since it is kept on that computer.
    if let Some(machine_id) = machine_id.as_deref() {
        identity.push(list_row(
            t,
            "Icon",
            Some(
                "Marks this computer in the sidebar. It is saved on that computer, so your phone and other computers show it too.",
            ),
            super::super::computer_icon::computer_icon_picker(tab, t, machine_id, window, cx),
            None,
        ));
    }
    identity.push(list_row(
        t,
        "Name",
        None,
        input(&name_input, window, cx),
        None,
    ));
    if let Some(machine_id) = machine_id.as_deref() {
        // CDXC:RemoteMachines 2026-12-05: its short name (gx-core computer_short_names.rs), kept
        // on that computer like its icon.
        identity.push(list_row(
            t,
            "Short name",
            Some(
                "What its Ghostex AI and Autopilot rows say, on every device. Leave it empty to use the name shown greyed.",
            ),
            super::super::computer_icon::computer_short_name_field(tab, t, machine_id, window, cx),
            None,
        ));
    }
    if !is_new {
        let visible = !draft.disabled;
        identity.push(list_switch_row(dialog_switch_row(
            t,
            "remote-machine-dialog-visible",
            "Show in sidebar",
            "Turn off to hide this machine from the sidebar without deleting it.",
            visible,
            move |tab| {
                if let Some(dialog) = tab.machine_dialog.as_mut() {
                    dialog.draft.disabled = visible;
                }
            },
            cx,
        )));
    }

    // Connection: how this computer reaches it, the way back, and its gxserver.
    let mut connection: Vec<AnyElement> = Vec::new();
    if let Some(reading) = &code_reading {
        // The reading of a pasted code stays under the field; only the empty field's how-to moves
        // into the (i).
        let message = match reading {
            CodeReading::Accepted { summary, .. } => Some((
                summary.clone(),
                Some(css_mix(gpui::rgb(0x4ade80), 0.78, t.foreground)),
            )),
            CodeReading::Rejected(reason) => Some((
                reason.clone(),
                Some(css_mix(gpui::rgb(0xf87171), 0.82, t.foreground)),
            )),
            CodeReading::Empty => None,
        };
        connection.push(list_row(
            t,
            "Easy Connect",
            Some("On the other computer, open Settings → Devices, click Connect a Computer, then Copy the code."),
            input(&code_input, window, cx),
            message,
        ));
    }
    if !easy_connect {
        connection.push(list_row(
            t,
            "SSH host",
            None,
            input(&host_input, window, cx),
            None,
        ));
    }
    connection.push(list_row(
        t,
        "SSH username",
        Some(words::USER_INFO),
        input(&user_input, window, cx),
        None,
    ));
    let password_row = if is_new {
        input(&password_input, window, cx)
    } else {
        let can_save_password = !draft.ssh_password.trim().is_empty() || draft.ssh_password_saved;
        h_flex()
            .w_full()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .child(input(&password_input, window, cx)),
            )
            .child(
                div()
                    .id("remote-machine-password-save-tooltip")
                    .flex_shrink_0()
                    .w(px(32.0))
                    .flex()
                    .justify_center()
                    .when(!can_save_password, |this| {
                        this.tooltip(tooltip_text("Enter a password to save first."))
                    })
                    .child(settings_icon_button(
                        &p,
                        "remote-machine-password-save",
                        ICON_DEVICE_FLOPPY,
                        16.0,
                        28.0,
                        ButtonVariant::Secondary,
                        None,
                        !can_save_password,
                        |tab: &mut RemoteTab, window, cx| tab.save_dialog_password(window, cx),
                        cx,
                    )),
            )
            .into_any_element()
    };
    connection.push(list_row(
        t,
        "SSH password",
        Some(words::password_info(is_new)),
        password_row,
        None,
    ));
    // CDXC:RemotePairing 2026-12-13 DECISION: a one-way link remains
    // one way until the owner asks. Reuse the signed Connect window and the
    // saved machine id, never draft fields or a remote-supplied pairing code.
    #[cfg(not(ghostex_web))]
    if let Some(id) = machine_id
        .as_ref()
        .filter(|id| !tab.this_computer.contains(*id))
    {
        let active = tab.connect_states.get(id).map(String::as_str) == Some("connected");
        let saved = id.clone();
        let line = if active {
            format!("Let {title} open this computer too. You’ll review the request first.")
        } else {
            format!("Reconnect {title} first to set this up.")
        };
        let action = compact_button(
            &t.p,
            "machine-connect-back",
            "Connect",
            None,
            Look::Filled,
            28.,
            13.,
            None,
            !active,
            None,
            move |tab: &mut RemoteTab, _window, cx| {
                tab.post(
                    json!({"type":"openConnectDevice","device":"computer","returnTo":saved}),
                    cx,
                );
            },
            cx,
        );
        connection.push(list_row(
            t,
            "Both ways",
            None,
            text_with_action(t, line, Some(action)),
            None,
        ));
    }
    // A machine that is this computer runs this app's own gxserver: installing or updating it
    // there would stop that gxserver, so the row explains instead of offering the button.
    let this_computer = machine_id
        .as_ref()
        .is_some_and(|id| tab.this_computer.contains(id));
    if this_computer {
        connection.push(list_row(
            t,
            "gxserver",
            None,
            text_with_action(
                t,
                "This is the computer you're on. Its gxserver is the one this app runs, so it is not installed or updated from here.",
                None,
            ),
            None,
        ));
    }
    if let Some(machine_id) = machine_id.clone().filter(|_| !this_computer) {
        // CDXC:RemoteMachines 2026-11-24 WHY: GitHub #745. When gxserver is already installed, Update gxserver passes `reinstall: true` so the connect replaces the remote managed package from this app's bundled or sealed on-demand release (instead of reusing the running daemon when no local unpacked package exists to compare build identities against) and reports why if the install cannot run. When gxserver is not installed, `reinstall` stays omitted so native still opens the approval modal after SSH proves gxserver is missing.
        let installed = install.as_ref().is_some_and(|install| install.installed);
        let version_text = install
            .as_ref()
            .filter(|install| install.installed)
            .map(|install| {
                install
                    .version
                    .as_deref()
                    .and_then(short_version)
                    .unwrap_or_else(|| "Installed".to_string())
            })
            .unwrap_or_else(|| "Not installed".to_string());
        // A build string shows as its version number; the whole one is on hover (long_value.rs).
        let version_full = install
            .as_ref()
            .filter(|install| install.installed)
            .and_then(|install| install.version.clone())
            .filter(|version| is_long_value(version));
        let line = div()
            .id("remote-machine-gxserver-version")
            .min_w_0()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .child(version_text);
        let line = match version_full {
            Some(full) => full_value_tooltip(line, format!("gxserver {full}")).into_any_element(),
            None => line.into_any_element(),
        };
        let button = settings_button_sized(
            &p,
            "remote-machine-install-gxserver",
            if installed { "Update" } else { "Install" },
            Some(if installed {
                ICON_REFRESH
            } else {
                icon::DOWNLOAD
            }),
            ButtonVariant::Secondary,
            ButtonSize::Sm,
            !has_endpoint,
            Some(
                if easy_connect {
                    "Paste a valid Easy Connect code first."
                } else {
                    "Enter an SSH host first."
                }
                .into(),
            ),
            move |tab: &mut RemoteTab, _window, cx| {
                let mut message = json!({
                    "remoteMachineId": machine_id,
                    "type": "reconnectRemoteMachine",
                });
                if installed {
                    message["reinstall"] = json!(true);
                }
                tab.post(message, cx);
            },
            cx,
        );
        connection.push(list_row(
            t,
            "gxserver",
            None,
            text_with_action(t, line, Some(button)),
            None,
        ));
    }

    // CDXC:RemotePairing 2026-09-05 DECISION: User: simplify adding a machine and hide the WSL version details under Advanced.
    let advanced_toggle = h_flex()
        .id("remote-machine-advanced-toggle")
        .w_full()
        .min_h(px(32.0))
        .px(px(2.0))
        .gap(px(8.0))
        .items_center()
        .cursor_pointer()
        .on_click(
            cx.listener(|tab: &mut RemoteTab, _: &ClickEvent, _window, cx| {
                if let Some(dialog) = tab.machine_dialog.as_mut() {
                    dialog.advanced_open = !dialog.advanced_open;
                }
                cx.notify();
            }),
        )
        .child(chevron(advanced_open, 14.0, colors.foreground))
        .child(
            div()
                .text_size(px(14.0))
                .text_color(hsla(colors.foreground))
                .child("Advanced"),
        )
        .when(!advanced_open, |row| {
            row.child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(px(12.0))
                    .text_color(hsla(colors.muted))
                    .child("Agent access, identity file, WSL"),
            )
        })
        .into_any_element();
    let mut advanced_rows: Vec<AnyElement> = Vec::new();
    if advanced_open {
        // CDXC:RemoteMachines 2026-11-03 DECISION: the user chose that connecting a computer is permission enough for agents on both computers to start, message and read each other's sessions, with one switch per machine to stop it (on by default). SEE-ALSO: server/src/connected_computers/registry.rs.
        // CDXC:RemoteMachines 2026-11-09 DECISION: User: "please move agent access to advanced at the bottom". It is the first row of Advanced; turning it on works as before.
        let agent_access = !draft.agent_access_off;
        advanced_rows.push(list_switch_row(dialog_switch_row(
            t,
            "remote-machine-dialog-agent-access",
            words::AGENT_ACCESS_TITLE,
            words::AGENT_ACCESS_INFO,
            agent_access,
            move |tab| {
                if let Some(dialog) = tab.machine_dialog.as_mut() {
                    dialog.draft.agent_access_off = agent_access;
                }
            },
            cx,
        )));
        if !easy_connect {
            advanced_rows.push(list_row(
                t,
                "SSH port",
                None,
                input(&port_input, window, cx),
                None,
            ));
        }
        advanced_rows.push(list_row(
            t,
            "Identity file",
            Some(words::IDENTITY_INFO),
            input(&identity_input, window, cx),
            None,
        ));
        advanced_rows.push(list_row(
            t,
            "WSL distribution",
            Some(words::WSL_INFO),
            input(&wsl_input, window, cx),
            None,
        ));
        // A Windows WSL machine's gxserver listens inside that distribution, where a forward in
        // the user's own SSH connection cannot land, so the setting is not offered for it.
        // Windows OpenSSH cannot multiplex, so the setting is macOS and Linux only.
        if cfg!(any(target_os = "macos", target_os = "linux"))
            && !easy_connect
            && draft.wsl_distribution.trim().is_empty()
        {
            // CDXC:RemoteMachines 2026-11-08 DECISION: GitHub #496, where the maintainer asked for
            // "an advanced toggle to be enabled in the remote tab": the machine can ride the SSH
            // connection the user already signed in to, so hosts that ask for a verification code
            // on every login (2FA) work over the master `~/.ssh/config` keeps open.
            // SEE-ALSO: helpers/remote/ssh_connection_share.rs (the check and the reused login).
            let reuse = draft.reuse_ssh_connection;
            advanced_rows.push(list_switch_row(dialog_switch_row(
                t,
                "remote-machine-dialog-reuse-ssh",
                words::REUSE_SSH_TITLE,
                words::REUSE_SSH_INFO,
                reuse,
                move |tab| {
                    if let Some(dialog) = tab.machine_dialog.as_mut() {
                        dialog.draft.reuse_ssh_connection = !reuse;
                    }
                },
                cx,
            )));
        }
    }

    let mut body = v_flex().w_full().min_w_0().gap(px(14.0)).pr(px(2.0));
    if let Some(machine_id) = machine_id.as_deref()
        && let Some(panel) = machine_status_panel(tab, t, &colors, machine_id, &title, cx)
    {
        body = body.child(panel);
    }
    // Open screen while that computer has Remote screen on (remote_screen.rs).
    if let Some(machine_id) = machine_id.as_deref()
        && let Some(panel) =
            super::super::remote_screen::open_screen_panel(tab, t, machine_id, &title, cx)
    {
        body = body.child(panel);
    }
    // The computers it keeps a server link with (server_links.rs).
    if let Some(machine_id) = machine_id.as_deref()
        && let Some(panel) = super::super::server_links::server_links_panel(
            tab,
            t,
            Some(machine_id.to_string()),
            &title,
            cx,
        )
    {
        body = body.child(panel);
    }
    // A new computer here is added over SSH; its Easy Connect code goes into the Connect a
    // computer window (CDXC:RemotePairing 2026-11-14 in connect_device_modal/computer_way.rs).
    body = body
        .child(list_group(t, "Identity", identity))
        .child(list_group(t, "Connection", connection))
        .child(
            v_flex()
                .w_full()
                .gap(px(6.0))
                .child(advanced_toggle)
                .when(!advanced_rows.is_empty(), |this| {
                    this.child(list_group(t, "", advanced_rows))
                }),
        );

    if let Some(machine_id) = machine_id.as_deref()
        && let Some(section) =
            super::super::app_update::dialog_update_section(tab, t, machine_id, cx)
    {
        body = body.child(section);
    }

    if let Some(pairing) = tab
        .machine_dialog
        .as_ref()
        .and_then(|dialog| dialog.pairing.clone())
    {
        body = body.child(computer_pairing_panel(t, &pairing));
    }
    let pairing_busy = tab.machine_dialog.as_ref().is_some_and(|dialog| {
        matches!(
            dialog.pairing,
            Some(ComputerPairing::Starting | ComputerPairing::Waiting { .. })
        )
    });

    let mut footer = h_flex().w_full().items_center().justify_end().gap(px(8.0));
    if let Some(machine_id) = dialog_machine_id(tab)
        .filter(|id| !tab.this_computer.contains(id) && id != ghostex_gx_core::LOCAL_MACHINE_ID)
    {
        footer = footer.child(div().mr_auto().child(settings_button_sized(
            &p,
            "remote-machine-remove",
            "Remove computer",
            Some(icon::TRASH),
            ButtonVariant::DestructiveDialog,
            ButtonSize::Default,
            false,
            None,
            move |tab: &mut RemoteTab, _window, cx| tab.remove_machine(machine_id.clone(), cx),
            cx,
        )));
    }
    footer = footer
        .child(settings_button_sized(
            &p,
            "remote-machine-cancel",
            "Cancel",
            None,
            ButtonVariant::Outline,
            ButtonSize::Default,
            false,
            None,
            |tab: &mut RemoteTab, _window, cx| tab.close_machine_dialog(cx),
            cx,
        ))
        .child(settings_button_sized(
            &p,
            "remote-machine-save",
            if pairing_busy {
                "Waiting for approval…"
            } else if is_new {
                "Add computer"
            } else {
                "Save"
            },
            None,
            ButtonVariant::Default,
            ButtonSize::Default,
            !can_save || pairing_busy,
            Some(save_reason.into()),
            |tab: &mut RemoteTab, _window, cx| tab.save_dialog_machine(cx),
            cx,
        ));

    let connected = machine_id
        .as_ref()
        .is_some_and(|id| tab.connect_states.get(id).map(String::as_str) == Some("connected"));
    let header_icon = match machine_id.as_deref() {
        Some(id) => super::super::computer_icon::computer_icon_asset(tab, id, cx),
        None => "titlebar/device-desktop.svg",
    };
    let subtitle: String = if is_new {
        words::NEW_INTRO.to_string()
    } else {
        let way = if easy_connect {
            "Easy Connect".to_string()
        } else if draft.ssh_user.trim().is_empty() {
            draft.ssh_host.trim().to_string()
        } else {
            format!("{}@{}", draft.ssh_user.trim(), draft.ssh_host.trim())
        };
        if connected {
            format!("Connected · {way}")
        } else {
            way
        }
    };
    let viewport = window.viewport_size();
    let sheet = settings_dialog_surface(&t.p, v_flex())
        .id("remote-machine-dialog")
        .track_focus(&focus)
        .occlude()
        .w(px(512.0))
        .max_w(viewport.width - px(32.0))
        .max_h(viewport.height - px(32.0))
        .p(px(16.0))
        .gap(px(12.0))
        .font_family(MODAL_UI_FONT)
        .text_size(px(14.0))
        .line_height(px(20.0))
        .text_color(hsla(colors.foreground))
        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_key_down(cx.listener(|tab, event: &KeyDownEvent, _window, cx| {
            if event.keystroke.key == "escape" {
                cx.stop_propagation();
                tab.close_machine_dialog(cx);
            }
        }))
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .gap(px(12.0))
                .items_center()
                .child(
                    div()
                        .flex_shrink_0()
                        .size(px(36.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(8.0))
                        .border_1()
                        .border_color(hsla(t.edge(0.92)))
                        .bg(hsla(t.card(0.58)))
                        .child(settings_icon(header_icon, 20.0, colors.foreground)),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap(px(2.0))
                        .child(
                            div()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_size(px(16.0))
                                .line_height(px(20.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(hsla(colors.foreground))
                                .child(title),
                        )
                        .child(
                            h_flex()
                                .min_w_0()
                                .gap(px(6.0))
                                .items_center()
                                .when(connected, |line| {
                                    line.child(
                                        div()
                                            .flex_shrink_0()
                                            .size(px(7.0))
                                            .rounded_full()
                                            .bg(hsla(t.success)),
                                    )
                                })
                                .child(
                                    div()
                                        .min_w_0()
                                        .text_size(px(13.0))
                                        .line_height(px(18.0))
                                        .text_color(hsla(colors.muted))
                                        .child(subtitle),
                                ),
                        ),
                ),
        )
        .child(
            div()
                .id("remote-machine-dialog-body")
                .w_full()
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(body),
        )
        .child(footer)
        .into_any_element();
    Some(dialog_overlay(
        "remote-machine-dialog-overlay",
        sheet,
        |tab: &mut RemoteTab, _window, cx| tab.close_machine_dialog(cx),
        window,
        cx,
    ))
}
