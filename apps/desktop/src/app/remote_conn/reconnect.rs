use futures::StreamExt as _;
use futures::channel::mpsc;

use crate::app::core::*;
use crate::app::helpers::board_gxserver::gxserver_health_and_daemon::*;
use crate::app::helpers::remote::attach::*;
use crate::app::helpers::remote::config::*;
use crate::app::helpers::remote::connect::*;
use crate::app::helpers::remote::kept_port::GpuiRemoteKeptPorts;
use crate::app::helpers::remote::tunnel_and_auth::*;
use crate::app::helpers::remote::types::*;
use crate::app::model::runtime_state::*;
use crate::app::remote_conn::beside::OldLink;
use crate::shared_settings;

impl GhostexGpuiApp {
    pub(crate) fn handle_gpui_reconnect_remote_machine_message(
        &mut self,
        command: &serde_json::Map<String, serde_json::Value>,
        cx: &mut gpui::Context<Self>,
    ) {
        /*
        CDXC:RemoteMachines 2026-06-24-14:34:
        Settings `reconnectRemoteMachine` must mirror the macOS app's Remote gxserver connect button: read the saved remote machine from shared Settings, start/read the remote daemon token over SSH, store only the token in Keychain, then open a checked localhost tunnel. The command may carry only the bounded machine id, install approval flag, and automatic-attempt flag; it must not carry host/user/path/token/password/command/output data from React.

        CDXC:RemoteMachines 2026-06-24-20:08:
        Approved install retries should surface the existing `installing` remote-machine state while Rust uploads/installs the bundled package, but React still provides no SSH details, package paths, commands, tokens, stdout/stderr, or daemon response authority.
        */
        let Some(remote_machine_id) = command
            .get("remoteMachineId")
            .and_then(serde_json::Value::as_str)
            .and_then(gpui_normalize_remote_machine_id)
        else {
            self.dispatch_gpui_sidebar_toast(
                "warning",
                "Remote connect failed",
                "Pick the computer again in the sidebar.",
                cx,
            );
            return;
        };
        let install_approved = command
            .get("installApproved")
            .and_then(serde_json::Value::as_bool)
            == Some(true);
        let automatic = command
            .get("automatic")
            .and_then(serde_json::Value::as_bool)
            == Some(true);
        if !self.remote_reconnect_admit(&remote_machine_id, automatic) {
            return;
        }
        // Another link beside one that fell silent, which stays until this one answers (beside.rs).
        let beside = self
            .gx_store
            .remote_reconnect
            .beside(&remote_machine_id)
            .filter(|_| automatic);
        // What runs on the link that stays keeps its generation (`give_way_to_link_beside`).
        let connect_generation = match beside {
            Some(_) => self
                .remote_gxserver_connect_generations
                .get(&remote_machine_id)
                .copied()
                .unwrap_or_default(),
            None => self.next_gpui_remote_gxserver_connect_generation(&remote_machine_id),
        };
        let settings_snapshot = shared_settings::shared_sidebar_settings_snapshot();
        let config = gpui_remote_machine_config_from_settings(
            settings_snapshot.object(),
            &remote_machine_id,
        );
        if beside.is_none()
            && self
                .source_code_server_runtime
                .target
                .as_ref()
                .is_some_and(|target| {
                    matches!(
                        &target.endpoint,
                        SourceCodeServerRuntimeEndpoint::Remote {
                            remote_machine_id: runtime_machine_id,
                            ..
                        } if runtime_machine_id == &remote_machine_id
                    )
                })
        {
            self.refresh_source_code_server_runtime_child(cx);
            // CDXC:CodeEditor 2026-09-23 WHY:
            // Code owns a separate SSH connection. Restarting it for an automatic API-only reconnect races the old listener's shutdown and can accept that old listener as the new launch's readiness.
            let preserve_code = automatic
                && !install_approved
                && self.source_code_server_runtime.state == SourceCodeServerRuntimeLaunchState::Ready
                && config.as_ref().is_some_and(|config| {
                    !config.disabled && self.source_code_server_runtime.target.as_ref().is_some_and(|target| {
                        matches!(&target.endpoint, SourceCodeServerRuntimeEndpoint::Remote { machine_config, .. } if machine_config == config)
                    })
                });
            if !preserve_code {
                self.stop_source_code_server_runtime(cx);
            }
        }
        if beside.is_none() {
            self.stop_code_runtime_of(&remote_machine_id, automatic && !install_approved, cx);
        }
        let Some(mut config) = config else {
            self.dispatch_gpui_remote_machine_status(remote_machine_id.as_str(), "invalid", cx);
            self.dispatch_gpui_sidebar_toast(
                "warning",
                "Remote connect failed",
                "The saved remote machine is missing or incomplete.",
                cx,
            );
            return;
        };
        // Settings > Devices > the machine's Update gxserver or Reinstall: replace the package Ghostex installed there.
        let reinstalling = !automatic
            && command
                .get("reinstall")
                .and_then(serde_json::Value::as_bool)
                == Some(true);
        config.reinstall_package = reinstalling;
        if automatic && config.disabled {
            if let Some(number) = beside {
                self.gx_store
                    .remote_reconnect
                    .end_beside(&remote_machine_id, number);
            }
            self.stop_gpui_remote_gxserver_connection(&remote_machine_id);
            self.dispatch_gpui_remote_machine_status(
                remote_machine_id.as_str(),
                "disconnected",
                cx,
            );
            return;
        }

        let silent_retry = automatic
            && !install_approved
            && !reinstalling
            && !self
                .remote_gxserver_connections
                .contains_key(remote_machine_id.as_str())
            && self
                .remote_machine_connect_states
                .get(remote_machine_id.as_str())
                .is_some_and(|state| gpui_remote_gxserver_status_state_is_broken(state.as_str()));
        if !silent_retry && beside.is_none() {
            self.stop_gpui_remote_gxserver_connection(&remote_machine_id);
            let status_state = if install_approved || reinstalling {
                "installing"
            } else {
                GpuiRemoteGxserverConnectState::Connecting.wire_status_state()
            };
            self.dispatch_gpui_remote_machine_status(remote_machine_id.as_str(), status_state, cx);
        }
        if !automatic {
            // CDXC:Notices 2026-11-06: the toasts name the computer, never "GPUI" or "gxserver" (Q1410, Q1412).
            let machine = saved_machine_name(&remote_machine_id);
            let (title, description) = if install_approved {
                (
                    format!("Setting up Ghostex on {machine}…"),
                    "This takes a minute the first time.",
                )
            } else if reinstalling {
                (format!("Updating Ghostex on {machine}…"), "")
            } else {
                (format!("Connecting to {machine}…"), "")
            };
            self.dispatch_gpui_sidebar_toast("info", &title, description, cx);
        }
        let (progress_tx, mut progress_rx) = mpsc::unbounded::<GpuiRemoteGxserverConnectProgress>();
        let progress_remote_machine_id = remote_machine_id.clone();
        cx.spawn(async move |this, cx| {
            while let Some(progress) = progress_rx.next().await {
                let should_continue = this
                    .update(cx, |this, cx| {
                        if !this.gpui_remote_gxserver_connect_generation_is_current(
                            progress_remote_machine_id.as_str(),
                            connect_generation,
                        ) {
                            return false;
                        }
                        // Another attempt beside the same link took this one's place.
                        if beside.is_some()
                            && this
                                .gx_store
                                .remote_reconnect
                                .beside(progress_remote_machine_id.as_str())
                                != beside
                        {
                            return false;
                        }
                        let in_progress = this
                            .remote_machine_connect_states
                            .get(progress_remote_machine_id.as_str())
                            .is_some_and(|state| {
                                gpui_remote_gxserver_status_state_is_connect_progress(
                                    state.as_str(),
                                )
                            })
                            || this
                                .gx_store
                                .remote_reconnect
                                .is_in_flight(progress_remote_machine_id.as_str());
                        if !in_progress {
                            return false;
                        }
                        let connecting =
                            matches!(progress.state, GpuiRemoteGxserverConnectState::Connecting);
                        if let Some(may_install) = progress.may_install {
                            // Turned off or removed in Settings meanwhile.
                            if !this
                                .gx_store
                                .remote_reconnect
                                .is_in_flight(progress_remote_machine_id.as_str())
                            {
                                return false;
                            }
                            this.gx_store
                                .remote_reconnect
                                .note_installing(progress_remote_machine_id.as_str());
                            let _ = may_install.send(());
                        }
                        // A computer whose own link is still there stays connected meanwhile.
                        let has_link = beside.is_some()
                            && this
                                .remote_gxserver_connections
                                .contains_key(progress_remote_machine_id.as_str());
                        // And every attempt has said already that it connects or installs.
                        if has_link || connecting {
                            return true;
                        }
                        this.dispatch_gpui_remote_machine_status(
                            progress_remote_machine_id.as_str(),
                            progress.state.wire_status_state(),
                            cx,
                        );
                        true
                    })
                    .unwrap_or(false);
                if !should_continue {
                    break;
                }
            }
        })
        .detach();
        let pairing_machine_id = remote_machine_id.clone();
        let old_port = beside.and_then(|_| {
            self.remote_gxserver_connections
                .get(&remote_machine_id)
                .map(|connection| connection.local_port)
        });
        // Run blocking SSH connect on its own OS thread instead of GPUI's shared background
        // executor pool so an unreachable remote computer never starves UI-adjacent background work.
        let (result_tx, result_rx) = futures::channel::oneshot::channel();
        let spawned = std::thread::Builder::new()
            .name("ghostex-remote-connect".into())
            .spawn(move || {
                let old_link = old_port.map(OldLink::ask);
                let easy_connect = config.uses_easy_connect();
                let mut result =
                    gpui_connect_remote_gxserver(config, install_approved, Some(progress_tx));
                if easy_connect
                    && matches!(
                        result.state,
                        GpuiRemoteGxserverConnectState::SshFailed
                            | GpuiRemoteGxserverConnectState::TunnelFailed
                    )
                    && waits_to_pair_again(&pairing_machine_id)
                {
                    result.state = GpuiRemoteGxserverConnectState::PairingRequired;
                    result.message = format!(
                        "Since Ghostex 11.1, {name}'s Easy Connect lets in only computers paired with it, so this one is turned away. On {name}, open Settings > Devices and copy its Easy Connect code, then paste it into this machine's Easy Connect code here (Settings > Devices, Edit) and Save, or use Pair in the pair-again notice.",
                        name = saved_machine_name(&pairing_machine_id)
                    );
                }
                // Only a new link that works can take the old one's place.
                let old_link_answered = old_link.is_some_and(|old_link| {
                    matches!(result.state, GpuiRemoteGxserverConnectState::Connected)
                        && old_link.answered()
                });
                let _ = result_tx.send((result, old_link_answered));
            })
            .is_ok();
        if !spawned {
            self.finish_gpui_reconnect_remote_machine(
                remote_machine_id,
                connect_generation,
                beside.map(|number| (number, true)),
                automatic,
                reinstalling,
                GpuiRemoteGxserverConnectResult::without_connection(
                    GpuiRemoteGxserverConnectState::SshFailed,
                    "Could not start the remote connection worker.",
                ),
                cx,
            );
            return;
        }
        cx.spawn(async move |this, cx| {
            let Ok((result, old_link_answered)) = result_rx.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.finish_gpui_reconnect_remote_machine(
                    remote_machine_id,
                    connect_generation,
                    beside.map(|number| (number, old_link_answered)),
                    automatic,
                    reinstalling,
                    result,
                    cx,
                );
            });
        })
        .detach();
    }

    pub(crate) fn finish_gpui_reconnect_remote_machine(
        &mut self,
        remote_machine_id: String,
        connect_generation: u64,
        beside: Option<(u64, bool)>,
        automatic: bool,
        reinstalling: bool,
        mut result: GpuiRemoteGxserverConnectResult,
        cx: &mut gpui::Context<Self>,
    ) {
        if !self.gpui_remote_gxserver_connect_generation_is_current(
            remote_machine_id.as_str(),
            connect_generation,
        ) {
            result.terminate_connection();
            return;
        }
        if let Some((number, old_link_answered)) = beside
            && !self.take_link_beside(
                &remote_machine_id,
                number,
                result.state,
                old_link_answered,
                cx,
            )
        {
            result.terminate_connection();
            return;
        }
        match result.state {
            GpuiRemoteGxserverConnectState::Connected => {
                if let Some(mut connection) = result.connection {
                    connection.kept_ports = GpuiRemoteKeptPorts::lead(
                        gpui_remote_gxserver_earlier_ports(
                            &remote_machine_id,
                            connection.local_port,
                        ),
                        connection.local_port,
                    );
                    /*
                    Reconnects replace the machine's connection entry. The
                    outgoing connection owns an `ssh -N` tunnel child that
                    nothing kills on drop, so terminate it explicitly or every
                    reconnect leaks a live tunnel process.
                    */
                    let replaced_holder_id = self
                        .remote_gxserver_connections
                        .insert(remote_machine_id.clone(), connection)
                        .map(|mut replaced| {
                            let holder_id = replaced.holder_id;
                            replaced.terminate();
                            holder_id
                        });
                    self.restart_gpui_remote_gxserver_presentation_stream(
                        remote_machine_id.clone(),
                        cx,
                    );
                    self.remote_reconnect_learn_door(&remote_machine_id, cx);
                    // Its Ghostex version and update, for the machine tab and Settings > Devices (app_update.rs).
                    self.refresh_remote_app_update(remote_machine_id.clone(), cx);
                    // Its sidebar meters read again now, so cards faded while it was away clear
                    // without waiting for the 30-second poll (titlebar/account_usage.rs).
                    self.refresh_titlebar_accounts(cx);
                    // Agents here can use the machine, and the machine's agents this computer.
                    self.renew_connected_computers(true, cx);
                    if let Some(replaced_holder_id) = replaced_holder_id {
                        self.release_replaced_connected_computer_holder(
                            remote_machine_id.as_str(),
                            replaced_holder_id,
                        );
                    }
                    let reconnects_active_remote_docs = self
                        .latest_sidebar_project_snapshot
                        .as_ref()
                        .and_then(|snapshot| snapshot.active_project_id.as_ref())
                        .and_then(|project_id| {
                            gpui_remote_project_reference_from_project_id(project_id.0.as_str())
                        })
                        .is_some_and(|reference| reference.remote_machine_id == remote_machine_id);
                    if reconnects_active_remote_docs {
                        /*
                        The synthetic Docs resource handler captures the exact
                        tunnel target that owns it. Recreate only the active
                        remote Docs surface after reconnect so resource reads
                        use the replacement tunnel instead of a dead port/token.
                        */
                        self.remove_project_workarea_runtime_cef_surface(
                            ProjectWorkareaCefSurfaceSlotKey::Manage,
                            cx,
                        );
                        self.ensure_project_workarea_runtime_cef_surfaces_for_current_context(cx);
                    }
                    if reconnects_active_remote_docs {
                        /*
                        CDXC:RemoteMachines 2026-08-29:
                        The titlebar Actions snapshot for a remote project is
                        read from the machine that owns it, so any refresh that
                        ran while the tunnel was down came back empty. The
                        active project id is unchanged by a reconnect, so the
                        active-project path will not re-run that read — do it
                        here, where the tunnel just became usable.
                        */
                        self.refresh_titlebar_actions_in_background(cx);
                    }
                    self.ensure_source_code_server_runtime_for_current_context(cx);
                    // Restored chat panes cannot create their page until the remote bootstrap is available.
                    self.reconcile_agents_pane_surfaces(cx);
                }
                self.dispatch_gpui_remote_machine_status(
                    remote_machine_id.as_str(),
                    "connected",
                    cx,
                );
                if self
                    .browser_tabs
                    .tabs
                    .iter()
                    .any(|tab| tab.remote_machine_id.as_deref() == Some(remote_machine_id.as_str()))
                {
                    self.ensure_remote_browser_tunnel(&remote_machine_id, true, cx);
                }
                self.keep_passed_on_ports(cx);
                /*
                A connect may have installed or upgraded the remote package, so
                refresh the version Settings shows next to its Install/Update
                action instead of leaving the pre-connect answer on screen.
                */
                self.probe_gpui_remote_gxserver_install(remote_machine_id.clone(), cx);
                if !automatic {
                    let machine = saved_machine_name(&remote_machine_id);
                    let title = if reinstalling {
                        format!("Updated Ghostex on {machine}")
                    } else {
                        format!("Connected to {machine}")
                    };
                    self.dispatch_gpui_sidebar_toast("success", &title, "", cx);
                }
            }
            GpuiRemoteGxserverConnectState::InstallApprovalRequired => {
                self.dispatch_gpui_remote_machine_status(
                    remote_machine_id.as_str(),
                    "installApprovalRequired",
                    cx,
                );
                self.dispatch_gpui_sidebar_toast(
                    "warning",
                    "Install approval required",
                    "Ghostex isn't installed on that computer yet. Approve to install it there.",
                    cx,
                );
                self.open_gpui_remote_gxserver_install_modal(remote_machine_id, cx);
            }
            // A login refused while the machine's password was being saved was made without it:
            // the save starts the connect again once the password lands
            // (`finish_gpui_remote_machine_password_save`).
            GpuiRemoteGxserverConnectState::AuthFailed
                if crate::app::remote_conn::settings_and_install_probe::wait_for_password_being_saved(
                    &remote_machine_id,
                ) => {}
            _ => {
                self.dispatch_gpui_remote_machine_status_with_message(
                    remote_machine_id.as_str(),
                    result.state.wire_status_state(),
                    Some(result.message.as_str()),
                    cx,
                );
                // Nothing in the sidebar says it while the computer is reached over its link, and
                // this one isn't tried again by itself.
                if automatic
                    && matches!(result.state, GpuiRemoteGxserverConnectState::AuthFailed)
                    && result.message == GPUI_REMOTE_PASSWORD_UNREADABLE_MESSAGE
                    && first_unreadable_password(&remote_machine_id)
                {
                    let name = gpui_remote_machine_name_from_settings(&remote_machine_id)
                        .unwrap_or_else(|| "a saved computer".to_string());
                    self.dispatch_gpui_sidebar_toast(
                        result.state.toast_level(),
                        &format!("Can't sign in to {name}"),
                        result.message.as_str(),
                        cx,
                    );
                }
                if !automatic {
                    self.dispatch_gpui_sidebar_toast(
                        result.state.toast_level(),
                        result.state.toast_title(),
                        result.message.as_str(),
                        cx,
                    );
                }
            }
        }
    }
}

/// Whether this run has not said yet that `machine_id`'s saved password can't be read: every
/// window connects on its own.
fn first_unreadable_password(machine_id: &str) -> bool {
    static SAID: std::sync::Mutex<std::collections::BTreeSet<String>> =
        std::sync::Mutex::new(std::collections::BTreeSet::new());
    SAID.lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(machine_id.to_owned())
}

/*
CDXC:RemotePairing 2026-11-08 WHY:
GitHub #508: since 11.1 an empty Easy Connect allow-list is closed (server/src/tailcat/supervisor.rs
`served_allow_list`), so a computer that reached another through Easy Connect before the update is
turned away ("ignoring meow") until it pairs again. Its dial then failed like an unreachable host,
`sshFailed`, which the reconnect ladder retries every minute for ever: the other computer's log
showed the refused/direct pair about every 80 s for an hour, and the user was told nothing they
could act on. A failed dial of a machine the pair-again notice still lists as waiting now says to
pair again and stops retrying (`pairingRequired`); a machine on the other computer's list by hand
connects as before and never gets here.
*/
/// Whether the pair-again notice (this computer's gxserver) still lists Easy Connect machine
/// `machine_id` as waiting to pair again. Blocking: called on a background thread.
fn waits_to_pair_again(machine_id: &str) -> bool {
    let Ok(view) = gpui_gxserver_rpc_result(
        crate::app::gx_store::security_notice::SECURITY_NOTICE_ENDPOINT,
        &serde_json::json!({ "op": "read" }),
        std::time::Duration::from_secs(5),
    ) else {
        return false;
    };
    view["computers"].as_array().is_some_and(|rows| {
        rows.iter().any(|row| {
            row["id"].as_str() == Some(machine_id)
                && matches!(row["status"].as_str(), Some("waiting" | "pending"))
        })
    })
}

/// The name the remote computer was saved under in Settings, or "the other computer".
fn saved_machine_name(machine_id: &str) -> String {
    crate::shared_settings::shared_sidebar_settings_snapshot()
        .object()
        .get("remoteMachines")
        .and_then(serde_json::Value::as_array)
        .and_then(|machines| {
            machines.iter().find(|machine| {
                machine.get("id").and_then(serde_json::Value::as_str) == Some(machine_id)
            })
        })
        .and_then(|machine| machine.get("name").and_then(serde_json::Value::as_str))
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| "the other computer".to_string())
}
