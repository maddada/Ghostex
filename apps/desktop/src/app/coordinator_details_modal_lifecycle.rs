//! Open and save for the native Goal & Instructions, Memory and Playbook overrides editors of an
//! orchestrator.
//! SEE-ALSO: apps/desktop/src/app/window/coordinator_details_modal.rs (the window), apps/desktop/src/app/gx_store/coordinator_actions.rs (the menu rows that open it).
use crate::app::gx_store::gx_rpc;
use crate::app::model::GpuiRemoteGxserverRequestTarget;
use crate::app::window::*;
use crate::*;
use serde_json::{Value, json};

impl GhostexGpuiApp {
    /// Opens the editor for an orchestrator read from `/api/readCoordinator` (`coordinator`); the
    /// Overrides mode also takes the `/api/readCoordinatorPlaybook` answer (`playbook`) and the
    /// guide that coordinator reads (`guide`, from `/api/readCoordinatorGuide`) for View playbook,
    /// whose page it opens on when `on_playbook` (the menus' View playbook rows).
    pub(crate) fn open_gpui_coordinator_details_modal(
        &mut self,
        mode: CoordinatorDetailsMode,
        remote: Option<GpuiRemoteGxserverRequestTarget>,
        coordinator: &Value,
        playbook: Option<&Value>,
        guide: Option<Result<String, String>>,
        on_playbook: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        let text = |key: &str| {
            coordinator
                .get(key)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        let project_id = text("projectId");
        let session_id = text("sessionId");
        let title = text("title");
        let config = CoordinatorDetailsModalConfig {
            mode,
            title: if title.trim().is_empty() {
                "this coordinator".to_string()
            } else {
                title
            },
            goal: text("goal"),
            instructions: text("instructions"),
            notes: coordinator
                .get("memory")
                .and_then(Value::as_array)
                .map(|notes| {
                    notes
                        .iter()
                        .filter_map(|note| note.get("text").and_then(Value::as_str))
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default(),
            overrides: playbook
                .and_then(|view| view["overrides"]["text"].as_str())
                .unwrap_or_default()
                .trim()
                .to_string(),
            old_copies_note: playbook
                .and_then(|view| old_copies_note_elsewhere(&old_copy_places(view))),
            guide,
            on_playbook,
            palette: self.gpui_native_dialog_palette(),
        };
        // The editor stays open while the save runs and closes only when gxserver accepted it
        // (CDXC:Coordinators 2026-10-14 in window/coordinator_details_modal.rs).
        let host = self.native_app_modal_host(cx, move |app, command, cx| {
            let ids = json!({ "projectId": project_id, "sessionId": session_id });
            let (endpoint, params, reply) = match command {
                CoordinatorDetailsModalCommand::SaveGoal {
                    goal,
                    instructions,
                    reply,
                } => {
                    let mut params = ids;
                    params["goal"] = json!(goal);
                    params["instructions"] = json!(instructions);
                    ("/api/updateCoordinator", params, reply)
                }
                CoordinatorDetailsModalCommand::SaveMemory { notes, reply } => {
                    let mut params = ids;
                    params["memory"] = json!(notes);
                    ("/api/updateCoordinator", params, reply)
                }
                CoordinatorDetailsModalCommand::SaveOverrides { overrides, reply } => (
                    "/api/setCoordinatorPlaybook",
                    json!({ "overrides": overrides }),
                    reply,
                ),
                CoordinatorDetailsModalCommand::Cancel => {
                    app.release_native_app_modal_window(GpuiAppModalKind::CoordinatorDetails, cx);
                    return;
                }
            };
            let remote = remote.clone();
            cx.spawn(async move |this, cx| {
                let saved = gx_rpc(remote, endpoint, params)
                    .await
                    .map(|_| ())
                    .map_err(|error| error.message);
                let _ = this.update(cx, |app, cx| {
                    let succeeded = saved.is_ok();
                    let failure = saved.as_ref().err().cloned();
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
        self.open_native_app_modal(
            GpuiAppModalKind::CoordinatorDetails,
            COORDINATOR_DETAILS_MODAL_WIDTH,
            COORDINATOR_DETAILS_MODAL_INITIAL_HEIGHT,
            move |window, cx| {
                cx.new(|cx| GpuiCoordinatorDetailsModalWindow::new(config, host, window, cx))
            },
            cx,
        );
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
        let palette = self.gpui_native_panel_palette();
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
                        window,
                        cx,
                    )
                })
            },
            cx,
        );
    }
}
