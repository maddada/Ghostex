//! Where Flow has Classic's Update button (`render_titlebar_update_button`): the same button, list
//! and moment, since Flow has no header to hold it.
//!
//! CDXC:Updates 2026-12-29 WHY:
//! Classic has the button left of the project name. In Flow that place is a pane's bar, where it would push the pane's title aside, move from pane to pane and be gone with the Inbox or a full page on screen. So it starts the sidebar's top row, in the row's free middle, and while the sidebar is closed or its top row is full it stands at the rail's bottom, above the icons there. In both places nothing else moves when it comes and goes.
//! SEE-ALSO: native_sidebar/navigation.rs and sidebar_rail/render.rs (the two places).

use gpui::{Bounds, Pixels, Window, point, px};

use crate::GhostexGpuiApp;
use crate::app::consts::HEADER_MENU_TRIGGER_GAP;
use crate::app::window::titlebar_panels::GpuiTitlebarPopupKind;

/// The button at its widest that still happens, its icon and a count of two digits, and the 5pt it
/// can stand in from the row's start.
pub(crate) const UPDATE_SIGN_WIDTH: f32 = 51.0;

/// What the list keeps free at the window's edges, as every dropdown does.
const WINDOW_MARGIN: f32 = 8.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum UpdateSignPlace {
    Sidebar,
    Rail,
}

impl GhostexGpuiApp {
    /// Where Flow has the button; `None` while there is nothing to tell, and in Classic.
    pub(crate) fn flow_update_sign_place(&self) -> Option<UpdateSignPlace> {
        if !self.islands_on() || !self.titlebar_update_button_shown() {
            return None;
        }
        Some(match self.docked_top_row_has_room_for_update_sign() {
            true => UpdateSignPlace::Sidebar,
            false => UpdateSignPlace::Rail,
        })
    }

    /// The Updates list is open from the rail, so the hidden sidebar must not float out over it.
    pub(crate) fn flow_update_list_beside_rail(&self) -> bool {
        self.titlebar_popup_menu_open(GpuiTitlebarPopupKind::Updates)
            && self.flow_update_sign_place() == Some(UpdateSignPlace::Rail)
    }

    /// Where the Updates list opens in Flow, given where it would from Classic's header. Hung from
    /// the button's right edge it would lie over the rail: from the sidebar it grows to the right,
    /// and from the rail it opens beside the button, as the rail's own menus do.
    pub(crate) fn flow_update_list_bounds(
        &self,
        kind: GpuiTitlebarPopupKind,
        trigger: Bounds<Pixels>,
        bounds: Bounds<Pixels>,
        window: &Window,
    ) -> Bounds<Pixels> {
        let place = match kind {
            GpuiTitlebarPopupKind::Updates => self.flow_update_sign_place(),
            _ => None,
        };
        let Some(place) = place else {
            return bounds;
        };
        let frame = window.bounds();
        let margin = px(WINDOW_MARGIN);
        let (left, top) = match place {
            UpdateSignPlace::Sidebar => (trigger.left(), bounds.top() - frame.top()),
            UpdateSignPlace::Rail => (trigger.right() + px(HEADER_MENU_TRIGGER_GAP), trigger.top()),
        };
        let left = left.min(frame.size.width - bounds.size.width - margin);
        let top = top.min(frame.size.height - bounds.size.height - margin);
        Bounds::new(
            frame.origin + point(left.max(margin), top.max(margin)),
            bounds.size,
        )
    }
}
