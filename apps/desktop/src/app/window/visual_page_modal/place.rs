//! Where the page is shown: in a window of its own, or beside the chat in Gx Air
//! (app/gx_air/page_beside.rs).

use std::cell::Cell;
use std::rc::Rc;

use gpui::{Context, IntoElement, StatefulInteractiveElement as _, Subscription, Window};

use super::super::page_controls::{ControlGlass, control_button};
use super::super::popup_dismissal::MainWindowPointerPress;
use super::{GpuiVisualPageModalWindow, VisualPageModalCommand};

const ICON_BESIDE: &str = "titlebar/layout-sidebar-right-expand.svg";
const ICON_POPUP: &str = "titlebar/app-window.svg";

/// Where a page beside the chat was last painted, in the main window; empty before its first paint.
pub(crate) type PageArea = Rc<Cell<gpui::Bounds<gpui::Pixels>>>;

/// Where the page is shown. In Gx Air it can also stand beside the chat, inside the main window
/// (app/gx_air/page_beside.rs); it is this same view there, with every option it has as a popup.
#[derive(Clone, Default)]
pub(crate) struct PagePlace {
    pub(crate) beside: Option<PageArea>,
    /// A button moves the page from one place to the other.
    pub(crate) can_move: bool,
}

impl GpuiVisualPageModalWindow {
    pub(crate) fn beside(&self) -> bool {
        self.place.beside.is_some()
    }

    pub(crate) fn is_hidden(&self) -> bool {
        self.hidden
    }

    /// The page's place in its window's content: all of it, or its part of the main window.
    pub(super) fn page_area(&self, window: &Window) -> gpui::Bounds<gpui::Pixels> {
        match &self.place.beside {
            Some(area) => area.get(),
            None => gpui::Bounds::new(gpui::Point::default(), window.viewport_size()),
        }
    }

    /// The page beside the chat was painted somewhere else than before.
    pub(crate) fn placed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.hidden {
            return;
        }
        if self.surface.is_none() && crate::cef::context_initialized() {
            self.create_surface(window, cx);
        }
        self.sync_page_glass(false, window, cx);
    }

    /// CDXC:GxAir 2026-12-26 DECISION:
    /// User: "i would rather live pages open as a popup optionally also (user can pick the default in settings)", "also user can click 1 button near the x on the top right there to do this", and "i want it fully shared with what we have in Max". The button moves this page only; the setting (`gxAirOpenPages`) says where the next one opens. A page beside the chat covers nothing, so it has no pin and no Hide.
    pub(super) fn place_button(
        &self,
        glass: ControlGlass,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let (place_icon, place_label) = if self.beside() {
            (ICON_POPUP, "Show in a popup")
        } else {
            (ICON_BESIDE, "Show beside the chat")
        };
        self.place.can_move.then(|| {
            control_button("visual-page-place", place_icon, place_label, glass).on_click(
                cx.listener(|this, _, _, cx| {
                    this.close_more_menu(cx);
                    this.close_split_menu(cx);
                    (this.host)(VisualPageModalCommand::MovePlace, cx)
                }),
            )
        })
    }
}

/// Beside the chat, a press anywhere else in the main window closes the ⋯ menu.
pub(super) fn close_more_menu_on_press_beside(
    window: &mut Window,
    cx: &mut Context<GpuiVisualPageModalWindow>,
) -> Subscription {
    let own_window = gpui::Window::window_handle(window).window_id();
    cx.observe_global_in::<MainWindowPointerPress>(window, move |this, window, cx| {
        let press = *cx.global::<MainWindowPointerPress>();
        let on_more_button = this
            .more_button
            .get()
            .is_some_and(|button| button.contains(&window.mouse_position()));
        let on_split_button = this
            .split_button
            .get()
            .is_some_and(|button| button.contains(&window.mouse_position()));
        if press.window == own_window
            && this.more_menu.is_some()
            && this.snooze_popover.is_none()
            && !on_more_button
        {
            this.close_more_menu(cx);
        }
        if press.window == own_window && this.split_menu.is_some() && !on_split_button {
            this.close_split_menu(cx);
        }
    })
}
