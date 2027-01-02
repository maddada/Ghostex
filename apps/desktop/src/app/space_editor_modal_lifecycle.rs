//! Open and sidebar bridge plumbing for the native New Space / Edit Space dialog.
//! SEE-ALSO: apps/desktop/src/app/window/space_editor_modal.rs (the window entity and its decision record), apps/desktop/src/app/native_app_modal_lifecycle.rs (the shared window path), apps/desktop/src/app/sidebar_dispatch/runtime_settings_and_host_messages.rs (`forward_gpui_sidebar_space_editor_result_to_sidebar`, the bridge arm this calls).
use crate::app::core::*;
use crate::app::model::app_modal_kind::*;
use crate::app::window::space_editor_modal::space_editor_holds::{
    SPACE_EDITOR_PAGES_HEIGHT, SPACE_EDITOR_PAGES_WIDTH,
};
use crate::app::window::space_editor_modal::*;
use crate::prelude::*;

/// The open message's routing fields, kept by the host closure so the result
/// carries the same ids the React page posted.
struct GpuiSpaceEditorContext {
    mode: SpaceEditorMode,
    space_id: Option<String>,
    member_collection_id: Option<String>,
    member_project_id: Option<String>,
    remote_machine_id: Option<String>,
}

impl GhostexGpuiApp {
    /// Opens the native dialog for the sidebar's `open` message of the
    /// `sidebarSpaceEditor` modal kind. Edit mode has to name a Space; create
    /// mode must not, or Save would patch whichever Space id was left on the
    /// message (the React host throws on the same payloads).
    pub(crate) fn open_gpui_space_editor_modal(
        &mut self,
        message: &serde_json::Value,
        cx: &mut gpui::Context<Self>,
    ) {
        let text = |key: &str| {
            message
                .get(key)
                .and_then(serde_json::Value::as_str)
                .map(str::to_string)
        };
        let non_empty = |key: &str| text(key).filter(|value| !value.trim().is_empty());
        let mode = if message.get("mode").and_then(serde_json::Value::as_str) == Some("edit") {
            SpaceEditorMode::Edit
        } else {
            SpaceEditorMode::Create
        };
        let space_id = non_empty("spaceId");
        if mode == SpaceEditorMode::Edit && space_id.is_none() {
            return;
        }
        let context = GpuiSpaceEditorContext {
            mode,
            space_id: (mode == SpaceEditorMode::Edit)
                .then_some(space_id)
                .flatten(),
            member_collection_id: (mode == SpaceEditorMode::Create)
                .then(|| non_empty("memberCollectionId"))
                .flatten(),
            member_project_id: (mode == SpaceEditorMode::Create)
                .then(|| non_empty("memberProjectId"))
                .flatten(),
            remote_machine_id: non_empty("remoteMachineId"),
        };
        #[cfg(not(ghostex_web))]
        let holds = {
            // gxserver keeps what a Space holds for this computer's Spaces alone.
            let here = context.remote_machine_id.is_none();
            self.flow_space_open_holds(context.space_id.as_deref().filter(|_| here))
        };
        #[cfg(ghostex_web)]
        let holds = None;
        let config = SpaceEditorModalConfig {
            mode,
            initial_name: text("spaceName"),
            initial_icon: text("spaceIcon"),
            initial_color: text("spaceColor"),
            initial_logo: text("spaceLogo"),
            initial_icon_source: text("spaceIconSource"),
            holds,
            palette: self.gpui_native_dialog_palette(),
        };
        self.open_space_editor_window(config, context, cx);
    }

    /// Accounts and connectors in Home's menu: the pages of Edit Space without General.
    #[cfg(not(ghostex_web))]
    pub(crate) fn open_gpui_home_holds(&mut self, cx: &mut gpui::Context<Self>) {
        let holds = self.flow_space_open_holds(Some(ghostex_gx_core::HOME_SPACE_ID));
        if holds.is_none() {
            return;
        }
        let config = SpaceEditorModalConfig {
            mode: SpaceEditorMode::Home,
            initial_name: None,
            initial_icon: None,
            initial_color: None,
            initial_logo: None,
            initial_icon_source: None,
            holds,
            palette: self.gpui_native_dialog_palette(),
        };
        let context = GpuiSpaceEditorContext {
            mode: SpaceEditorMode::Home,
            space_id: None,
            member_collection_id: None,
            member_project_id: None,
            remote_machine_id: None,
        };
        self.open_space_editor_window(config, context, cx);
    }

    fn open_space_editor_window(
        &mut self,
        config: SpaceEditorModalConfig,
        context: GpuiSpaceEditorContext,
        cx: &mut gpui::Context<Self>,
    ) {
        let (width, height) = match config.holds {
            Some(_) => (SPACE_EDITOR_PAGES_WIDTH, SPACE_EDITOR_PAGES_HEIGHT),
            None => (SPACE_EDITOR_MODAL_WIDTH, SPACE_EDITOR_MODAL_INITIAL_HEIGHT),
        };
        let host = self.native_app_modal_host(cx, move |app, command, cx| {
            app.handle_gpui_space_editor_modal_command(&context, command, cx);
        });
        self.open_native_app_modal(
            GpuiAppModalKind::SidebarSpaceEditor,
            width,
            height,
            move |window, cx| {
                cx.new(|cx| GpuiSpaceEditorModalWindow::new(config, host, window, cx))
            },
            cx,
        );
        #[cfg(not(ghostex_web))]
        self.flow_space_read_holds(cx);
    }

    /// Posts the same `sidebarSpaceEditorResult` the React page did and lets
    /// the sidebar apply it to the current Space document.
    fn handle_gpui_space_editor_modal_command(
        &mut self,
        context: &GpuiSpaceEditorContext,
        command: SpaceEditorModalCommand,
        cx: &mut gpui::Context<Self>,
    ) {
        let kind = GpuiAppModalKind::SidebarSpaceEditor;
        // The dialog stays open, except for the picks that go on in Settings.
        if let SpaceEditorModalCommand::Holds(_pick) = command {
            #[cfg(not(ghostex_web))]
            self.pick_flow_space_holds(_pick, cx);
            return;
        }
        let mut message = serde_json::Map::new();
        message.insert(
            "type".to_string(),
            serde_json::json!("sidebarSpaceEditorResult"),
        );
        if let Some(remote_machine_id) = &context.remote_machine_id {
            message.insert(
                "remoteMachineId".to_string(),
                serde_json::json!(remote_machine_id),
            );
        }
        match command {
            SpaceEditorModalCommand::Submit {
                name,
                icon,
                color,
                logo,
                icon_source,
            } => {
                message.insert("color".to_string(), serde_json::json!(color));
                message.insert("icon".to_string(), serde_json::json!(icon));
                // Always sent, `null` too, so Remove logo removes it (gx-core `SpaceEditorResult`).
                message.insert("logo".to_string(), serde_json::json!(logo));
                message.insert("iconSource".to_string(), serde_json::json!(icon_source));
                if let Some(member_collection_id) = &context.member_collection_id {
                    message.insert(
                        "memberCollectionId".to_string(),
                        serde_json::json!(member_collection_id),
                    );
                }
                if let Some(member_project_id) = &context.member_project_id {
                    message.insert(
                        "memberProjectId".to_string(),
                        serde_json::json!(member_project_id),
                    );
                }
                message.insert(
                    "mode".to_string(),
                    serde_json::json!(match context.mode {
                        SpaceEditorMode::Create => "create",
                        SpaceEditorMode::Edit | SpaceEditorMode::Home => "edit",
                    }),
                );
                message.insert("name".to_string(), serde_json::json!(name));
                if context.mode == SpaceEditorMode::Edit
                    && let Some(space_id) = &context.space_id
                {
                    message.insert("spaceId".to_string(), serde_json::json!(space_id));
                }
                self.forward_gpui_sidebar_space_editor_result_to_sidebar(&message, cx);
            }
            SpaceEditorModalCommand::Delete => {
                if let Some(space_id) = &context.space_id {
                    message.insert("mode".to_string(), serde_json::json!("delete"));
                    message.insert("spaceId".to_string(), serde_json::json!(space_id));
                    self.forward_gpui_sidebar_space_editor_result_to_sidebar(&message, cx);
                }
            }
            SpaceEditorModalCommand::Cancel | SpaceEditorModalCommand::Holds(_) => {}
        }
        self.release_native_app_modal_window(kind, cx);
    }
}
