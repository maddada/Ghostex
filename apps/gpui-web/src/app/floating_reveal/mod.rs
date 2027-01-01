//! The hidden sidebar floating over the work area while the pointer rests on the window's left edge
//! or on the rail, drawn inside the page.
//!
//! CDXC:WebGpui 2026-12-08 WHY:
//! The desktop floats the hidden sidebar in a native pop-up window of its own (the desktop's
//! `floating_reveal/window.rs` and `host_desktop.rs`), which a page cannot open beside its canvas.
//! The page draws the same panel in place, with the desktop's Windows and Linux geometry: beside the
//! rail, from the work area header's bottom to the window's floor, the sidebar's width, rounded
//! `FLOATING_PANEL_CORNER_RADIUS`, sliding open over the motion speed Settings picks. The 10pt edge
//! strip right of the rail arms it at once and the rail after a 300ms rest, as on the desktop, and the
//! pointer leaving the panel slides it away after the desktop's 0.2s grace. The panel is drawn after
//! the work area, so it covers it; the sidebar's menus are drawn above it (`deferred`).
//!
//! CDXC:WebGpui 2026-12-25 DECISION:
//! User (pick-fixes page, "narrow"): "The sidebar closes by itself. In a narrow window you see only the chat. The sidebar button opens the sidebar over it, and it closes when you pick a chat." Below `DOCKED_SIDEBAR_MIN_WINDOW` the docked sidebar is left out of the layout, as the desktop does beside an open view (CDXC:Workarea 2026-12-10 in the desktop's sidebar_dispatch/sidebar_divider.rs); the user's own open or closed choice (`sidebar_collapsed`) stays as it is and counts again when the window widens. The sidebar button floats this same panel out and it stays, whatever the pointer does, until a chat or page is opened, the button or the dimmed chat beside it is pressed, or Escape.
//! SEE-ALSO: apps/desktop/src/app/floating_reveal/ (the desktop's panel), app/web_host/sidebar_rail.rs
//! (the rail's dwell), shell.rs (where the strip and the panel sit).

use std::time::Duration;

use gpui::{
    Animation, AnimationExt as _, AnyElement, Context, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};

use crate::GhostexGpuiApp;
use crate::app::consts::{SIDEBAR_DIVIDER_WIDTH, SIDEBAR_MIN_WIDTH};
use crate::app::helpers::{WORK_AREA_FRAME_BORDER, WORK_AREA_FRAME_MARGIN};

pub(crate) mod window;
#[allow(dead_code)]
pub(crate) mod model {
    include!(concat!(env!("OUT_DIR"), "/floating_reveal_model.rs"));
}

/// How long the pointer may stay off the panel before it slides away (the desktop hosts' 0.2s).
const DISMISS_DELAY: Duration = Duration::from_millis(200);
/// How long the pointer rests on the rail before the panel floats out (the desktop rail's dwell).
const RAIL_DWELL: Duration = Duration::from_millis(300);

/// Narrower than this the page leaves the docked sidebar out: beside it, the header's buttons and
/// the chat no longer fit.
const DOCKED_SIDEBAR_MIN_WINDOW: f32 = 900.0;
/// How much of the dimmed chat stays beside the sidebar in the narrowest windows, for a finger.
const NARROW_SIDEBAR_CLOSE_ROOM: f32 = 56.0;

/// The page's floating sidebar.
#[derive(Default)]
pub(crate) struct WebFloatingReveal {
    /// The panel is out.
    open: bool,
    /// The sidebar button opened it in a narrow window, so the pointer leaving does not close it.
    held: bool,
    /// Counts each open, so the slide animates once per open.
    opens: u64,
    /// Counts every pointer move between the panel, the strip and the rail, so a pending close or
    /// a rail dwell that the pointer has since overtaken does nothing.
    generation: u64,
    /// The pointer is over the panel.
    panel_hovered: bool,
    /// Which half of the rail has the pointer (`Some(true)`: the top), for the rail's dwell.
    rail_half: Option<bool>,
}

impl GhostexGpuiApp {
    /// Whether the hidden sidebar can float out: it is hidden.
    fn web_reveal_available(&self) -> bool {
        self.sidebar_layout_collapsed()
    }

    /// Leaves the docked sidebar out of a window too narrow for it, and puts it back when the
    /// window widens. Runs before each frame's layout.
    pub(crate) fn sync_web_narrow_window(&mut self, window_width: f32) {
        let narrow = window_width < DOCKED_SIDEBAR_MIN_WINDOW;
        if narrow != self.sidebar_hidden_for_narrow_window {
            self.sidebar_hidden_for_narrow_window = narrow;
            self.web_put_away_floating_sidebar();
        }
    }

    /// The work area card's inner width in a window this wide.
    pub(crate) fn web_work_area_width(&self, window_width: f32) -> f32 {
        let docked = !self.sidebar_layout_collapsed();
        let sidebar = if docked {
            self.sidebar_width + SIDEBAR_DIVIDER_WIDTH
        } else {
            0.0
        };
        let frame = self.work_area_frame_left_gutter(docked)
            + WORK_AREA_FRAME_MARGIN
            + 2.0 * WORK_AREA_FRAME_BORDER;
        (window_width - self.sidebar_rail_width() - sidebar - frame).max(0.0)
    }

    /// The sidebar button has the sidebar out over the chat of a narrow window.
    pub(crate) fn web_narrow_sidebar_open(&self) -> bool {
        self.sidebar_hidden_for_narrow_window && self.web_reveal.open && self.web_reveal.held
    }

    /// Whether the hidden sidebar is currently floating out over the work area.
    pub(crate) fn web_floating_reveal_open(&self) -> bool {
        self.web_reveal.open
    }

    /// The sidebar button in a narrow window. A panel the pointer floated out stays then.
    pub(crate) fn web_toggle_narrow_sidebar(&mut self, cx: &mut Context<Self>) {
        if self.web_narrow_sidebar_open() {
            self.web_close_floating_reveal(cx);
            return;
        }
        self.web_open_floating_reveal(cx);
        self.web_hold_narrow_sidebar();
        cx.notify();
    }

    /// Keeps a narrow window's sidebar out whatever the pointer does: a button opened it.
    pub(crate) fn web_hold_narrow_sidebar(&mut self) {
        self.web_reveal.held = self.sidebar_hidden_for_narrow_window && self.web_reveal.open;
    }

    /// Puts a narrow window's sidebar away for the chat or page that was just opened.
    pub(crate) fn web_put_away_narrow_sidebar(&mut self) {
        if self.sidebar_hidden_for_narrow_window {
            self.web_put_away_floating_sidebar();
        }
    }

    fn web_put_away_floating_sidebar(&mut self) {
        self.web_reveal.generation += 1;
        self.web_reveal.panel_hovered = false;
        self.web_reveal.held = false;
        self.web_reveal.open = false;
    }

    /// The hidden sidebar is floating over the work area. The links card's hover gate
    /// (native_sidebar/session_hover.rs) reads it.
    pub(crate) fn floating_sidebar_shown(&self) -> bool {
        self.web_reveal.open && self.web_reveal_available()
    }

    /// A browser page has no traffic lights, so no row keeps room for them.
    pub(crate) fn window_controls_reserved(&self) -> bool {
        false
    }

    /// A browser page has no traffic lights, so the rail's top slot keeps Toggle sidebar.
    pub(crate) fn window_lights_in_rail(&self) -> bool {
        false
    }

    /// The desktop's (floating_reveal/pin.rs): here a pin takes the panel away at once.
    pub(crate) fn floating_sidebar_drawn_docked(&self) -> bool {
        false
    }

    /// The panel runs from the header's bottom, as on Windows and Linux (full height is macOS only).
    pub(crate) fn floating_sidebar_full_height(&self) -> bool {
        false
    }

    /// A browser page has no traffic lights to show over the header.
    pub(crate) fn window_lights_over_header(&self) -> bool {
        false
    }

    /// The panel floats beside the rail, level with the work area card's left edge.
    pub(crate) fn floating_reveal_left_inset(&self) -> f32 {
        self.sidebar_rail_width()
    }

    /// The panel's top row shows no lights in a page.
    pub(crate) fn floating_sidebar_lights_row(&self) -> Option<(f32, f32)> {
        None
    }

    pub(crate) fn web_open_floating_reveal(&mut self, cx: &mut Context<Self>) {
        self.web_reveal.generation += 1;
        if self.web_reveal.open || !self.web_reveal_available() {
            return;
        }
        self.web_reveal.open = true;
        self.web_reveal.opens += 1;
        cx.notify();
    }

    /// Slides the panel away now.
    pub(crate) fn web_close_floating_reveal(&mut self, cx: &mut Context<Self>) {
        let was_open = self.web_reveal.open;
        self.web_put_away_floating_sidebar();
        if was_open {
            cx.notify();
        }
    }

    /// The pointer left the panel or the strip: the panel goes after the grace, unless the pointer
    /// came back or one of the sidebar's menus is open.
    fn web_leave_floating_reveal(&mut self, cx: &mut Context<Self>) {
        if !self.web_reveal.open || self.web_reveal.held {
            return;
        }
        self.web_reveal.generation += 1;
        let generation = self.web_reveal.generation;
        cx.spawn(async move |app, cx| {
            cx.background_executor().timer(DISMISS_DELAY).await;
            let _ = app.update(cx, |app, cx| {
                if app.web_reveal.generation == generation
                    && !app.web_reveal.panel_hovered
                    && !app.web_reveal.held
                    && app.native_sidebar.menu.is_none()
                {
                    app.web_close_floating_reveal(cx);
                }
            });
        })
        .detach();
    }

    /// The rail's hover (app/sidebar_rail/render.rs): resting on it for `RAIL_DWELL` floats the
    /// hidden sidebar out, from either half (a page has no folded sessions column for the bottom
    /// half to float).
    pub(crate) fn sidebar_rail_reveal_hover(
        &mut self,
        top_half: Option<bool>,
        cx: &mut Context<Self>,
    ) {
        if self.web_reveal.rail_half == top_half {
            return;
        }
        self.web_reveal.rail_half = top_half;
        let Some(half) = top_half else {
            // Off the rail: a panel it floated leaves as the pointer leaves it.
            if !self.web_reveal.panel_hovered {
                self.web_leave_floating_reveal(cx);
            }
            return;
        };
        if self.web_reveal.open {
            // Back on the rail from the panel: it stays.
            self.web_reveal.generation += 1;
            return;
        }
        if !self.web_reveal_available() || self.sidebar_rail_holds_reveal() {
            return;
        }
        self.web_reveal.generation += 1;
        let generation = self.web_reveal.generation;
        cx.spawn(async move |app, cx| {
            cx.background_executor().timer(RAIL_DWELL).await;
            let _ = app.update(cx, |app, cx| {
                if app.web_reveal.generation == generation && app.web_reveal.rail_half == Some(half)
                {
                    app.web_open_floating_reveal(cx);
                }
            });
        })
        .detach();
    }

    /// The 10pt strip right of the rail that floats the hidden sidebar out (the desktop's
    /// `render_floating_reveal_edge_strip`): transparent, over the work area card's left edge.
    pub(crate) fn render_web_floating_reveal_edge_strip(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.web_reveal_available() {
            return None;
        }
        Some(
            div()
                .id("ghostex-gpui-floating-reveal-edge")
                .absolute()
                .top_0()
                .left(px(self.sidebar_rail_width()))
                .w(px(model::FLOATING_REVEAL_EDGE_WIDTH))
                .h_full()
                .occlude()
                .on_mouse_move(cx.listener(|app, _: &gpui::MouseMoveEvent, _, cx| {
                    if app.sidebar_rail_holds_reveal() {
                        return;
                    }
                    app.web_open_floating_reveal(cx);
                }))
                .on_hover(cx.listener(|app, hovered: &bool, _, cx| {
                    if !*hovered && !app.web_reveal.panel_hovered {
                        app.web_leave_floating_reveal(cx);
                    }
                }))
                .into_any_element(),
        )
    }

    /// The dimmed work area behind a narrow window's sidebar: a press on it puts the sidebar away
    /// and reaches nothing underneath.
    pub(crate) fn render_web_narrow_sidebar_dim(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.web_narrow_sidebar_open() {
            return None;
        }
        Some(
            div()
                .id("ghostex-web-narrow-sidebar-dim")
                .absolute()
                .top_0()
                .bottom_0()
                .right_0()
                .left(px(self.sidebar_rail_width()))
                .bg(gpui::black().opacity(0.45))
                .occlude()
                .on_click(cx.listener(|app, _, _, cx| {
                    cx.stop_propagation();
                    app.web_close_floating_reveal(cx);
                }))
                .into_any_element(),
        )
    }

    /// The floating sidebar, while it is out.
    pub(crate) fn render_web_floating_reveal(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.web_reveal.open {
            return None;
        }
        if !self.web_reveal_available() {
            // Shown docked again, or the layout changed under it.
            self.web_put_away_floating_sidebar();
            return None;
        }
        let docked_width = self.sidebar_width;
        let room = window.viewport_size().width.as_f32()
            - self.floating_reveal_left_inset()
            - NARROW_SIDEBAR_CLOSE_ROOM;
        let width = docked_width.min(room.max(SIDEBAR_MIN_WIDTH));
        let top = crate::app::render::workarea_header::workarea_header_bottom_y();
        let radius = px(model::FLOATING_PANEL_CORNER_RADIUS);
        // The sidebar's rows read their width off the app; here it may be narrower than docked.
        self.sidebar_width = width;
        let sidebar = self.render_native_sidebar_in_reveal(window, cx);
        self.sidebar_width = docked_width;
        let panel = div()
            .id("ghostex-gpui-floating-reveal")
            .absolute()
            .left(px(self.floating_reveal_left_inset()))
            .top(px(top))
            .bottom_0()
            .w(px(width))
            .overflow_hidden()
            .rounded(radius)
            .occlude()
            .on_hover(cx.listener(|app, hovered: &bool, _, cx| {
                app.web_reveal.panel_hovered = *hovered;
                if *hovered {
                    app.web_reveal.generation += 1;
                } else {
                    app.web_leave_floating_reveal(cx);
                }
            }))
            .child(
                // The panels stay pinned to the panel's right edge while it grows, as the desktop
                // hosts pin them, so the sidebar slides in from the rail.
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right_0()
                    .w(px(width))
                    .bg(crate::app::helpers::window_shell_background())
                    .children(crate::app::helpers::window_art_backdrop(cx))
                    .child(div().size_full().child(sidebar)),
            );
        let duration = crate::app::panel_motion::panel_motion_duration();
        if duration.is_zero() || self.gpui_reduce_motion_enabled {
            return Some(panel.into_any_element());
        }
        Some(
            panel
                .with_animation(
                    ("ghostex-gpui-floating-reveal-slide", self.web_reveal.opens),
                    Animation::new(duration)
                        .with_easing(crate::app::panel_motion::panel_motion_eased),
                    move |panel, delta| panel.w(px((width * delta).max(1.0))),
                )
                .into_any_element(),
        )
    }
}
