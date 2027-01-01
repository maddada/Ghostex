use super::model::NativeSidebarRevealRequest;
use super::state::NativeSidebarState;
use crate::app::consts::SIDEBAR_LIST_BOTTOM_FADE_HEIGHT;
use crate::{GhostexGpuiApp, app::helpers::*};
use ghostex_islands_core::spring::Spring;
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
    /// It goes along with Ghostex Flow's strip instead of in a time of its own.
    along: Option<Along>,
}

/// The list's way beside the strip's.
struct Along {
    offset: Spring,
    /// How much faster than real time the strip runs.
    pace: f32,
    drawn: Instant,
}

impl Along {
    /// Where the list is now, which was last seen `at`. `None` when something else moved it since:
    /// the user has its scrollbar.
    fn step(&mut self, at: Pixels, now: Instant) -> Option<Pixels> {
        if (at.as_f32() - self.offset.value).abs() > 1.0 {
            return None;
        }
        let passed = now.duration_since(self.drawn).as_secs_f32();
        self.drawn = now;
        self.offset.step(passed * self.pace);
        Some(px(self.offset.value))
    }
}

impl NativeSidebarState {
    /// The user takes the list somewhere, so it no longer goes along with the strip.
    pub(super) fn stop_going_along(&mut self) {
        self.scroll_animation.take_if(|it| it.along.is_some());
        self.pending_reveal.take_if(|request| request.follows);
    }

    /// The list's offset once it has come to rest.
    fn rests_at(&self) -> Pixels {
        let animation = self.scroll_animation.as_ref();
        animation.map_or_else(|| self.scroll.offset().y, |it| it.to.y)
    }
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
        if cx.has_active_drag() {
            self.native_sidebar.stop_going_along();
        }
        let sidebar = &mut self.native_sidebar;
        let animation = sidebar.scroll_animation.as_mut();
        if let Some(along) = animation.and_then(|animation| animation.along.as_mut()) {
            let at = sidebar.scroll.offset();
            let next = along.step(at.y, Instant::now());
            let there = along.offset.settled();
            if let Some(y) = next {
                sidebar.scroll.set_offset(Point::new(at.x, y));
                // The rows of this picture were laid out before that. Only the sidebar is drawn
                // again: the strip moves at the same time.
                window.request_animation_frame();
            }
            if there || next.is_none() {
                sidebar.scroll_animation = None;
            }
            return;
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
                along: None,
            });
        }
        cx.notify();
    }

    /// The user's click or key opens or folds a row of the list, which scrolls to show what opens
    /// (opened_into_view.rs). `heading` says the row is pinned to the list's top itself, so it
    /// needs no room for the project header that is.
    pub(crate) fn note_native_sidebar_opening(&mut self, heading: bool) {
        self.native_sidebar.stop_going_along();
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
            // Where the list is on its way to.
            let to_come = sidebar.rests_at() - sidebar.scroll.offset().y;
            let (top, bottom) = (bounds.top() + to_come, bounds.bottom() + to_come);
            let is_pinned = top < list.top()
                && lane
                    .is_some_and(|lane| lane.bottom() + to_come >= list.top() + bounds.size.height);
            if is_pinned || top >= list.top() && bottom <= list.bottom() {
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
        if follows {
            #[cfg(not(ghostex_web))]
            self.go_along_to(bounds, scale, window, cx);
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
        if delta.abs() < px(1.0) {
            self.native_sidebar.reveal_flash = Some((session_id.to_owned(), Instant::now()));
        } else {
            let from = self.native_sidebar.scroll.offset();
            self.native_sidebar.scroll_animation = Some(SidebarScrollAnimation {
                from,
                to: Point::new(from.x, (from.y - delta).min(px(0.0))),
                started: Instant::now(),
                flashes: Some(session_id.to_owned()),
                along: None,
            });
        }
        window.request_animation_frame();
        cx.notify();
    }

    /// The user went to `row` in Ghostex Flow (islands/open_rows.rs), and the list goes along once
    /// it knows where that is. One that is being shown because they asked for it goes its own way.
    pub(crate) fn native_sidebar_goes_along(&mut self, row: String, cx: &mut gpui::Context<Self>) {
        let sidebar = &mut self.native_sidebar;
        let waits = sidebar.pending_reveal.as_ref();
        let shows = sidebar.scroll_animation.as_ref();
        if waits.is_some_and(|request| request.session_id == row)
            || shows.is_some_and(|animation| animation.flashes.as_ref() == Some(&row))
        {
            return;
        }
        sidebar.pending_reveal = Some(NativeSidebarRevealRequest {
            session_id: row,
            // Only reveal requests of the sidebar snapshot are numbered.
            request_id: 0,
            follows: true,
        });
        self.notify_native_sidebar(cx);
    }

    /// Takes the list to the row at `bounds` in step with the strip. Not while the user is busy in
    /// the sidebar: what they press or scroll there stays under the pointer.
    #[cfg(not(ghostex_web))]
    fn go_along_to(
        &mut self,
        bounds: Bounds<Pixels>,
        scale: f32,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        // Classic may have taken the strip's place meanwhile.
        if !self.islands_on() {
            return;
        }
        let (travel, pace) = self.islands_travel(cx);
        let sidebar = &mut self.native_sidebar;
        let pointed = sidebar.pointer_inside && !window.last_input_was_keyboard();
        if pointed || cx.has_active_drag() || super::session_hover::scroll_in_flight() {
            return;
        }
        let (from, rest) = (sidebar.scroll.offset(), sidebar.rests_at());
        let row = bounds + Point::new(px(0.0), rest - from.y);
        let end = sidebar.scroll.max_offset().y;
        let Some(y) = offset_with_row_in_sight(sidebar.scroll.bounds(), row, rest, end, scale)
        else {
            return;
        };
        let to = Point::new(from.x, y);
        let before = sidebar.scroll_animation.take();
        if let Some(travel) = travel {
            let mut offset = travel.in_step(from.y.as_f32(), y.as_f32());
            // Nothing slides in the strip, but the list may still be on its way to the last row.
            if travel.settled()
                && let Some(before) = before.and_then(|animation| animation.along)
            {
                offset.velocity = before.offset.velocity;
            }
            let now = Instant::now();
            sidebar.scroll_animation = Some(SidebarScrollAnimation {
                from,
                to,
                started: now,
                flashes: None,
                along: Some(Along {
                    offset,
                    pace,
                    drawn: now,
                }),
            });
        } else {
            sidebar.scroll.set_offset(to);
        }
        window.request_animation_frame();
    }
}

/// The offset at which a row of the list is well in sight, `row` being where it is with the list at
/// `offset`. `None` when it is there already, or as near as the list's ends let it come. The list
/// scrolls as far as `end`.
fn offset_with_row_in_sight(
    viewport: Bounds<Pixels>,
    row: Bounds<Pixels>,
    offset: Pixels,
    end: Pixels,
    scale: f32,
) -> Option<Pixels> {
    let top = viewport.top() + px(PINNED_HEIGHT * scale);
    if row.top() >= top
        && row.bottom() <= viewport.bottom() - px(SIDEBAR_LIST_BOTTOM_FADE_HEIGHT * scale)
    {
        return None;
    }
    let to = (offset - reveal_delta(viewport, row, scale))
        .max(-end)
        .min(px(0.0));
    ((to - offset).abs() >= px(1.0)).then_some(to)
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

#[cfg(test)]
mod tests {
    use super::*;
    use ghostex_islands_core::spring::TRAVEL;
    use std::time::Duration;

    /// A list 600 high from 100 down, and a row in it.
    fn in_sight(row_top: f32, offset: f32, end: f32) -> Option<f32> {
        let bounds = |top: f32, height: f32| {
            Bounds::new(
                Point::new(px(0.0), px(top)),
                gpui::size(px(240.0), px(height)),
            )
        };
        let (list, row) = (bounds(100.0, 600.0), bounds(row_top, 30.0));
        offset_with_row_in_sight(list, row, px(offset), px(end), 1.0).map(Pixels::as_f32)
    }

    #[test]
    fn the_list_moves_only_for_a_row_that_is_not_well_in_sight() {
        assert_eq!(in_sight(300.0, -200.0, 1000.0), None);
        // Under the pinned header, and in the fade at the lower end.
        assert_eq!(in_sight(110.0, -200.0, 1000.0), Some(-130.0));
        assert_eq!(in_sight(660.0, -200.0, 1000.0), Some(-240.0));
        // Out of sight on either side.
        assert_eq!(in_sight(-40.0, -500.0, 1000.0), Some(-280.0));
        assert_eq!(in_sight(900.0, -200.0, 1000.0), Some(-480.0));
    }

    #[test]
    fn the_list_goes_no_further_than_its_ends() {
        assert_eq!(in_sight(110.0, 0.0, 1000.0), None);
        assert_eq!(in_sight(660.0, -1000.0, 1000.0), None);
        assert_eq!(in_sight(900.0, -990.0, 1000.0), Some(-1000.0));
    }

    /// The strip on its way to the next lane, thrown by a swipe, and the list beside it.
    fn beside_a_swipe(now: Instant) -> (Spring, Along) {
        let mut lanes = Spring::unit(0.3, TRAVEL);
        lanes.to(1.0);
        lanes.velocity = 4.0;
        let offset = lanes.in_step(-100.0, -450.0);
        let along = Along {
            offset,
            pace: 1.0,
            drawn: now,
        };
        (lanes, along)
    }

    #[test]
    fn the_list_is_as_far_along_as_the_strip_at_any_time() {
        let start = Instant::now();
        let (mut lanes, mut along) = beside_a_swipe(start);
        let mut at = px(-100.0);
        for frame in 1..=12 {
            lanes.step(0.016);
            let now = start + Duration::from_millis(16 * frame);
            at = along.step(at, now).expect("nobody else moves the list");
            let of_strip = (lanes.value - 0.3) / 0.7;
            let of_list = (at.as_f32() + 100.0) / -350.0;
            assert!((of_strip - of_list).abs() < 0.01, "{of_strip} {of_list}");
        }
        let later = start + Duration::from_secs(3);
        assert_eq!(along.step(at, later), Some(px(-450.0)));
        assert!(along.offset.settled());
    }

    #[test]
    fn a_list_the_user_moves_stops_going_along() {
        let start = Instant::now();
        let (_, mut along) = beside_a_swipe(start);
        let now = start + Duration::from_millis(16);
        assert!(along.step(px(-100.0), now).is_some());
        assert_eq!(along.step(px(-20.0), now), None);
    }
}
