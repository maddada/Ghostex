//! Input a windowless page gets from the element that draws it: coordinates are DIPs relative to
//! the page's top-left corner, modifiers are CEF `EVENTFLAG_*` bits (`offscreen_modifiers`).
//! `OffscreenPageInput` is implemented by every windowless page (`OffscreenBrowser`,
//! `CefBrowser`), so the element forwards input the same way to both.
use super::*;
use cef::{
    CompositionUnderline, DragOperationsMask, GestureScrollUnits, ImplDragData as _,
    MouseButtonType, MouseEvent, WheelEventPhase, WheelInputEvent,
};

/// CEF's `cef_event_flags_t` bits (stable across CEF versions).
const EVENTFLAG_SHIFT_DOWN: u32 = 1 << 1;
const EVENTFLAG_CONTROL_DOWN: u32 = 1 << 2;
const EVENTFLAG_ALT_DOWN: u32 = 1 << 3;
const EVENTFLAG_LEFT_MOUSE_BUTTON: u32 = 1 << 4;
const EVENTFLAG_MIDDLE_MOUSE_BUTTON: u32 = 1 << 5;
const EVENTFLAG_RIGHT_MOUSE_BUTTON: u32 = 1 << 6;
const EVENTFLAG_COMMAND_DOWN: u32 = 1 << 7;

/// Scroll gesture phase for CEF 158's `SendWheelEvent` (`cef_wheel_event_phase_t`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OffscreenWheelPhase {
    #[default]
    None,
    Began,
    Stationary,
    Changed,
    Ended,
    Cancelled,
    MayBegin,
    Blocked,
}

impl OffscreenWheelPhase {
    /// Maps an AppKit `NSEventPhase` bitmask (`0`, `Began=1`, `Stationary=2`, `Changed=4`,
    /// `Ended=8`, `Cancelled=16`, `MayBegin=32`) to a CEF wheel phase. `allow_blocked` is false
    /// for direct `phase` (CEF rejects `BLOCKED` on `phase`).
    pub fn from_macos_nsevent_phase(bits: u32, allow_blocked: bool) -> Self {
        if bits & 16 != 0 {
            Self::Cancelled
        } else if bits & 8 != 0 {
            Self::Ended
        } else if bits & 1 != 0 {
            Self::Began
        } else if bits & 4 != 0 {
            Self::Changed
        } else if bits & 2 != 0 {
            Self::Stationary
        } else if bits & 32 != 0 {
            Self::MayBegin
        } else if allow_blocked && bits & 64 != 0 {
            Self::Blocked
        } else {
            Self::None
        }
    }

    fn cef(self) -> WheelEventPhase {
        use cef::sys::cef_wheel_event_phase_t as P;
        WheelEventPhase::from(match self {
            Self::None => P::CEF_WHEEL_PHASE_NONE,
            Self::Began => P::CEF_WHEEL_PHASE_BEGAN,
            Self::Stationary => P::CEF_WHEEL_PHASE_STATIONARY,
            Self::Changed => P::CEF_WHEEL_PHASE_CHANGED,
            Self::Ended => P::CEF_WHEEL_PHASE_ENDED,
            Self::Cancelled => P::CEF_WHEEL_PHASE_CANCELLED,
            Self::MayBegin => P::CEF_WHEEL_PHASE_MAY_BEGIN,
            Self::Blocked => P::CEF_WHEEL_PHASE_BLOCKED,
        })
    }
}

/// One wheel or trackpad scroll event forwarded via CEF 158's `SendWheelEvent`.
///
/// CDXC:Browser 2026-12-12 DECISION:
/// User (Q1455, "Smoother scrolling in windowless Live pages"): move windowless pages from CEF's
/// legacy integer `SendMouseWheelEvent` to CEF 158's `SendWheelEvent` (`_cef_wheel_input_event_t`),
/// preserving fractional pixel deltas (so slow trackpad glides under 0.5 px are not rounded to 0
/// and dropped) and coherent scroll/momentum phases across macOS, Linux, and Windows.
#[derive(Clone, Copy, Debug)]
pub struct OffscreenWheelEvent {
    pub x: f32,
    pub y: f32,
    pub screen_x: f32,
    pub screen_y: f32,
    pub delta_x: f32,
    pub delta_y: f32,
    pub wheel_ticks_x: f32,
    pub wheel_ticks_y: f32,
    pub modifiers: u32,
    pub precise: bool,
    pub phase: OffscreenWheelPhase,
    pub momentum_phase: OffscreenWheelPhase,
}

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

/// Strips Control and Alt flags from a Windows AltGr `CHAR` event so Blink inserts the translated
/// character instead of treating Control as a shortcut modifier.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn offscreen_altgr_char_modifiers(modifiers: u32) -> u32 {
    modifiers & !(EVENTFLAG_CONTROL_DOWN | EVENTFLAG_ALT_DOWN)
}

/// The drag operations a page may do with what is dragged onto it from outside (files).
fn every_drag_operation() -> DragOperationsMask {
    cef::sys::cef_drag_operations_mask_t::DRAG_OPERATION_EVERY.into()
}

/// The edit commands macOS sends as key equivalents (Cmd+C and the rest), which Chromium does not
/// read from a key event on macOS: the page runs them on its focused frame instead.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OffscreenEditCommand {
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    SelectAll,
}

/// The macOS edit command a keystroke stands for (Cmd+Z, Cmd+Shift+Z, Cmd+X/C/V/A).
pub fn offscreen_edit_command(keystroke: &gpui::Keystroke) -> Option<OffscreenEditCommand> {
    let modifiers = &keystroke.modifiers;
    if !cfg!(target_os = "macos") || !modifiers.platform || modifiers.control || modifiers.alt {
        return None;
    }
    Some(match (keystroke.key.as_str(), modifiers.shift) {
        ("z", false) => OffscreenEditCommand::Undo,
        ("z", true) => OffscreenEditCommand::Redo,
        ("x", false) => OffscreenEditCommand::Cut,
        ("c", false) => OffscreenEditCommand::Copy,
        ("v", false) => OffscreenEditCommand::Paste,
        ("a", false) => OffscreenEditCommand::SelectAll,
        _ => return None,
    })
}

/// A macOS text-field chord with Command held, and the editing command macOS runs for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OffscreenMacTextCommand {
    /// Blink's editing command (macOS's selector without the colon).
    pub command: &'static str,
    /// The DOM `key` and `code` the page reads from the key down.
    pub key: &'static str,
}

/// macOS: the Command chords a text field runs as editing commands (Cmd+Left/Right to the line's
/// start or end, Cmd+Up/Down to the text's start or end, with Shift to select, and Cmd+Backspace /
/// Cmd+Delete to delete to the line's start or end).
///
/// CDXC:Hotkeys 2026-12-12 WHY: the user: "in the live page when i do cmd + right / left arrow ...
/// then it's not moving correctly in the input box". On macOS Blink has no key bindings for these:
/// a windowed page gets them as editing commands AppKit's key bindings send with the key (Option
/// chords are in Blink's own table and already worked). A windowless page sends keys through
/// `send_key_event`, which carries no commands, so the caret stayed put. These keys go through
/// DevTools' `Input.dispatchKeyEvent` instead, which carries them, so the page still sees the key
/// down and can cancel it, as on a windowed page. Ghostex has no shortcut on these chords.
pub fn offscreen_mac_text_command(keystroke: &gpui::Keystroke) -> Option<OffscreenMacTextCommand> {
    let modifiers = &keystroke.modifiers;
    if !cfg!(target_os = "macos") || !modifiers.platform || modifiers.control || modifiers.alt {
        return None;
    }
    let (command, select_command, key) = match keystroke.key.as_str() {
        "left" => (
            "MoveToBeginningOfLine",
            "MoveToBeginningOfLineAndModifySelection",
            "ArrowLeft",
        ),
        "right" => (
            "MoveToEndOfLine",
            "MoveToEndOfLineAndModifySelection",
            "ArrowRight",
        ),
        "up" => (
            "MoveToBeginningOfDocument",
            "MoveToBeginningOfDocumentAndModifySelection",
            "ArrowUp",
        ),
        "down" => (
            "MoveToEndOfDocument",
            "MoveToEndOfDocumentAndModifySelection",
            "ArrowDown",
        ),
        "backspace" if !modifiers.shift => ("DeleteToBeginningOfLine", "", "Backspace"),
        "delete" if !modifiers.shift => ("DeleteToEndOfLine", "", "Delete"),
        _ => return None,
    };
    Some(OffscreenMacTextCommand {
        command: if modifiers.shift {
            select_command
        } else {
            command
        },
        key,
    })
}

/// DevTools' `Input.dispatchKeyEvent` modifier bits for CEF's.
fn devtools_modifiers(flags: u32) -> i32 {
    [
        (EVENTFLAG_ALT_DOWN, 1),
        (EVENTFLAG_CONTROL_DOWN, 2),
        (EVENTFLAG_COMMAND_DOWN, 4),
        (EVENTFLAG_SHIFT_DOWN, 8),
    ]
    .into_iter()
    .filter(|(flag, _)| flags & flag != 0)
    .map(|(_, bit)| bit)
    .sum()
}

/// The input every windowless page takes. Only `page_browser` is per page.
pub trait OffscreenPageInput {
    /// The page's browser, while it lives.
    fn page_browser(&self) -> Option<cef::Browser>;

    fn page_host(&self) -> Option<cef::BrowserHost> {
        self.page_browser().and_then(|browser| browser.host())
    }

    fn mouse_move(&self, x: i32, y: i32, modifiers: u32, leave: bool) {
        if let Some(host) = self.page_host() {
            host.send_mouse_move_event(Some(&MouseEvent { x, y, modifiers }), c_int::from(leave));
        }
    }

    fn mouse_click(
        &self,
        x: i32,
        y: i32,
        button: OffscreenMouseButton,
        up: bool,
        click_count: i32,
        modifiers: u32,
    ) {
        if let Some(host) = self.page_host() {
            // A person's press on this page, which a file chooser the page opens next may answer
            // (hidden_page_dialogs.rs).
            if !up {
                super::super::note_real_user_press(super::super::host_view_key(&host));
            }
            let modifiers = modifiers | button.flag();
            host.send_mouse_click_event(
                Some(&MouseEvent { x, y, modifiers }),
                button.cef(),
                c_int::from(up),
                click_count.max(1),
            );
        }
    }

    /// Forwards a wheel or trackpad scroll event through CEF 158's `SendWheelEvent`, preserving
    /// fractional pixel deltas and coherent gesture/momentum phases. Zero-delta phase transition
    /// events (such as `Began`, `MayBegin`, `Ended`, `Cancelled`) are forwarded too so Chromium
    /// sees complete gesture boundaries.
    fn mouse_wheel(&self, event: &OffscreenWheelEvent) {
        if event.delta_x == 0.0
            && event.delta_y == 0.0
            && event.phase == OffscreenWheelPhase::None
            && event.momentum_phase == OffscreenWheelPhase::None
        {
            return;
        }
        if let Some(host) = self.page_host() {
            let delta_units = if event.precise {
                cef::sys::cef_gesture_scroll_units_t::CEF_GESTURE_SCROLL_PRECISE_PIXEL
            } else {
                cef::sys::cef_gesture_scroll_units_t::CEF_GESTURE_SCROLL_PIXEL
            };
            let wheel = WheelInputEvent {
                modifiers: event.modifiers,
                timestamp: 0,
                x: event.x,
                y: event.y,
                screen_x: event.screen_x,
                screen_y: event.screen_y,
                delta_x: event.delta_x,
                delta_y: event.delta_y,
                wheel_ticks_x: event.wheel_ticks_x,
                wheel_ticks_y: event.wheel_ticks_y,
                delta_units: GestureScrollUnits::from(delta_units),
                phase: event.phase.cef(),
                momentum_phase: event.momentum_phase.cef(),
                ..Default::default()
            };
            host.send_wheel_event(Some(&wheel));
        }
    }

    /// The pointer left the page while a button was held over it (another window took it).
    fn capture_lost(&self) {
        if let Some(host) = self.page_host() {
            host.send_capture_lost_event();
        }
    }

    fn key(&self, event: &OffscreenKey) {
        if let Some(host) = self.page_host() {
            if event.kind == OffscreenKeyKind::RawKeyDown {
                super::super::note_real_user_press(super::super::host_view_key(&host));
            }
            host.send_key_event(Some(&event.cef()));
        }
    }

    /// A key down that carries a macOS editing command (`offscreen_mac_text_command`).
    fn key_down_with_command(&self, event: &OffscreenKey, text: OffscreenMacTextCommand) {
        let Some(host) = self.page_host() else {
            return;
        };
        super::super::note_real_user_press(super::super::host_view_key(&host));
        let (Some(mut params), Some(mut commands)) =
            (cef::dictionary_value_create(), cef::list_value_create())
        else {
            return;
        };
        commands.set_string(0, Some(&CefString::from(text.command)));
        let set_string = |name: &str, value: &str| {
            params.set_string(Some(&CefString::from(name)), Some(&CefString::from(value)));
        };
        set_string("type", "rawKeyDown");
        set_string("key", text.key);
        set_string("code", text.key);
        let set_int = |name: &str, value: i32| {
            params.set_int(Some(&CefString::from(name)), value);
        };
        set_int("modifiers", devtools_modifiers(event.modifiers));
        set_int("windowsVirtualKeyCode", event.windows_key_code);
        set_int("nativeVirtualKeyCode", event.native_key_code);
        params.set_list(Some(&CefString::from("commands")), Some(&mut commands));
        host.execute_dev_tools_method(
            next_page_appearance_devtools_message_id(),
            Some(&CefString::from("Input.dispatchKeyEvent")),
            Some(&mut params),
        );
    }

    /// Runs a macOS edit command on the page's focused frame.
    fn edit_command(&self, command: OffscreenEditCommand) {
        let Some(browser) = self.page_browser() else {
            return;
        };
        let Some(frame) = browser.focused_frame().or_else(|| browser.main_frame()) else {
            return;
        };
        match command {
            OffscreenEditCommand::Undo => frame.undo(),
            OffscreenEditCommand::Redo => frame.redo(),
            OffscreenEditCommand::Cut => frame.cut(),
            OffscreenEditCommand::Copy => frame.copy(),
            OffscreenEditCommand::Paste => frame.paste(),
            OffscreenEditCommand::SelectAll => frame.select_all(),
        }
    }

    /// An input method's text being composed (`text`, optionally replacing `replacement_range` in
    /// UTF-16 document offsets, with the caret or selection at `selection` in UTF-16 units inside
    /// `text`).
    fn ime_set_composition(
        &self,
        text: &str,
        replacement_range: Option<std::ops::Range<usize>>,
        selection: Option<std::ops::Range<usize>>,
    ) {
        let Some(host) = self.page_host() else {
            return;
        };
        let length = text.encode_utf16().count() as u32;
        let selection = selection.map_or(
            cef::Range {
                from: length,
                to: length,
            },
            |range| cef::Range {
                from: range.start as u32,
                to: range.end as u32,
            },
        );
        let underline = CompositionUnderline {
            size: std::mem::size_of::<cef::sys::cef_composition_underline_t>(),
            range: cef::Range {
                from: 0,
                to: length,
            },
            color: 0xFF00_0000,
            background_color: 0,
            thick: 0,
            ..Default::default()
        };
        // An invalid replacement range (u32::MAX) replaces the current composition.
        let replace = cef_replacement_range(replacement_range);
        host.ime_set_composition(
            Some(&CefString::from(text)),
            Some(&[underline]),
            Some(&replace),
            Some(&selection),
        );
    }

    /// The input method's text is final, optionally replacing `replacement_range` in UTF-16
    /// document offsets (e.g. macOS Press-and-Hold replacing the base letter with an accented one).
    fn ime_commit(&self, text: &str, replacement_range: Option<std::ops::Range<usize>>) {
        let Some(host) = self.page_host() else {
            return;
        };
        let replace = cef_replacement_range(replacement_range);
        host.ime_commit_text(Some(&CefString::from(text)), Some(&replace), 0);
    }

    /// The input method kept what it composed as it is (focus left, Enter in some methods).
    fn ime_finish(&self) {
        if let Some(host) = self.page_host() {
            host.ime_finish_composing_text(0);
        }
    }

    fn ime_cancel(&self) {
        if let Some(host) = self.page_host() {
            host.ime_cancel_composition();
        }
    }

    fn set_focus(&self, focused: bool) {
        if let Some(browser) = self.page_browser() {
            super::super::note_windowless_page_focus(browser.identifier(), focused);
        }
        if let Some(host) = self.page_host() {
            host.set_focus(c_int::from(focused));
        }
    }

    /// Files from the system dragged over the page: `paths` on enter, then moves, then a drop or
    /// a leave.
    fn file_drag_enter(&self, paths: &[std::path::PathBuf], x: i32, y: i32, modifiers: u32) {
        let (Some(host), Some(mut data)) = (self.page_host(), cef::drag_data_create()) else {
            return;
        };
        for path in paths {
            let path = path.to_string_lossy();
            data.add_file(Some(&CefString::from(path.as_ref())), None);
        }
        host.drag_target_drag_enter(
            Some(&mut data),
            Some(&MouseEvent { x, y, modifiers }),
            every_drag_operation(),
        );
    }

    fn file_drag_over(&self, x: i32, y: i32, modifiers: u32) {
        if let Some(host) = self.page_host() {
            host.drag_target_drag_over(
                Some(&MouseEvent { x, y, modifiers }),
                every_drag_operation(),
            );
        }
    }

    fn file_drag_drop(&self, x: i32, y: i32, modifiers: u32) {
        if let Some(host) = self.page_host() {
            host.drag_target_drop(Some(&MouseEvent { x, y, modifiers }));
        }
    }

    fn file_drag_leave(&self) {
        if let Some(host) = self.page_host() {
            host.drag_target_drag_leave();
        }
    }

    /// A drag the page started (`OffscreenView::with_drag`) moved to `x`, `y`: the page is its
    /// own drop target.
    fn page_drag_move(&self, view: &OffscreenView, x: i32, y: i32, modifiers: u32) {
        let Some(host) = self.page_host() else {
            return;
        };
        let event = MouseEvent { x, y, modifiers };
        view.with_drag(|drag| {
            let Some(drag) = drag.as_mut() else {
                return;
            };
            if !drag.entered {
                drag.entered = true;
                host.drag_target_drag_enter(Some(&mut drag.data), Some(&event), drag.allowed);
            }
            host.drag_target_drag_over(Some(&event), drag.allowed);
        });
    }

    /// The button came up: the page's drag drops at `x`, `y` and ends.
    fn page_drag_end(&self, view: &OffscreenView, x: i32, y: i32, modifiers: u32) {
        let Some(drag) = view.with_drag(Option::take) else {
            return;
        };
        let Some(host) = self.page_host() else {
            return;
        };
        let event = MouseEvent { x, y, modifiers };
        let mut drag = drag;
        if !drag.entered {
            host.drag_target_drag_enter(Some(&mut drag.data), Some(&event), drag.allowed);
            host.drag_target_drag_over(Some(&event), drag.allowed);
        }
        host.drag_target_drop(Some(&event));
        host.drag_source_ended_at(x, y, drag.operation);
        host.drag_source_system_drag_ended();
    }
}

/// Converts an optional UTF-16 replacement range to CEF's `Range` (`u32::MAX` means invalid /
/// replace the current composition or selection).
fn cef_replacement_range(range: Option<std::ops::Range<usize>>) -> cef::Range {
    range.map_or(
        cef::Range {
            from: u32::MAX,
            to: u32::MAX,
        },
        |range| cef::Range {
            from: range.start as u32,
            to: range.end as u32,
        },
    )
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    fn command(key: &'static str) -> Option<&'static str> {
        let keystroke = gpui::Keystroke::parse(key).expect("valid keystroke");
        offscreen_mac_text_command(&keystroke).map(|text| text.command)
    }

    #[test]
    fn command_chords_carry_macos_editing_commands() {
        assert_eq!(command("cmd-left"), Some("MoveToBeginningOfLine"));
        assert_eq!(
            command("cmd-shift-right"),
            Some("MoveToEndOfLineAndModifySelection")
        );
        assert_eq!(command("cmd-backspace"), Some("DeleteToBeginningOfLine"));
        // Option chords are in Blink's own table, and Cmd+A is an edit command on the frame.
        assert_eq!(command("alt-left"), None);
        assert_eq!(command("cmd-a"), None);
        assert_eq!(command("left"), None);
    }
}
