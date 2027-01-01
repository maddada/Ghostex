//! What a tap on a panel does: Ghostex's built-in actions (open a project, focus a session, start
//! an agent, give a coordinator a task, open a link or a view), checked against the permissions
//! the user granted; an extension's own action, sent to gxserver, which tells the extension; and
//! an editable checklist's edits, which gxserver applies (`/api/extensionPanelAction`).

use ghostex_gx_core::extension_panel::{
    panel_action_allowed, panel_project_coordinator, resolve_panel_project,
};
use ghostex_gx_core::{MachineId, ProjectKey, SessionKey, SidebarMode};
use ghostex_gx_protocol::extension_panel::{PanelAction, PanelMenuItem};
use gpui::{AppContext as _, Window};
use gpui_component::input::{InputEvent, InputState};
use serde_json::{Value, json};

use super::PanelPlace;
use crate::GhostexGpuiApp;
use crate::app::gx_store::gx_rpc;

/// A user's edit of an editable checklist, which gxserver applies and saves.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum ExtensionPanelEdit {
    Check {
        item_id: String,
        done: bool,
    },
    Add {
        text: String,
    },
    Rename {
        item_id: String,
        text: String,
    },
    Delete {
        item_id: String,
    },
    /// A new text for an editable text block.
    Text {
        text: String,
    },
}

impl ExtensionPanelEdit {
    fn wire(&self) -> Value {
        match self {
            Self::Check { item_id, done } => {
                json!({"op": "check", "itemId": item_id, "done": done})
            }
            Self::Add { text } => json!({"op": "add", "text": text}),
            Self::Rename { item_id, text } => {
                json!({"op": "rename", "itemId": item_id, "text": text})
            }
            Self::Delete { item_id } => json!({"op": "delete", "itemId": item_id}),
            Self::Text { text } => json!({"op": "text", "text": text}),
        }
    }
}

/// The name editor's id for a checklist item being renamed or added (rename.rs).
pub(super) fn editor_id(place: &PanelPlace, block_id: &str, item_id: Option<&str>) -> String {
    json!({"place": place.wire(), "block": block_id, "item": item_id}).to_string()
}

/// The label of a permission in a refusal, as Settings > Extensions names it.
fn permission_label(permission: &str) -> &'static str {
    match permission {
        "sessions.open" => "Open projects and sessions",
        "sessions.manage" => "Pin, rename, and park chats",
        "spaces.read" => "See and switch your Spaces",
        "inbox.read" => "See your Inbox count",
        "usage.read" => "See your AI usage limits",
        "agents.start" => "Start agents",
        "projects.read" => "See your projects",
        "sessions.read" => "See your sessions",
        "agents.message" => "Hear from your agents",
        "sessions.message" => "Message a thread when you tap its panel",
        "coordinators.message" => "Send to a coordinator on click",
        "agents.note" => "Tell new agent sessions about it",
        "views.open" => "Open its view in the side panel",
        _ => "this permission",
    }
}

impl GhostexGpuiApp {
    /// Runs a tap on `action` from a block of `place`.
    pub(crate) fn run_native_panel_action(
        &mut self,
        place: &PanelPlace,
        block_id: &str,
        item_id: Option<&str>,
        action: &PanelAction,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if !panel_action_allowed(action, &place.granted_permissions) {
            let needed = action.required_permission().unwrap_or_default();
            self.dispatch_gpui_sidebar_toast(
                "warning",
                "Extension not allowed",
                &format!(
                    "{} needs “{}”. Allow it in Settings > Extensions.",
                    place.extension_id,
                    permission_label(needed)
                ),
                cx,
            );
            return;
        }
        match action {
            PanelAction::OpenProject(reference) => {
                self.open_native_panel_project(place, reference, window, cx)
            }
            PanelAction::FocusSession(session) => {
                self.focus_native_panel_session(place, session, window, cx)
            }
            PanelAction::NewAgent(new_agent) => {
                let Some(project_id) = self.native_panel_project_id(&new_agent.project) else {
                    self.native_panel_missing_project(&new_agent.project, cx);
                    return;
                };
                let project = ProjectKey {
                    machine: MachineId::Local,
                    project_id,
                };
                let agent_id = new_agent
                    .agent
                    .clone()
                    .or_else(|| {
                        crate::app::gx_store::read_agent_choices()
                            .agent_for(&self.gx_store_project_agent_choice_place(&project))
                            .map(str::to_string)
                    })
                    .unwrap_or_else(|| "claude".to_string());
                let group_id = project.to_sidebar_group_id();
                self.gx_store_request_agent_launch_with_draft(
                    &agent_id,
                    Some(&group_id),
                    None,
                    new_agent.draft.as_deref(),
                    cx,
                );
            }
            PanelAction::MessageCoordinator(message)
                if message.submit == Some(true) && place.can_submit() =>
            {
                self.submit_panel_review(place, block_id, item_id, message, cx);
            }
            PanelAction::MessageCoordinator(message) => {
                self.message_native_panel_coordinator(&message.project, &message.draft, window, cx)
            }
            PanelAction::OpenUrl(url) => cx.open_url(url),
            PanelAction::OpenView(view) => self.open_native_panel_view(view, window, cx),
            PanelAction::Extension(target) => {
                self.native_sidebar.extension_panel_timing.note_action_sent(
                    &place.extension_id,
                    place.surface,
                    place.revision,
                    "action",
                );
                let mut params = place.wire();
                params["blockId"] = json!(block_id);
                params["action"] = json!(target.name());
                if let Some(item_id) = item_id {
                    params["itemId"] = json!(item_id);
                }
                if let ghostex_gx_protocol::extension_panel::ExtensionActionTarget::Detailed {
                    data: Some(data),
                    ..
                } = target
                {
                    params["data"] = data.clone();
                }
                self.send_native_panel_rpc(params, cx);
            }
        }
    }

    /// Sends a checklist edit; gxserver applies it, and the new panel arrives with the next
    /// `extensionPanelsChanged`.
    pub(crate) fn send_native_panel_edit(
        &mut self,
        place: &PanelPlace,
        block_id: &str,
        edit: ExtensionPanelEdit,
        cx: &mut gpui::Context<Self>,
    ) {
        self.native_sidebar.extension_panel_timing.note_action_sent(
            &place.extension_id,
            place.surface,
            place.revision,
            "edit",
        );
        let mut params = place.wire();
        params["blockId"] = json!(block_id);
        params["edit"] = edit.wire();
        self.send_native_panel_rpc(params, cx);
    }

    fn send_native_panel_rpc(&mut self, params: Value, cx: &mut gpui::Context<Self>) {
        cx.spawn(async move |app, cx| {
            let answer = gx_rpc(None, "/api/extensionPanelAction", params).await;
            if let Err(error) = answer {
                let _ = app.update(cx, |app, cx| {
                    app.dispatch_gpui_sidebar_toast(
                        "warning",
                        "Panel didn't update",
                        &error.message,
                        cx,
                    );
                });
            }
        })
        .detach();
    }

    /// The local project a panel names, by id or path.
    fn native_panel_project_id(&self, reference: &str) -> Option<String> {
        let loaded = self
            .gx_store
            .core
            .presentation()
            .loaded_live(&MachineId::Local)?;
        resolve_panel_project(
            reference,
            loaded
                .projects()
                .iter()
                .map(|project| (project.project_id.as_str(), project.path.as_deref())),
            native_panel_home_dir().as_deref(),
        )
    }

    fn native_panel_missing_project(&mut self, reference: &str, cx: &mut gpui::Context<Self>) {
        self.dispatch_gpui_sidebar_toast(
            "warning",
            "Project not found",
            &format!("{reference} isn't a project on this computer. Add it with Add Project."),
            cx,
        );
    }

    /// Opens a project: its most recent session, shown in the Projects list.
    pub(crate) fn open_native_panel_project(
        &mut self,
        place: &PanelPlace,
        reference: &str,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(project_id) = self.native_panel_project_id(reference) else {
            self.native_panel_missing_project(reference, cx);
            return;
        };
        let latest = self
            .gx_store
            .core
            .presentation()
            .loaded_live(&MachineId::Local)
            .and_then(|loaded| {
                loaded
                    .server_sessions()
                    .filter(|session| session.project_id == project_id)
                    .max_by(|left, right| left.last_active_at.cmp(&right.last_active_at))
                    .map(|session| session.session_id.clone())
            });
        self.leave_native_extension_mode(place, cx);
        match latest {
            Some(session_id) => self.focus_native_panel_session(
                place,
                &format!("{project_id}:{session_id}"),
                window,
                cx,
            ),
            // A project with no session yet still becomes the open one.
            None => {
                self.swap_agents_workspace_to_project_id(Some(project_id), cx);
                cx.notify();
            }
        }
    }

    /// Focuses a session (`<projectId>:<sessionId>`) as a click on its row does.
    ///
    /// CDXC:Extensions 2026-12-18 DECISION:
    /// Issue #1809: a list of sessions waiting on the user is how they jump from one to the next, so opening a session from an extension's sidebar mode keeps that mode on screen (as the phone does) instead of going back to the Projects list; the panel below the Projects list stays too. Opening a project still shows the Projects list, where its row is.
    pub(crate) fn focus_native_panel_session(
        &mut self,
        _place: &PanelPlace,
        session: &str,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        self.focus_local_chat(session, window, cx);
    }

    /// Opens a chat with `draft` after what its message box has, not sent.
    pub(crate) fn open_chat_with_draft(
        &mut self,
        session: &SessionKey,
        draft: &str,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        self.add_to_native_panel_coordinator_draft(session, draft, cx);
        self.focus_chat(session, window, cx);
    }

    /// The project's one main coordinator, on whichever computer it is
    /// (gx-core main_coordinators.rs). A gxserver older than main coordinators marks none, so the
    /// project's most recently active coordinator here stands in.
    pub(crate) fn project_coordinator_to_write_to(&self, project_id: &str) -> Option<SessionKey> {
        let presentation = self.gx_store.core.presentation();
        let project = ProjectKey {
            machine: MachineId::Local,
            project_id: project_id.to_string(),
        };
        presentation
            .main_coordinator_in_reach(&project)
            .or_else(|| {
                let loaded = presentation.loaded_live(&MachineId::Local)?;
                let session_id = panel_project_coordinator(project_id, loaded.server_sessions())?;
                Some(SessionKey::local(project_id, session_id))
            })
    }

    /// Opens a local project from a custom sidebar page (`projects.open` bridge call) without
    /// leaving the custom sidebar mode.
    #[cfg(not(ghostex_web))]
    pub(crate) fn open_custom_sidebar_project(
        &mut self,
        reference: &str,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> Result<(), String> {
        let Some(project_id) = self.native_panel_project_id(reference) else {
            return Err(format!("{reference} isn't a project on this computer."));
        };
        let latest = self
            .gx_store
            .core
            .presentation()
            .loaded_live(&MachineId::Local)
            .and_then(|loaded| {
                loaded
                    .server_sessions()
                    .filter(|session| session.project_id == project_id)
                    .max_by(|left, right| left.last_active_at.cmp(&right.last_active_at))
                    .map(|session| session.session_id.clone())
            });
        match latest {
            Some(session_id) => {
                self.focus_local_chat(&format!("{project_id}:{session_id}"), window, cx);
            }
            None => {
                self.swap_agents_workspace_to_project_id(Some(project_id), cx);
                cx.notify();
            }
        }
        Ok(())
    }

    /// Starts a new agent/chat from a custom sidebar page (`agents.start` bridge call).
    #[cfg(not(ghostex_web))]
    pub(crate) fn start_custom_sidebar_session(
        &mut self,
        project_ref: &str,
        agent: Option<String>,
        draft: Option<String>,
        cx: &mut gpui::Context<Self>,
    ) -> Result<(), String> {
        let Some(project_id) = self.native_panel_project_id(project_ref) else {
            return Err(format!("{project_ref} isn't a project on this computer."));
        };
        let project = ProjectKey {
            machine: MachineId::Local,
            project_id,
        };
        let agent_id = agent
            .filter(|a| !a.trim().is_empty())
            .or_else(|| {
                crate::app::gx_store::read_agent_choices()
                    .agent_for(&self.gx_store_project_agent_choice_place(&project))
                    .map(str::to_string)
            })
            .unwrap_or_else(|| "claude".to_string());
        let group_id = project.to_sidebar_group_id();
        self.gx_store_request_agent_launch_with_draft(
            &agent_id,
            Some(&group_id),
            None,
            draft.as_deref(),
            cx,
        );
        Ok(())
    }

    pub(crate) fn focus_local_chat(
        &mut self,
        session: &str,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some((project_id, session_id)) = session.split_once(':') else {
            return;
        };
        self.focus_chat(&SessionKey::local(project_id, session_id), window, cx);
    }

    fn focus_chat(
        &mut self,
        session: &SessionKey,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let sidebar_session_id = session.to_sidebar_session_id();
        self.close_sidebar_extension_view(window, cx);
        self.dispatch_native_sidebar_ui(
            json!({"type": "selectSession", "sessionId": sidebar_session_id, "mode": "focus"}),
            cx,
        );
        let _ = self.react_to_native_sidebar_session_click(&sidebar_session_id, cx);
        self.reveal_floating_sessions(cx);
    }

    /// `messageCoordinator`: the project's main coordinator opens with `draft` after what its chat
    /// box holds, unsent. Text for a chat box that is not open and ready yet waits for it.
    fn message_native_panel_coordinator(
        &mut self,
        reference: &str,
        draft: &str,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(project_id) = self.native_panel_project_id(reference) else {
            self.native_panel_missing_project(reference, cx);
            return;
        };
        let Some(coordinator) = self.project_coordinator_to_write_to(&project_id) else {
            self.dispatch_gpui_sidebar_toast(
                "warning",
                "No coordinator here",
                &format!("{reference} has no coordinator. Start one in that project first."),
                cx,
            );
            return;
        };
        self.open_chat_with_draft(&coordinator, draft, window, cx);
    }

    #[cfg(not(ghostex_web))]
    pub(crate) fn add_to_native_panel_coordinator_draft(
        &mut self,
        session: &SessionKey,
        draft: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        use crate::app::helpers::GpuiWorkspaceTerminalSessionKey;
        let key = crate::app::islands::workspace_key(session);
        let open = match &key {
            GpuiWorkspaceTerminalSessionKey::Local(key) => {
                self.local_workspace_session_mappings.get(key).copied()
            }
            GpuiWorkspaceTerminalSessionKey::Remote(key) => {
                self.remote_attach_sessions.get(key).copied()
            }
        };
        // A tab's number names it only in the project on screen.
        match open.and_then(|open| self.shell_session_if_still(open, &key)) {
            Some(shell_session) => self.append_to_session_chat_composer(shell_session, draft, cx),
            None => self.hold_for_chat_composer_of(key, draft),
        }
    }

    #[cfg(ghostex_web)]
    pub(crate) fn add_to_native_panel_coordinator_draft(
        &mut self,
        session: &SessionKey,
        draft: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        self.ensure_native_chat(session, cx)
            .update(cx, |view, cx| view.append_prompt(draft, cx));
    }

    /// A tap in the sidebar's extension mode, or in the panel below Projects while a mode is
    /// showing, that opens a project shows the Projects list again, where that row now is. A side
    /// panel leaves the sidebar alone.
    fn leave_native_extension_mode(&mut self, place: &PanelPlace, cx: &mut gpui::Context<Self>) {
        if place.surface == "sidebar" && self.gx_store_sidebar_mode().extension_id().is_some() {
            self.dispatch_native_sidebar_ui(
                json!({"type": "setSidebarMode", "mode": SidebarMode::Projects.as_wire()}),
                cx,
            );
        }
    }

    #[cfg(not(ghostex_web))]
    fn open_native_panel_view(
        &mut self,
        view: &str,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let mode = crate::app::model::TitlebarMode::from_slug(view).or_else(|| {
            crate::ExtensionId::new(view).map(crate::app::model::TitlebarMode::Extension)
        });
        match mode.filter(|mode| self.titlebar_mode_available(*mode)) {
            Some(mode) => {
                self.open_view_tab(mode, window, cx);
            }
            None => self.dispatch_gpui_sidebar_toast(
                "warning",
                "View not available",
                &format!("{view} isn't a view Ghostex can open here."),
                cx,
            ),
        }
    }

    #[cfg(ghostex_web)]
    fn open_native_panel_view(
        &mut self,
        view: &str,
        _window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        self.dispatch_gpui_sidebar_toast(
            "info",
            "Open it on the computer",
            &format!("The {view} view opens in the Ghostex app."),
            cx,
        );
    }

    /// The right-click menu of an item: its own menu, then Rename and Delete for an editable
    /// checklist's item. Every row is a sidebar menu command (`extensionPanel`).
    pub(crate) fn native_panel_menu(
        place: &PanelPlace,
        block_id: &str,
        item_id: Option<&str>,
        menu: Option<&[PanelMenuItem]>,
        editable: bool,
    ) -> Value {
        let mut items: Vec<Value> = menu
            .unwrap_or_default()
            .iter()
            .map(|item| {
                let allowed = panel_action_allowed(&item.action, &place.granted_permissions);
                json!({
                    "label": item.title,
                    "icon": item.icon.clone().unwrap_or_default(),
                    "disabled": !allowed,
                    "command": {
                        "type": "extensionPanel",
                        "op": "action",
                        "place": place.wire_with_grants(),
                        "blockId": block_id,
                        "itemId": item_id,
                        "action": item.action,
                    },
                })
            })
            .map(|mut item| {
                if item["icon"] == "" {
                    item.as_object_mut().map(|item| item.remove("icon"));
                }
                item
            })
            .collect();
        if editable && let Some(item_id) = item_id {
            if !items.is_empty() {
                items.push(json!({"separator": true}));
            }
            for (label, icon, op) in [
                ("Rename", "pencil", "rename"),
                ("Delete", "trash", "delete"),
            ] {
                items.push(json!({
                    "label": label,
                    "icon": icon,
                    "command": {
                        "type": "extensionPanel",
                        "op": op,
                        "place": place.wire_with_grants(),
                        "blockId": block_id,
                        "itemId": item_id,
                    },
                }));
            }
        }
        Value::Array(items)
    }

    /// A sidebar menu row of a panel (`native_panel_menu`), routed here by actions.rs.
    pub(crate) fn run_native_sidebar_extension_panel_command(
        &mut self,
        command: &Value,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(place) = PanelPlace::from_wire(&command["place"]) else {
            return;
        };
        let block_id = command["blockId"].as_str().unwrap_or_default().to_string();
        let item_id = command["itemId"].as_str().map(str::to_string);
        match command["op"].as_str() {
            Some("action") => {
                if let Ok(action) = serde_json::from_value::<PanelAction>(command["action"].clone())
                {
                    self.run_native_panel_action(
                        &place,
                        &block_id,
                        item_id.as_deref(),
                        &action,
                        window,
                        cx,
                    );
                }
            }
            Some("delete") => {
                if let Some(item_id) = item_id {
                    self.send_native_panel_edit(
                        &place,
                        &block_id,
                        ExtensionPanelEdit::Delete { item_id },
                        cx,
                    );
                }
            }
            Some("rename") => {
                let text = command["text"].as_str().map(str::to_string).or_else(|| {
                    self.native_panel_item_text(&place, &block_id, item_id.as_deref()?)
                });
                self.begin_native_panel_item_editor(
                    &place,
                    &block_id,
                    item_id.as_deref(),
                    text.as_deref().unwrap_or_default(),
                    window,
                    cx,
                );
            }
            _ => {}
        }
    }

    /// The text of a checklist item as the panel on screen has it.
    fn native_panel_item_text(
        &self,
        place: &PanelPlace,
        block_id: &str,
        item_id: &str,
    ) -> Option<String> {
        let panels = self.native_extension_panels()?;
        let entry = panels.0.get(&place.extension_id)?;
        let document = match (place.surface, &place.session) {
            ("sidebar", _) => &entry.sidebar.as_ref()?.document,
            (_, Some(session)) => entry
                .side_panel
                .as_ref()?
                .sessions
                .get(session)
                .map(|panel| &panel.document)
                .unwrap_or(&entry.side_panel.as_ref()?.document),
            _ => &entry.side_panel.as_ref()?.document,
        };
        let block = document.blocks.iter().find(|block| block.id == block_id)?;
        match &block.body {
            ghostex_gx_protocol::extension_panel::PanelBlockBody::Checklist { items, .. } => items
                .iter()
                .find(|item| item.id == item_id)
                .map(|item| item.text.clone()),
            _ => None,
        }
    }

    /// Opens the inline field that renames a checklist item, or adds one (`item_id` `None`).
    pub(crate) fn begin_native_panel_item_editor(
        &mut self,
        place: &PanelPlace,
        block_id: &str,
        item_id: Option<&str>,
        initial: &str,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let kind = if item_id.is_some() {
            "extensionItem"
        } else {
            "extensionAdd"
        };
        self.open_native_panel_editor(kind, place, block_id, item_id, initial, window, cx);
    }

    /// Opens the inline field that rewrites an editable text block.
    pub(crate) fn begin_native_panel_text_editor(
        &mut self,
        place: &PanelPlace,
        block_id: &str,
        initial: &str,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        self.open_native_panel_editor("extensionText", place, block_id, None, initial, window, cx);
    }

    fn open_native_panel_editor(
        &mut self,
        kind: &'static str,
        place: &PanelPlace,
        block_id: &str,
        item_id: Option<&str>,
        initial: &str,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let input = cx.new(|cx| {
            let input = InputState::new(window, cx).default_value(initial.to_string());
            if kind == "extensionAdd" {
                input.placeholder("Add an item")
            } else {
                input
            }
        });
        let subscription = cx.subscribe_in(&input, window, |app, _, event, _, cx| match event {
            InputEvent::Focus => {
                app.drop_pending_browser_keyboard_handoff();
                app.reclaim_gpui_root_for_chrome_input_focus();
            }
            InputEvent::PressEnter { .. } | InputEvent::Blur => {
                app.finish_native_sidebar_rename(true, cx);
            }
            _ => {}
        });
        self.native_sidebar.name_editor =
            Some(crate::app::native_sidebar::rename::SidebarNameEditor::new(
                kind,
                editor_id(place, block_id, item_id),
                input.clone(),
                subscription,
            ));
        let length = initial.len();
        input.update(cx, |input, cx| {
            input.focus(window, cx);
            input.set_selected_range(0..length, cx);
        });
        cx.notify();
    }

    /// Saves what the inline field holds (rename.rs calls this for the panel editors).
    pub(crate) fn finish_native_panel_item_editor(
        &mut self,
        kind: &str,
        id: &str,
        text: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        let Ok(editor) = serde_json::from_str::<Value>(id) else {
            return;
        };
        let Some(place) = PanelPlace::from_wire(&editor["place"]) else {
            return;
        };
        let block_id = editor["block"].as_str().unwrap_or_default().to_string();
        let edit = match (kind, editor["item"].as_str()) {
            ("extensionItem", Some(item_id)) => ExtensionPanelEdit::Rename {
                item_id: item_id.to_string(),
                text: text.to_string(),
            },
            ("extensionAdd", _) => ExtensionPanelEdit::Add {
                text: text.to_string(),
            },
            ("extensionText", _) => ExtensionPanelEdit::Text {
                text: text.to_string(),
            },
            _ => return,
        };
        self.send_native_panel_edit(&place, &block_id, edit, cx);
    }
}

#[cfg(not(ghostex_web))]
fn native_panel_home_dir() -> Option<String> {
    std::env::var("HOME")
        .ok()
        .or_else(|| std::env::var("USERPROFILE").ok())
        .filter(|home| !home.is_empty())
}

#[cfg(ghostex_web)]
fn native_panel_home_dir() -> Option<String> {
    None
}
