//! The rail's items in the web build: what a page can open. The desktop's are in
//! apps/desktop/src/app/sidebar_rail/host.rs; a page has no Claude or Grok embed, no Hubs, no
//! side panel views and no bell, so those items do not apply here. Settings and the Theme editor
//! open as overlay canvases (web_host/settings.rs); a page has no Usage window, so the rail's Usage
//! button stays out.

use gpui::Window;
use serde_json::json;

use crate::GhostexGpuiApp;
use crate::app::sidebar_rail::RailItemState;

impl GhostexGpuiApp {
    pub(crate) fn sidebar_rail_item_state(&self, key: &str, _cx: &gpui::App) -> RailItemState {
        let snapshot = self.native_sidebar.snapshot.as_ref();
        let mut state = RailItemState::default();
        match key {
            "search" | "settings" | "theme" => state.available = true,
            "remote" => {
                state.available = true;
                state.showing = self.native_sidebar.checks.open;
            }
            "mainHub" => {
                state.available = true;
            }
            "hermes" => {
                state.available = snapshot.is_some_and(|snapshot| snapshot.bots_enabled);
                state.showing = snapshot.is_some_and(|snapshot| snapshot.bots_mode);
            }
            // The GBots space (CDXC:GBots 2026-12-10 in gx-core sidebar_view/gbots.rs).
            "gbots" => {
                state.available = snapshot.is_some_and(|snapshot| snapshot.gbots_available);
                state.showing = snapshot.is_some_and(|snapshot| snapshot.gbots_mode);
            }
            "autopilot" => {
                state.available = snapshot.is_some_and(|snapshot| snapshot.autopilot_available);
                state.showing = snapshot.is_some_and(|snapshot| snapshot.autopilot_mode);
                state.dot = snapshot.is_some_and(|snapshot| snapshot.autopilot_needs_you);
            }
            _ => {}
        }
        state
    }

    pub(crate) fn run_sidebar_rail_item(
        &mut self,
        key: &'static str,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        match key {
            "search" => self.dispatch_native_sidebar_ui(
                json!({"type": "sidebarAction", "action": "sessions"}),
                cx,
            ),
            "mainHub" => self.handle_native_sidebar_action(
                &crate::app::native_sidebar::actions::NativeSidebarAction {
                    command: json!({ "type": "chief", "op": "open" }),
                },
                window,
                cx,
            ),
            "settings" => {
                self.open_app_modal_from_bridge(json!({ "modal": "settings", "type": "open" }), cx)
            }
            "theme" => self.open_web_theme_editor_modal(cx),
            "remote" => self.toggle_remote_from_rail(window, cx),
            "hermes" => self.toggle_native_sidebar_bots_mode(cx),
            "gbots" => self.toggle_native_sidebar_gbots_mode(cx),
            "autopilot" => self.toggle_native_sidebar_autopilot_mode(cx),
            _ => {}
        }
    }

    /// A page in a browser has no links' page (app/custom_links/ on the desktop), so it shows no
    /// pinned link.
    pub(crate) fn sidebar_rail_link_pin(
        &self,
        _key: &str,
    ) -> Option<crate::app::sidebar_rail::RailLinkPin> {
        None
    }

    pub(crate) fn run_sidebar_rail_link(
        &mut self,
        _id: &str,
        _window: &mut Window,
        _cx: &mut gpui::Context<Self>,
    ) {
    }

    /// A page in a browser has no extension views in its side panel, so the rail lists and draws
    /// none (`ext:<id>` pins, packages/gx-core/src/sidebar_rail.rs).
    pub(crate) fn sidebar_rail_extension_views(
        &self,
    ) -> Vec<crate::app::sidebar_rail::RailExtensionView> {
        Vec::new()
    }

    pub(crate) fn sidebar_rail_extension_pin(
        &self,
        _key: &str,
    ) -> Option<crate::app::sidebar_rail::RailExtensionView> {
        None
    }

    pub(crate) fn run_sidebar_rail_extension(
        &mut self,
        _id: &str,
        _window: &mut Window,
        _cx: &mut gpui::Context<Self>,
    ) {
    }
}
