//! Input injection with CGEvent. Keys arrive as X keysyms: characters are looked up in
//! the Mac's current keyboard layout (so the right key and Shift/Option are pressed,
//! whatever the layout), named keys come from a table, and characters the layout
//! can't type are sent as Unicode text. Scrolling is pixel-precise.

use super::ffi::*;
use std::collections::HashMap;
use std::sync::mpsc;
use std::time::{Duration, Instant};

pub enum InputEvent {
    Move {
        x: i32,
        y: i32,
    },
    Button {
        button: u8,
        down: bool,
    },
    /// Wheel ticks: positive dy scrolls down, positive dx scrolls right.
    Scroll {
        dx: i32,
        dy: i32,
    },
    /// Precise scroll in desktop pixels (trackpads, smooth wheels).
    ScrollPx {
        dx: f64,
        dy: f64,
    },
    Key {
        keysym: u32,
        down: bool,
    },
    /// Remote clipboard update, ordered with the key events around it.
    Clipboard(super::desktop::ClipContent),
    ReleaseAll,
    /// Finish queued input on its original geometry before selecting another display.
    DisplayBarrier(mpsc::Sender<()>),
    /// Release everything before exit.
    Shutdown,
}

/// X.Org standard keysym for the Fn / Globe key (`XF86XK_Fn = _EVDEVK(0x1d0)` in
/// `X11/XF86keysym.h`). Its value minus `0x0100_0000` is outside Unicode scalar range, so older
/// servers and Windows/Linux backends ignore it cleanly as a no-op.
pub(crate) const XK_FN: u32 = 0x1008_11d0;

/// macOS virtual keycode for Fn / Globe (`kVK_Function` in `HIToolbox/Events.h`).
pub(crate) const KVK_FUNCTION: u16 = 63;

/// Modifier keysyms: virtual key, flag, and the device bit for its side.
fn modifier(keysym: u32) -> Option<(u16, u64)> {
    Some(match keysym {
        0xffe1 => (56, kCGEventFlagMaskShift | NX_DEVICELSHIFTKEYMASK),
        0xffe2 => (60, kCGEventFlagMaskShift | NX_DEVICERSHIFTKEYMASK),
        0xffe3 => (59, kCGEventFlagMaskControl | NX_DEVICELCTLKEYMASK),
        0xffe4 => (62, kCGEventFlagMaskControl | NX_DEVICERCTLKEYMASK),
        // Alt is Option; AltGr (ISO_Level3_Shift) is the right Option.
        0xffe9 => (58, kCGEventFlagMaskAlternate | NX_DEVICELALTKEYMASK),
        0xffea | 0xfe03 => (61, kCGEventFlagMaskAlternate | NX_DEVICERALTKEYMASK),
        // Super and Meta are Command (the web client sends Command as Super).
        0xffeb | 0xffe7 => (55, kCGEventFlagMaskCommand | NX_DEVICELCMDKEYMASK),
        0xffec | 0xffe8 => (54, kCGEventFlagMaskCommand | NX_DEVICERCMDKEYMASK),
        // Fn / Globe key: posted via kCGEventFlagsChanged with kVK_Function (63) and
        // kCGEventFlagMaskSecondaryFn (0x0080_0000), matching real Apple hardware keyboards.
        XK_FN => (KVK_FUNCTION, kCGEventFlagMaskSecondaryFn),
        _ => return None,
    })
}

/// Returns the `CGEventFlags` bitmask for a modifier keysym, or `0` for non-modifiers.
pub(crate) fn modifier_flag_for_keysym(keysym: u32) -> u64 {
    modifier(keysym).map(|(_, flag)| flag).unwrap_or(0)
}

/// Returns `Some(reason)` when pressing `keysym` with `held_flags` would trigger a macOS
/// system-global shortcut (Spotlight, App Switcher, Mission Control, Spaces, Quit/Hide, Force
/// Quit, Lock Screen, or cycling to another window of the same app) that escapes a confined
/// single-window session.
pub(crate) fn is_blocked_single_window_shortcut(
    keysym: u32,
    held_flags: u64,
) -> Option<&'static str> {
    let cmd = (held_flags & kCGEventFlagMaskCommand) != 0;
    let ctrl = (held_flags & kCGEventFlagMaskControl) != 0;
    let opt = (held_flags & kCGEventFlagMaskAlternate) != 0;
    let fn_key = (held_flags & kCGEventFlagMaskSecondaryFn) != 0;
    if fn_key {
        match keysym {
            0x61 | 0x41 => {
                return Some(
                    "Dock and Launchpad shortcuts (Fn+A / Fn+Shift+A) are blocked in single-window control.",
                )
            }
            0x63 | 0x43 => {
                return Some(
                    "Control Center and window tiling shortcuts (Fn+C / Ctrl+Fn+C) are blocked in single-window control.",
                )
            }
            0x6e | 0x4e => {
                return Some(
                    "Notification Center shortcuts (Fn+N) are blocked in single-window control.",
                )
            }
            0x71 | 0x51 => {
                return Some("Quick Note shortcuts (Fn+Q) are blocked in single-window control.")
            }
            0x6d | 0x4d => {
                return Some("Menu bar focus shortcuts (Fn+M) are blocked in single-window control.")
            }
            0x68 | 0x48 => {
                return Some("Desktop reveal shortcuts (Fn+H) are blocked in single-window control.")
            }
            0x66 | 0x46 => {
                return Some(
                    "Full screen and window tiling shortcuts (Fn+F / Ctrl+Fn+F) are blocked in single-window control.",
                )
            }
            0x72 | 0x52 if ctrl => {
                return Some("Window tiling shortcuts (Ctrl+Fn+R) are blocked in single-window control.")
            }
            0xff51 | 0xff52 | 0xff53 | 0xff54 if ctrl => {
                return Some("Window tiling shortcuts (Ctrl+Fn+Arrow) are blocked in single-window control.")
            }
            _ => {}
        }
    }
    if cmd {
        match keysym {
            0x20 => {
                return Some(
                    "Spotlight and system search shortcuts are blocked in single-window control.",
                )
            }
            0xff09 | 0xfe20 => {
                return Some(
                    "App switching shortcuts (Cmd+Tab) are blocked in single-window control.",
                )
            }
            0x60 | 0x7e => {
                return Some(
                    "Window cycling shortcuts (Cmd+`) are blocked in single-window control.",
                )
            }
            0x68 | 0x48 => {
                return Some("Hiding the application (Cmd+H) is blocked in single-window control.")
            }
            0x71 | 0x51 => {
                return Some(
                    "Quitting or locking (Cmd+Q / Ctrl+Cmd+Q) is blocked in single-window control.",
                )
            }
            0xff1b if opt => {
                return Some("Force Quit (Opt+Cmd+Esc) is blocked in single-window control.")
            }
            _ => {}
        }
    }
    if ctrl && !cmd {
        match keysym {
            0x20 => return Some("System search/input-source shortcuts (Ctrl+Space) are blocked in single-window control."),
            0xff51 | 0xff52 | 0xff53 | 0xff54 => {
                return Some("Mission Control and Space switching shortcuts are blocked in single-window control.");
            }
            _ => {}
        }
    }
    None
}

/// Keys that don't type a character.
fn named(keysym: u32) -> Option<u16> {
    Some(match keysym {
        0xff08 => 51,          // BackSpace -> Delete
        0xff09 | 0xfe20 => 48, // Tab, ISO_Left_Tab
        0xff0d => 36,          // Return
        0xff8d => 76,          // KP_Enter
        0xff1b => 53,          // Escape
        0xffff => 117,         // Delete -> Forward Delete
        0xff50 => 115,         // Home
        0xff51 => 123,         // Left
        0xff52 => 126,         // Up
        0xff53 => 124,         // Right
        0xff54 => 125,         // Down
        0xff55 => 116,         // Page Up
        0xff56 => 121,         // Page Down
        0xff57 => 119,         // End
        0xff63 => 114,         // Insert -> Help
        0xff67 => 110,         // Menu -> Contextual Menu
        0xff7f => 71,          // Num_Lock -> Clear
        0xff61 => 105,         // Print -> F13
        0xff14 => 107,         // Scroll_Lock -> F14
        0xff13 => 113,         // Pause -> F15
        0x20 => 49,            // space
        0xffbe..=0xffd5 => {
            // F1..F20
            const F: [u16; 20] = [
                122, 120, 99, 118, 96, 97, 98, 100, 101, 109, 103, 111, 105, 107, 113, 106, 64, 79,
                80, 90,
            ];
            *F.get((keysym - 0xffbe) as usize)?
        }
        _ => return None,
    })
}

/// Shift and Option as UCKeyTranslate modifier states (Carbon modifiers >> 8).
const UC_SHIFT: u32 = 0x02;
const UC_OPTION: u32 = 0x08;

/// Character -> (virtual key, needs Shift, needs Option) for the current layout.
fn layout_map() -> HashMap<char, (u16, bool, bool)> {
    let mut map = HashMap::new();
    // Keyboard layout APIs must be called on the main thread.
    let ok = dispatch2::run_on_main(|_| unsafe {
        let src = TISCopyCurrentKeyboardLayoutInputSource();
        if src.is_null() {
            return false;
        }
        let data = TISGetInputSourceProperty(src, kTISPropertyUnicodeKeyLayoutData);
        if data.is_null() {
            CFRelease(src);
            return false;
        }
        let layout = CFDataGetBytePtr(data);
        let kbd = LMGetKbdType() as u32;
        // Plain keys first, then Shift, Option, Shift+Option; the main block before
        // the keypad, so digits come from the number row.
        let keys: Vec<u16> = (0..65).chain(93..128).chain(65..93).collect();
        for mods in [0, UC_SHIFT, UC_OPTION, UC_SHIFT | UC_OPTION] {
            for &kc in &keys {
                let mut dead = 0u32;
                let mut buf = [0u16; 4];
                let mut len = 0usize;
                let st = UCKeyTranslate(
                    layout,
                    kc,
                    kUCKeyActionDown,
                    mods,
                    kbd,
                    0,
                    &mut dead,
                    buf.len(),
                    &mut len,
                    buf.as_mut_ptr(),
                );
                // Dead keys (accents that wait for the next key) are typed as text instead.
                if st != 0 || dead != 0 || len == 0 {
                    continue;
                }
                let mut it = char::decode_utf16(buf[..len].iter().copied());
                if let (Some(Ok(c)), None) = (it.next(), it.next()) {
                    if !c.is_control() {
                        map.entry(c)
                            .or_insert((kc, mods & UC_SHIFT != 0, mods & UC_OPTION != 0));
                    }
                }
            }
        }
        CFRelease(src);
        true
    });
    if !ok {
        log::warn!("keyboard layout unavailable; typing characters as text");
    }
    map
}

struct Injector {
    src: CGEventSourceRef,
    chars: HashMap<char, (u16, bool, bool)>,
    chars_at: Instant,
    /// keysym -> (virtual key, extra flags it was pressed with).
    pressed: HashMap<u32, (u16, u64)>,
    /// Held modifier keysyms and their flags.
    mods: HashMap<u32, u64>,
    buttons: [bool; 16],
    pos: CGPoint,
    /// Last streamed pixel coordinates received for confined single-window hit-testing.
    last_px: Option<(i32, i32)>,
    /// Last emitted single-window input refusal reason + timestamp for clean throttling.
    last_refusal: Option<(&'static str, Instant)>,
    last_click: (Instant, CGPoint, u8),
    clicks: i64,
    scroll_acc: (f64, f64),
    clipboard: Option<super::desktop::ClipboardHandle>,
}

unsafe impl Send for Injector {}

impl Injector {
    fn flags(&self) -> u64 {
        self.mods.values().fold(0, |a, &f| a | f)
    }

    fn post(&self, e: CGEventRef) {
        if !e.is_null() {
            unsafe {
                CGEventPost(kCGHIDEventTap, e);
                CFRelease(e as CFTypeRef);
            }
        }
    }

    fn to_point(&self, x: i32, y: i32) -> CGPoint {
        let Some(g) = *super::GEOMETRY.lock() else {
            return CGPoint::default();
        };
        let k = 1.0 / g.scale();
        CGPoint {
            x: g.bounds.origin.x + (x as f64 + 0.5) * k,
            y: g.bounds.origin.y + (y as f64 + 0.5) * k,
        }
    }

    fn mouse(&self, ty: u32, button: u32) {
        let e = unsafe { CGEventCreateMouseEvent(self.src, ty, self.pos, button) };
        if e.is_null() {
            return;
        }
        unsafe {
            CGEventSetFlags(e, self.flags() | NX_NONCOALSESCEDMASK);
            if ty != kCGEventMouseMoved {
                CGEventSetIntegerValueField(e, kCGMouseEventClickState, self.clicks);
            }
            CGEventSetIntegerValueField(e, kCGMouseEventButtonNumber, button as i64);
        }
        self.post(e);
    }

    fn key_event(&self, kc: u16, down: bool, flags: u64, repeat: bool) {
        let e = unsafe { CGEventCreateKeyboardEvent(self.src, kc, down) };
        if e.is_null() {
            return;
        }
        unsafe {
            CGEventSetFlags(e, flags | NX_NONCOALSESCEDMASK);
            if repeat {
                CGEventSetIntegerValueField(e, kCGKeyboardEventAutorepeat, 1);
            }
        }
        self.post(e);
    }

    fn type_text(&self, c: char) {
        let mut buf = [0u16; 2];
        let s = c.encode_utf16(&mut buf);
        for down in [true, false] {
            let e = unsafe { CGEventCreateKeyboardEvent(self.src, 0, down) };
            if e.is_null() {
                return;
            }
            unsafe {
                CGEventSetFlags(e, NX_NONCOALSESCEDMASK);
                CGEventKeyboardSetUnicodeString(e, s.len(), s.as_ptr());
            }
            self.post(e);
        }
    }

    fn note_refusal(&mut self, window_id: u32, refusal: &super::windows::InputRefusal) {
        // Release every held mouse button, key, and modifier before refusing so nothing stays
        // stuck on macOS when a shared window becomes covered, moved, resized, or closed.
        self.release_all();
        let should_emit = match self.last_refusal {
            Some((prev, at)) => {
                prev != refusal.reason || at.elapsed() >= Duration::from_millis(250)
            }
            None => true,
        };
        if should_emit {
            self.last_refusal = Some((refusal.reason, Instant::now()));
            super::set_input_refusal(Some(refusal.to_json()));
            crate::notify_input_refused(window_id, refusal);
        }
    }

    fn clear_refusal(&mut self, window_id: u32) {
        if self.last_refusal.take().is_some() {
            super::set_input_refusal(None);
            crate::notify_input_ready(window_id);
        }
    }

    fn handle(&mut self, ev: InputEvent) {
        let geom = *super::GEOMETRY.lock();
        match ev {
            InputEvent::Move { x, y } => {
                self.last_px = Some((x, y));
                if let Some(g) = geom.filter(|g| g.window.is_some()) {
                    let wid = g.window.unwrap();
                    let dragging = self.buttons[1] || self.buttons[2] || self.buttons[3];
                    match super::windows::preflight_window_pointer(g, x, y, dragging) {
                        Ok((gx, gy)) => {
                            self.clear_refusal(wid);
                            self.pos = CGPoint { x: gx, y: gy };
                        }
                        Err(refusal) => {
                            self.note_refusal(wid, &refusal);
                            return;
                        }
                    }
                } else {
                    self.pos = self.to_point(x, y);
                }
                let (ty, b) = if self.buttons[1] {
                    (kCGEventLeftMouseDragged, 0)
                } else if self.buttons[3] {
                    (kCGEventRightMouseDragged, 1)
                } else if self.buttons[2] {
                    (kCGEventOtherMouseDragged, 2)
                } else {
                    (kCGEventMouseMoved, 0)
                };
                self.mouse(ty, b);
            }
            InputEvent::Button { button, down } => {
                let b = button as usize;
                if b >= self.buttons.len() || self.buttons[b] == down {
                    return;
                }
                // Always allow button-up so held buttons never stick if the window covers or closes.
                if down {
                    if let Some(g) = geom.filter(|g| g.window.is_some()) {
                        let wid = g.window.unwrap();
                        let Some((px, py)) = self.last_px else {
                            self.note_refusal(
                                wid,
                                &super::windows::InputRefusal::simple(
                                    "outOfBounds",
                                    "Move pointer onto the target window before clicking.",
                                ),
                            );
                            return;
                        };
                        match super::windows::preflight_window_pointer(g, px, py, true) {
                            Ok((gx, gy)) => {
                                self.clear_refusal(wid);
                                self.pos = CGPoint { x: gx, y: gy };
                            }
                            Err(refusal) => {
                                self.note_refusal(wid, &refusal);
                                return;
                            }
                        }
                    }
                }
                self.buttons[b] = down;
                if down {
                    // macOS wants the click count on the events for double/triple clicks.
                    let (t, p, last) = self.last_click;
                    let near = (p.x - self.pos.x).abs() < 4.0 && (p.y - self.pos.y).abs() < 4.0;
                    self.clicks =
                        if last == button && near && t.elapsed() < Duration::from_millis(500) {
                            self.clicks % 3 + 1
                        } else {
                            1
                        };
                    self.last_click = (Instant::now(), self.pos, button);
                }
                // X buttons: 1 left, 2 middle, 3 right, 8 back, 9 forward.
                let (dn, up, mb) = match button {
                    1 => (kCGEventLeftMouseDown, kCGEventLeftMouseUp, 0),
                    3 => (kCGEventRightMouseDown, kCGEventRightMouseUp, 1),
                    2 => (kCGEventOtherMouseDown, kCGEventOtherMouseUp, 2),
                    8 => (kCGEventOtherMouseDown, kCGEventOtherMouseUp, 3),
                    9 => (kCGEventOtherMouseDown, kCGEventOtherMouseUp, 4),
                    _ => return,
                };
                self.mouse(if down { dn } else { up }, mb);
            }
            InputEvent::Scroll { dx, dy } => {
                if let Some(g) = geom.filter(|g| g.window.is_some()) {
                    let wid = g.window.unwrap();
                    let (px, py) = self.last_px.unwrap_or(((g.width / 2) as i32, 40));
                    match super::windows::preflight_window_pointer(g, px, py, true) {
                        Ok((gx, gy)) => {
                            self.clear_refusal(wid);
                            self.pos = CGPoint { x: gx, y: gy };
                            self.mouse(kCGEventMouseMoved, 0);
                        }
                        Err(refusal) => {
                            self.note_refusal(wid, &refusal);
                            return;
                        }
                    }
                }
                let e = unsafe {
                    CGEventCreateScrollWheelEvent2(
                        self.src,
                        kCGScrollEventUnitLine,
                        2,
                        -dy.clamp(-20, 20),
                        -dx.clamp(-20, 20),
                        0,
                    )
                };
                self.post(e);
            }
            InputEvent::ScrollPx { dx, dy } => {
                if let Some(g) = geom.filter(|g| g.window.is_some()) {
                    let wid = g.window.unwrap();
                    let (px, py) = self.last_px.unwrap_or(((g.width / 2) as i32, 40));
                    match super::windows::preflight_window_pointer(g, px, py, true) {
                        Ok((gx, gy)) => {
                            self.clear_refusal(wid);
                            self.pos = CGPoint { x: gx, y: gy };
                            self.mouse(kCGEventMouseMoved, 0);
                        }
                        Err(refusal) => {
                            self.note_refusal(wid, &refusal);
                            return;
                        }
                    }
                }
                // Desktop pixels -> points; macOS scrolls content down for positive values.
                let k = super::GEOMETRY
                    .lock()
                    .map(|g| 1.0 / g.scale())
                    .unwrap_or(1.0);
                self.scroll_acc.0 -= dx * k;
                self.scroll_acc.1 -= dy * k;
                let (x, y) = (self.scroll_acc.0.trunc(), self.scroll_acc.1.trunc());
                if x == 0.0 && y == 0.0 {
                    return;
                }
                self.scroll_acc.0 -= x;
                self.scroll_acc.1 -= y;
                let e = unsafe {
                    CGEventCreateScrollWheelEvent2(
                        self.src,
                        kCGScrollEventUnitPixel,
                        2,
                        y as i32,
                        x as i32,
                        0,
                    )
                };
                if !e.is_null() {
                    unsafe { CGEventSetIntegerValueField(e, kCGScrollWheelEventIsContinuous, 1) };
                }
                self.post(e);
            }
            InputEvent::Key { keysym, down } => {
                // Always allow key-up so modifiers/keys never stay stuck.
                if down {
                    if let Some(g) = geom.filter(|g| g.window.is_some()) {
                        let wid = g.window.unwrap();
                        if let Some(detail) =
                            is_blocked_single_window_shortcut(keysym, self.flags())
                        {
                            self.note_refusal(
                                wid,
                                &super::windows::InputRefusal::simple(
                                    "systemShortcutBlocked",
                                    detail,
                                ),
                            );
                            return;
                        }
                        match super::windows::preflight_window_keyboard(g, true) {
                            Ok(()) => self.clear_refusal(wid),
                            Err(refusal) => {
                                self.note_refusal(wid, &refusal);
                                return;
                            }
                        }
                    }
                }
                self.key(keysym, down);
            }
            InputEvent::Clipboard(content) => {
                if let Some(g) = geom.filter(|g| g.window.is_some()) {
                    let wid = g.window.unwrap();
                    match super::windows::preflight_window_keyboard(g, true) {
                        Ok(()) => self.clear_refusal(wid),
                        Err(refusal) => {
                            self.note_refusal(wid, &refusal);
                            return;
                        }
                    }
                }
                if let Some(c) = &self.clipboard {
                    c.set_blocking(content);
                }
            }
            InputEvent::ReleaseAll | InputEvent::Shutdown => self.release_all(),
            InputEvent::DisplayBarrier(done) => {
                self.last_px = None;
                self.last_refusal = None;
                self.release_all();
                let _ = done.send(());
            }
        }
    }

    /// Updates the modifier table for a modifier keysym and returns the `(keycode, flags)` pair
    /// to post in a `kCGEventFlagsChanged` event, or `None` for non-modifiers or duplicate state.
    fn transition_modifier(&mut self, keysym: u32, down: bool) -> Option<(u16, u64)> {
        let (kc, flag) = modifier(keysym)?;
        if down == self.mods.contains_key(&keysym) {
            return None;
        }
        if down {
            self.mods.insert(keysym, flag);
        } else {
            self.mods.remove(&keysym);
        }
        Some((kc, self.flags() | NX_NONCOALSESCEDMASK))
    }

    fn key(&mut self, keysym: u32, down: bool) {
        if modifier(keysym).is_some() {
            if let Some((kc, flags)) = self.transition_modifier(keysym, down) {
                // Modifier keys are flag changes, carrying the state after the change.
                let e = unsafe { CGEventCreateKeyboardEvent(self.src, kc, down) };
                if !e.is_null() {
                    unsafe {
                        CGEventSetType(e, kCGEventFlagsChanged);
                        CGEventSetFlags(e, flags);
                    }
                    self.post(e);
                }
            }
            return;
        }
        if !down {
            if let Some((kc, extra)) = self.pressed.remove(&keysym) {
                self.key_event(kc, false, self.flags() | extra, false);
            }
            return;
        }
        if let Some(&(kc, extra)) = self.pressed.get(&keysym) {
            // Autorepeat.
            self.key_event(kc, true, self.flags() | extra, true);
            return;
        }
        if let Some(kc) = named(keysym) {
            self.pressed.insert(keysym, (kc, 0));
            self.key_event(kc, true, self.flags(), false);
            return;
        }
        // Printable: Latin-1 keysyms are the code point, others 0x01000000 + code point.
        let cp = if keysym >= 0x0100_0000 {
            keysym - 0x0100_0000
        } else {
            keysym
        };
        let Some(c) = char::from_u32(cp) else {
            return;
        };
        if self.chars_at.elapsed() > Duration::from_secs(3) {
            // Pick up layout switches.
            self.chars = layout_map();
            self.chars_at = Instant::now();
        }
        match self.chars.get(&c).copied() {
            Some((kc, shift, option)) => {
                // The character decides Shift and Option (the viewer's layout already
                // applied them); Command and Control stay as held, for shortcuts. Alt
                // held with a plain letter stays too (Option-letter shortcuts).
                let held = self.flags();
                let keep_option = !option && c.is_ascii_alphanumeric();
                let mut flags = held
                    & !(kCGEventFlagMaskShift | NX_DEVICELSHIFTKEYMASK | NX_DEVICERSHIFTKEYMASK);
                if !keep_option {
                    flags &=
                        !(kCGEventFlagMaskAlternate | NX_DEVICELALTKEYMASK | NX_DEVICERALTKEYMASK);
                }
                let mut extra = 0;
                if shift {
                    extra |= kCGEventFlagMaskShift;
                }
                if option {
                    extra |= kCGEventFlagMaskAlternate;
                }
                // Release uses the same flags, so remember them relative to `held`.
                let flags = flags | extra;
                self.pressed.insert(keysym, (kc, flags & !held));
                self.key_event(kc, true, flags, false);
            }
            None => self.type_text(c),
        }
    }

    fn release_all(&mut self) {
        for (_, (kc, extra)) in std::mem::take(&mut self.pressed) {
            self.key_event(kc, false, self.flags() | extra, false);
        }
        for ks in self.mods.keys().copied().collect::<Vec<_>>() {
            self.key(ks, false);
        }
        for b in 1..self.buttons.len() {
            if self.buttons[b] {
                self.handle(InputEvent::Button {
                    button: b as u8,
                    down: false,
                });
            }
        }
    }
}

pub fn spawn(
    _display: Option<String>,
    clipboard: Option<super::desktop::ClipboardHandle>,
    _px_per_notch: f64,
) -> Result<mpsc::Sender<InputEvent>, String> {
    let src = unsafe { CGEventSourceCreate(kCGEventSourceStateHIDSystemState) };
    if src.is_null() {
        return Err("CGEventSourceCreate failed".into());
    }
    let chars = layout_map();
    log::info!("keyboard layout: {} characters", chars.len());
    let mut inj = Injector {
        src,
        chars,
        chars_at: Instant::now(),
        pressed: HashMap::new(),
        mods: HashMap::new(),
        buttons: [false; 16],
        pos: CGPoint::default(),
        last_px: None,
        last_refusal: None,
        last_click: (Instant::now(), CGPoint::default(), 0),
        clicks: 1,
        scroll_acc: (0.0, 0.0),
        clipboard,
    };
    let (tx, rx) = mpsc::channel::<InputEvent>();
    std::thread::Builder::new()
        .name("input".into())
        .spawn(move || {
            while let Ok(first) = rx.recv() {
                let mut pending_move: Option<(i32, i32)> = None;
                let handle =
                    |inj: &mut Injector, ev: InputEvent, pm: &mut Option<(i32, i32)>| match ev {
                        InputEvent::Move { x, y } => *pm = Some((x, y)),
                        other => {
                            if let Some((x, y)) = pm.take() {
                                inj.handle(InputEvent::Move { x, y });
                            }
                            inj.handle(other);
                        }
                    };
                handle(&mut inj, first, &mut pending_move);
                // Coalesce whatever queued up meanwhile; moves collapse to the latest.
                while let Ok(ev) = rx.try_recv() {
                    handle(&mut inj, ev, &mut pending_move);
                }
                if let Some((x, y)) = pending_move {
                    inj.handle(InputEvent::Move { x, y });
                }
            }
        })
        .unwrap();
    Ok(tx)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_window_blocks_system_shortcuts_and_allows_in_window_chords() {
        let cmd = kCGEventFlagMaskCommand;
        let ctrl = kCGEventFlagMaskControl;
        let opt = kCGEventFlagMaskAlternate;

        // Blocked system / cross-window shortcuts
        assert!(is_blocked_single_window_shortcut(0x20, cmd).is_some()); // Cmd+Space (Spotlight)
        assert!(is_blocked_single_window_shortcut(0x20, cmd | opt).is_some()); // Opt+Cmd+Space
        assert!(is_blocked_single_window_shortcut(0xff09, cmd).is_some()); // Cmd+Tab
        assert!(is_blocked_single_window_shortcut(0xfe20, cmd).is_some()); // Cmd+Shift+Tab
        assert!(is_blocked_single_window_shortcut(0x60, cmd).is_some()); // Cmd+` (cycle app windows)
        assert!(is_blocked_single_window_shortcut(0x7e, cmd).is_some()); // Cmd+~
        assert!(is_blocked_single_window_shortcut(0x68, cmd).is_some()); // Cmd+H
        assert!(is_blocked_single_window_shortcut(0x71, cmd).is_some()); // Cmd+Q
        assert!(is_blocked_single_window_shortcut(0x71, cmd | ctrl).is_some()); // Ctrl+Cmd+Q
        assert!(is_blocked_single_window_shortcut(0xff1b, cmd | opt).is_some()); // Opt+Cmd+Esc
        assert!(is_blocked_single_window_shortcut(0x20, ctrl).is_some()); // Ctrl+Space
        assert!(is_blocked_single_window_shortcut(0xff52, ctrl).is_some()); // Ctrl+Up (Mission Control)

        // Allowed normal in-window shortcuts and typing
        assert!(is_blocked_single_window_shortcut(0x63, cmd).is_none()); // Cmd+C
        assert!(is_blocked_single_window_shortcut(0x76, cmd).is_none()); // Cmd+V
        assert!(is_blocked_single_window_shortcut(0x73, cmd).is_none()); // Cmd+S
        assert!(is_blocked_single_window_shortcut(0x7a, cmd).is_none()); // Cmd+Z
        assert!(is_blocked_single_window_shortcut(0x61, cmd).is_none()); // Cmd+A
        assert!(is_blocked_single_window_shortcut(0x20, 0).is_none()); // Plain space
        assert!(is_blocked_single_window_shortcut(0xff09, 0).is_none()); // Plain Tab
        assert!(is_blocked_single_window_shortcut(0xff52, 0).is_none()); // Plain Up arrow

        // Blocked macOS Globe / Fn system shortcuts that escape single-window control
        let fn_flag = kCGEventFlagMaskSecondaryFn;
        assert!(is_blocked_single_window_shortcut(0x63, fn_flag).is_some()); // Fn+C (Control Center)
        assert!(is_blocked_single_window_shortcut(0x6e, fn_flag).is_some()); // Fn+N (Notification Center)
        assert!(is_blocked_single_window_shortcut(0x61, fn_flag).is_some()); // Fn+A (Dock)
        assert!(is_blocked_single_window_shortcut(0x41, fn_flag | kCGEventFlagMaskShift).is_some()); // Fn+Shift+A (Apps/Launchpad)
        assert!(is_blocked_single_window_shortcut(0x71, fn_flag).is_some()); // Fn+Q (Quick Note)
        assert!(is_blocked_single_window_shortcut(0x6d, fn_flag).is_some()); // Fn+M (Menu Bar)
        assert!(is_blocked_single_window_shortcut(0x68, fn_flag).is_some()); // Fn+H (Show Desktop)
        assert!(is_blocked_single_window_shortcut(0x66, fn_flag).is_some()); // Fn+F (Full Screen)
        assert!(is_blocked_single_window_shortcut(0x66, fn_flag | ctrl).is_some()); // Ctrl+Fn+F (Fill window)
        assert!(is_blocked_single_window_shortcut(0x72, fn_flag | ctrl).is_some()); // Ctrl+Fn+R (Restore tiled window)
        assert!(is_blocked_single_window_shortcut(0xff51, fn_flag | ctrl).is_some()); // Ctrl+Fn+Left (Tile window)
        assert!(is_blocked_single_window_shortcut(0xff53, fn_flag | ctrl).is_some()); // Ctrl+Fn+Right (Tile window)

        // Bare fn and in-window fn navigation/editing/function keys stay allowed
        assert!(is_blocked_single_window_shortcut(XK_FN, 0).is_none());
        assert!(is_blocked_single_window_shortcut(0xff08, fn_flag).is_none()); // Fn+Delete
        assert!(is_blocked_single_window_shortcut(0xff52, fn_flag).is_none()); // Fn+Up (Page Up)
        assert!(is_blocked_single_window_shortcut(0xff54, fn_flag).is_none()); // Fn+Down (Page Down)
        assert!(is_blocked_single_window_shortcut(0xffc2, fn_flag).is_none()); // Fn+F5
        assert!(is_blocked_single_window_shortcut(0x65, fn_flag).is_none()); // Fn+E (Emoji picker)
    }

    #[test]
    fn note_refusal_releases_held_keys_modifiers_and_buttons() {
        let mut inj = Injector {
            src: std::ptr::null_mut(),
            chars: HashMap::new(),
            chars_at: Instant::now(),
            pressed: HashMap::from([(0x61, (0, 0))]),
            mods: HashMap::from([(0xffe1, kCGEventFlagMaskShift | NX_DEVICELSHIFTKEYMASK)]),
            buttons: [false; 16],
            pos: CGPoint::default(),
            last_px: Some((10, 10)),
            last_refusal: None,
            last_click: (Instant::now(), CGPoint::default(), 0),
            clicks: 1,
            scroll_acc: (0.0, 0.0),
            clipboard: None,
        };
        inj.buttons[1] = true;

        let refusal = super::super::windows::InputRefusal::covered(Some("Overlay".into()));
        inj.note_refusal(123, &refusal);

        assert!(
            inj.pressed.is_empty(),
            "held keys must be released on refusal"
        );
        assert!(
            inj.mods.is_empty(),
            "held modifiers must be released on refusal"
        );
        assert!(
            !inj.buttons[1],
            "held mouse buttons must be released on refusal"
        );
    }

    #[test]
    fn fn_key_maps_to_kvk_function_secondary_fn_and_transitions_flags_cleanly() {
        // Wire contract: XF86XK_Fn maps to kVK_Function (63) + kCGEventFlagMaskSecondaryFn,
        // and older servers subtracting 0x0100_0000 get an out-of-range scalar (safe no-op).
        assert_eq!(modifier(XK_FN), Some((63, kCGEventFlagMaskSecondaryFn)));
        assert_eq!(modifier_flag_for_keysym(XK_FN), 0x0080_0000);
        assert!(char::from_u32(XK_FN - 0x0100_0000).is_none());
        assert!(is_blocked_single_window_shortcut(XK_FN, 0).is_none());

        let mut inj = Injector {
            src: std::ptr::null_mut(),
            chars: HashMap::new(),
            chars_at: Instant::now(),
            pressed: HashMap::new(),
            mods: HashMap::new(),
            buttons: [false; 16],
            pos: CGPoint::default(),
            last_px: None,
            last_refusal: None,
            last_click: (Instant::now(), CGPoint::default(), 0),
            clicks: 1,
            scroll_acc: (0.0, 0.0),
            clipboard: None,
        };

        // First press emits (63, SecondaryFn | NonCoalesced); duplicate press is ignored.
        assert_eq!(
            inj.transition_modifier(XK_FN, true),
            Some((63, kCGEventFlagMaskSecondaryFn | NX_NONCOALSESCEDMASK))
        );
        assert_eq!(inj.transition_modifier(XK_FN, true), None);
        assert_eq!(inj.flags(), kCGEventFlagMaskSecondaryFn);

        // Chording with Command preserves SecondaryFn alongside Command bits.
        assert_eq!(
            inj.transition_modifier(0xffeb, true),
            Some((
                55,
                kCGEventFlagMaskSecondaryFn
                    | kCGEventFlagMaskCommand
                    | NX_DEVICELCMDKEYMASK
                    | NX_NONCOALSESCEDMASK
            ))
        );

        // Releasing Fn clears SecondaryFn while keeping Command held.
        assert_eq!(
            inj.transition_modifier(XK_FN, false),
            Some((
                63,
                kCGEventFlagMaskCommand | NX_DEVICELCMDKEYMASK | NX_NONCOALSESCEDMASK
            ))
        );
        // Releasing Command clears everything back to plain NonCoalesced.
        assert_eq!(
            inj.transition_modifier(0xffeb, false),
            Some((55, NX_NONCOALSESCEDMASK))
        );
        assert_eq!(inj.flags(), 0);

        // Double-tap produces two clean down/up transitions.
        for _ in 0..2 {
            assert_eq!(
                inj.transition_modifier(XK_FN, true),
                Some((63, kCGEventFlagMaskSecondaryFn | NX_NONCOALSESCEDMASK))
            );
            assert_eq!(
                inj.transition_modifier(XK_FN, false),
                Some((63, NX_NONCOALSESCEDMASK))
            );
        }
    }

    #[test]
    fn right_modifiers_map_to_right_keycodes_and_device_masks_in_cgevent() {
        extern "C" {
            fn CGEventGetType(e: CGEventRef) -> u32;
            fn CGEventGetFlags(e: CGEventRef) -> u64;
            fn CGEventGetIntegerValueField(e: CGEventRef, field: u32) -> i64;
        }
        const K_CG_KEYBOARD_EVENT_KEYCODE: u32 = 9;

        let mut inj = Injector {
            src: std::ptr::null_mut(),
            chars: HashMap::new(),
            chars_at: Instant::now(),
            pressed: HashMap::new(),
            mods: HashMap::new(),
            buttons: [false; 16],
            pos: CGPoint::default(),
            last_px: None,
            last_refusal: None,
            last_click: (Instant::now(), CGPoint::default(), 0),
            clicks: 1,
            scroll_acc: (0.0, 0.0),
            clipboard: None,
        };

        for (keysym, expected_kc, expected_flag) in [
            (
                0xffec_u32,
                54_u16,
                kCGEventFlagMaskCommand | NX_DEVICERCMDKEYMASK,
            ),
            (
                0xffe4_u32,
                62_u16,
                kCGEventFlagMaskControl | NX_DEVICERCTLKEYMASK,
            ),
            (
                0xffea_u32,
                61_u16,
                kCGEventFlagMaskAlternate | NX_DEVICERALTKEYMASK,
            ),
        ] {
            let (kc, down_flags) = inj.transition_modifier(keysym, true).unwrap();
            assert_eq!(kc, expected_kc);
            assert_eq!(down_flags, expected_flag | NX_NONCOALSESCEDMASK);

            // Construct the real CoreGraphics kCGEventFlagsChanged event without posting it and
            // confirm macOS preserves the right-side virtual keycode and device mask verbatim.
            let ev = unsafe { CGEventCreateKeyboardEvent(std::ptr::null_mut(), kc, true) };
            assert!(!ev.is_null());
            unsafe {
                CGEventSetType(ev, kCGEventFlagsChanged);
                CGEventSetFlags(ev, down_flags);
                assert_eq!(CGEventGetType(ev), kCGEventFlagsChanged);
                assert_eq!(
                    CGEventGetIntegerValueField(ev, K_CG_KEYBOARD_EVENT_KEYCODE),
                    i64::from(expected_kc)
                );
                assert_eq!(CGEventGetFlags(ev) & expected_flag, expected_flag);
                CFRelease(ev as CFTypeRef);
            }

            let (up_kc, up_flags) = inj.transition_modifier(keysym, false).unwrap();
            assert_eq!(up_kc, expected_kc);
            assert_eq!(up_flags, NX_NONCOALSESCEDMASK);
        }
    }
}
