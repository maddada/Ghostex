//! A menu row's hint: a row that carries a `tooltip` (the Inbox's Dismiss all pings) shows it beside
//! the menu once the pointer has rested on the row, as the chat's menus do
//! (native_chat/option_menu/row_hints.rs, with the user's decision that rows explain themselves).
//!
//! CDXC:Tooltips 2026-12-26 DECISION:
//! User, of Mark all as read and Dismiss all in the Inbox: "I want hovering on them to give me this
//! explanation, please". So a row's own hint is the second exception, after the (i), to the
//! 2026-10-17 rule that no tooltip shows while a menu is open (menus.rs).

use std::{cell::Cell, rc::Rc};

use gpui::{Bounds, Pixels, StatefulInteractiveElement as _, Window};
use gpui_component::{ElementExt as _, Placement, Root};

use crate::GhostexGpuiApp;

impl GhostexGpuiApp {
    /// Gives `row`, the row `at` (its panel and place in it) or a button in it, its hint `text`.
    /// `reach` is how far right of it the hint starts: past the menu's edge, for a button.
    pub(super) fn native_sidebar_menu_row_hint(
        &self,
        row: gpui::Stateful<gpui::Div>,
        at: (usize, usize),
        text: String,
        reach: Pixels,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        self.native_sidebar_menu_hint_on(row, at, text, reach, Placement::Left, cx)
    }

    /// The same on the side `placement` of it.
    pub(super) fn native_sidebar_menu_hint_on(
        &self,
        row: gpui::Stateful<gpui::Div>,
        at: (usize, usize),
        text: String,
        reach: Pixels,
        placement: Placement,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let delay = self.configured_tooltip_delay();
        let bounds = Rc::new(Cell::new(Bounds::<Pixels>::default()));
        let drawn = bounds.clone();
        row.on_prepaint(move |mut bounds, _, _| {
            bounds.size.width += reach;
            drawn.set(bounds)
        })
        .on_hover(cx.listener(move |app, hovered: &bool, window, cx| {
            app.set_native_sidebar_menu_hovered_row(at, *hovered, cx);
            if *hovered {
                app.show_native_sidebar_menu_row_hint(
                    at,
                    bounds.get(),
                    text.clone(),
                    placement,
                    delay,
                    window,
                    cx,
                );
            } else {
                app.leave_native_sidebar_menu_row_hint(at, window, cx);
            }
        }))
    }

    /// The pointer came to the row `at` or left it, which shows or hides its hotkey.
    pub(super) fn set_native_sidebar_menu_hovered_row(
        &mut self,
        at: (usize, usize),
        hovered: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(menu) = self.native_sidebar.menu.as_mut() else {
            return;
        };
        if hovered {
            menu.hovered = Some(at);
        } else if menu.hovered == Some(at) {
            menu.hovered = None;
        }
        cx.notify();
    }

    fn show_native_sidebar_menu_row_hint(
        &mut self,
        at: (usize, usize),
        bounds: Bounds<Pixels>,
        text: String,
        placement: Placement,
        delay: std::time::Duration,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        self.set_native_sidebar_menu_info_hover(true, window, cx);
        let Some(menu) = self.native_sidebar.menu.as_mut() else {
            return;
        };
        menu.hinted = Some(at);
        let Some(overlay) = Root::tooltip_overlay(window, cx) else {
            return;
        };
        let request = gpui_base::TooltipRequest::new(bounds, move |window, cx| {
            crate::app::screenshot_mode::tooltip(text.clone()).build(window, cx)
        })
        .managed_placement(placement.into())
        .with_show_delay(delay);
        overlay.update(cx, |overlay, cx| overlay.request_show(request, window, cx));
    }

    /// The pointer left the row. The next row's hint may be up already, which this leaves alone.
    pub(super) fn leave_native_sidebar_menu_row_hint(
        &mut self,
        at: (usize, usize),
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(menu) = self.native_sidebar.menu.as_mut() else {
            Root::hide_tooltip(window, cx);
            return;
        };
        if menu.hinted == Some(at) {
            menu.hinted = None;
            Root::hide_tooltip(window, cx);
            self.set_native_sidebar_menu_info_hover(false, window, cx);
        }
    }
}
