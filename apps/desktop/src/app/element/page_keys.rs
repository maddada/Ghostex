//! A focused windowless page gets every key first, as a windowed page's child view does: a
//! keystroke interceptor (it runs before GPUI's key bindings) sends a key down to the page whose
//! element has GPUI's focus and stops it there. A key the page leaves alone comes back from CEF
//! (cef/shell/offscreen/key_routing.rs) and is dispatched to the window again, this time to GPUI's
//! key bindings only, so Ghostex's shortcuts run for keys the page did not want. Key ups go from
//! the element's own listener (`page_key_up`).
//!
//! Only keys a shortcut could be (with Control, Alt, Command/Super or Fn held, the F keys and
//! Escape) come back; plain typing that a page did not take is not a shortcut, as on a windowed
//! page, where GPUI never sees it.
//!
//! CDXC:Hotkeys 2026-12-10 DECISION: see cef/shell/offscreen/key_routing.rs (the user's words).
//! SEE-ALSO: app/element/page_frame.rs (the frames and the input method), cef/shell/lifecycle.rs
//! (`GhostexGpuiSurfaceKeyboardHandler`: the chords caught before the page, and `on_key_event`).

#[cfg(target_os = "windows")]
use super::page_frame::PendingWinChar;
use super::page_frame::{PageFrame, SharedPageFrame};
use crate::app::helpers::menu_letters::{KEY_COMES_AGAIN, key_comes_again};
use crate::app::islands::key_goes_where_a_swipe_stops;
use crate::cef::{self, OffscreenPageInput as _};
use crate::terminal_element::closes_window_on_windows;
use futures::StreamExt as _;
#[cfg(target_os = "windows")]
use gpui::InputPreference;
use gpui::{
    AnyWindowHandle, App, FocusHandle, KeyDownEvent, Keystroke, KeystrokeEvent, PlatformInput,
    Window,
};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use std::rc::{Rc, Weak};

thread_local! {
    /// The page frame each windowless page element's focus handle belongs to, from its last paint.
    static PAGE_FOCUS: RefCell<Vec<(FocusHandle, Weak<RefCell<PageFrame>>)>> =
        RefCell::new(Vec::new());
    /// A key the page left alone is being dispatched to GPUI: the interceptor lets it through.
    static REPLAYING: Cell<bool> = const { Cell::new(false) };
    /// A key that was stopped for the island of the strip that gets the keyboard is here again.
    static CAME_AGAIN: Cell<bool> = const { Cell::new(false) };
    /// Keys sent to a page that may come back, by the token key_routing.rs hands out.
    static PENDING: RefCell<HashMap<u64, (AnyWindowHandle, Keystroke)>> =
        RefCell::new(HashMap::new());
}

/// The element drawing `frame` is focused by `focus` (from `paint_page_frame`).
pub(crate) fn note_page_focus_handle(focus: &FocusHandle, frame: &SharedPageFrame) {
    PAGE_FOCUS.with(|pages| {
        let mut pages = pages.borrow_mut();
        if let Some(entry) = pages.iter_mut().find(|(handle, _)| handle == focus) {
            entry.1 = Rc::downgrade(frame);
            return;
        }
        pages.retain(|(_, frame)| frame.strong_count() > 0);
        pages.push((focus.clone(), Rc::downgrade(frame)));
    });
}

fn focused_page_frame(window: &Window, cx: &App) -> Option<SharedPageFrame> {
    let focused = window.focused(cx)?;
    PAGE_FOCUS.with(|pages| {
        pages
            .borrow()
            .iter()
            .find(|(handle, _)| *handle == focused)
            .and_then(|(_, frame)| frame.upgrade())
    })
}

/// The focused page is being given this key now, and it comes again if the page leaves it alone (or
/// the strip's next island gets it, `KEY_COMES_AGAIN`). For
/// listeners that capture keys: GPUI runs them for a key the interceptor stopped too.
pub(crate) fn page_has_key_first(window: &Window, cx: &App) -> bool {
    key_comes_again()
        || !REPLAYING.with(Cell::get)
            && focused_page_frame(window, cx).is_some_and(|frame| frame.borrow().target().is_some())
}

/// Whether a key the page left alone goes on to GPUI's key bindings.
fn could_be_shortcut(keystroke: &Keystroke) -> bool {
    let modifiers = &keystroke.modifiers;
    if modifiers.control || modifiers.alt || modifiers.platform || modifiers.function {
        return true;
    }
    let key = keystroke.key.as_str();
    key == "escape"
        || (key.len() >= 2
            && key.starts_with('f')
            && key[1..].chars().all(|ch| ch.is_ascii_digit()))
}

/// Installs the interceptor and the replay of keys the page left alone. Once, at start.
pub(crate) fn install(cx: &mut App) {
    let (unhandled, mut unhandled_keys) = futures::channel::mpsc::unbounded::<u64>();
    cef::set_unhandled_page_key_sink(Rc::new(move |token| {
        let _ = unhandled.unbounded_send(token);
    }));
    cx.spawn(async move |cx| {
        while let Some(token) = unhandled_keys.next().await {
            let Some((handle, keystroke)) =
                PENDING.with(|pending| pending.borrow_mut().remove(&token))
            else {
                continue;
            };
            let mut keystroke = Some(keystroke);
            // CEF answers while its pump runs, which can be inside an app update: try again a
            // frame later then (CDXC:CefRuntime 2026-12-09 in page_frame.rs).
            crate::app::element::page_frame::retry_while_app_borrowed(
                cx.background_executor().clone(),
                || {
                    let Some(stroke) = keystroke.clone() else {
                        return true;
                    };
                    let done = cx
                        .update(|cx| {
                            handle.update(cx, |_, window, cx| {
                                REPLAYING.with(|replaying| replaying.set(true));
                                window.dispatch_event(
                                    PlatformInput::KeyDown(KeyDownEvent {
                                        keystroke: stroke,
                                        is_held: false,
                                        prefer_character_input: false,
                                    }),
                                    cx,
                                );
                                REPLAYING.with(|replaying| replaying.set(false));
                            })
                        })
                        .is_ok();
                    if done {
                        keystroke = None;
                    }
                    done
                },
            )
            .await;
        }
    })
    .detach();
    cx.intercept_keystrokes(|event, window, cx| {
        if REPLAYING.with(Cell::get) || event.keystroke.key.is_empty() {
            return;
        }
        if !CAME_AGAIN.with(Cell::get) && key_goes_where_a_swipe_stops(&event.keystroke, window, cx)
        {
            cx.stop_propagation();
            KEY_COMES_AGAIN.with(|comes| comes.set(true));
            let key = event.keystroke.clone();
            window.defer(cx, move |window, cx| {
                KEY_COMES_AGAIN.with(|comes| comes.set(false));
                CAME_AGAIN.with(|came| came.set(true));
                window.dispatch_keystroke(key, cx);
                CAME_AGAIN.with(|came| came.set(false));
            });
            return;
        }
        let Some(frame) = focused_page_frame(window, cx) else {
            return;
        };
        if main_menu_takes_function_chord(&event.keystroke) {
            cx.stop_propagation();
            return;
        }
        if closes_window_on_windows(&event.keystroke) {
            return;
        }
        if forward_key_down(&frame, event, window) {
            cx.stop_propagation();
        }
    })
    .detach();
}

/// macOS: a Fn chord (Fn+D starts dictation, Fn+E opens Emoji & Symbols) goes to the main menu
/// before the page, as in any Mac app (CDXC:Hotkeys 2026-12-12 in GpuiCefAppKitHooks.m). GPUI sets
/// `function` only for Fn with a letter or symbol, not for the arrows and F keys macOS also flags.
#[cfg(target_os = "macos")]
fn main_menu_takes_function_chord(keystroke: &Keystroke) -> bool {
    let modifiers = &keystroke.modifiers;
    modifiers.function
        && !modifiers.control
        && !modifiers.alt
        && !modifiers.platform
        && cef::main_menu_takes_current_function_key()
}

#[cfg(not(target_os = "macos"))]
fn main_menu_takes_function_chord(_keystroke: &Keystroke) -> bool {
    false
}

/// Sends a key down to the page. Returns whether the page took it in hand (it always does while
/// it has a page; a key it leaves alone comes back through `install`'s replay).
fn forward_key_down(frame: &SharedPageFrame, event: &KeystrokeEvent, window: &Window) -> bool {
    let keystroke = &event.keystroke;
    let target = {
        let state = frame.borrow();
        let Some(target) = state.target().cloned() else {
            return false;
        };
        target
    };
    // macOS: Blink reads no Command shortcuts from key events; edit commands run on the frame.
    if let Some(command) = cef::offscreen_edit_command(keystroke) {
        frame.borrow_mut().finish_composition_before_command();
        target.edit_command(command);
        target.wake_for_input();
        return true;
    }
    if let Some(text) = cef::offscreen_mac_text_command(keystroke) {
        frame.borrow_mut().finish_composition_before_command();
        let events = cef::offscreen_key_events(keystroke, true);
        if let Some(first) = events.first() {
            target.key_down_with_command(first, text);
            target.wake_for_input();
            return true;
        }
    }

    // Linux: XKB dead-key / Compose results and synthetic Unicode keysyms (e.g. `xdotool`) have no
    // physical VKEY/scan code or span surrogate pairs; commit them via CEF IME so Aura inserts
    // accented letters and astral emoji intact instead of splitting surrogates across CHAR events.
    #[cfg(target_os = "linux")]
    if !keystroke.modifiers.control
        && !keystroke.modifiers.platform
        && !keystroke.modifiers.alt
        && let Some(key_char) = keystroke
            .key_char
            .as_deref()
            .filter(|text| !text.is_empty())
    {
        let raw = cef::offscreen_key_down_only(keystroke);
        if (raw.windows_key_code == 0 && raw.native_key_code == 0)
            || key_char.encode_utf16().count() > 1
        {
            target.ime_commit(key_char, None);
            target.ask_caret();
            target.wake_for_input();
            return true;
        }
    }

    // Windows: for text, dead-key and AltGr `WM_KEYDOWN`s, send `RawKeyDown` now and let Win32's
    // `TranslateMessage` deliver the real `WM_DEADCHAR` / `WM_CHAR` through `PageInputHandler`.
    #[cfg(target_os = "windows")]
    {
        let modifiers = &keystroke.modifiers;
        let prefer_char = event.input_preference == InputPreference::CharacterInput
            && (!modifiers.alt || modifiers.control);
        let defers_char = !modifiers.platform
            && (prefer_char
                || (!modifiers.control && !modifiers.alt && keystroke.key_char.is_some()));
        if defers_char {
            let raw = cef::offscreen_key_down_only(keystroke);
            if could_be_shortcut(keystroke) {
                note_pending_shortcut(&target, raw.windows_key_code, keystroke, window);
            }
            frame
                .borrow_mut()
                .note_pending_win_char(Some(PendingWinChar {
                    browser_id: target.browser_id(),
                    vk: raw.windows_key_code,
                    native_key_code: raw.native_key_code,
                    modifiers: raw.modifiers,
                    is_altgr: modifiers.control && modifiers.alt,
                    sent_at: std::time::Instant::now(),
                }));
            target.key(&raw);
            target.wake_for_input();
            return true;
        }
        frame.borrow_mut().note_pending_win_char(None);
    }

    let events = cef::offscreen_key_events(keystroke, true);
    if could_be_shortcut(keystroke)
        && let Some(first) = events.first()
    {
        note_pending_shortcut(&target, first.windows_key_code, keystroke, window);
    }
    {
        let modifiers = &keystroke.modifiers;
        let typed = (!modifiers.control && !modifiers.platform && !modifiers.alt)
            .then(|| {
                keystroke
                    .key_char
                    .as_deref()
                    .filter(|text| !text.is_empty() && text.chars().all(|c| !c.is_control()))
            })
            .flatten();
        frame.borrow_mut().note_typed_char(typed);
    }
    for key in events {
        target.key(&key);
    }
    if cfg!(target_os = "macos") {
        target.ask_caret();
    }
    target.wake_for_input();
    true
}

fn note_pending_shortcut(
    target: &super::page_frame::PageTarget,
    windows_key_code: i32,
    keystroke: &Keystroke,
    window: &Window,
) {
    let token = cef::note_forwarded_page_key(target.browser_id(), windows_key_code);
    PENDING.with(|pending| {
        let mut pending = pending.borrow_mut();
        if pending.len() > 256 {
            pending.clear();
        }
        pending.insert(token, (window.window_handle(), keystroke.clone()));
    });
}
