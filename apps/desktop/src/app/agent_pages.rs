//! The app's pages an agent asks to show with `ghostex open-page <page>` (`APP_PAGES` in gx-core's
//! renderer_commands), and the reconnect of a saved computer an agent asks gxserver for. A page
//! opens after the user's Open on the toast (switch_requests.rs), from this computer or another.
//!
//! SEE-ALSO: server/src/agent_controls/, server/src/switch_requests.rs, the web build's own in
//! apps/gpui-web/src/app/web_host/agent_pages.rs.

use gpui::{Context, WeakEntity, Window};
use serde_json::json;

use crate::GhostexGpuiApp;
use crate::app::claude_web::TakeoverPage;
use crate::app::helpers::{
    gpui_remote_machine_id_from_value, gpui_remote_machine_name_from_settings,
};
use ghostex_gx_core::{MachineId, SessionKey};

impl GhostexGpuiApp {
    /// Shows `page`, and leaves it as it is when it is already on screen. `machine` is the
    /// computer whose agent asked, whose coordinator `coordinator` (project, session) is.
    pub(crate) fn open_agent_page(
        &mut self,
        page: &str,
        machine: MachineId,
        coordinator: Option<(String, String)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if !ghostex_gx_core::app_page_ready(page) {
            return Err("This page is not in this version of Ghostex.".into());
        }
        match page {
            "usage" => _ = self.show_takeover_page(TakeoverPage::Usage, cx),
            "agents-hub" => _ = self.show_takeover_page(TakeoverPage::AgentsHub, cx),
            "automations" => _ = self.show_takeover_page(TakeoverPage::AllAutomations, cx),
            "storage" => _ = self.show_takeover_page(TakeoverPage::Storage, cx),
            "library" => _ = self.show_takeover_page(TakeoverPage::Library, cx),
            "media" => _ = self.show_takeover_page(TakeoverPage::MediaGen, cx),
            "achievements" => self.show_achievements_page(None, cx),
            "live-pages" => self.show_live_pages_place(cx),
            "notifications" => {
                if !self.titlebar_notification_bell_visible() {
                    return Err("Notifications are turned off in this view.".into());
                }
                self.show_gpui_notifications_popup(window, cx)
            }
            "inbox" => self.show_inbox_page(cx),
            "devices" => self.open_app_modal_from_bridge(
                json!({ "modal": "settings", "type": "open", "initialTab": "remote" }),
                cx,
            ),
            "theme" => self.open_gpui_theme_editor_modal(&serde_json::Value::Null, cx),
            "commands" => self.run_sidebar_rail_item("commands", None, window, cx),
            "ask-ghostex" => self.handle_native_sidebar_action(
                &crate::app::native_sidebar::actions::NativeSidebarAction {
                    command: json!({ "type": "chief", "op": "open" }),
                },
                window,
                cx,
            ),
            "gbots" => self.dispatch_native_sidebar_ui(
                json!({ "type": "setSidebarMode", "mode": "gbots" }),
                cx,
            ),
            "control-panel" => {
                let (project_id, session_id) =
                    coordinator.ok_or("Say which chat's page to open.")?;
                let key = SessionKey {
                    machine,
                    project_id,
                    session_id,
                };
                let sidebar_id = key.to_sidebar_session_id();
                if !self.dispatch_gpui_status_activation(&sidebar_id, cx) {
                    return Err("That chat is not open in Ghostex any more.".into());
                }
                let remote = match &key.machine {
                    MachineId::Remote(id) => Some(
                        self.gpui_remote_gxserver_request_target(id)
                            .ok_or("Connect to that computer first.")?,
                    ),
                    _ => None,
                };
                // Its chat may still be opening; the panel looks for it again on Add to chat.
                let chat = self
                    .visible_native_chat(&sidebar_id)
                    .map_or_else(WeakEntity::new_invalid, |view| view.downgrade());
                self.open_coordinator_control(
                    chat,
                    remote,
                    key.project_id,
                    key.session_id,
                    None,
                    cx,
                );
            }
            _ => return Err("This Ghostex does not know that page.".into()),
        }
        Ok(())
    }

    /// Connects again to the saved computer called `wanted` (its name, machine id or gxserver
    /// server id), as its own Reconnect does. Returns its name.
    pub(crate) fn reconnect_saved_computer(
        &mut self,
        wanted: &str,
        cx: &mut Context<Self>,
    ) -> Result<String, String> {
        let settings = crate::shared_settings::shared_sidebar_settings_snapshot();
        let ids: Vec<String> = settings
            .object()
            .get("remoteMachines")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(gpui_remote_machine_id_from_value)
            .collect();
        let name = |id: &str| gpui_remote_machine_name_from_settings(id).unwrap_or_default();
        let found: Vec<&String> = ids
            .iter()
            .filter(|id| {
                id.as_str() == wanted
                    || name(id).eq_ignore_ascii_case(wanted)
                    || super::remote_conn::connected_computers::gpui_remote_machine_server_id(id)
                        .is_some_and(|server_id| server_id == wanted)
            })
            .collect();
        match found.as_slice() {
            [id] => {
                self.remote_reconnect_from_sidebar(id, cx);
                Ok(name(id))
            }
            [] => Err(format!("No saved computer is called \"{wanted}\".")),
            _ => Err(format!(
                "Several saved computers are called \"{wanted}\". Reconnect it from Settings > Devices."
            )),
        }
    }
}
