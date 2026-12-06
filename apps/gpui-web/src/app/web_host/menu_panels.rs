//! The app's menu panels (Resources, Extensions, Dev servers, Ask Ghostex) in the web build: they
//! are the desktop's own windows (apps/desktop/src/app/titlebar/menu_panels.rs), so a page that is
//! asked for one (the slow computer chip opens Resources) says it can't.

use gpui::Window;

use crate::GhostexGpuiApp;

impl GhostexGpuiApp {
    pub(crate) fn open_sidebar_menu_panel(
        &mut self,
        _panel_id: &str,
        _window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        self.dispatch_gpui_app_modal_toast(
            "info",
            "Open this on the computer",
            "The browser can't show this panel.",
            cx,
        );
    }
}
