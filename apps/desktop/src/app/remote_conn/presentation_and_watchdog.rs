use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;

use futures::StreamExt as _;
use futures::channel::mpsc;

use crate::app::core::*;
use crate::app::helpers::os_cli::process_and_constants::*;
use crate::app::helpers::remote::browser_tunnel::*;
use crate::app::helpers::remote::easy_connect_forward::*;
use crate::app::helpers::remote::link_log::*;
use crate::app::helpers::remote::tunnel_liveness::*;
use crate::app::helpers::remote::tunnel_stop;
use crate::app::helpers::remote::types::*;
use crate::app::helpers::remote::websocket_presentation::*;
use crate::app::model::runtime_state::*;

impl GhostexGpuiApp {
    /// Asks the store's client for that machine for a full snapshot, after a remote add, clone,
    /// restore or command pane attach that the machine's stream may not have reported.
    ///
    /// CDXC:RemoteMachines 2026-09-25 WHY:
    /// This read used to fetch `/api/readPresentationSnapshot` for the app runtime's copy of the
    /// machine, which is gone. The machine the sidebar draws is the Rust store's
    /// (gx_store/remote_clients.rs), so the same pull is its resubscribe, on its own socket, or with
    /// its next connect when that socket is the broken part (CDXC:AddProject 2026-07-30).
    pub(crate) fn refresh_gpui_remote_gxserver_presentation_in_background(
        &mut self,
        remote_machine_id: &str,
    ) {
        self.gx_store
            .remote
            .request_full_snapshot(remote_machine_id);
    }

    pub(crate) fn next_gpui_remote_gxserver_connect_generation(
        &mut self,
        remote_machine_id: &str,
    ) -> u64 {
        let generation = self
            .remote_gxserver_connect_generations
            .entry(remote_machine_id.to_string())
            .or_insert(0);
        *generation = generation.wrapping_add(1);
        if *generation == 0 {
            *generation = 1;
        }
        *generation
    }

    pub(crate) fn gpui_remote_gxserver_connect_generation_is_current(
        &self,
        remote_machine_id: &str,
        generation: u64,
    ) -> bool {
        self.remote_gxserver_connect_generations
            .get(remote_machine_id)
            .copied()
            == Some(generation)
    }

    pub(crate) fn next_gpui_remote_gxserver_presentation_stream_generation(&mut self) -> u64 {
        self.remote_gxserver_presentation_stream_generation = self
            .remote_gxserver_presentation_stream_generation
            .wrapping_add(1);
        if self.remote_gxserver_presentation_stream_generation == 0 {
            self.remote_gxserver_presentation_stream_generation = 1;
        }
        self.remote_gxserver_presentation_stream_generation
    }

    pub(crate) fn gpui_remote_gxserver_presentation_stream_is_current(
        &self,
        remote_machine_id: &str,
        generation: u64,
    ) -> bool {
        self.remote_gxserver_connections
            .get(remote_machine_id)
            .and_then(|connection| connection.presentation_stream_generation)
            == Some(generation)
    }

    pub(crate) fn restart_gpui_remote_gxserver_presentation_stream(
        &mut self,
        remote_machine_id: String,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if !self
            .remote_gxserver_connections
            .contains_key(remote_machine_id.as_str())
        {
            return false;
        }
        let generation = self.next_gpui_remote_gxserver_presentation_stream_generation();
        let cancel = Arc::new(AtomicBool::new(false));
        let target = {
            let Some(connection) = self
                .remote_gxserver_connections
                .get_mut(remote_machine_id.as_str())
            else {
                return false;
            };
            if let Some(previous_cancel) = connection.presentation_stream_cancel.as_ref() {
                previous_cancel.store(true, Ordering::SeqCst);
            }
            let target = connection.request_target();
            connection.presentation_stream_cancel = Some(cancel.clone());
            connection.presentation_stream_generation = Some(generation);
            target
        };
        self.start_gpui_remote_gxserver_presentation_stream(
            remote_machine_id,
            target,
            generation,
            cancel,
            cx,
        );
        true
    }

    /// Starts the quiet sign-of-life event stream for a connected remote machine.
    ///
    /// CDXC:RemoteMachines 2026-12-28 WHY:
    /// The stream loop blocks synchronously on `TcpStream::read` for the lifetime of the connection (`websocket_presentation.rs`). Running it on `cx.background_executor()` permanently pins one pool worker per connected computer per window; once that count reaches the pool size (`available_parallelism().max(2)` on Linux), every `background_executor().spawn()` and `background_executor().timer()` in the app stops because GPUI's `BackgroundExecutor::timer` wraps the scheduler timer in `self.spawn(...)` — halting toasts, undo countdowns, delayed sends/saves, and remote reconnect watchdogs. Keep the loop on its own OS thread, matching `ghostex-remote-connect` and `ghostex-remote-probe`.
    pub(crate) fn start_gpui_remote_gxserver_presentation_stream(
        &mut self,
        remote_machine_id: String,
        target: GpuiRemoteGxserverRequestTarget,
        generation: u64,
        cancel: Arc<AtomicBool>,
        cx: &mut gpui::Context<Self>,
    ) {
        /*
        CDXC:RemoteMachines 2026-06-24-19:54:
        A connected remote machine keeps one quiet event stream open through its localhost SSH tunnel as a sign of life (websocket_presentation.rs). A terminal stream failure enters the shared broken-status funnel, which tears down the stale tunnel before the sidebar schedules a full reconnect.
        */
        let (tx, mut rx) = mpsc::unbounded::<GpuiRemoteGxserverPresentationStreamMessage>();
        let spawned = std::thread::Builder::new()
            .name("ghostex-remote-stream".into())
            .spawn(move || {
                gpui_remote_gxserver_presentation_stream_loop(target, cancel, tx);
            })
            .is_ok();
        if !spawned {
            return;
        }
        cx.spawn(async move |this, cx| {
            while let Some(message) = rx.next().await {
                let should_continue = this
                    .update(cx, |this, cx| {
                        if !this.gpui_remote_gxserver_presentation_stream_is_current(
                            remote_machine_id.as_str(),
                            generation,
                        ) {
                            return false;
                        }
                        match message {
                            GpuiRemoteGxserverPresentationStreamMessage::Failed => {
                                this.note_gpui_remote_link_ended(
                                    remote_machine_id.as_str(),
                                    GpuiRemoteLinkEnd::LiveStreamFailed,
                                );
                                this.dispatch_gpui_remote_machine_status(
                                    remote_machine_id.as_str(),
                                    GpuiRemoteGxserverConnectState::PresentationStreamFailed
                                        .wire_status_state(),
                                    cx,
                                );
                                false
                            }
                            GpuiRemoteGxserverPresentationStreamMessage::ServerStaysAway => {
                                this.start_remote_gxserver_beside(&remote_machine_id);
                                true
                            }
                            GpuiRemoteGxserverPresentationStreamMessage::Silent => {
                                this.note_remote_link_silent(&remote_machine_id, true, false, cx);
                                true
                            }
                            GpuiRemoteGxserverPresentationStreamMessage::Answers => {
                                this.note_remote_link_silent(&remote_machine_id, false, false, cx);
                                true
                            }
                        }
                    })
                    .unwrap_or(false);
                if !should_continue {
                    break;
                }
            }
        })
        .detach();
    }

    pub(crate) fn start_gpui_remote_gxserver_watchdog(&mut self, cx: &mut gpui::Context<Self>) {
        self.start_network_watch(cx);
        /*
        CDXC:RemoteMachines 2026-11-10 WHY:
        A tunnel whose SSH exited was found only at the watchdog's next health check, up to 15 s later, during which the computer still read as connected while every request to it failed. An exited process costs nothing to notice, so it is looked for every 2 s and the reconnect starts then.
        */
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(GPUI_REMOTE_GXSERVER_TUNNEL_EXIT_CHECK_INTERVAL)
                    .await;
                if this
                    .update(cx, |this, cx| {
                        this.drop_exited_gpui_remote_gxserver_tunnels(cx)
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(GPUI_REMOTE_GXSERVER_WATCHDOG_INTERVAL)
                    .await;
                if this
                    .update(cx, |this, cx| {
                        this.validate_gpui_remote_gxserver_connections(false, cx);
                        this.keep_passed_on_ports(cx);
                        // A connected machine's Ghostex version and update, read again every half hour (app_update.rs).
                        this.refresh_expired_remote_app_updates(cx);
                        // Connected computers' registrations, renewed once a minute (connected_computers.rs).
                        this.renew_connected_computers(false, cx);
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    /// Drops every connection whose tunnel SSH exited, which starts its reconnect.
    pub(crate) fn drop_exited_gpui_remote_gxserver_tunnels(
        &mut self,
        cx: &mut gpui::Context<Self>,
    ) {
        let exited_machine_ids = self
            .remote_gxserver_connections
            .iter_mut()
            .filter_map(|(machine_id, connection)| {
                // A forward in the user's own SSH master has no ssh process to watch; the health
                // probe below is what notices its master going away (GitHub #496).
                connection
                    .child
                    .as_mut()
                    .is_some_and(|child| !matches!(child.try_wait(), Ok(None)))
                    .then(|| machine_id.clone())
            })
            .collect::<Vec<_>>();
        for machine_id in exited_machine_ids {
            self.note_gpui_remote_link_ended(machine_id.as_str(), GpuiRemoteLinkEnd::TunnelExited);
            self.stop_gpui_remote_gxserver_connection(machine_id.as_str());
            self.dispatch_gpui_remote_machine_status_with_message(
                machine_id.as_str(),
                "disconnected",
                Some("The remote SSH tunnel disconnected."),
                cx,
            );
        }
    }

    pub(crate) fn validate_gpui_remote_gxserver_connections(
        &mut self,
        wake_validation: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        self.drop_exited_gpui_remote_gxserver_tunnels(cx);

        let probes = self
            .remote_gxserver_connections
            .iter()
            .filter_map(|(machine_id, connection)| {
                if !wake_validation
                    && self
                        .remote_gxserver_watchdog_probes_in_flight
                        .contains(machine_id)
                {
                    return None;
                }
                let generation = self
                    .remote_gxserver_connect_generations
                    .get(machine_id)
                    .copied()?;
                Some((machine_id.clone(), generation, connection.request_target()))
            })
            .collect::<Vec<_>>();
        for (machine_id, generation, target) in probes {
            self.validate_gpui_remote_gxserver_connection_one(
                machine_id,
                generation,
                target,
                wake_validation,
                cx,
            );
        }
    }

    fn validate_gpui_remote_gxserver_connection_by_id(
        &mut self,
        machine_id: &str,
        wake_validation: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        self.drop_exited_gpui_remote_gxserver_tunnels(cx);
        if !wake_validation
            && self
                .remote_gxserver_watchdog_probes_in_flight
                .contains(machine_id)
        {
            return;
        }
        let Some(connection) = self.remote_gxserver_connections.get(machine_id) else {
            return;
        };
        let Some(generation) = self
            .remote_gxserver_connect_generations
            .get(machine_id)
            .copied()
        else {
            return;
        };
        let target = connection.request_target();
        self.validate_gpui_remote_gxserver_connection_one(
            machine_id.to_string(),
            generation,
            target,
            wake_validation,
            cx,
        );
    }

    fn validate_gpui_remote_gxserver_connection_one(
        &mut self,
        machine_id: String,
        generation: u64,
        target: GpuiRemoteGxserverRequestTarget,
        wake_validation: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        if !wake_validation {
            self.remote_gxserver_watchdog_probes_in_flight
                .insert(machine_id.clone());
        }
        let (tx, rx) = futures::channel::oneshot::channel();
        let spawn_ok = std::thread::Builder::new()
            .name("ghostex-remote-probe".into())
            .spawn(move || {
                let probe = gpui_remote_health_probe(
                    target.local_port,
                    target.token.as_str(),
                    GPUI_REMOTE_GXSERVER_HEALTH_TIMEOUT,
                );
                // A chat read or sidebar call answered since the last probe proves the
                // tunnel too, which matters when a big read holds the link.
                let answered_meanwhile = gpui_remote_tunnel_answered_within(
                    target.local_port,
                    GPUI_REMOTE_GXSERVER_WATCHDOG_INTERVAL + GPUI_REMOTE_GXSERVER_HEALTH_TIMEOUT,
                );
                let _ = tx.send((target.local_port, probe, answered_meanwhile));
            })
            .is_ok();
        if !spawn_ok {
            if !wake_validation {
                self.remote_gxserver_watchdog_probes_in_flight
                    .remove(&machine_id);
            }
            return;
        }
        cx.spawn(async move |this, cx| {
            let outcome = rx.await.ok();
            let _ = this.update(cx, |this, cx| {
                if !wake_validation {
                    this.remote_gxserver_watchdog_probes_in_flight
                        .remove(&machine_id);
                }
                let Some((local_port, probe, answered_meanwhile)) = outcome else {
                    return;
                };
                if !this.gpui_remote_gxserver_connect_generation_is_current(
                    machine_id.as_str(),
                    generation,
                ) {
                    return;
                }
                let Some(connection) = this
                    .remote_gxserver_connections
                    .get_mut(machine_id.as_str())
                else {
                    return;
                };
                if connection.local_port != local_port {
                    return;
                }
                // Slow is still connected: the sidebar, the chat and the terminal (which has
                // its own SSH) keep agreeing that the machine is there (GitHub #361). After
                // a wake a tunnel gets a second check before it is replaced
                // (CDXC:RemoteMachines 2026-11-10 in tunnel_liveness.rs).
                let verdict = if wake_validation {
                    connection
                        .liveness
                        .record_after_wake(&probe, answered_meanwhile)
                } else {
                    connection.liveness.record(&probe, answered_meanwhile)
                };
                match verdict {
                    // Only this probe's own answer: right after a wake "answered meanwhile" can be
                    // an answer from before the sleep.
                    GpuiRemoteTunnelVerdict::Live => {
                        if matches!(probe, GpuiRemoteHealthProbe::Healthy(_)) {
                            this.note_remote_contact(&machine_id, cx);
                        }
                    }
                    GpuiRemoteTunnelVerdict::Slow if wake_validation => {
                        let recheck_machine = machine_id.clone();
                        cx.spawn(async move |this, cx| {
                            cx.background_executor()
                                .timer(GPUI_REMOTE_GXSERVER_WAKE_RECHECK_DELAY)
                                .await;
                            let _ = this.update(cx, |this, cx| {
                                this.validate_gpui_remote_gxserver_connection_by_id(
                                    recheck_machine.as_str(),
                                    true,
                                    cx,
                                );
                            });
                        })
                        .detach();
                    }
                    GpuiRemoteTunnelVerdict::Slow => {}
                    GpuiRemoteTunnelVerdict::Dropped => {
                        let reason = if connection.liveness.dropped_after_wake() {
                            GpuiRemoteLinkEnd::WakeUnconfirmed
                        } else if matches!(probe, GpuiRemoteHealthProbe::NoAnswer) {
                            GpuiRemoteLinkEnd::HealthUnanswered
                        } else {
                            GpuiRemoteLinkEnd::HealthRefused
                        };
                        this.note_gpui_remote_link_ended(machine_id.as_str(), reason);
                        this.stop_gpui_remote_gxserver_connection(machine_id.as_str());
                        this.dispatch_gpui_remote_machine_status_with_message(
                            machine_id.as_str(),
                            "disconnected",
                            Some("The remote gxserver tunnel stopped responding."),
                            cx,
                        );
                    }
                }
            });
        })
        .detach();
    }

    pub(crate) fn stop_gpui_remote_gxserver_connection(&mut self, remote_machine_id: &str) {
        self.remote_gxserver_watchdog_probes_in_flight
            .remove(remote_machine_id);
        self.remote_attach_requests
            .cancel_machine(remote_machine_id);
        self.pending_keep_view_remote_focus
            .retain(|key| key.remote_machine_id != remote_machine_id);
        self.stop_remote_browser_tunnel(remote_machine_id);
        if let Some(mut connection) = self.remote_gxserver_connections.remove(remote_machine_id) {
            let holder_id = connection.holder_id;
            // Cancel stream immediately, then run `ssh -O cancel` and child reaping off the UI thread.
            if let Some(cancel) = connection.presentation_stream_cancel.as_ref() {
                cancel.store(true, std::sync::atomic::Ordering::SeqCst);
            }
            tunnel_stop::stop_in_background(remote_machine_id, move || connection.terminate());
            self.unregister_connected_computer(remote_machine_id, holder_id);
        }
        // Its sidebar meters stop counting its accounts' last state (CDXC:AgentProviders 2026-11-19
        // in titlebar/account_usage.rs `signed_out`): a dropped computer's stale "signed out"
        // can't keep a card amber.
        crate::app::titlebar::account_usage::flag_stopped_machine_accounts(
            &mut self.titlebar_accounts,
            remote_machine_id,
        );
        // The machine's Easy Connect forwarder stays: its terminals and the other windows'
        // connections ride on it (CDXC:RemotePairing 2026-11-10 in easy_connect_forward.rs).
    }

    pub(crate) fn stop_all_gpui_remote_gxserver_connections(&mut self) {
        self.take_all_gpui_remote_gxserver_connections().stop();
    }

    /// Takes every remote link out of the app, still open, with the app's bookkeeping for them
    /// done; they close when the returned links are stopped or dropped. The quit closes them only
    /// after its pages saved over them (`flush_gpui_quit_persistence`).
    pub(crate) fn take_all_gpui_remote_gxserver_connections(&mut self) -> RemoteLinksToClose {
        self.remote_gxserver_watchdog_probes_in_flight.clear();
        self.remote_attach_requests.clear();
        self.pending_keep_view_remote_focus.clear();
        let tunnels: Vec<_> = self
            .remote_browser
            .tunnels
            .drain()
            .map(|(_, tunnel)| tunnel)
            .collect();
        let mut connections = Vec::new();
        let drained: Vec<_> = self.remote_gxserver_connections.drain().collect();
        for (machine_id, connection) in drained {
            self.unregister_connected_computer(&machine_id, connection.holder_id);
            crate::app::titlebar::account_usage::flag_stopped_machine_accounts(
                &mut self.titlebar_accounts,
                &machine_id,
            );
            connections.push(connection);
        }
        RemoteLinksToClose {
            tunnels,
            connections,
            // The Easy Connect forwarders are process-wide, shared with another open window's
            // connection to the same machine (app/workspace_windows/).
            last_window: self.is_last_workspace_window(),
        }
    }
}

/// Remote links taken out of the app (`take_all_gpui_remote_gxserver_connections`), closed by
/// `stop` or, at the latest, when dropped.
pub(crate) struct RemoteLinksToClose {
    tunnels: Vec<Arc<RemoteBrowserTunnel>>,
    connections: Vec<GpuiRemoteGxserverConnection>,
    last_window: bool,
}

impl RemoteLinksToClose {
    pub(crate) fn stop(mut self) {
        self.close();
    }

    fn close(&mut self) {
        for tunnel in self.tunnels.drain(..) {
            // Another window may still use this tunnel. The last window must
            // stop it even when a temporary background reference is still held.
            if self.last_window || !tunnel.is_alive() {
                tunnel.stop();
            }
            // Otherwise the last owner's Drop stops it synchronously.
        }
        for mut connection in self.connections.drain(..) {
            connection.terminate();
        }
        if std::mem::take(&mut self.last_window) {
            tunnel_stop::wait_for_stops(None);
            gpui_stop_all_easy_connect_forwards();
        }
    }
}

impl Drop for RemoteLinksToClose {
    fn drop(&mut self) {
        self.close();
    }
}
