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

use super::page_frame::{PageFrame, SharedPageFrame};
use crate::app::islands::key_goes_where_a_swipe_stops;
use crate::cef::{self, OffscreenPageInput as _};
use futures::StreamExt as _;
use gpui::{AnyWindowHandle, App, FocusHandle, KeyDownEvent, Keystroke, PlatformInput, Window};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use std::rc::{Rc, Weak};

thread_local! {
    /// The page frame each windowless page element's focus handle belongs to, from its last paint.
    static PAGE_FOCUS: RefCell<Vec<(FocusHandle, Weak<RefCell<PageFrame>>)>> =
        RefCell::new(Vec::new());
    /// A key the page left alone is being dispatched to GPUI: the interceptor lets it through.
    static REPLAYING: Cell<bool> = const { Cell::new(false) };
    /// This key comes again, to the island of the strip that gets the keyboard for it.
    static COMES_AGAIN: Cell<bool> = const { Cell::new(false) };
    /// Now it does.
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

/// GPUI asks every interceptor also about a key that one of them stopped: one that acts on letters
/// leaves this one alone, for it comes again.
pub(crate) fn key_comes_again() -> bool {
    COMES_AGAIN.with(Cell::get)
}

/// The focused page is being given this key now, and it comes again if the page leaves it alone (or
/// the strip's next island gets it, `COMES_AGAIN`). For
/// listeners that capture keys: GPUI runs them for a key the interceptor stopped too.
pub(crate) fn page_has_key_first(window: &Window, cx: &App) -> bool {
    COMES_AGAIN.with(Cell::get)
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
            COMES_AGAIN.with(|comes| comes.set(true));
            let key = event.keystroke.clone();
            window.defer(cx, move |window, cx| {
                COMES_AGAIN.with(|comes| comes.set(false));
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
        if forward_key_down(&frame, &event.keystroke, window) {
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
fn forward_key_down(frame: &SharedPageFrame, keystroke: &Keystroke, window: &Window) -> bool {
    let state = frame.borrow();
    let Some(target) = state.target() else {
        return false;
    };
    // macOS: Blink reads no Command shortcuts from key events; edit commands run on the frame.
    if let Some(command) = cef::offscreen_edit_command(keystroke) {
        target.edit_command(command);
        target.note_interaction();
        if target.draws_on_input() {
            target.view().frames().wake();
        }
        return true;
    }
    let events = cef::offscreen_key_events(keystroke, true);
    if let Some(text) = cef::offscreen_mac_text_command(keystroke)
        && let Some(first) = events.first()
    {
        target.key_down_with_command(first, text);
        target.note_interaction();
        if target.draws_on_input() {
            target.view().frames().wake();
        }
        return true;
    }
    if could_be_shortcut(keystroke)
        && let Some(first) = events.first()
    {
        let token = cef::note_forwarded_page_key(target.browser_id(), first.windows_key_code);
        PENDING.with(|pending| {
            let mut pending = pending.borrow_mut();
            if pending.len() > 256 {
                pending.clear();
            }
            pending.insert(token, (window.window_handle(), keystroke.clone()));
        });
    }
    for key in events {
        target.key(&key);
    }
    target.note_interaction();
    if target.draws_on_input() {
        target.view().frames().wake();
    }
    true
}
