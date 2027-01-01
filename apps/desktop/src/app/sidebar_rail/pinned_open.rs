//! The rail's pin: kept open beside the sidebar, or hidden until the pointer touches the window's
//! left edge.
//!
//! CDXC:Sidebar 2027-01-01 DECISION:
//! User (#3643, Q4135 and Q4138 "aside"): "we need a pin icon in the sidebar to bring back the rail otherwise the rail hides and shows on hover / and the sidebar button only appears in the sidebar itself (cuz we can hover to see it appear". So the sidebar's top row has the pin (native_sidebar/navigation.rs). With it out the rail is gone from the window; the left edge slides it in and moves the sidebar aside, over the work area, which stays where it is, and it goes as the pointer leaves. With the sidebar hidden too both come in together. Toggle sidebar is in the sidebar's top row then, and nowhere else. The rail starts pinned, so nobody's window changes until they press the pin.
//!
//! What slides in is the floating panel (app/floating_reveal/), carrying the rail and the sidebar
//! at the window's left edge. Over a docked sidebar it opens from that one's own width, so the
//! sidebar is seen moving aside. The web build keeps the rail open.

use std::cell::Cell;

#[cfg(not(ghostex_web))]
use gpui::{Context, Window};
#[cfg(not(ghostex_web))]
use serde_json::json;

#[cfg(not(ghostex_web))]
use crate::GhostexGpuiApp;

/// The setting: whether the rail stays open, which is the default.
#[cfg(not(ghostex_web))]
const SETTING: &str = "sidebarRailKeepOpen";

/// Whether the rail stays in the window.
pub(crate) fn sidebar_rail_kept_open() -> bool {
    #[cfg(ghostex_web)]
    return true;
    #[cfg(not(ghostex_web))]
    {
        let settings = crate::shared_settings::shared_sidebar_settings_snapshot();
        settings.object().get(SETTING) != Some(&serde_json::Value::Bool(false))
    }
}

thread_local! {
    static IN_REVEAL: Cell<bool> = const { Cell::new(false) };
}

/// Whether the rail being drawn is the floating panel's.
pub(super) fn drawn_in_reveal() -> bool {
    IN_REVEAL.with(Cell::get)
}

#[cfg(not(ghostex_web))]
pub(super) fn draw_in_reveal<T>(draw: impl FnOnce() -> T) -> T {
    IN_REVEAL.with(|flag| flag.set(true));
    let drawn = draw();
    IN_REVEAL.with(|flag| flag.set(false));
    drawn
}

/// The rail's top moves the window, except in the floating panel, which is a window of its own.
pub(super) fn drag_region_unless_in_reveal<E: gpui::InteractiveElement>(element: E) -> E {
    if drawn_in_reveal() {
        return element;
    }
    crate::app::render::window_drag_region::window_drag_region(element)
}

#[cfg(not(ghostex_web))]
impl GhostexGpuiApp {
    /// The pin in the sidebar's top row.
    pub(crate) fn toggle_sidebar_rail_kept_open(&mut self, cx: &mut Context<Self>) {
        let keep = !sidebar_rail_kept_open();
        self.floating_reveal.docked_covered = false;
        if keep {
            // The panel stays over the rail until that has come in under it.
            self.floating_reveal.rail_staying = self.floating_rail_out();
        } else if self.floating_reveal.panel.is_some() {
            self.close_floating_reveal(cx);
            self.hold_floating_reveal_until_left();
        }
        self.handle_gpui_app_modal_update_settings_patch_message(
            &json!({
                "type": "updateSettingsPatch",
                "source": "sidebar:railPin",
                "patch": { SETTING: keep },
            }),
            cx,
        );
        cx.notify();
    }

    /// The rail is out in the floating panel.
    pub(crate) fn floating_rail_out(&self) -> bool {
        self.floating_reveal
            .panel
            .as_ref()
            .is_some_and(|panel| panel.content.rail)
    }

    /// Whether the docked sidebar is out of sight, whole, under the floating panel that shows the
    /// same one: it draws nothing then, so its menus, fields and places are only the panel's.
    pub(crate) fn docked_sidebar_covered(&self) -> bool {
        self.floating_reveal.docked_covered && self.floating_rail_out()
    }

    /// Runs what a rail button does in the main window, where its pages are, also when the button
    /// was pressed in the floating panel. Remote screen opens a menu beside itself, in its own.
    pub(super) fn in_rail_work_window(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
        run: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let here = gpui::Window::window_handle(window).window_id();
        let elsewhere = self
            .main_window_handle
            .is_some_and(|main| main.window_id() != here);
        if key == "remoteScreen" || !elsewhere {
            run(self, window, cx);
            return;
        }
        self.defer_in_main_window(cx, run);
    }
}

#[cfg(ghostex_web)]
impl crate::GhostexGpuiApp {
    pub(super) fn in_rail_work_window(
        &mut self,
        _key: &str,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
        run: impl FnOnce(&mut Self, &mut gpui::Window, &mut gpui::Context<Self>) + 'static,
    ) {
        run(self, window, cx);
    }
}
