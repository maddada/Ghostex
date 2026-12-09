//! Input a windowless page gets from the element that draws it: coordinates are DIPs relative to
//! the page's top-left corner, modifiers are CEF `EVENTFLAG_*` bits (`offscreen_modifiers`).
use super::*;
use cef::{MouseButtonType, MouseEvent};

/// CEF's `cef_event_flags_t` bits (stable across CEF versions).
const EVENTFLAG_SHIFT_DOWN: u32 = 1 << 1;
const EVENTFLAG_CONTROL_DOWN: u32 = 1 << 2;
const EVENTFLAG_ALT_DOWN: u32 = 1 << 3;
const EVENTFLAG_LEFT_MOUSE_BUTTON: u32 = 1 << 4;
const EVENTFLAG_MIDDLE_MOUSE_BUTTON: u32 = 1 << 5;
const EVENTFLAG_RIGHT_MOUSE_BUTTON: u32 = 1 << 6;
const EVENTFLAG_COMMAND_DOWN: u32 = 1 << 7;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OffscreenMouseButton {
    Left,
    Middle,
    Right,
}

impl OffscreenMouseButton {
    fn cef(self) -> MouseButtonType {
        match self {
            Self::Left => MouseButtonType::LEFT,
            Self::Middle => MouseButtonType::MIDDLE,
            Self::Right => MouseButtonType::RIGHT,
        }
    }

    fn flag(self) -> u32 {
        match self {
            Self::Left => EVENTFLAG_LEFT_MOUSE_BUTTON,
            Self::Middle => EVENTFLAG_MIDDLE_MOUSE_BUTTON,
            Self::Right => EVENTFLAG_RIGHT_MOUSE_BUTTON,
        }
    }
}

/// CEF modifier bits for gpui's modifiers and the mouse button held, if any.
pub fn offscreen_modifiers(
    modifiers: &gpui::Modifiers,
    pressed: Option<OffscreenMouseButton>,
) -> u32 {
    let mut flags = 0;
    if modifiers.shift {
        flags |= EVENTFLAG_SHIFT_DOWN;
    }
    if modifiers.control {
        flags |= EVENTFLAG_CONTROL_DOWN;
    }
    if modifiers.alt {
        flags |= EVENTFLAG_ALT_DOWN;
    }
    if modifiers.platform {
        flags |= EVENTFLAG_COMMAND_DOWN;
    }
    if let Some(button) = pressed {
        flags |= button.flag();
    }
    flags
}

impl OffscreenBrowser {
    pub fn mouse_move(&self, x: i32, y: i32, modifiers: u32, leave: bool) {
        if let Some(host) = self.host() {
            host.send_mouse_move_event(Some(&MouseEvent { x, y, modifiers }), c_int::from(leave));
        }
    }

    pub fn mouse_click(
        &self,
        x: i32,
        y: i32,
        button: OffscreenMouseButton,
        up: bool,
        click_count: i32,
        modifiers: u32,
    ) {
        if let Some(host) = self.host() {
            let modifiers = modifiers | button.flag();
            host.send_mouse_click_event(
                Some(&MouseEvent { x, y, modifiers }),
                button.cef(),
                c_int::from(up),
                click_count.max(1),
            );
        }
    }

    /// `delta_x`/`delta_y` in DIPs; positive `delta_y` scrolls the page up (towards its top).
    pub fn mouse_wheel(&self, x: i32, y: i32, delta_x: i32, delta_y: i32, modifiers: u32) {
        if let Some(host) = self.host() {
            host.send_mouse_wheel_event(Some(&MouseEvent { x, y, modifiers }), delta_x, delta_y);
        }
    }

    pub fn key(&self, event: &OffscreenKey) {
        if let Some(host) = self.host() {
            host.send_key_event(Some(&event.cef()));
        }
    }

    pub fn set_focus(&self, focused: bool) {
        if let Some(host) = self.host() {
            host.set_focus(c_int::from(focused));
        }
    }
}
