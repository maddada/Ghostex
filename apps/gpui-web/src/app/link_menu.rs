//! The web page's stand-in for the desktop's link menu (apps/desktop/src/app/link_menu.rs): the
//! page has no shared context menu, and its links already open in a browser tab, so a right press
//! on a link shows nothing.

use gpui::{App, Modifiers, Pixels, Point, Window};

pub(crate) fn show_link_menu(
    _url: &str,
    _position: Point<Pixels>,
    _window: &mut Window,
    _cx: &mut App,
) -> bool {
    false
}

pub(crate) fn text_view_link_menu()
-> impl Fn(&str, Modifiers, &mut Window, &mut App) + Send + Sync + 'static {
    |_, _, _, _| {}
}

/// The desktop's `.link_menu(url)`, which the page leaves as it is.
pub(crate) trait LinkMenuExt: Sized {
    fn link_menu(self, _url: Option<String>) -> Self {
        self
    }
}

impl<E> LinkMenuExt for E {}
