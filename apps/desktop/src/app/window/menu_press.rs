//! Which menu the press going on right now closed, for every button that opens a menu, dropdown,
//! picker or floating card.
//!
//! CDXC:ContextMenus 2026-12-27 DECISION:
//! User: "when i click on 3 dot button or menu trigger button if i click on that button again we should close that dropdown/menu please!! always !! eveyrwhere in ghsotex!!" Every button that opens a menu, dropdown, picker or floating card closes it again on its second click, by mouse, Enter or Space. A click on another menu's button still closes the first menu and opens the second at once, and right-click menus open again at the pointer as before.
//!
//! CDXC:ContextMenus 2026-12-27 WHY:
//! The press goes down first and closes the menu as a click outside it; the click arrives when the button comes up, finds no menu and opens a new one. Each menu used to guess that from a clock (closed less than 250 to 400 ms ago), so a slower click, or a busy app, flashed the menu closed and open again, and a click elsewhere followed quickly by the button did nothing. A menu now keeps a `MenuClosed` stamp of the press that closed it, which holds until that press is released, however long that takes. Never bring a time limit back.
//!
//! For a new menu, one of these is enough:
//! - Drawn in the window of its button: leave a press inside the button's bounds to the button's own toggle (`if trigger.contains(&event.position) { return; }` in `on_mouse_down_out`).
//! - Opened through the sidebar's menus, `GpuiContextMenu::toggle_below`, the header's dropdowns or `chat_menu_toggled_shut`: they do it themselves, once the button is named.
//! - Anything else, a window of its own among them: `note_menu_closed(key)` when a press outside closes it, and open nothing while `closed_by_this_press(key)` is true.
//!
//! The window the button is drawn in has to watch its presses (`watch_presses`).

use std::cell::{Cell, RefCell};
use std::time::Duration;

use gpui::{
    IntoElement, MouseDownEvent, MouseUpEvent, Pixels, Point, SharedString, Styled as _, Window,
};
use web_time::Instant;

/// macOS and Windows take the keyboard from a menu's window just before they report the press that
/// did it, so a menu closed this shortly before a press was closed by it.
const FOCUS_LEADS_PRESS: Duration = Duration::from_millis(150);

/// A released press still counts while its click is being handled, which some buttons put off to
/// the end of the update.
const CLICK_FOLLOWS_RELEASE: Duration = Duration::from_millis(400);

#[derive(Clone, Copy)]
struct Press {
    serial: u64,
    window: gpui::WindowId,
    position: Point<Pixels>,
    button: gpui::MouseButton,
    down_at: Instant,
    up_at: Option<Instant>,
}

impl Press {
    /// Whether its click can still be on its way at `now`.
    fn goes_on(&self, now: Instant) -> bool {
        self.up_at
            .is_none_or(|up| now.saturating_duration_since(up) < CLICK_FOLLOWS_RELEASE)
    }
}

thread_local! {
    /// The latest press in a window that watches its presses (`watch_presses`).
    static LATEST: Cell<Option<Press>> = const { Cell::new(None) };
    /// The menu a press outside it closed last, by its button's key (`note_menu_closed`).
    static CLOSED: RefCell<Option<(SharedString, MenuClosed)>> = const { RefCell::new(None) };
}

fn note_down(window: gpui::WindowId, event: &MouseDownEvent, now: Instant) {
    let position = event.position;
    LATEST.with(|latest| {
        let last = latest.get();
        // The app's root and a chat in it both watch the window: they see one press.
        if last.is_some_and(|last| {
            last.up_at.is_none() && last.window == window && last.position == position
        }) {
            return;
        }
        latest.set(Some(Press {
            serial: last.map_or(0, |last| last.serial) + 1,
            window,
            position,
            button: event.button,
            down_at: now,
            up_at: None,
        }));
    });
}

fn note_up(now: Instant) {
    LATEST.with(|latest| {
        if let Some(mut press) = latest.get().filter(|press| press.up_at.is_none()) {
            press.up_at = Some(now);
            latest.set(Some(press));
        }
    });
}

/// Watches every press in the window it is drawn in, also those on parts that hide the root from
/// the pointer (the chat box). Draw it once in the root of a window whose buttons open menus.
pub(crate) fn watch_presses() -> impl IntoElement {
    gpui::canvas(
        |_, _, _| {},
        |_, _, window, _| {
            window.on_mouse_event(|event: &MouseDownEvent, phase, window, _| {
                if phase == gpui::DispatchPhase::Capture {
                    let id = Window::window_handle(window).window_id();
                    note_down(id, event, Instant::now());
                }
            });
            window.on_mouse_event(|_: &MouseUpEvent, phase, _, _| {
                if phase == gpui::DispatchPhase::Capture {
                    note_up(Instant::now());
                }
            });
        },
    )
    .absolute()
    .size_0()
}

/// The main window's `watch_presses`, which also tells the popups open in windows of their own of
/// each press (Linux, `popup_dismissal::observe_main_window_press`). The root's own mouse-down
/// listener misses the presses on parts that hide the root, so a menu opened from the Inbox bar
/// over the chat box stayed open and its button opened it again.
#[cfg(not(ghostex_web))]
pub(crate) fn watch_main_window_presses() -> impl IntoElement {
    use gpui::ParentElement as _;
    let tell_popups = gpui::canvas(
        |_, _, _| {},
        |_, _, window, _| {
            window.on_mouse_event(|_: &MouseDownEvent, phase, window, cx| {
                if phase == gpui::DispatchPhase::Capture {
                    crate::app::window::popup_dismissal::note_main_window_pointer_press(
                        Window::window_handle(window).window_id(),
                        cx,
                    );
                }
            });
        },
    )
    .absolute()
    .size_0();
    gpui::div()
        .absolute()
        .size_0()
        .child(watch_presses())
        .child(tell_popups)
}

/// The press going on only closes a menu: the keyboard stays where it is, and no text box or page
/// text takes the press as the start of a selection. Buttons still get their click. For a listener
/// of the capture phase.
pub(crate) fn press_only_closes_menu(window: &mut Window, cx: &mut gpui::App) {
    window.prevent_default();
    gpui_base::GlobalState::suppress_text_selection(cx);
}

/// When a menu closed, and the press going on at that moment.
#[derive(Clone, Copy, Debug)]
pub(crate) struct MenuClosed {
    at: Instant,
    during: Option<u64>,
}

impl MenuClosed {
    pub(crate) fn now() -> Self {
        Self::at(Instant::now())
    }

    fn at(now: Instant) -> Self {
        let press = LATEST.with(Cell::get).filter(|press| press.goes_on(now));
        Self {
            at: now,
            during: press.map(|press| press.serial),
        }
    }

    /// Whether the press going on now is the one that closed the menu: its click on the menu's own
    /// button is the closing half of a toggle and opens nothing. False for a key.
    pub(crate) fn by_this_press(self) -> bool {
        self.by_press_at(Instant::now())
    }

    fn by_press_at(self, now: Instant) -> bool {
        let Some(press) = LATEST.with(Cell::get).filter(|press| press.goes_on(now)) else {
            return false;
        };
        match self.during {
            Some(serial) => serial == press.serial,
            None => self.at + FOCUS_LEADS_PRESS >= press.down_at,
        }
    }
}

/// A press outside closed the menu of the button `key`.
pub(crate) fn note_menu_closed(key: impl Into<SharedString>) {
    CLOSED.with(|closed| *closed.borrow_mut() = Some((key.into(), MenuClosed::now())));
}

/// Whether the press going on now closed the menu of the button `key`: its click opens nothing.
pub(crate) fn closed_by_this_press(key: &str) -> bool {
    CLOSED.with(|closed| {
        matches!(&*closed.borrow(), Some((owner, at)) if owner == key && at.by_this_press())
    })
}

/// The latest press, by its number.
pub(crate) fn latest_press() -> u64 {
    LATEST.with(Cell::get).map_or(0, |press| press.serial)
}

/// Where the press going on now went down, in its window.
pub(crate) fn press_position() -> Option<Point<Pixels>> {
    LATEST
        .with(Cell::get)
        .filter(|press| press.goes_on(Instant::now()))
        .map(|press| press.position)
}

/// Whether a press of the left button is going on: the click that opens a menu from a button. A right
/// click opens its menu again at the pointer, and a key is no press at all.
pub(crate) fn left_press() -> bool {
    LATEST.with(Cell::get).is_some_and(|press| {
        press.goes_on(Instant::now()) && press.button == gpui::MouseButton::Left
    })
}

/// Whether the press going on now went down on `button`, drawn in `window`.
pub(crate) fn pressed_on(button: gpui::Bounds<Pixels>, window: &Window) -> bool {
    let id = Window::window_handle(window).window_id();
    LATEST.with(Cell::get).is_some_and(|press| {
        press.goes_on(Instant::now()) && press.window == id && button.contains(&press.position)
    })
}
