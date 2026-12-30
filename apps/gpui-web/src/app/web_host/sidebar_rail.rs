//! The rail's items in the web build: what a page can open. The desktop's are in
//! apps/desktop/src/app/sidebar_rail/host.rs; a page has no Claude or Grok embed, no Hubs, no
//! side panel views and no bell, so those items do not apply here. Settings and the Theme editor
//! open as overlay canvases (web_host/settings.rs); a page has no Usage window, so the rail's Usage
//! button stays out. Docs opens the docs site in a new tab. Storage draws in the work area (web_host/storage.rs).

use gpui::Window;
use serde_json::json;

use crate::GhostexGpuiApp;
use crate::app::sidebar_rail::RailItemState;

impl GhostexGpuiApp {
    pub(crate) fn sidebar_rail_item_state(&self, key: &str, cx: &gpui::App) -> RailItemState {
        let snapshot = self.native_sidebar.snapshot.as_ref();
        let mut state = RailItemState::default();
        match key {
            // Devices opens in Settings, a window over the page, never shown as on.
            // Docs opens ghostex.dev/docs in a new tab: a page has no Docs window (CDXC:GhostexDocs
            // 2026-12-18 in server/src/docs_site/mod.rs).
            "search" | "commands" | "settings" | "theme" | "remote" | "docs" => {
                state.available = true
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
            // Shown while the Storage scanner is installed (CDXC:Storage 2026-12-16 in gx-core
            // sidebar_rail.rs) or its page is open; the page draws it in the work area
            // (web_host/storage.rs).
            "storage" => {
                state.showing = self.storage_open;
                state.available =
                    crate::app::native_storage::storage_installed_here(cx) || state.showing;
            }
            "library" | "mediaGen" => {
                state.available = true;
                state.showing = self.library_open == Some(key == "mediaGen");
            }
            "achievements" => {
                state.available = true;
                state.showing = self.achievements_open;
            }
            "livePages" => {
                state.available = true;
                state.showing = self.live_pages_open;
            }
            _ => {}
        }
        // Turned off from ⋯ in the app (app/sidebar_rail/off.rs).
        if crate::app::sidebar_rail::rail_item_off(key) {
            state.available = false;
        }
        state
    }

    pub(crate) fn run_sidebar_rail_item(
        &mut self,
        key: &'static str,
        _press: Option<gpui::Point<gpui::Pixels>>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        match key {
            "search" => self.dispatch_native_sidebar_ui(
                json!({"type": "sidebarAction", "action": "search"}),
                cx,
            ),
            "commands" => self.dispatch_native_sidebar_ui(
                json!({"type": "sidebarAction", "action": ghostex_gx_core::COMMANDS_ACTION}),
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
            "storage" => self.web_toggle_storage(cx),
            "library" | "mediaGen" => self.web_toggle_library(key == "mediaGen", cx),
            "achievements" => self.web_toggle_achievements(cx),
            "livePages" => self.web_toggle_live_pages(cx),
            "docs" => crate::app::helpers::gpui_open_external_url("https://ghostex.dev/docs", cx),
            _ => {}
        }
    }

    /// The desktop's is in apps/desktop/src/app/sidebar_rail/host.rs.
    pub(crate) fn open_extension_place(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        match ghostex_gx_core::sidebar_rail::rail_item(key) {
            Some(item) if self.sidebar_rail_item_state(item.key, cx).showing => {}
            Some(item)
                if matches!(
                    item.key,
                    "storage"
                        | "library"
                        | "mediaGen"
                        | "achievements"
                        | "livePages"
                        | "gbots"
                        | "hermes"
                ) =>
            {
                self.run_sidebar_rail_item(item.key, None, window, cx)
            }
            _ => self.dispatch_gpui_workspace_action_toast(
                "info",
                "Not in the browser",
                "This page opens in the Ghostex desktop app.",
                cx,
            ),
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
