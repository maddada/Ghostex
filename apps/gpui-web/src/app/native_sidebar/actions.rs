//! The web build's sidebar command route. The desktop's `actions.rs` routes sidebar commands into desktop-only UI (native window prompts, titlebar popups) that a page does not have, so only the action type and the two entry points the drawing code calls are lifted from it (`extracted-items.txt`); where a command goes is this file's.
use serde_json::{Value, json};

use crate::GhostexGpuiApp;

include!(concat!(env!("OUT_DIR"), "/native_sidebar_actions.rs"));

impl GhostexGpuiApp {
    pub(crate) fn dispatch_native_sidebar_ui(
        &mut self,
        command: Value,
        cx: &mut gpui::Context<Self>,
    ) {
        if command["type"] == "command"
            && matches!(
                command["message"]["type"].as_str(),
                Some("createSession" | "selectProject" | "selectMachine")
            )
        {
            self.close_device_checks(cx);
        }
        // Move to Project, as on the desktop (move_to_project.rs).
        if command["type"] == "command" && command["message"]["type"] == "moveSessionToProject" {
            self.move_native_sidebar_session_to_project(&command["message"], cx);
            return;
        }
        // Back with its project (gx_store/chat_places.rs).
        if command["type"] == "placeSession" {
            self.gx_store_place_session(&command, cx);
            return;
        }
        // Bring back a fork to its parent chat (bring_back_fork.rs, Q5394).
        if command["type"] == "command" && command["message"]["type"] == "bringBackFork" {
            self.bring_back_native_sidebar_fork(&command["message"], cx);
            return;
        }
        if command["type"] == "command" && command["message"]["type"] == "deleteSession" {
            self.delete_native_sidebar_chat(&command, cx);
            return;
        }
        self.web_run_sidebar_command(command, cx);
    }
}
