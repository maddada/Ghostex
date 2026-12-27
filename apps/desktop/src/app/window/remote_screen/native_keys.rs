//! The keyboard of the Linux viewer: GPUI's key events as the keysyms the helper takes, with this
//! computer's modifier keys as the person set them (key_map.rs), and the system's own shortcuts
//! too while the window is in full screen.

use gpui::{Keystroke, Modifiers};
use x11rb::connection::Connection as _;
use x11rb::protocol::xproto::{ConnectionExt as _, GrabMode};
use x11rb::rust_connection::RustConnection;
use x11rb::xcb_ffi::XCBConnection;

use super::key_map::{KeyMap, Modifier};

const SHIFT: u32 = 0xffe1;

/// This computer's modifiers, with the X keycodes of their left and right keys.
const OWN: [(Option<Modifier>, u8, u8); 4] = [
    (Some(Modifier::Control), 37, 105),
    (Some(Modifier::Alt), 64, 108),
    (Some(Modifier::Super), 133, 134),
    (None, 50, 62), // Shift
];

#[derive(Default)]
pub(super) struct HeldKeys {
    /// The keysym each of [`OWN`] went over as, while it is down.
    modifiers: [Option<u32>; 4],
    /// GPUI's name of each other key that is down, and the keysym it went over as: Shift let go
    /// first makes it another character here, and the one pressed there would stay down.
    keys: Vec<(String, u32)>,
    x11: Option<RustConnection>,
}

impl HeldKeys {
    /// Presses and lets go of modifiers until the ones held here are held there.
    pub(super) fn modifiers(
        &mut self,
        now: Modifiers,
        map: KeyMap,
        send: &mut dyn FnMut(u32, bool),
    ) {
        let wanted = [now.control, now.alt, now.platform, now.shift];
        for (index, (own, left, right)) in OWN.into_iter().enumerate() {
            match (wanted[index], self.modifiers[index]) {
                (true, None) => {
                    let right = self.only_right(left, right);
                    let keysym = match own {
                        Some(own) => map.sent(own).keysym(right),
                        None => SHIFT + u32::from(right),
                    };
                    self.modifiers[index] = Some(keysym);
                    send(keysym, true);
                }
                (false, Some(keysym)) => {
                    self.modifiers[index] = None;
                    // Two of the keys here can be the same one there.
                    if !self.modifiers.contains(&Some(keysym)) {
                        send(keysym, false);
                    }
                }
                _ => {}
            }
        }
    }

    pub(super) fn down(&mut self, key: &Keystroke, send: &mut dyn FnMut(u32, bool)) {
        let Some(keysym) = keysym_of(key) else { return };
        if !self.keys.iter().any(|(_, held)| *held == keysym) {
            self.keys.push((name_of(key), keysym));
        }
        send(keysym, true);
    }

    pub(super) fn up(&mut self, key: &Keystroke, send: &mut dyn FnMut(u32, bool)) {
        let (name, keysym) = (name_of(key), keysym_of(key));
        let held = self
            .keys
            .iter()
            .position(|(held, sent)| *held == name || Some(*sent) == keysym);
        match held {
            Some(index) => send(self.keys.remove(index).1, false),
            // Shift made another key of it: which one is not said, so none stays down.
            None => {
                for (_, keysym) in self.keys.drain(..) {
                    send(keysym, false);
                }
            }
        }
    }

    /// Everything was let go there.
    pub(super) fn forget(&mut self) {
        self.modifiers = Default::default();
        self.keys.clear();
    }

    /// GPUI doesn't say which side's key is held.
    fn only_right(&mut self, left: u8, right: u8) -> bool {
        if self.x11.is_none() {
            self.x11 = x11rb::connect(None).ok().map(|(x11, _)| x11);
        }
        let Some(keys) = self
            .x11
            .as_ref()
            .and_then(|x11| x11.query_keymap().ok()?.reply().ok())
            .map(|reply| reply.keys)
        else {
            return false;
        };
        let held = |code: u8| keys[usize::from(code / 8)] & (1 << (code % 8)) != 0;
        held(right) && !held(left)
    }
}

/// The key whatever Shift makes of it, where GPUI's name keeps that apart.
fn name_of(key: &Keystroke) -> String {
    key.key.to_lowercase()
}

fn keysym_of(ks: &Keystroke) -> Option<u32> {
    let key = ks.key.as_str();
    let named = match key {
        "enter" | "return" => 0xff0d,
        "backspace" => 0xff08,
        "tab" => 0xff09,
        "escape" => 0xff1b,
        "space" => 0x0020,
        "delete" => 0xffff,
        "insert" => 0xff63,
        "home" => 0xff50,
        "end" => 0xff57,
        "pageup" => 0xff55,
        "pagedown" => 0xff56,
        "left" => 0xff51,
        "up" => 0xff52,
        "right" => 0xff53,
        "down" => 0xff54,
        _ => 0,
    };
    if named != 0 {
        return Some(named);
    }
    if let Some(number) = key.strip_prefix('f').and_then(|n| n.parse::<u32>().ok())
        && (1..=24).contains(&number)
    {
        return Some(0xffbd + number);
    }
    // The character the key types, AltGr's and a dead key's too, unless it is a shortcut.
    let shortcut = ks.modifiers.control || ks.modifiers.alt || ks.modifiers.platform;
    let typed = ks
        .key_char
        .as_deref()
        .filter(|_| !shortcut)
        .and_then(single);
    typed
        .or_else(|| {
            single(key).map(|ch| {
                if ks.modifiers.shift {
                    ch.to_ascii_uppercase()
                } else {
                    ch
                }
            })
        })
        .and_then(keysym_of_char)
}

fn single(text: &str) -> Option<char> {
    let mut chars = text.chars();
    chars.next().filter(|_| chars.next().is_none())
}

fn keysym_of_char(ch: char) -> Option<u32> {
    match ch as u32 {
        cp @ (0x20..=0x7e | 0xa0..=0xff) => Some(cp),
        cp @ 0x100.. => Some(0x0100_0000 | cp),
        _ => None,
    }
}

/// The whole keyboard, also the desktop's own shortcuts (Super, Alt+Tab), while the screen fills
/// this one.
///
/// CDXC:RemoteScreen 2026-12-27 DECISION: asked when the system's own keys should go over, the
/// user picked "fullscreen": only while the viewer is in full screen. In a window they stay with
/// this computer, and the Keys menu sends them.
///
/// CDXC:RemoteScreen 2026-12-27 WHY: the grab goes through GPUI's own X connection, because a
/// grabbed keyboard reports only to the connection that asked. Under Wayland it is Xwayland that
/// asks the desktop; one without `xwayland-keyboard-grab` (Hyprland 0.57) keeps its shortcuts.
pub(super) struct KeyboardGrab(XCBConnection);

impl KeyboardGrab {
    pub(super) fn take(window: &gpui::Window) -> Option<Self> {
        let raw_window_handle::RawWindowHandle::Xcb(handle) = window_handle(window)? else {
            return None;
        };
        let raw_window_handle::RawDisplayHandle::Xcb(display) =
            raw_window_handle::HasDisplayHandle::display_handle(window)
                .ok()?
                .as_raw()
        else {
            return None;
        };
        let connection = display.connection?;
        // GPUI's connection lives as long as the app; `false` leaves it open when this drops.
        let x11 =
            unsafe { XCBConnection::from_raw_xcb_connection(connection.as_ptr(), false) }.ok()?;
        let grab = x11
            .grab_keyboard(
                true,
                handle.window.get(),
                x11rb::CURRENT_TIME,
                GrabMode::ASYNC,
                GrabMode::ASYNC,
            )
            .ok()?;
        // Read on another turn it would block GPUI's events; the grab works or it does not.
        grab.discard_reply_and_errors();
        x11.flush().ok()?;
        Some(Self(x11))
    }
}

impl Drop for KeyboardGrab {
    fn drop(&mut self) {
        if let Ok(ungrab) = self.0.ungrab_keyboard(x11rb::CURRENT_TIME) {
            ungrab.ignore_error();
        }
        let _ = self.0.flush();
    }
}

/// GPUI's own `Window::window_handle` is its app-level handle, so the trait is named.
fn window_handle(window: &gpui::Window) -> Option<raw_window_handle::RawWindowHandle> {
    Some(
        raw_window_handle::HasWindowHandle::window_handle(window)
            .ok()?
            .as_raw(),
    )
}
