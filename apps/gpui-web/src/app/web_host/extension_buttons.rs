//! Claude and Grok Bot in the browser: extensions are hosted by the desktop app, so this build has
//! neither (apps/desktop/src/app/claude_web/header_buttons.rs is the desktop's answer).

use gpui::{Context, Window};

use crate::GhostexGpuiApp;

impl GhostexGpuiApp {
    pub(crate) fn close_sidebar_extension_view(
        &mut self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> bool {
        false
    }
}
