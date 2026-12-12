//! Input a windowless page gets from the element that draws it: coordinates are DIPs relative to
//! the page's top-left corner, modifiers are CEF `EVENTFLAG_*` bits (`offscreen_modifiers`).
//! `OffscreenPageInput` is implemented by every windowless page (`OffscreenBrowser`,
//! `CefBrowser`), so the element forwards input the same way to both.
use super::*;
use cef::{
    CompositionUnderline, DragOperationsMask, ImplDragData as _, MouseButtonType, MouseEvent,
};

/// CEF's `cef_event_flags_t` bits (stable across CEF versions).
const EVENTFLAG_SHIFT_DOWN: u32 = 1 << 1;
const EVENTFLAG_CONTROL_DOWN: u32 = 1 << 2;
const EVENTFLAG_ALT_DOWN: u32 = 1 << 3;
const EVENTFLAG_LEFT_MOUSE_BUTTON: u32 = 1 << 4;
const EVENTFLAG_MIDDLE_MOUSE_BUTTON: u32 = 1 << 5;
const EVENTFLAG_RIGHT_MOUSE_BUTTON: u32 = 1 << 6;
const EVENTFLAG_COMMAND_DOWN: u32 = 1 << 7;
/// Marks a wheel event as a trackpad's precise scroll (`EVENTFLAG_PRECISION_SCROLLING_DELTA`).
const EVENTFLAG_PRECISION_SCROLLING_DELTA: u32 = 1 << 14;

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

    /// `delta_x`/`delta_y` in DIPs; positive `delta_y` scrolls the page up (towards its top).
    /// `precise` marks a trackpad's pixel deltas, which Chromium scrolls by exactly, without
    /// its wheel animation.
    fn mouse_wheel(
        &self,
        x: i32,
        y: i32,
        delta_x: i32,
        delta_y: i32,
        modifiers: u32,
        precise: bool,
    ) {
        if delta_x == 0 && delta_y == 0 {
            return;
        }
        if let Some(host) = self.page_host() {
            let modifiers = if precise {
                modifiers | EVENTFLAG_PRECISION_SCROLLING_DELTA
            } else {
                modifiers
            };
            host.send_mouse_wheel_event(Some(&MouseEvent { x, y, modifiers }), delta_x, delta_y);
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

    /// An input method's text being composed (`text`, with the caret or selection at
    /// `selection` in UTF-16 units inside it).
    fn ime_set_composition(&self, text: &str, selection: Option<std::ops::Range<usize>>) {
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
        let replace = cef::Range {
            from: u32::MAX,
            to: u32::MAX,
        };
        host.ime_set_composition(
            Some(&CefString::from(text)),
            Some(&[underline]),
            Some(&replace),
            Some(&selection),
        );
    }

    /// The input method's text is final.
    fn ime_commit(&self, text: &str) {
        let Some(host) = self.page_host() else {
            return;
        };
        let replace = cef::Range {
            from: u32::MAX,
            to: u32::MAX,
        };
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
