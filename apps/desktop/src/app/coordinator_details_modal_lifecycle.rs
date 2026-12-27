//! Open and save for the native Goal & Instructions, Memory and Playbook overrides editors of an
//! orchestrator.
//! SEE-ALSO: apps/desktop/src/app/window/coordinator_details_modal.rs (the window), apps/desktop/src/app/gx_store/coordinator_actions.rs (the menu rows that open it).
use crate::app::gx_store::coordinator_actions::{
    ActiveDetailsModal, ActiveDetailsTarget, CachedCoordinatorDetails, CachedCoordinatorPlaybook,
    CoordinatorCacheKey, PlaybookCacheKey, coordinator_machine_key,
};
use crate::app::gx_store::gx_rpc;
use crate::app::model::GpuiRemoteGxserverRequestTarget;
use crate::app::window::*;
use crate::*;
use ghostex_gx_core::SessionKey;
use serde_json::{Value, json};
use std::cell::RefCell;
use std::rc::Rc;

impl GhostexGpuiApp {
    /// Opens Goal & Instructions, Memory, Playbook Overrides, or View Playbook immediately in the
    /// same frame as the click, seeded from `cached_details` / `cached_playbook` when available
    /// and registered with `coordinator_cache.active_details_modal` so an in-flight prefetch or
    /// quiet background refresh updates it in place without clobbering user edits.
    pub(crate) fn open_gpui_coordinator_details_modal_instant(
        &mut self,
        mode: CoordinatorDetailsMode,
        session: SessionKey,
        cached_details: Option<&CachedCoordinatorDetails>,
        cached_playbook: Option<&CachedCoordinatorPlaybook>,
        on_playbook: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        let machine_key = coordinator_machine_key(&session.machine);
        let details_key: CoordinatorCacheKey = (
            machine_key.clone(),
            session.project_id.clone(),
            session.session_id.clone(),
        );
        let playbook_key: PlaybookCacheKey = (machine_key.clone(), session.project_id.clone());
        let known_title = cached_details
            .map(|cached| cached.title.as_str())
            .filter(|title| !title.trim().is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| self.coordinator_known_title(&session));
        let loaded = match mode {
            CoordinatorDetailsMode::Goal | CoordinatorDetailsMode::Memory => {
                cached_details.is_some()
            }
            CoordinatorDetailsMode::Overrides => {
                cached_playbook.is_some_and(|cached| cached.supported)
            }
        };
        let config = CoordinatorDetailsModalConfig {
            mode,
            title: known_title.clone(),
            goal: cached_details
                .map(|cached| cached.goal.clone())
                .unwrap_or_default(),
            instructions: cached_details
                .map(|cached| cached.instructions.clone())
                .unwrap_or_default(),
            notes: cached_details
                .map(|cached| cached.notes.clone())
                .unwrap_or_default(),
            overrides: cached_playbook
                .map(|cached| cached.overrides.clone())
                .unwrap_or_default(),
            old_copies_note: cached_playbook.and_then(|cached| cached.old_copies_note.clone()),
            guide: cached_playbook.and_then(|cached| cached.guide.clone()),
            on_playbook,
            loaded,
            fresh_synced: false,
            remote_computer_name: self.coordinator_remote_computer_name(&session.machine),
            palette: self.gpui_native_dialog_palette(),
        };
        let open_id = self.gx_store.coordinator_cache.next_id();
        let active_target = match mode {
            CoordinatorDetailsMode::Goal | CoordinatorDetailsMode::Memory => {
                ActiveDetailsTarget::Details(details_key.clone())
            }
            CoordinatorDetailsMode::Overrides => {
                ActiveDetailsTarget::Playbook(playbook_key.clone())
            }
        };
        let project_id = session.project_id.clone();
        let session_id = session.session_id.clone();
        // The editor stays open while the save runs and closes only when gxserver accepted it
        // (CDXC:Coordinators 2026-10-14 in window/coordinator_details_modal.rs).
        let host = self.native_app_modal_host(cx, move |app, command, cx| {
            let resolve_target =
                |app: &GhostexGpuiApp| -> Result<Option<GpuiRemoteGxserverRequestTarget>, String> {
                    match &session.machine {
                        ghostex_gx_core::MachineId::Local => Ok(None),
                        ghostex_gx_core::MachineId::Remote(machine_id) => app
                            .gpui_remote_gxserver_request_target(machine_id)
                            .map(Some)
                            .ok_or_else(|| "That computer is not connected.".to_string()),
                    }
                };
            let ids = json!({ "projectId": project_id, "sessionId": session_id });
            enum SavedUpdate {
                Goal {
                    goal: Option<String>,
                    instructions: Option<String>,
                },
                Memory {
                    notes: Vec<String>,
                },
                Overrides {
                    overrides: String,
                },
            }
            let (endpoint, params, reply, saved_update) = match command {
                CoordinatorDetailsModalCommand::SaveGoal {
                    goal,
                    instructions,
                    reply,
                } => {
                    app.gx_store
                        .coordinator_cache
                        .bump_details_mutation(&details_key);
                    let mut params = ids;
                    if let Some(goal) = goal.as_ref() {
                        params["goal"] = json!(goal);
                    }
                    if let Some(instructions) = instructions.as_ref() {
                        params["instructions"] = json!(instructions);
                    }
                    (
                        "/api/updateCoordinator",
                        params,
                        reply,
                        SavedUpdate::Goal { goal, instructions },
                    )
                }
                CoordinatorDetailsModalCommand::SaveMemory { notes, reply } => {
                    app.gx_store
                        .coordinator_cache
                        .bump_details_mutation(&details_key);
                    let mut params = ids;
                    params["memory"] = json!(notes);
                    (
                        "/api/updateCoordinator",
                        params,
                        reply,
                        SavedUpdate::Memory { notes },
                    )
                }
                CoordinatorDetailsModalCommand::SaveOverrides { overrides, reply } => {
                    app.gx_store
                        .coordinator_cache
                        .bump_playbook_mutation(&machine_key);
                    (
                        "/api/setCoordinatorPlaybook",
                        json!({ "overrides": overrides }),
                        reply,
                        SavedUpdate::Overrides { overrides },
                    )
                }
                CoordinatorDetailsModalCommand::RetryLoad => {
                    let current_remote = match resolve_target(app) {
                        Ok(target) => target,
                        Err(message) => {
                            if let Some(handle) = app
                                .gx_store
                                .coordinator_cache
                                .active_details_modal
                                .as_ref()
                                .filter(|active| active.open_id == open_id)
                                .map(|active| active.handle.clone())
                            {
                                handle.apply_load_error(message, cx);
                            }
                            return;
                        }
                    };
                    match mode {
                        CoordinatorDetailsMode::Goal | CoordinatorDetailsMode::Memory => {
                            app.gx_store_fetch_coordinator_details(
                                session.clone(),
                                current_remote,
                                true,
                                cx,
                            );
                        }
                        CoordinatorDetailsMode::Overrides => {
                            app.gx_store_fetch_coordinator_playbook(
                                session.clone(),
                                current_remote,
                                true,
                                cx,
                            );
                        }
                    }
                    return;
                }
                CoordinatorDetailsModalCommand::Cancel => {
                    app.gx_store
                        .coordinator_cache
                        .clear_active_details_modal(open_id);
                    app.release_native_app_modal_window(GpuiAppModalKind::CoordinatorDetails, cx);
                    return;
                }
            };
            let current_remote = match resolve_target(app) {
                Ok(target) => target,
                Err(message) => {
                    if !reply.finish(Err(message.clone()), cx) {
                        app.dispatch_gpui_app_modal_toast(
                            "warning",
                            "Coordinator not updated",
                            &message,
                            cx,
                        );
                    }
                    return;
                }
            };
            let details_key = details_key.clone();
            let machine_key = machine_key.clone();
            let known_title = known_title.clone();
            cx.spawn(async move |this, cx| {
                let saved = gx_rpc(current_remote, endpoint, params)
                    .await
                    .map(|_| ())
                    .map_err(|error| error.message);
                let _ = this.update(cx, |app, cx| {
                    let succeeded = saved.is_ok();
                    let failure = saved.as_ref().err().cloned();
                    if succeeded {
                        match saved_update {
                            SavedUpdate::Goal { goal, instructions } => {
                                app.gx_store.coordinator_cache.record_saved_goal(
                                    &details_key,
                                    &known_title,
                                    goal,
                                    instructions,
                                );
                            }
                            SavedUpdate::Memory { notes } => {
                                app.gx_store.coordinator_cache.record_saved_memory(
                                    &details_key,
                                    &known_title,
                                    notes,
                                );
                            }
                            SavedUpdate::Overrides { overrides } => {
                                app.gx_store
                                    .coordinator_cache
                                    .record_saved_overrides(&machine_key, overrides);
                            }
                        }
                        app.gx_store
                            .coordinator_cache
                            .clear_active_details_modal(open_id);
                    }
                    let shown = reply.finish(saved, cx);
                    if succeeded && shown {
                        app.release_native_app_modal_window(
                            GpuiAppModalKind::CoordinatorDetails,
                            cx,
                        );
                    } else if let (false, Some(message)) = (shown, failure) {
                        // Cancelled while the save ran: nothing is left to show the refusal in.
                        app.dispatch_gpui_app_modal_toast(
                            "warning",
                            "Coordinator not updated",
                            &message,
                            cx,
                        );
                    }
                });
            })
            .detach();
        });
        let handle_slot: Rc<RefCell<Option<CoordinatorDetailsModalHandle>>> =
            Rc::new(RefCell::new(None));
        let handle_out = handle_slot.clone();
        self.open_native_app_modal(
            GpuiAppModalKind::CoordinatorDetails,
            COORDINATOR_DETAILS_MODAL_WIDTH,
            COORDINATOR_DETAILS_MODAL_INITIAL_HEIGHT,
            move |window, cx| {
                let view =
                    cx.new(|cx| GpuiCoordinatorDetailsModalWindow::new(config, host, window, cx));
                *handle_out.borrow_mut() = Some(CoordinatorDetailsModalHandle {
                    view: view.downgrade(),
                    window: gpui::Window::window_handle(window),
                });
                view
            },
            cx,
        );
        if let Some(handle) = handle_slot.borrow_mut().take() {
            self.gx_store.coordinator_cache.active_details_modal = Some(ActiveDetailsModal {
                open_id,
                target: active_target,
                handle,
            });
        }
    }
}

impl GhostexGpuiApp {
    pub(crate) fn open_coordinator_control(
        &mut self,
        chat: gpui::WeakEntity<crate::app::native_chat::state::NativeChatView>,
        remote: Option<GpuiRemoteGxserverRequestTarget>,
        project: String,
        sid: String,
        initial: Option<Value>,
        cx: &mut gpui::Context<Self>,
    ) {
        let palette = self.gpui_native_dialog_palette();
        #[cfg(not(ghostex_web))]
        let machine_key = remote
            .as_ref()
            .map(|target| target.machine_id.clone())
            .unwrap_or_else(|| ghostex_gx_core::LOCAL_MACHINE_ID.to_string());
        #[cfg(ghostex_web)]
        let machine_key = ghostex_gx_core::LOCAL_MACHINE_ID.to_string();
        let cache_key: CoordinatorCacheKey = (machine_key, project.clone(), sid.clone());
        let cached = self
            .gx_store
            .coordinator_cache
            .get_control_panel(&cache_key)
            .cloned();
        let app_weak = cx.weak_entity();
        let gen_app_weak = app_weak.clone();
        let gen_cache_key = cache_key.clone();
        let cache_hooks = coordinator_control::ControlPanelCacheHooks {
            read_details_gen: Rc::new(move |cx: &gpui::App| {
                gen_app_weak
                    .upgrade()
                    .map(|app| {
                        app.read(cx)
                            .gx_store
                            .coordinator_cache
                            .details_mutation_gen(&gen_cache_key)
                    })
                    .unwrap_or(0)
            }),
            on_cache: Rc::new(
                move |data: Value,
                      from_save: bool,
                      started_details_gen: Option<u64>,
                      cx: &mut gpui::App| {
                    let cache_key = cache_key.clone();
                    let _ = app_weak.update(cx, |app, _cx| {
                        app.gx_store
                            .coordinator_cache
                            .record_control_panel_snapshot(
                                &cache_key,
                                data,
                                from_save,
                                started_details_gen,
                            );
                    });
                },
            ),
        };
        use coordinator_control::PanelAction;
        #[cfg(not(ghostex_web))]
        let sidebar_id = ghostex_gx_core::SessionKey {
            machine: remote
                .as_ref()
                .map_or(ghostex_gx_core::MachineId::Local, |remote| {
                    ghostex_gx_core::MachineId::Remote(remote.machine_id.clone())
                }),
            project_id: project.clone(),
            session_id: sid.clone(),
        }
        .to_sidebar_session_id();
        let host = self.native_app_modal_host(cx, move |app, action:PanelAction, cx| {
            let chat = chat.upgrade();
            // A panel opened by `ghostex open-page` can come up before its chat does.
            #[cfg(not(ghostex_web))]
            let chat = chat.or_else(|| app.visible_native_chat(&sidebar_id));
            if chat.is_none() && matches!(action, PanelAction::Ask(_)) {
                app.dispatch_gpui_app_modal_toast(
                    "warning",
                    "Open the chat first",
                    "Your words are still here. Show this coordinator's chat in this window, then press Add to chat again.",
                    cx,
                );
                return;
            }
            let _=chat.map(|chat|chat.update(cx,|view,cx|{
                match action {
                    PanelAction::Close=>{},
                    PanelAction::Launch(v)=>view.coordinator_control=Some(v),
                    PanelAction::Ask(request)=>view.append_prompt(&format!("Read ghostex coordinator panel show --json and make this change. Use ghostex coordinator panel set for a switch panel show marks as yours to change. If it refuses, do what it says. Propose thread rules, playbook text and prompts for my review with ghostex coordinator panel propose. {request}"),cx),
                }
                cx.notify()
            }));
            if app.native_app_modal_kind()==Some(GpuiAppModalKind::CoordinatorDetails){
                app.remove_native_app_modal_window(cx);
            }
        });
        let (width, height) = settings_dialog_modal_size(
            settings_modal::SETTINGS_MODAL_WIDTH,
            settings_modal::SETTINGS_MODAL_HEIGHT,
        );
        self.open_native_app_modal(
            GpuiAppModalKind::CoordinatorDetails,
            width,
            height,
            move |window, cx| {
                cx.new(|cx| {
                    coordinator_control::ControlPanel::new(
                        palette,
                        host,
                        remote,
                        json!({"projectId":project,"sessionId":sid}),
                        initial,
                        cached,
                        Some(cache_hooks),
                        window,
                        cx,
                    )
                })
            },
            cx,
        );
    }
}
