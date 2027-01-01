//! Picking a row of a dropdown or right-click menu with its letter
//! (gx-core `menu_letters`), for the menus drawn with GPUI Kit's `PopupMenu`.
//!
//! CDXC:ContextMenus 2026-12-24 WHY: these menus read their letters with a keystroke interceptor,
//! not from the focused menu. On macOS and Windows a menu's own window never takes the keyboard
//! from the window it opened over, so there the letter arrives in that window and would be typed
//! into its chat box or terminal.

use std::rc::Rc;

use ghostex_gx_core::menu_letters::{MenuLabel, MenuLetter, menu_letters, pressed_letter};
use gpui::{Action, AnyWindowHandle, App, DismissEvent, Subscription, WeakEntity, Window};

use crate::app::actions::*;
use crate::app::core::*;
use crate::app::helpers::menu_letters::{key_comes_again, types_a_character};
use crate::app::model::titlebar_panels::*;
use crate::app::window::titlebar_panels::GpuiTitlebarPopupWindow;
use crate::app::window::titlebar_panels::*;

/// A row a letter picks.
#[derive(Clone)]
pub(crate) struct MenuPick {
    pub(crate) letter: char,
    /// Whether the row reads "Are you sure?" now.
    pub(crate) armed: Rc<dyn Fn() -> bool>,
    /// What a click on the row does; true when the menu then closes.
    pub(crate) press: Rc<dyn Fn(&mut Window, &mut App) -> bool>,
}

impl MenuPick {
    pub(crate) fn new(
        letter: char,
        press: impl Fn(&mut Window, &mut App) -> bool + 'static,
    ) -> Self {
        Self {
            letter,
            armed: Rc::new(|| false),
            press: Rc::new(press),
        }
    }

    fn action(letter: char, action: Box<dyn Action>) -> Self {
        Self::new(letter, move |window, cx| {
            window.dispatch_action(action.boxed_clone(), cx);
            true
        })
    }
}

/// The rows of a menu that letters pick, and the window it opened over.
#[derive(Clone, Default)]
pub(crate) struct MenuPicks {
    pub(crate) rows: Vec<MenuPick>,
    pub(crate) source: Option<AnyWindowHandle>,
}

/// The letters of a header menu's rows, by their labels.
pub(crate) fn label_letters(labels: &[&str]) -> Vec<Option<MenuLetter>> {
    let labels: Vec<_> = labels
        .iter()
        .map(|label| Some(MenuLabel::english(label)))
        .collect();
    menu_letters(&labels)
}

impl GhostexGpuiApp {
    /// What the letters of the open (or opening) `kind` menu pick.
    pub(crate) fn titlebar_menu_picks(&self, kind: GpuiTitlebarPopupKind) -> MenuPicks {
        let rows: Vec<(Option<MenuLetter>, Box<dyn Action>)> = match kind {
            GpuiTitlebarPopupKind::ContextMenu => {
                return self
                    .context_menu
                    .as_ref()
                    .map(|menu| MenuPicks {
                        rows: menu.picks(),
                        source: menu.source_window(),
                    })
                    .unwrap_or_default();
            }
            GpuiTitlebarPopupKind::Git => self
                .titlebar_git_menu_state
                .as_ref()
                .filter(|state| state.is_repo)
                .map(|state| {
                    state
                        .rows
                        .iter()
                        .enumerate()
                        .zip(git_row_letters(&state.rows))
                        .map(|((row_index, row), letter)| {
                            (
                                letter.filter(|_| !row.disabled),
                                Box::new(RunGpuiTitlebarGitMenuAction {
                                    row_index: row_index as u64,
                                }) as Box<dyn Action>,
                            )
                        })
                        .collect()
                })
                .unwrap_or_default(),
            GpuiTitlebarPopupKind::HeaderMore => self.header_more_picks(),
            _ => Vec::new(),
        };
        MenuPicks {
            rows: rows
                .into_iter()
                .filter_map(|(letter, action)| Some(MenuPick::action(letter?.letter, action)))
                .collect(),
            source: self.main_window_handle,
        }
    }
}

/// The letters of the Git menu's actions.
pub(crate) fn git_row_letters(rows: &[GpuiTitlebarGitMenuRow]) -> Vec<Option<MenuLetter>> {
    let labels: Vec<_> = rows.iter().map(|row| row.label.as_str()).collect();
    label_letters(&labels)
}

/// Reads the letters of `popup`'s menu for as long as it is kept, in the menu's window and in the
/// one it opened over: every key that types something is the menu's. Enter answers the row a
/// letter just armed, and any other key leaves it to the mouse again.
pub(crate) fn watch_menu_picks(
    popup: WeakEntity<GpuiTitlebarPopupWindow>,
    popup_window: AnyWindowHandle,
    cx: &mut App,
) -> Subscription {
    cx.intercept_keystrokes(move |event, window, cx| {
        let here = Window::window_handle(window);
        let Ok((picks, armed)) =
            popup.read_with(cx, |popup, _| (popup.picks.clone(), popup.armed_letter))
        else {
            return;
        };
        if key_comes_again() || (here != popup_window && picks.source != Some(here)) {
            return;
        }
        let keystroke = &event.keystroke;
        let types = types_a_character(keystroke);
        let answers =
            armed.is_some() && keystroke.key == "enter" && !keystroke.modifiers.modified();
        if !types && !answers {
            if armed.is_some() && !keystroke.key.is_empty() {
                let _ = popup.update(cx, |popup, _| popup.armed_letter = None);
            }
            return;
        }
        cx.stop_propagation();
        let letter = if answers {
            armed
        } else {
            pressed_letter(&keystroke.key)
        };
        let Some(pick) = letter
            .and_then(|letter| picks.rows.iter().find(|pick| pick.letter == letter))
            .cloned()
        else {
            return;
        };
        // An armed row waits for Enter or a click (helpers/menu_letters.rs), and Enter answers
        // only a row still armed.
        if (pick.armed)() != answers {
            return;
        }
        if here == popup_window {
            press_menu_pick(&popup, &pick, window, cx);
        } else {
            let popup = popup.clone();
            let _ = popup_window.update(cx, |_, window, cx| {
                press_menu_pick(&popup, &pick, window, cx);
            });
        }
    })
}

/// Presses `pick` in its menu's window, closing the menu as `PopupMenu` does after a click.
fn press_menu_pick(
    popup: &WeakEntity<GpuiTitlebarPopupWindow>,
    pick: &MenuPick,
    window: &mut Window,
    cx: &mut App,
) {
    let closes = (pick.press)(window, cx);
    let menu = popup
        .update(cx, |popup, _| {
            popup.armed_letter = (pick.armed)().then_some(pick.letter);
            popup.menu()
        })
        .ok()
        .flatten();
    if closes && let Some(menu) = menu {
        menu.update(cx, |_, cx| cx.emit(DismissEvent));
    }
}
