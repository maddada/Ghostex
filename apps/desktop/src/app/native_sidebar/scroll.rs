use crate::{GhostexGpuiApp, app::helpers::*};
use gpui::{
    AnyElement, Bounds, IntoElement, MouseButton, MouseMoveEvent, Pixels, PlatformInput, Point,
    Styled, Window, canvas, px,
};
use web_time::Instant;

/// The project header pinned at the top of the list (sticky.rs).
const PINNED_HEIGHT: f32 = 30.0;

pub(crate) struct SidebarScrollAnimation {
    from: Point<Pixels>,
    to: Point<Pixels>,
    started: Instant,
    /// The row to flash once it is there.
    flashes: Option<String>,
}

impl GhostexGpuiApp {
    /// The pointer moved while something is dragged: held at the list's upper or lower edge, it
    /// scrolls the list. Noted here rather than read while the sidebar is laid out, which would
    /// have the engine build the whole sidebar again at every move (hint_rows.rs).
    pub(crate) fn note_drag_over_native_sidebar(
        &mut self,
        pointer: Point<Pixels>,
        cx: &mut gpui::Context<Self>,
    ) {
        let bounds = self.native_sidebar.scroll.bounds();
        let edge = px(30.0);
        let step = if !bounds.contains(&pointer) {
            px(0.0)
        } else if pointer.y < bounds.top() + edge {
            px(6.0)
        } else if pointer.y > bounds.bottom() - edge {
            px(-6.0)
        } else {
            px(0.0)
        };
        if std::mem::replace(&mut self.native_sidebar.drag_edge_step, step) != step {
            self.notify_native_sidebar(cx);
        }
    }

    /// Called as the sidebar is painted, by the window that shows it.
    ///
    /// CDXC:Sidebar 2026-12-28 WHY:
    /// What the computers sent during a drag shows when the pointer rests (gx_store/drag_rest.rs), which is just before the user lets go. Rows can move then, and the line stayed with the row that had been under the pointer while the release took the one that is there now. The pointer is sent where it already is, over the rows just painted, so the line and the release agree.
    pub(crate) fn aim_native_sidebar_drag_again(&mut self, window: &mut Window) {
        if !std::mem::take(&mut self.native_sidebar.drag_aims_again) {
            return;
        }
        window.on_next_frame(|window, cx| {
            if cx.has_active_drag() {
                let still = MouseMoveEvent {
                    position: window.mouse_position(),
                    pressed_button: Some(MouseButton::Left),
                    modifiers: window.modifiers(),
                };
                window.dispatch_event(PlatformInput::MouseMove(still), cx);
            }
        });
    }

    pub(crate) fn update_native_sidebar_scroll(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        // CDXC:Sidebar 2026-10-01 WHY:
        // A drop target is chosen by the row under the pointer when the pointer moves, so a list that scrolls under a still pointer (the edge auto-scroll below, or the wheel) left the line on a row that had moved away, and a release over the gap then performed it. Any scroll during a drag drops the target until the pointer picks a row again.
        if cx.has_active_drag() {
            let offset = self.native_sidebar.scroll.offset();
            let last = self.native_sidebar.drag_scroll_offset.replace(offset);
            if last.is_some_and(|last| last != offset) {
                self.native_sidebar.drop_memo = None;
                self.set_native_sidebar_drop(None, cx);
            }
        } else {
            self.native_sidebar.drag_scroll_offset = None;
        }
        if cx.has_active_drag() {
            let scroll = &self.native_sidebar.scroll;
            let current = scroll.offset();
            let next = (current.y + self.native_sidebar.drag_edge_step)
                .max(-scroll.max_offset().y)
                .min(px(0.0));
            if self.native_sidebar.drag_edge_step != px(0.0) && next != current.y {
                scroll.set_offset(Point::new(current.x, next));
                window.request_animation_frame();
                self.notify_native_sidebar(cx);
            }
        } else {
            self.native_sidebar.drag_edge_step = px(0.0);
        }
        if let Some(offset) = self.native_sidebar.pending_scroll_offset.take() {
            self.native_sidebar.scroll.set_offset(offset);
            cx.notify();
            return;
        }
        if self.native_sidebar.opened.following() {
            self.native_sidebar.scroll_animation = None;
        }
        if let Some(animation) = &self.native_sidebar.scroll_animation {
            let t = (animation.started.elapsed().as_secs_f32() / 0.22).min(1.0);
            let eased = 1.0 - (1.0 - t).powi(3);
            self.native_sidebar
                .scroll
                .set_offset(animation.from + (animation.to - animation.from) * eased);
            if t >= 1.0 {
                if let Some(row) = animation.flashes.clone() {
                    self.native_sidebar.reveal_flash = Some((row, Instant::now()));
                }
                self.native_sidebar.scroll_animation = None;
            }
            window.request_animation_frame();
            cx.notify();
        }
    }

    /// Glides the list down by `by`, or up when it is negative; Reduce Motion jumps.
    pub(super) fn glide_native_sidebar_by(&mut self, by: Pixels, cx: &mut gpui::Context<Self>) {
        let sidebar = &mut self.native_sidebar;
        let from = sidebar.scroll.offset();
        let to = Point::new(from.x, (from.y - by).min(px(0.0)));
        if cx.reduce_motion() {
            sidebar.pending_scroll_offset = Some(to);
        } else {
            sidebar.scroll_animation = Some(SidebarScrollAnimation {
                from,
                to,
                started: Instant::now(),
                flashes: None,
            });
        }
        cx.notify();
    }

    /// The user's click or key opens or folds a row of the list, which scrolls to show what opens
    /// (opened_into_view.rs). `heading` says the row is pinned to the list's top itself, so it
    /// needs no room for the project header that is.
    pub(crate) fn note_native_sidebar_opening(&mut self, heading: bool) {
        let sidebar = &self.native_sidebar;
        let scale = sidebar.focus_stops.scale();
        let row = sidebar.focus_stops.pressed_row(sidebar.opened.pointer());
        let pinned = if heading { 0.0 } else { PINNED_HEIGHT * scale };
        sidebar.opened.pressed(&sidebar.scroll, row, pinned);
    }

    /// [`Self::reveal_native_session_bounds`] for the header of a lane, `row` being its lead or the
    /// lane's own group. It is in sight too while its copy is pinned at the top of the list.
    pub(super) fn reveal_lane_header(
        &mut self,
        row: &str,
        group_id: &str,
        bounds: Bounds<Pixels>,
        scale: f32,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let sidebar = &mut self.native_sidebar;
        let waits = sidebar.pending_reveal.as_ref();
        if sidebar.pending_scroll_offset.is_none()
            && waits.is_some_and(|request| request.follows && request.session_id == row)
        {
            let list = sidebar.scroll.bounds();
            let lane = sidebar.group_bounds.get(group_id);
            let is_pinned = bounds.top() < list.top()
                && lane.is_some_and(|lane| lane.bottom() >= list.top() + bounds.size.height);
            if is_pinned || bounds.top() >= list.top() && bounds.bottom() <= list.bottom() {
                sidebar.pending_reveal = None;
                return;
            }
        }
        self.reveal_native_session_bounds(row, bounds, scale, window, cx);
    }

    pub(crate) fn reveal_native_session_bounds(
        &mut self,
        session_id: &str,
        bounds: Bounds<Pixels>,
        scale: f32,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let request = self.native_sidebar.pending_reveal.as_ref();
        let Some(follows) = request
            .filter(|request| request.session_id == session_id)
            .filter(|_| self.native_sidebar.pending_scroll_offset.is_none())
            .map(|request| request.follows)
        else {
            return;
        };
        let viewport = self.native_sidebar.scroll.bounds();
        if follows && viewport.size.height <= px(0.0) {
            // The list has not been laid out yet, so where it would have to go is not known.
            window.request_animation_frame();
            return;
        }
        self.native_sidebar.pending_reveal = None;
        let pinned = px(PINNED_HEIGHT * scale);
        if follows
            && bounds.top() >= viewport.top() + pinned
            && bounds.bottom() <= viewport.bottom()
        {
            return;
        }
        let delta = reveal_delta(viewport, bounds, scale);
        if self.gx_store_selection_is_settling() {
            // A held previous or next session key reveals one row per key repeat. Following it is an instant scroll with no animation and no flash per row; the row the key is released on is revealed again once the selection settles (gx_store/session_walk.rs).
            if delta.abs() >= px(1.0) {
                let from = self.native_sidebar.scroll.offset();
                self.native_sidebar
                    .scroll
                    .set_offset(Point::new(from.x, (from.y - delta).min(px(0.0))));
                cx.notify();
            }
            return;
        }
        let flashes = (!follows).then(|| session_id.to_owned());
        if delta.abs() < px(1.0) {
            if let Some(row) = flashes {
                self.native_sidebar.reveal_flash = Some((row, Instant::now()));
            }
        } else {
            let from = self.native_sidebar.scroll.offset();
            self.native_sidebar.scroll_animation = Some(SidebarScrollAnimation {
                from,
                to: Point::new(from.x, (from.y - delta).min(px(0.0))),
                started: Instant::now(),
                flashes,
            });
        }
        window.request_animation_frame();
        cx.notify();
    }
}

/// How far the list must scroll so `bounds` sits inside `viewport`, clear of a pinned project
/// header at its top and with some room around it; zero when it already does.
pub(crate) fn reveal_delta(viewport: Bounds<Pixels>, bounds: Bounds<Pixels>, scale: f32) -> Pixels {
    let pinned_height = px(PINNED_HEIGHT * scale);
    let padding = px(50.0 * scale)
        .min(((viewport.size.height - pinned_height - bounds.size.height) / 2.0).max(px(0.0)));
    let top = viewport.top() + pinned_height + padding;
    let bottom = viewport.bottom() - padding;
    if bounds.top() < top {
        bounds.top() - top
    } else if bounds.bottom() > bottom {
        bounds.bottom() - bottom
    } else {
        px(0.0)
    }
}

pub(crate) fn reveal_flash(start: Instant, scale: f32) -> AnyElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            paint_flash_ring(
                bounds,
                start,
                px(5.0 * scale),
                chrome_color(0xffffff, 0x93c5fd).into(),
                scale,
                window,
            );
        },
    )
    .absolute()
    .inset_0()
    .into_any_element()
}

/// How long a reveal's outline lasts: two pulses.
pub(crate) const FLASH_SECONDS: f32 = 1.1;

/// The reveal's outline around `bounds`, two pulses over [`FLASH_SECONDS`] from `start`, asking for
/// the next frame while it lasts. The chat's Session details panel flashes its Background tasks
/// card with it too.
pub(crate) fn paint_flash_ring(
    bounds: Bounds<Pixels>,
    start: Instant,
    radius: Pixels,
    color: gpui::Hsla,
    scale: f32,
    window: &mut Window,
) {
    let elapsed = start.elapsed().as_secs_f32();
    if elapsed >= FLASH_SECONDS {
        return;
    }
    let phase = (elapsed % 0.55) / 0.55;
    let opacity = if phase < 0.2 {
        phase / 0.2
    } else if phase <= 0.55 {
        1.0
    } else {
        (1.0 - phase) / 0.45
    };
    window.paint_quad(gpui::quad(
        bounds,
        radius,
        gpui::rgba(0x00000000),
        px(2.0 * scale),
        color.opacity(opacity),
        gpui::BorderStyle::Solid,
    ));
    window.request_animation_frame();
}
