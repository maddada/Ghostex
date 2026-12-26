//! The Broadcasting pill: shown in the work area header while Broadcast mode is on. A click opens
//! its menu (titlebar/broadcast_menu.rs), or turns Broadcast mode off when it doesn't turn on by
//! itself.
//!
//! CDXC:ScreenshotMode 2026-12-16 WHY: the plan moved the indicator from the amber chip at the
//! sidebar's foot to the header, so it still shows with the sidebar collapsed (Broadcast mode's
//! 2026-11-20 rule: "clearly shown as on so it is not left on by mistake"). It is never masked.
//! Its tooltip lists what Broadcast mode hides and what it cannot (OrcDev's "Ship order" had the
//! pill say terminals weren't masked while Phase 1 shipped alone; they are now).

use std::cell::Cell;

use gpui::{
    AnyElement, Bounds, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _,
    Pixels, StatefulInteractiveElement as _, Styled as _, div, px,
};
use gpui_component::ElementExt as _;
use gpui_component::h_flex;
use gpui_component::tooltip::ManagedTooltipExt as _;

use crate::app::core::*;
use crate::app::helpers::titlebar::tooltips_and_popup_geometry::*;
use crate::app::window::titlebar_panels::*;
use crate::prelude::*;

/// What the pill's tooltip says.
const TOOLTIP: &str = "Broadcast mode is on: emails, keys, IPs, hosts, account names and your home folder are hidden, and web pages stay covered until you allow them. Pictures and other apps still show. Click to turn it off.";

thread_local! {
    /// Where the pill was last painted, for its menu to hang from.
    static ANCHOR: Cell<Option<Bounds<Pixels>>> = const { Cell::new(None) };
}

impl GhostexGpuiApp {
    pub(super) fn render_workarea_header_broadcast_pill(
        &self,
        compact: bool,
        cx: &mut gpui::Context<Self>,
    ) -> Option<AnyElement> {
        if !crate::app::screenshot_mode::screenshot_mode_on() {
            return None;
        }
        // Red, as a live "on air" light reads, so it is never mistaken for a quiet label.
        let tone: gpui::Hsla = gpui::rgb(0xef4444).into();
        let open = self.titlebar_popup_menu_open(GpuiTitlebarPopupKind::Broadcast);
        let pill = h_flex()
            .id("ghostex-gpui-workarea-broadcast-pill")
            .role(gpui::Role::Button)
            .aria_label(ghostex_i18n::tr("Broadcast mode is on. Turn it off"))
            .flex_shrink_0()
            .gap(px(5.0))
            .h(px(22.0))
            .px(px(8.0))
            .mr(px(6.0))
            .rounded_full()
            .border_1()
            .border_color(tone.opacity(0.5))
            .bg(tone.opacity(if open { 0.3 } else { 0.14 }))
            .hover(move |pill| pill.bg(tone.opacity(0.22)))
            .active(move |pill| pill.bg(tone.opacity(0.3)))
            .cursor_pointer()
            .text_size(px(12.0))
            .text_color(tone)
            .child(titlebar_svg_icon("titlebar/broadcast.svg", 13.0, tone))
            .when_some(
                (!compact).then(|| ghostex_i18n::tr("Broadcasting")),
                |pill, label| pill.child(label),
            )
            // The open menu says what a click does, so the tooltip doesn't cover it.
            .when(!open, |pill| {
                pill.managed_tooltip(|window, cx| {
                    crate::app::native_sidebar::tooltips::sidebar_style_tooltip(
                        ghostex_i18n::tr(TOOLTIP).to_string(),
                        window,
                        cx,
                    )
                })
            })
            .on_prepaint(|bounds, _, _| ANCHOR.with(|anchor| anchor.set(Some(bounds))))
            // On the press, as the header's other menus open, so a press on the pill closes an open
            // menu instead of reopening it.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|app, _, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    app.press_broadcast_pill(window, cx);
                }),
            )
            .on_a11y_action(gpui::AccessibleAction::Click, {
                let app = cx.entity().downgrade();
                move |_, window, cx| {
                    let _ = app.update(cx, |app, cx| app.press_broadcast_pill(window, cx));
                }
            });
        Some(div().flex_shrink_0().child(pill).into_any_element())
    }

    fn press_broadcast_pill(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) {
        if !crate::app::screenshot_mode::auto_on_enabled() {
            self.set_screenshot_mode(false, "header:broadcastPill", cx);
            return;
        }
        let open = self.titlebar_popup_menu_open(GpuiTitlebarPopupKind::Broadcast);
        self.set_gpui_titlebar_popup_open(
            GpuiTitlebarPopupKind::Broadcast,
            !open,
            ANCHOR.with(Cell::get),
            window,
            cx,
        );
    }
}
