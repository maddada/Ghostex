//! Messages dispatched to the open app modal and Tips panel, app toasts, and quit persistence.

use std::sync::atomic::Ordering;

use crate::app::consts::*;
use crate::app::core::*;
use crate::app::helpers::board_gxserver::gxserver_health_and_daemon::*;
use crate::app::helpers::remote::types::*;
use crate::app::model::app_modal_kind::*;
use crate::app::window::toast::*;
use crate::shared_settings;
use crate::support_logs;

impl GhostexGpuiApp {
    pub(crate) fn refresh_open_gpui_app_modal_sidebar_state(
        &mut self,
        sidebar_state_message: serde_json::Value,
        cx: &mut gpui::Context<Self>,
    ) {
        // The native Settings modal (settings_modal_lifecycle.rs) follows the same hydrate.
        let sidebar_state_message =
            self.with_gpui_command_pane_sidebar_indicators(sidebar_state_message);
        self.refresh_native_settings_modal_sidebar_state(sidebar_state_message, cx);
    }

    pub(crate) fn dispatch_open_gpui_app_modal_sidebar_state_payload(
        &mut self,
        payload: serde_json::Value,
        cx: &mut gpui::Context<Self>,
    ) {
        /*
        CDXC:AppModal 2026-09-25 WHY:
        Quick Access is a native GPUI window with no modal-host page; its model is gx-core's
        (apps/desktop/src/app/quick_access/host.rs). Its answers (recent projects, saved
        prompts, previous sessions, transcript sizes) go straight to that model.
        */
        if self
            .native_app_modal_kind()
            .and_then(crate::app::window::quick_access::QuickAccessTabId::from_modal_kind)
            .is_some()
        {
            self.quick_access_receive(payload, cx);
            return;
        }
        // The native onboarding reads the same detection, CLI and install answers (onboarding_modal_lifecycle.rs).
        if self.native_app_modal_kind() == Some(GpuiAppModalKind::Onboarding) {
            self.receive_gpui_onboarding_status_payload(payload, cx);
            return;
        }
        // The native Settings modal takes the same status answers (settings_modal_lifecycle.rs).
        self.receive_native_settings_modal_payload(&payload, cx);
    }

    pub(crate) fn dispatch_open_gpui_app_modal_message(
        &mut self,
        message: serde_json::Value,
        cx: &mut gpui::Context<Self>,
    ) {
        self.receive_native_app_modal_message(&message, cx);
    }

    pub(crate) fn dispatch_gpui_app_modal_toast(
        &mut self,
        level: &str,
        title: &str,
        description: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        // The React host's toast dies with its window; what a native modal did goes to the app's
        // toasts, which Settings draws itself while it is open (window/toast/placement.rs).
        // The onboarding draws app toasts in its own toast, above its buttons
        // (`GpuiOnboardingWindow::receive_app_toast`).
        if self.native_app_modal_kind() == Some(GpuiAppModalKind::Onboarding) {
            self.show_gpui_onboarding_app_toast(level, title, description, cx);
            return;
        }
        if self.app_modal_window.is_none() {
            self.dispatch_gpui_workspace_action_toast(level, title, description, cx);
            return;
        }
        self.dispatch_open_gpui_app_modal_message(
            serde_json::json!({
                "description": gpui_normalized_app_toast_description(title, Some(description)),
                "level": level,
                "title": title,
                "type": "toast",
            }),
            cx,
        );
    }

    /*
    CDXC:RemoteMachines 2026-08-20:
    Toasts sent to the app-modal host only render while a modal window is open,
    because that host IS the modal window. Sidebar and tab-strip actions run with
    no modal up, so their failures were dropped on the floor and the click looked
    like it did nothing at all. Report those outcomes through the dedicated
    bottom-center app-toast window, which is the same modal-independent surface
    the sidebar bridge and daemon bootstrap already use.
    */
    pub(crate) fn dispatch_gpui_workspace_action_toast(
        &mut self,
        level: &str,
        title: &str,
        description: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        self.raise_gpui_workspace_action_toast(None, level, title, description, cx);
    }

    /// A workspace toast that takes the place of the one on the screen that says `words` already.
    pub(crate) fn dispatch_gpui_workspace_action_toast_once(
        &mut self,
        words: &str,
        level: &str,
        title: &str,
        description: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        let mut shown = self.app_toasts.iter();
        let same =
            shown.find(|toast| toast.title == words || toast.description.as_deref() == Some(words));
        let id = same.map(|toast| toast.id.clone());
        self.raise_gpui_workspace_action_toast(id, level, title, description, cx);
    }

    fn raise_gpui_workspace_action_toast(
        &mut self,
        id: Option<String>,
        level: &str,
        title: &str,
        description: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        let id = id.unwrap_or_else(|| {
            self.app_toast_id_counter = self.app_toast_id_counter.wrapping_add(1);
            format!("gpui-app-toast-{}", self.app_toast_id_counter)
        });
        self.upsert_gpui_app_toast(
            GpuiAppToast {
                id,
                copy_text: None,
                level: GpuiAppToastLevel::from_raw(Some(level)),
                title: title.to_string(),
                description: (!description.is_empty()).then(|| description.to_string()),
                loading: false,
                persistent: false,
                duration_ms: GPUI_APP_TOAST_DEFAULT_DURATION_MS,
                action: None,
                epoch: 0,
            },
            cx,
        );
    }

    /// A sidebar-related toast shown floating above the bottom of the sidebar, or beside the rail
    /// while the sidebar is hidden (CDXC:AppModal 2026-12-30 DECISION, Q3861-Q3865).
    pub(crate) fn dispatch_gpui_sidebar_toast(
        &mut self,
        level: &str,
        title: &str,
        description: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        self.raise_gpui_sidebar_toast(None, level, title, description, cx);
    }

    /// A sidebar toast that takes the place of the one on the screen that says `words` already.
    pub(crate) fn dispatch_gpui_sidebar_toast_once(
        &mut self,
        words: &str,
        level: &str,
        title: &str,
        description: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        let mut shown = self.app_toasts.iter();
        let same =
            shown.find(|toast| toast.title == words || toast.description.as_deref() == Some(words));
        let id = same.map(|toast| toast.id.clone());
        self.raise_gpui_sidebar_toast(id, level, title, description, cx);
    }

    fn raise_gpui_sidebar_toast(
        &mut self,
        id: Option<String>,
        level: &str,
        title: &str,
        description: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        let id = id.unwrap_or_else(|| {
            self.app_toast_id_counter = self.app_toast_id_counter.wrapping_add(1);
            format!("gpui-app-toast-{}", self.app_toast_id_counter)
        });
        self.upsert_gpui_sidebar_toast(
            GpuiAppToast {
                id,
                copy_text: None,
                level: GpuiAppToastLevel::from_raw(Some(level)),
                title: title.to_string(),
                description: (!description.is_empty()).then(|| description.to_string()),
                loading: false,
                persistent: false,
                duration_ms: GPUI_APP_TOAST_DEFAULT_DURATION_MS,
                action: None,
                epoch: 0,
            },
            cx,
        );
    }

    /// A sidebar toast whose plain description is what the user reads, with raw error details
    /// behind Copy details (routes to notice modal when `details` is non-empty, sidebar toast
    /// otherwise).
    pub(crate) fn dispatch_gpui_sidebar_toast_with_details(
        &mut self,
        level: &str,
        title: &str,
        description: &str,
        details: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        self.app_toast_id_counter = self.app_toast_id_counter.wrapping_add(1);
        let id = format!("gpui-app-toast-{}", self.app_toast_id_counter);
        self.upsert_gpui_sidebar_toast(
            GpuiAppToast {
                id,
                copy_text: (!details.trim().is_empty()).then(|| details.to_string()),
                level: GpuiAppToastLevel::from_raw(Some(level)),
                title: title.to_string(),
                description: (!description.is_empty()).then(|| description.to_string()),
                loading: false,
                persistent: false,
                duration_ms: GPUI_APP_TOAST_DEFAULT_DURATION_MS,
                action: None,
                epoch: 0,
            },
            cx,
        );
    }

    /// A workspace toast whose plain description is what the user reads, with the raw error
    /// behind its Copy details button.
    /// CDXC:Notices 2026-11-06 DECISION: User (Q1411): raw errors go behind Details, never as the
    /// toast's text, so support can still get them.
    pub(crate) fn dispatch_gpui_workspace_action_toast_with_details(
        &mut self,
        level: &str,
        title: &str,
        description: &str,
        details: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        self.app_toast_id_counter = self.app_toast_id_counter.wrapping_add(1);
        let id = format!("gpui-app-toast-{}", self.app_toast_id_counter);
        self.upsert_gpui_app_toast(
            GpuiAppToast {
                id,
                copy_text: (!details.trim().is_empty()).then(|| details.to_string()),
                level: GpuiAppToastLevel::from_raw(Some(level)),
                title: title.to_string(),
                description: (!description.is_empty()).then(|| description.to_string()),
                loading: false,
                persistent: false,
                duration_ms: GPUI_APP_TOAST_DEFAULT_DURATION_MS,
                action: None,
                epoch: 0,
            },
            cx,
        );
    }

    /// App toasts from the sidebar bridge (git/worktree/sync/clone progress), drawn in the main
    /// window like every toast (window/toast/placement.rs).
    pub(crate) fn receive_gpui_app_toast_bridge_message(
        &mut self,
        message: &serde_json::Value,
        cx: &mut gpui::Context<Self>,
    ) {
        self.app_toast_id_counter = self.app_toast_id_counter.wrapping_add(1);
        let generated_id = format!("gpui-app-toast-{}", self.app_toast_id_counter);
        let Some(toast) = gpui_app_toast_from_bridge_message(message, generated_id) else {
            return;
        };
        self.upsert_gpui_app_toast(toast, cx);
    }

    /// Sidebar-originated bridge toast, shown above the bottom of the sidebar.
    pub(crate) fn receive_gpui_sidebar_toast_bridge_message(
        &mut self,
        message: &serde_json::Value,
        cx: &mut gpui::Context<Self>,
    ) {
        self.app_toast_id_counter = self.app_toast_id_counter.wrapping_add(1);
        let generated_id = format!("gpui-app-toast-{}", self.app_toast_id_counter);
        let Some(toast) = gpui_app_toast_from_bridge_message(message, generated_id) else {
            return;
        };
        self.upsert_gpui_sidebar_toast(toast, cx);
    }

    pub(crate) fn upsert_gpui_app_toast(
        &mut self,
        toast: GpuiAppToast,
        cx: &mut gpui::Context<Self>,
    ) {
        self.upsert_gpui_app_toast_inner(toast, false, cx);
    }

    pub(crate) fn upsert_gpui_sidebar_toast(
        &mut self,
        toast: GpuiAppToast,
        cx: &mut gpui::Context<Self>,
    ) {
        self.upsert_gpui_app_toast_inner(toast, true, cx);
    }

    fn upsert_gpui_app_toast_inner(
        &mut self,
        mut toast: GpuiAppToast,
        sidebar: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        toast.description =
            gpui_normalized_app_toast_description(&toast.title, toast.description.as_deref());
        // A toast with a button waits in the centred notice modal instead (app/notice_modal_host.rs).
        let Some(toast) = self.app_notice_take(toast, cx) else {
            return;
        };
        let Some(mut toast) = gpui_app_toast_without_repeats(&self.app_toasts, toast) else {
            return;
        };
        if sidebar {
            self.sidebar_toast_ids.insert(toast.id.clone());
        }
        self.app_toast_epoch = self.app_toast_epoch.wrapping_add(1);
        toast.epoch = self.app_toast_epoch;
        let auto_dismiss =
            (!toast.persistent).then(|| (toast.id.clone(), toast.epoch, toast.shown_ms()));
        if let Some(existing) = self
            .app_toasts
            .iter_mut()
            .find(|existing| existing.id == toast.id)
        {
            *existing = toast;
        } else {
            let is_sidebar = self.sidebar_toast_ids.contains(&toast.id);
            self.app_toasts.push(toast);
            let max_visible = if is_sidebar {
                GPUI_SIDEBAR_TOAST_MAX_VISIBLE
            } else {
                GPUI_APP_TOAST_MAX_VISIBLE
            };
            while self
                .app_toasts
                .iter()
                .filter(|item| self.sidebar_toast_ids.contains(&item.id) == is_sidebar)
                .count()
                > max_visible
            {
                if let Some(oldest) = self
                    .app_toasts
                    .iter()
                    .position(|item| self.sidebar_toast_ids.contains(&item.id) == is_sidebar)
                {
                    let removed = self.app_toasts.remove(oldest);
                    self.sidebar_toast_ids.remove(&removed.id);
                } else {
                    break;
                }
            }
        }
        if let Some((toast_id, epoch, duration_ms)) = auto_dismiss {
            self.schedule_gpui_app_toast_auto_dismiss(toast_id, epoch, duration_ms, cx);
        }
        self.sync_gpui_app_toast_window(cx);
    }

    /// A notice's button (`GpuiAppToastAction`), from the notice modal (app/notice_modal_host.rs).
    pub(crate) fn run_gpui_app_toast_action(
        &mut self,
        action: &GpuiAppToastAction,
        cx: &mut gpui::Context<Self>,
    ) {
        match action {
            GpuiAppToastAction::SwitchRequest(_) => {
                self.accept_gpui_switch_request_toast(None, cx);
            }
            GpuiAppToastAction::ChatUndo(undo) => undo.run(cx),
            GpuiAppToastAction::FirstUsePart { name, title } => {
                self.wait_for_first_use_part(name, title, cx, |_, _, _| {});
            }
            GpuiAppToastAction::OpenAccounts { provider } => {
                self.open_gpui_settings_accounts_page_for_provider(provider.as_deref(), None, cx);
            }
            GpuiAppToastAction::OpenViewSettings => {
                self.open_gpui_settings_extensions_page(None, cx);
            }
            GpuiAppToastAction::OpenCanvas => self.open_canvas_from_note(cx),
            GpuiAppToastAction::OpenChatFileInCode {
                remote_machine_id,
                project_id,
                session_id,
                path,
            } => {
                let key = GpuiRemoteAttachSessionKey {
                    remote_machine_id: remote_machine_id.clone(),
                    project_id: project_id.clone(),
                    session_id: session_id.clone(),
                };
                let path = path.clone();
                self.defer_in_main_window(cx, move |app, window, cx| {
                    app.open_remote_session_chat_file_for_key(
                        key,
                        &path,
                        None,
                        None,
                        Some(shared_settings::SharedChatFileOpenView::Code),
                        window,
                        cx,
                    );
                });
            }
            GpuiAppToastAction::OpenPasswordTerminal {
                machine_id,
                project_id,
                session_id,
            } => {
                self.gx_store_focus_shown_command_terminal(
                    &self.gx_store_asked_from(),
                    machine_id.as_deref(),
                    project_id,
                    session_id,
                    cx,
                );
            }
            GpuiAppToastAction::OpenAgentSettings => {
                self.open_gpui_settings_tab("agents", None, cx);
            }
            GpuiAppToastAction::OpenSyncSettings { .. } => {
                self.open_gpui_settings_tab("sync", None, cx);
            }
            GpuiAppToastAction::InstallAgent {
                agent_id,
                name,
                group_id,
                account_id,
            } => {
                self.install_missing_agent_from_notice(
                    agent_id.clone(),
                    name.clone(),
                    group_id.clone(),
                    account_id.clone(),
                    cx,
                );
            }
            GpuiAppToastAction::OpenUpdateDownloadPage => {
                #[cfg(target_os = "linux")]
                self.open_linux_update_download_page(cx);
            }
            GpuiAppToastAction::NativeProjectPathAction { payload, .. } => {
                self.receive_sidebar_native_project_path_action_payload(&payload.to_string(), cx);
            }
            GpuiAppToastAction::RunInNewTerminal {
                title,
                command,
                pane_id,
                ..
            } => {
                self.run_toast_command_in_new_terminal(title, command, *pane_id, cx);
            }
            GpuiAppToastAction::UndoSyncedChange { id } => {
                self.gx_store_undo_settings_sync_change(id, cx);
            }
            GpuiAppToastAction::ResetInterfaceScale => {
                self.reset_interface_scale_to_default(cx);
            }
            GpuiAppToastAction::RepairSpaceo => {
                self.repair_gpui_spaceo(cx);
            }
            // The same command the step's Settings button sends.
            GpuiAppToastAction::RetrySetupStep { command } => {
                let message = serde_json::json!({ "message": { "type": command } });
                self.defer_in_main_window(cx, move |app, window, cx| {
                    app.handle_gpui_app_modal_sidebar_command(message, window, cx);
                });
            }
            GpuiAppToastAction::SecurityApproval {
                request,
                deny,
                machine_id,
                ..
            } => {
                self.owner_security_decide(request, *deny, machine_id.as_deref(), cx);
            }
            GpuiAppToastAction::AskToManage {
                machine_id,
                request,
                ..
            } => {
                self.owner_security_ask_to_manage(machine_id.clone(), (**request).clone(), cx);
            }
            GpuiAppToastAction::ProjectFileTrust { ask_id } => {
                crate::app::project_file_trust::answer(ask_id, true);
            }
            GpuiAppToastAction::WindowlessRestart { turn_on, .. } => {
                self.windowless_save_and_restart(*turn_on, cx);
            }
            GpuiAppToastAction::RemoteScreenApproval {
                approval_id,
                decision,
                sharing_epoch,
            } => {
                self.remote_screen_answer(approval_id.clone(), *decision, *sharing_epoch, cx);
            }
        }
    }

    pub(crate) fn show_gpui_gxserver_bootstrap_toast(
        &mut self,
        level: &str,
        title: &str,
        description: &str,
        persistent: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        // Every daemon-bootstrap outcome funnels through this toast, so the
        // sidebar-refresh support log records the same fixed level/title pair
        // (warning/error outcomes persist without the scenario).
        support_logs::append(
            support_logs::GpuiSupportLog::SidebarRefresh,
            if level == "info" {
                "gpui.sidebar.gxserverBootstrapStatus"
            } else {
                "gpui.sidebar.gxserverBootstrapWarning"
            },
            serde_json::json!({ "level": level, "title": title }),
        );
        self.upsert_gpui_sidebar_toast(
            GpuiAppToast {
                copy_text: None,
                id: GPUI_GXSERVER_DAEMON_TOAST_ID.to_string(),
                level: GpuiAppToastLevel::from_raw(Some(level)),
                title: title.to_string(),
                description: (!description.is_empty()).then(|| description.to_string()),
                loading: level == "info" && persistent,
                persistent,
                duration_ms: GPUI_APP_TOAST_DEFAULT_DURATION_MS,
                action: None,
                epoch: 0,
            },
            cx,
        );
    }

    /// Will-terminate persistence flush (macOS `applicationWillTerminate`
    /// parity): persist shell state, restore lid-close sleep by stopping the
    /// Keep Awake runtime, stop the app-owned code-server and remote tunnels,
    /// and deliberately never stop gxserver. The remote tunnels close in the
    /// returned wait, after every Live page saved over them (visual_page_quit.rs).
    /// CEF owns the Browser store and requests cookie flushes separately
    /// (cef/shell/lifecycle.rs). Never copy cookies or site storage into shell state.
    pub(crate) fn flush_gpui_quit_persistence(
        &mut self,
        cx: &mut gpui::Context<Self>,
    ) -> futures::future::LocalBoxFuture<'static, ()> {
        /*
        CDXC:Workarea 2026-07-10:
        App teardown closes the local GPUI/Ghostty renderer that is attached to
        each command zmx session. That renderer exit is not a terminal-session
        exit: command providers and their processes must remain alive so the
        next app process can reattach. Mark the quit boundary before persistence
        or runtime teardown so a final render cannot consume detach as an exit,
        delete the saved tab, and route an explicit gxserver close.
        */
        GPUI_APP_QUIT_IN_PROGRESS.store(true, Ordering::Release);
        // Kept with debug logging off: a later reader needs to see that the app quit at all.
        support_logs::append_always(
            support_logs::GpuiSupportLog::HostLifecycle,
            "gpui.host.willTerminate",
            serde_json::json!({ "pid": std::process::id() }),
        );
        self.islands_name_unused_drafts(cx);
        #[cfg(not(ghostex_web))]
        self.save_open_reading_for_restart(cx);
        self.flush_shell_layout_state();
        self.stop_gpui_keep_awake_runtime();
        self.source_code_server_runtime.stop();
        self.stop_other_code_runtimes(cx);
        // The process can exit after this hook without dropping the app, so `Drop for
        // GhostexGpuiApp` must not be the only place the tunnels' ssh children are stopped
        // (tunnel_registry.rs covers a quit that never reaches this hook). They close once the
        // Live pages saved over them (visual_page_quit.rs).
        let links = self.take_all_gpui_remote_gxserver_connections();
        self.save_visual_pages_before_links_close(links, cx)
    }
}
