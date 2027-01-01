//! The on-demand code-server runtime behind the Code view: starting it for the current
//! project, finishing and retrying its load, stopping it, and installing or uninstalling its
//! component. Moved verbatim out of `app/workarea.rs` on 2026-09-20.

use crate::app::consts::*;
use crate::app::core::*;
use crate::app::helpers::os_cli::source_code_server_port_holder::*;
use crate::app::helpers::os_cli::source_code_server_spawn::*;
use crate::app::helpers::remote::attach::*;
use crate::app::helpers::remote::config::*;
use crate::app::helpers::remote::source_code_server::*;
use crate::app::helpers::remote::tunnel_and_auth::*;
use crate::app::helpers::source_server::*;
use crate::app::model::runtime_state::*;
use crate::app::model::titlebar_mode::*;
use crate::component_store;
use crate::prelude::*;
use crate::shared_settings;
use crate::support_logs;
use anyhow::Result;
use futures::StreamExt as _;
use futures::channel::mpsc;
use std::time::Instant;

impl GhostexGpuiApp {
    fn trace_source_runtime_state(&self, phase: &str) {
        let snapshot = self.latest_sidebar_project_snapshot.as_ref();
        let remote = snapshot
            .and_then(|snapshot| snapshot.active_project_id.as_ref())
            .and_then(|id| gpui_remote_project_reference_from_project_id(&id.0));
        let connection = remote.as_ref().and_then(|remote| {
            self.remote_gxserver_connections
                .get(&remote.remote_machine_id)
        });
        let surface = self
            .project_workarea_runtime_cef_surfaces
            .get(&ProjectWorkareaCefSurfaceSlotKey::Source);
        support_logs::append_for_scenario(
            support_logs::GpuiSupportLog::SidebarRefresh,
            "native.sidebar.refresh",
            "gpui.codeRuntime.state",
            serde_json::json!({
                "phase": phase,
                "activeMode": format!("{:?}", self.active_mode),
                "awake": self.project_editor_shell.is_mode_awake(TitlebarMode::Source),
                "mayBeVisible": self.project_workarea_runtime_cef_surface_may_be_visible(ProjectWorkareaCefSurfaceSlotKey::Source),
                "hasSnapshot": snapshot.is_some(),
                "hasProject": snapshot.is_some_and(|snapshot| snapshot.active_project_id.is_some()),
                "hasSourceIdentity": snapshot.is_some_and(|snapshot| snapshot.surface_ids.source_workarea_id.is_some()),
                "hasProjectPath": snapshot.is_some_and(|snapshot| snapshot.in_memory_project_path.is_some()),
                "sourceAvailable": snapshot.is_some_and(|snapshot| snapshot.feature_availability.source),
                "quickProjectless": snapshot.is_some_and(|snapshot| snapshot.is_quick_projectless),
                "remote": remote.is_some(),
                "connected": connection.is_some(),
                "hasComponentPlatform": connection.is_some_and(|connection| connection.code_server_component_platform.is_some()),
                "hasTarget": snapshot.and_then(|snapshot| self.source_code_server_runtime_target(snapshot)).is_some(),
                "runtimeState": format!("{:?}", self.source_code_server_runtime.state),
                "generation": self.source_code_server_runtime.generation,
                "hasChild": self.source_code_server_runtime.child.is_some(),
                "hasSurface": surface.is_some(),
                "pageReady": surface.is_some_and(|surface| surface.page_ready()),
            }),
        );
    }

    pub(crate) fn ensure_source_code_server_runtime_for_current_context(
        &mut self,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        /*
        CDXC:CodeEditor 2026-06-24-23:17:
        Source startup is lazy and visible-workarea scoped. Selecting or focusing awake Source may launch the shared code-server process in the background, but CEF creation still waits for the runtime readiness result and an authorized folder URL; no hidden Source CEF prewarm, fallback localhost adoption, persistent URL storage, or renderer-provided path is allowed.
        */
        if self.active_mode == TitlebarMode::Source {
            self.trace_source_runtime_state("ensure");
        }
        if self.code_runtime_is_aside() {
            return false;
        }
        if self.source_code_server_runtime.state == SourceCodeServerRuntimeLaunchState::Installing {
            return false;
        }
        if !self.project_workarea_runtime_cef_surface_may_be_visible(self.active_code_editor_slot())
        {
            return false;
        }
        let Some(target) = self
            .latest_sidebar_project_snapshot
            .as_ref()
            .and_then(|snapshot| self.source_code_server_runtime_target(snapshot))
        else {
            return self.check_source_code_server_remote_platform(false, cx);
        };
        self.code_runtime_for_classic(&target);
        let settings = SourceCodeServerRuntimeSettings::from_sidebar_runtime_settings(
            &self.sidebar_runtime_settings_snapshot,
        );
        let mut changed = self.refresh_source_code_server_runtime_child(cx);
        if let Some(shared) =
            self.share_source_code_server_runtime_with_other_windows(&target, &settings, cx)
        {
            return changed | shared;
        }
        if matches!(
            self.source_code_server_runtime.state,
            SourceCodeServerRuntimeLaunchState::InstallRequired
                | SourceCodeServerRuntimeLaunchState::Failed
        ) && self.source_code_server_runtime.target.as_ref() == Some(&target)
            && self.source_code_server_runtime.settings.as_ref() == Some(&settings)
        {
            return changed;
        }
        if self
            .source_code_server_runtime
            .can_reuse_ready_process(&target, &settings)
        {
            let previous_target = self.source_code_server_runtime.target.clone();
            if previous_target.as_ref() != Some(&target) {
                self.source_code_server_runtime
                    .pending_remote_prompt_editor_request = None;
            }
            self.source_code_server_runtime
                .set_ready_target(target, settings);
            changed |= previous_target != self.source_code_server_runtime.target;
            return changed;
        }
        if self
            .source_code_server_runtime
            .launching_matches(&target, &settings)
        {
            self.prepare_code_view_web_runtime(cx);
            return changed;
        }
        if self
            .source_code_server_runtime
            .launching_can_share(&target, &settings)
        {
            if self.source_code_server_runtime.target.as_ref() != Some(&target) {
                self.source_code_server_runtime
                    .pending_remote_prompt_editor_request = None;
            }
            self.source_code_server_runtime.target = Some(target);
            self.prepare_code_view_web_runtime(cx);
            return true;
        }
        if self
            .source_code_server_runtime
            .child_is_within_startup_grace()
            && self.source_code_server_runtime.settings.as_ref() == Some(&settings)
        {
            return changed;
        }

        if self.source_code_server_runtime.child.is_some() {
            self.stop_source_code_server_runtime(cx);
        }

        let generation = self.source_code_server_runtime.next_generation();
        let started_at = Instant::now();
        self.source_code_server_runtime
            .set_launching(target.clone(), settings.clone(), started_at);
        self.prepare_code_view_web_runtime(cx);
        self.trace_source_runtime_state("launchStarted");
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(SOURCE_CODE_SERVER_LOADING_PLACEHOLDER_DELAY)
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.source_code_server_runtime.generation == generation
                    && this.source_code_server_runtime.state
                        == SourceCodeServerRuntimeLaunchState::Launching
                {
                    cx.notify();
                }
            });
        })
        .detach();
        let give_up_after = if matches!(target.endpoint, SourceCodeServerRuntimeEndpoint::Local) {
            SOURCE_CODE_SERVER_LOCAL_LAUNCH_GIVE_UP
        } else {
            SOURCE_CODE_SERVER_LAUNCH_GIVE_UP
        };
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(give_up_after).await;
            let _ = this.update(cx, |this, cx| {
                this.with_code_runtime(
                    |runtime| runtime.generation == generation,
                    |this| this.give_up_source_code_server_launch(generation, cx),
                );
            });
        })
        .detach();
        let (launch_target, launch_settings) = (target.clone(), settings.clone());
        let (sender, receiver) = futures::channel::oneshot::channel();
        /*
        CDXC:CodeEditor 2026-12-01 WHY (GitHub #928):
        The launch blocks on SSH, a payload upload and the editor's start for up to minutes. On
        its own thread it starts at once and cannot wait behind other blocked work in the shared
        background pool; a launch that still never answers is given up by the timer above.
        */
        let spawned = std::thread::Builder::new()
            .name("ghostex-code-launch".to_string())
            .spawn(move || {
                // Availability verifies the installed component and walks its files; it belongs
                // to the same background launch as SSH, not Code focus or the render loop.
                // Start the readiness budget afterward: verifying a large archive can outlast it.
                let result = match source_code_server_runtime_availability(&target) {
                    SourceCodeServerRuntimeAvailability::Available => {
                        let startup_deadline = Instant::now() + SOURCE_CODE_SERVER_STARTUP_TIMEOUT;
                        Ok(source_code_server_start_runtime_for_target(
                            target,
                            settings,
                            startup_deadline,
                        ))
                    }
                    unavailable => Err((target, settings, unavailable)),
                };
                let _ = sender.send(result);
            });
        if spawned.is_err() {
            // Nothing will answer: `receiver` reads the dropped sender as a failed launch.
            support_logs::append_for_scenario(
                support_logs::GpuiSupportLog::SidebarRefresh,
                "native.sidebar.refresh",
                "gpui.codeRuntime.launchThreadFailed",
                serde_json::json!({ "generation": generation }),
            );
        }
        cx.spawn(async move |this, cx| {
            let result = receiver.await.unwrap_or(Err((
                launch_target,
                launch_settings,
                SourceCodeServerRuntimeAvailability::Failed(SourceCodeServerRuntimeFailure::Launch),
            )));
            let finish = move |this: &mut Self, cx: &mut gpui::Context<Self>| match result {
                Ok(result) => this.finish_source_code_server_runtime_start(generation, result, cx),
                Err((target, settings, availability)) => {
                    if this.source_code_server_runtime.generation != generation {
                        return;
                    }
                    let target = this
                        .source_code_server_runtime
                        .target
                        .clone()
                        .filter(|current| current.can_share_runtime_with(&target))
                        .unwrap_or(target);
                    match availability {
                        SourceCodeServerRuntimeAvailability::InstallRequired => {
                            this.source_code_server_runtime
                                .set_install_required(target, settings);
                        }
                        SourceCodeServerRuntimeAvailability::UpdateRequired => {
                            this.update_source_code_server_component(cx);
                            return;
                        }
                        SourceCodeServerRuntimeAvailability::Failed(failure) => {
                            this.source_code_server_runtime
                                .set_failed(target, settings, None, None, failure);
                        }
                        SourceCodeServerRuntimeAvailability::Available => unreachable!(),
                    }
                    this.trace_source_runtime_state("availabilityFinished");
                    cx.notify();
                }
            };
            let _ = this.update(cx, |this, cx| {
                this.with_code_runtime(
                    |runtime| runtime.generation == generation,
                    |this| finish(this, cx),
                );
                this.island_view_pages_due(cx);
            });
        })
        .detach();
        true
    }

    /// Starts CEF and the Code view's disk-backed RequestContext as soon as the user opens a
    /// visible Code view so browser/profile setup overlaps with `code-server` startup instead of
    /// waiting sequentially until `/healthz` answers. No hidden CEF page is created before the
    /// runtime is ready (respects CDXC:CodeEditor 2026-06-24-23:17).
    fn prepare_code_view_web_runtime(&mut self, cx: &mut gpui::Context<Self>) {
        self.request_cef_runtime(cx);
        let _ = self.prepare_workspace_browser_context(CODE_VIEW_CEF_PROFILE, cx);
    }

    /// The launch `generation` is still running past `SOURCE_CODE_SERVER_LAUNCH_GIVE_UP`: the
    /// Code view shows that with Retry, and a late answer from it is thrown away (its process
    /// stopped) because the generation moved on.
    fn give_up_source_code_server_launch(&mut self, generation: u64, cx: &mut gpui::Context<Self>) {
        let runtime = &mut self.source_code_server_runtime;
        if runtime.generation != generation
            || runtime.state != SourceCodeServerRuntimeLaunchState::Launching
            || runtime.waiting_for_shared_launch
        {
            return;
        }
        let (Some(target), Some(settings)) = (runtime.target.clone(), runtime.settings.clone())
        else {
            return;
        };
        runtime.next_generation();
        runtime.set_failed(
            target,
            settings,
            None,
            None,
            SourceCodeServerRuntimeFailure::LaunchStalled,
        );
        self.remove_code_editor_surfaces(cx);
        self.refresh_project_workarea_runtime_cef_surfaces_from_runtime_state(cx);
        self.trace_source_runtime_state("launchGaveUp");
        self.offer_source_code_server_runtime_to_other_windows(cx);
        cx.notify();
    }

    /// The active remote project's machine and connect generation when its connection came up
    /// without knowing which system the machine runs, so the Code view has nothing to launch there.
    pub(crate) fn source_code_server_remote_platform_missing(&self) -> Option<(String, u64)> {
        let snapshot = self.latest_sidebar_project_snapshot.as_ref()?;
        let project_id = snapshot.active_project_id.as_ref()?;
        let reference = gpui_remote_project_reference_from_project_id(project_id.0.as_str())?;
        let connection = self
            .remote_gxserver_connections
            .get(reference.remote_machine_id.as_str())?;
        if connection.code_server_component_platform.is_some() {
            return None;
        }
        let generation = self
            .remote_gxserver_connect_generations
            .get(reference.remote_machine_id.as_str())
            .copied()?;
        Some((reference.remote_machine_id, generation))
    }

    /// Asks the remote machine which system it runs again, when its connection came up without
    /// the answer: once by itself per connection, and again on Retry or Reload.
    ///
    /// CDXC:CodeEditor 2026-12-01 WHY (GitHub #928):
    /// The connection asks once, when it opens; a check that timed out left the remote project's
    /// Code view with no editor to launch, so it showed its loading skeleton with no error until
    /// the app restarted and connected again. The view asks again itself, and when that fails too
    /// it says so with Retry.
    fn check_source_code_server_remote_platform(
        &mut self,
        retry: bool,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let Some(key) = self.source_code_server_remote_platform_missing() else {
            return false;
        };
        let runtime = &self.source_code_server_runtime;
        if runtime.remote_platform_check.as_ref() == Some(&key)
            || (!retry && runtime.remote_platform_check_failed.as_ref() == Some(&key))
        {
            return false;
        }
        let Some(execution_target) = self
            .remote_gxserver_connections
            .get(key.0.as_str())
            .map(|connection| connection.execution_target.clone())
        else {
            return false;
        };
        let settings = shared_settings::shared_sidebar_settings_snapshot();
        let Some(config) = gpui_remote_machine_config_from_settings(settings.object(), &key.0)
        else {
            self.source_code_server_runtime.remote_platform_check_failed = Some(key);
            cx.notify();
            return true;
        };
        self.source_code_server_runtime.remote_platform_check = Some(key.clone());
        self.source_code_server_runtime.remote_platform_check_failed = None;
        let (sender, receiver) = futures::channel::oneshot::channel();
        let _ = std::thread::Builder::new()
            .name("ghostex-code-platform".to_string())
            .spawn(move || {
                let _ = sender.send(gpui_remote_code_server_component_platform(
                    &config,
                    &execution_target,
                ));
            });
        cx.spawn(async move |this, cx| {
            let platform = receiver.await.ok().flatten();
            let _ = this.update(cx, |this, cx| {
                let current = this
                    .remote_gxserver_connect_generations
                    .get(key.0.as_str())
                    .copied()
                    == Some(key.1);
                let connection = this.remote_gxserver_connections.get_mut(key.0.as_str());
                let answered = match (platform, connection) {
                    (Some(platform), Some(connection)) if current => {
                        connection.code_server_component_platform = Some(platform);
                        true
                    }
                    _ => false,
                };
                let asked = Some(key.clone());
                this.with_code_runtime(
                    |runtime| runtime.remote_platform_check == asked,
                    |this| {
                        let runtime = &mut this.source_code_server_runtime;
                        if runtime.remote_platform_check == asked {
                            runtime.remote_platform_check = None;
                        }
                        if !answered {
                            runtime.remote_platform_check_failed = Some(key);
                        }
                    },
                );
                this.trace_source_runtime_state("remotePlatformChecked");
                this.ensure_project_workarea_runtime_cef_surfaces_for_current_context(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
        true
    }

    pub(crate) fn source_code_server_runtime_target(
        &self,
        snapshot: &GpuiProjectSnapshot,
    ) -> Option<SourceCodeServerRuntimeTarget> {
        let active_project_id = snapshot.active_project_id.as_ref()?;
        let endpoint = if let Some(reference) =
            gpui_remote_project_reference_from_project_id(active_project_id.0.as_str())
        {
            let connection_generation = self
                .remote_gxserver_connect_generations
                .get(reference.remote_machine_id.as_str())
                .copied()?;
            let connection = self
                .remote_gxserver_connections
                .get(reference.remote_machine_id.as_str())?;
            let component_platform = connection.code_server_component_platform.clone()?;
            let settings = shared_settings::shared_sidebar_settings_snapshot();
            let machine_config = gpui_remote_machine_config_from_settings(
                settings.object(),
                reference.remote_machine_id.as_str(),
            )?;
            SourceCodeServerRuntimeEndpoint::Remote {
                component_platform,
                connection_generation,
                execution_target: connection.execution_target.clone(),
                machine_config,
                remote_machine_id: reference.remote_machine_id,
            }
        } else {
            SourceCodeServerRuntimeEndpoint::Local
        };
        source_code_server_runtime_target_from_project_snapshot(snapshot, endpoint)
    }

    pub(crate) fn finish_source_code_server_runtime_start(
        &mut self,
        generation: u64,
        result: Result<
            (
                SourceCodeServerRuntimeTarget,
                SourceCodeServerRuntimeSettings,
                SourceCodeServerRuntimeStartOutput,
            ),
            (
                SourceCodeServerRuntimeTarget,
                SourceCodeServerRuntimeSettings,
                SourceCodeServerSpawnError,
            ),
        >,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.source_code_server_runtime.generation != generation {
            self.trace_source_runtime_state("staleLaunchFinished");
            if let Ok((_, _, mut output)) = result {
                let _ = output.child.kill();
                let _ = output.child.wait();
            }
            return;
        }

        if !matches!(&result, Ok((_, _, output)) if output.http_runtime_ready) {
            component_store::forget_verified_component(SOURCE_CODE_SERVER_COMPONENT_NAME);
        }
        match result {
            Ok((launched_target, settings, output))
                if output.http_runtime_ready && output.prompt_editor_ipc_ready =>
            {
                let target = self
                    .source_code_server_runtime
                    .target
                    .clone()
                    .filter(|target| target.can_share_runtime_with(&launched_target))
                    .unwrap_or(launched_target);
                self.source_code_server_runtime.set_ready(
                    target,
                    settings,
                    output.child,
                    output.forward,
                    output.started_at,
                    output.runtime_origin,
                    output.runtime_key,
                    output.prompt_editor_ipc_ready,
                );
                self.watch_source_code_server_runtime_child(generation, cx);
                self.refresh_project_workarea_runtime_cef_surfaces_from_runtime_state(cx);
                self.ensure_project_workarea_runtime_cef_surfaces_for_current_context(cx);
            }
            Ok((target, settings, output)) => {
                self.source_code_server_runtime.set_failed(
                    target,
                    settings,
                    Some((output.child, output.forward)),
                    Some(output.started_at),
                    SourceCodeServerRuntimeFailure::Launch,
                );
                self.remove_code_editor_surfaces(cx);
                self.refresh_project_workarea_runtime_cef_surfaces_from_runtime_state(cx);
            }
            Err((target, settings, error)) => {
                let (failure, port_in_use) = match error {
                    SourceCodeServerSpawnError::PortInUse(port_in_use) => {
                        (SourceCodeServerRuntimeFailure::PortInUse, Some(port_in_use))
                    }
                    SourceCodeServerSpawnError::Message(message)
                        if message == SOURCE_CODE_SERVER_REMOTE_EDITOR_MISSING_MESSAGE =>
                    {
                        (SourceCodeServerRuntimeFailure::RemoteEditorMissing, None)
                    }
                    SourceCodeServerSpawnError::Message(_) => {
                        (SourceCodeServerRuntimeFailure::Launch, None)
                    }
                };
                self.source_code_server_runtime
                    .set_failed(target, settings, None, None, failure);
                self.source_code_server_runtime.port_in_use = port_in_use;
                self.remove_code_editor_surfaces(cx);
                self.refresh_project_workarea_runtime_cef_surfaces_from_runtime_state(cx);
            }
        }
        self.deliver_pending_remote_prompt_editor_request_if_ready(cx);
        self.update_project_workarea_runtime_cef_surface_visibility(cx);
        self.trace_source_runtime_state("launchFinished");
        self.offer_source_code_server_runtime_to_other_windows(cx);
        cx.notify();
    }

    /// Another workspace window may already run, or be launching, the editor this window's Code
    /// view needs (`SharedSourceCodeServerChild`). Adopts a ready one, or waits for one being
    /// launched; `None` when this window has to launch its own. A window that runs or launches its
    /// own process keeps it.
    fn share_source_code_server_runtime_with_other_windows(
        &mut self,
        target: &SourceCodeServerRuntimeTarget,
        settings: &SourceCodeServerRuntimeSettings,
        cx: &mut gpui::Context<Self>,
    ) -> Option<bool> {
        if self.source_code_server_runtime.child.is_some()
            || self.source_code_server_runtime.owns_launch()
        {
            return None;
        }
        let others = crate::app::workspace_windows::other_workspace_window_apps(cx.entity_id());
        let ready = others.iter().find_map(|other| {
            other
                .read(cx)
                .code_runtimes()
                .find_map(|runtime| runtime.shareable_ready_process(target, settings))
        });
        if let Some(shared) = ready {
            let generation = self.source_code_server_runtime.next_generation();
            self.source_code_server_runtime
                .adopt_shared(target.clone(), settings.clone(), shared);
            self.watch_source_code_server_runtime_child(generation, cx);
            self.refresh_project_workarea_runtime_cef_surfaces_from_runtime_state(cx);
            self.ensure_project_workarea_runtime_cef_surfaces_for_current_context(cx);
            self.deliver_pending_remote_prompt_editor_request_if_ready(cx);
            self.update_project_workarea_runtime_cef_surface_visibility(cx);
            self.trace_source_runtime_state("sharedReady");
            cx.notify();
            return Some(true);
        }
        let launching_elsewhere = others.iter().any(|other| {
            other.read(cx).code_runtimes().any(|runtime| {
                runtime.owns_launch() && runtime.launching_can_share(target, settings)
            })
        });
        if launching_elsewhere {
            if self.source_code_server_runtime.waiting_for_shared_launch
                && self.source_code_server_runtime.target.as_ref() == Some(target)
            {
                return Some(false);
            }
            self.source_code_server_runtime
                .set_waiting_for_shared_launch(target.clone(), settings.clone());
            self.trace_source_runtime_state("sharedWaiting");
            cx.notify();
            return Some(true);
        }
        if self.source_code_server_runtime.waiting_for_shared_launch {
            // The launch it waited for ended without a process to share: it launches its own.
            self.source_code_server_runtime.stop();
        }
        None
    }

    /// A launch here ended: the other windows waiting for it, or showing a failure, adopt the
    /// process or launch their own.
    fn offer_source_code_server_runtime_to_other_windows(&self, cx: &mut gpui::Context<Self>) {
        let others = crate::app::workspace_windows::other_workspace_window_apps(cx.entity_id());
        if others.is_empty() {
            return;
        }
        cx.defer(move |cx| {
            for other in others {
                other.update(cx, |app, cx| {
                    if app.source_code_server_runtime.child.is_none() {
                        app.ensure_source_code_server_runtime_for_current_context(cx);
                    }
                    app.island_view_pages_due(cx);
                });
            }
        });
    }

    /// CDXC:CodeEditor 2026-09-23 WHY:
    /// A matching CEF URL does not prove its owned Code process is alive. Reconnect can lose the new SSH child after readiness; retire that dead page and show Retry instead of leaving a permanently blank view.
    pub(crate) fn refresh_source_code_server_runtime_child(
        &mut self,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if !self.source_code_server_runtime.refresh_child_exit() {
            return false;
        }
        self.remove_code_editor_surfaces(cx);
        self.trace_source_runtime_state("childExited");
        cx.notify();
        true
    }

    fn watch_source_code_server_runtime_child(
        &self,
        generation: u64,
        cx: &mut gpui::Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let keep_watching = this
                    .update(cx, |this, cx| {
                        this.with_code_runtime(
                            |runtime| runtime.generation == generation,
                            |this| {
                                if this.source_code_server_runtime.generation != generation
                                    || this.source_code_server_runtime.state
                                        != SourceCodeServerRuntimeLaunchState::Ready
                                {
                                    return false;
                                }
                                !this.refresh_source_code_server_runtime_child(cx)
                            },
                        )
                    })
                    .unwrap_or(false);
                if !keep_watching {
                    break;
                }
            }
        })
        .detach();
    }

    pub(crate) fn stop_source_code_server_runtime(&mut self, cx: &mut gpui::Context<Self>) -> bool {
        self.trace_source_runtime_state("stop");
        let changed = self.source_code_server_runtime.stop();
        let removed = self.remove_code_editor_surfaces(cx);
        if changed || removed {
            self.refresh_project_workarea_runtime_cef_surfaces_from_runtime_state(cx);
        }
        changed || removed
    }

    pub(crate) fn restart_source_code_server_runtime_after_settings_change(
        &mut self,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        self.stop_other_code_runtimes(cx);
        if !self
            .project_editor_shell
            .is_mode_awake(TitlebarMode::Source)
        {
            // A sleeping Code view still lets go of the editor, so a window restarting it with the
            // new settings is not left waiting for the port (app/workspace_windows/).
            return self.source_code_server_runtime.child.is_some()
                && self.stop_source_code_server_runtime(cx);
        }
        let stopped = self.stop_source_code_server_runtime(cx);
        self.ensure_source_code_server_runtime_for_current_context(cx) || stopped
    }

    pub(crate) fn retry_source_code_server_load(&mut self, cx: &mut gpui::Context<Self>) {
        if self.source_code_server_remote_platform_missing().is_some() {
            self.check_source_code_server_remote_platform(true, cx);
            return;
        }
        if matches!(
            self.source_code_server_runtime.failure,
            Some(
                SourceCodeServerRuntimeFailure::InstallDownload
                    | SourceCodeServerRuntimeFailure::InstallIntegrity
                    | SourceCodeServerRuntimeFailure::InstallOther
            )
        ) {
            self.install_source_code_server_component(cx);
            return;
        }
        self.stop_source_code_server_runtime(cx);
        self.ensure_source_code_server_runtime_for_current_context(cx);
        cx.notify();
    }

    /// The Code view card's "Close it and retry": ends the program on the editor's port, found
    /// again now, then opens the editor as Retry does.
    ///
    /// CDXC:CodeEditor 2026-10-19 DECISION:
    /// User: "Add a button there to kill that other app and retry please". When another program holds the Code editor's port the card names it and offers this button next to Retry. On Windows a program this app may not end (a Code editor another computer started over SSH runs elevated) is ended after the user approves the Windows permission prompt; a declined prompt is said on the card.
    pub(crate) fn close_source_code_server_port_holder_and_retry(
        &mut self,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(port_in_use) = self.source_code_server_runtime.port_in_use.as_mut() else {
            self.retry_source_code_server_load(cx);
            return;
        };
        if port_in_use.closing {
            return;
        }
        port_in_use.closing = true;
        port_in_use.close_problem = None;
        let port = port_in_use.port;
        let generation = self.source_code_server_runtime.generation;
        cx.notify();
        let background = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let close = background
                .spawn(async move { source_code_server_close_port_holders(port) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.with_code_runtime(
                    |runtime| runtime.generation == generation,
                    |this| {
                        if this.source_code_server_runtime.generation != generation {
                            return;
                        }
                        let problem = match close {
                            SourceCodeServerPortHolderClose::Closed => {
                                this.retry_source_code_server_load(cx);
                                return;
                            }
                            SourceCodeServerPortHolderClose::ElevationRefused => {
                                "Windows didn’t get permission to close it.".to_string()
                            }
                            SourceCodeServerPortHolderClose::Failed(message) => message,
                        };
                        let port_in_use = this.source_code_server_runtime.port_in_use.as_mut();
                        if let Some(port_in_use) = port_in_use {
                            port_in_use.closing = false;
                            port_in_use.close_problem = Some(problem);
                        }
                        cx.notify();
                    },
                );
                this.island_view_pages_due(cx);
            });
        })
        .detach();
    }

    pub(crate) fn install_source_code_server_component(&mut self, cx: &mut gpui::Context<Self>) {
        if self.source_code_server_runtime.state == SourceCodeServerRuntimeLaunchState::Installing {
            return;
        }
        let target = self
            .latest_sidebar_project_snapshot
            .as_ref()
            .and_then(|snapshot| self.source_code_server_runtime_target(snapshot));
        let settings = target.as_ref().map(|_| {
            SourceCodeServerRuntimeSettings::from_sidebar_runtime_settings(
                &self.sidebar_runtime_settings_snapshot,
            )
        });
        self.stop_source_code_server_runtime(cx);
        let generation = self.source_code_server_runtime.next_generation();
        self.source_code_server_runtime
            .set_installing(target.clone(), settings.clone());

        let (progress_tx, mut progress_rx) = mpsc::unbounded();
        cx.spawn(async move |this, cx| {
            while let Some(progress) = progress_rx.next().await {
                let _ = this.update(cx, |this, cx| {
                    this.with_code_runtime(
                        |runtime| runtime.generation == generation,
                        |this| {
                            let runtime = &mut this.source_code_server_runtime;
                            if runtime.generation != generation
                                || runtime.state != SourceCodeServerRuntimeLaunchState::Installing
                            {
                                return;
                            }
                            runtime.install_progress = Some(progress);
                            this.refresh_gpui_plugins_modal(cx);
                            cx.notify();
                        },
                    );
                    this.island_view_pages_due(cx);
                });
            }
        })
        .detach();

        let background = cx.background_executor().clone();
        let install_target = target.clone();
        cx.spawn(async move |this, cx| {
            let result = background
                .spawn(async move {
                    source_code_server_install_component(install_target.as_ref(), progress_tx)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.with_code_runtime(
                    |runtime| runtime.generation == generation,
                    |this| {
                        if this.source_code_server_runtime.generation != generation {
                            return;
                        }
                        match result {
                            Ok(_) => {
                                this.source_code_server_runtime.reset_after_install();
                                this.ensure_source_code_server_runtime_for_current_context(cx);
                            }
                            Err(message) => {
                                let failure = source_code_server_install_failure(&message);
                                this.source_code_server_runtime
                                    .set_install_failed(target, settings, failure);
                            }
                        }
                        this.refresh_gpui_plugins_modal(cx);
                        cx.notify();
                    },
                );
                this.island_view_pages_due(cx);
            });
        })
        .detach();
        cx.notify();
    }

    /// CDXC:CodeEditor 2026-11-10 WHY:
    /// GitHub #530: after an app update that sealed a new editor version, the Code view showed the first-install prompt ("a 150mb optional install (one-time)") to a user who had installed it, every time the component changed. Having installed it is the user's yes: the new version installs in the Code view without asking, which is also what Settings › Updates promises ("it also installs the next time it's needed").
    pub(crate) fn update_source_code_server_component(&mut self, cx: &mut gpui::Context<Self>) {
        self.install_source_code_server_component(cx);
        if self.source_code_server_runtime.state == SourceCodeServerRuntimeLaunchState::Installing {
            self.source_code_server_runtime.install_is_update = true;
        }
    }

    #[allow(dead_code)]
    pub(crate) fn uninstall_component(
        &mut self,
        name: &str,
        cx: &mut gpui::Context<Self>,
    ) -> Result<bool, String> {
        if name == SOURCE_CODE_SERVER_COMPONENT_NAME {
            self.stop_source_code_server_runtime(cx);
            self.stop_other_code_runtimes(cx);
        }
        let Some(store) = on_demand_component_store()? else {
            return Err("The sealed component manifest is unavailable.".to_string());
        };
        let installed = if name == SOURCE_CODE_SERVER_COMPONENT_NAME {
            source_code_server_query_local_component(&store)?
        } else {
            store.query_current(name)?
        };
        let removed = store.uninstall(name, &installed.version)?;
        if removed && name == SOURCE_CODE_SERVER_COMPONENT_NAME {
            self.ensure_source_code_server_runtime_for_current_context(cx);
        }
        self.refresh_gpui_plugins_modal(cx);
        cx.notify();
        Ok(removed)
    }
}
