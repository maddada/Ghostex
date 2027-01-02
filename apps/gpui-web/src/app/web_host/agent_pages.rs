//! The pages an agent asks to show with `ghostex open-page <page>` that the web page has, opened
//! from the toast's Open. The desktop's own list is apps/desktop/src/app/agent_pages.rs.

use ghostex_gx_core::{MachineId, SessionKey};
use gpui::Context;
use serde_json::{Value, json};

use crate::GhostexGpuiApp;

impl GhostexGpuiApp {
    pub(crate) fn open_agent_page(
        &mut self,
        payload: &Value,
        machine: MachineId,
        cx: &mut Context<Self>,
    ) {
        let text = |key: &str| payload[key].as_str().map(str::to_string);
        match payload["page"].as_str().unwrap_or_default() {
            "inbox" => self.show_inbox_page(cx),
            "achievements" => self.show_achievements_page(None, cx),
            "live-pages" => self.show_live_pages_place(cx),
            "library" | "media" => {
                let media = payload["page"] == "media";
                if self.library_open != Some(media) {
                    self.web_toggle_library(media, cx);
                }
            }
            "devices" => self.open_app_modal_from_bridge(
                json!({ "modal": "settings", "type": "open", "initialTab": "remote" }),
                cx,
            ),
            "theme" => self.open_web_theme_editor_modal(cx),
            "gbots" => self.dispatch_native_sidebar_ui(
                json!({ "type": "setSidebarMode", "mode": "gbots" }),
                cx,
            ),
            // The chat whose page it is, where the panel is one click away.
            "control-panel" => {
                if let Some((project_id, session_id)) = text("projectId").zip(text("sessionId")) {
                    let key = SessionKey {
                        machine,
                        project_id,
                        session_id,
                    };
                    self.web_open_session_in_work_area(key, false, cx);
                }
            }
            _ => self.dispatch_gpui_workspace_action_toast(
                "info",
                "Not in the browser",
                "This page opens in the Ghostex desktop app.",
                cx,
            ),
        }
    }
}
