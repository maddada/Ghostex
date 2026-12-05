use crate::{GhostexGpuiApp, app::helpers::*};
use gpui::{AnyElement, Bounds, IntoElement, Pixels, Point, Styled, Window, canvas, px};
use web_time::Instant;

pub(crate) struct SidebarScrollAnimation {
    from: Point<Pixels>,
    to: Point<Pixels>,
    started: Instant,
    session_id: String,
}

impl GhostexGpuiApp {
    pub(crate) fn update_native_sidebar_scroll(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        // CDXC:Sidebar 2026-10-01 WHY:
        // A drop target is chosen by the row under the pointer when the pointer moves, so a list that scrolls under a still pointer (the edge auto-scroll below, or the wheel) left the line on a row that had moved away, and a release over the gap then performed it. Any scroll during a drag drops the target until the pointer picks a row again.
        if cx.has_active_drag() {
            let offset = self.native_sidebar.scroll.offset();
            if self
                .native_sidebar
                .drag_scroll_offset
                .replace(offset)
                .is_some_and(|last| last != offset)
                && self.native_sidebar.drop_command.take().is_some()
            {
                self.native_sidebar.drop_memo = None;
                cx.notify();
            }
        } else {
            self.native_sidebar.drag_scroll_offset = None;
        }
        if cx.has_active_drag() {
            let bounds = self.native_sidebar.scroll.bounds();
            let pointer = window.mouse_position();
            if bounds.contains(&pointer) {
                let edge = px(30.0);
                let delta = if pointer.y < bounds.top() + edge {
                    px(6.0)
                } else if pointer.y > bounds.bottom() - edge {
                    px(-6.0)
                } else {
                    px(0.0)
                };
                if delta != px(0.0) {
                    let current = self.native_sidebar.scroll.offset();
                    self.native_sidebar
                        .scroll
                        .set_offset(Point::new(current.x, (current.y + delta).min(px(0.0))));
                    window.request_animation_frame();
                    cx.notify();
                }
            }
        }
        if let Some(offset) = self.native_sidebar.pending_scroll_offset.take() {
            self.native_sidebar.scroll.set_offset(offset);
            cx.notify();
            return;
        }
        if let Some(animation) = &self.native_sidebar.scroll_animation {
            let t = (animation.started.elapsed().as_secs_f32() / 0.22).min(1.0);
            let eased = 1.0 - (1.0 - t).powi(3);
            self.native_sidebar
                .scroll
                .set_offset(animation.from + (animation.to - animation.from) * eased);
            if t >= 1.0 {
                self.native_sidebar.reveal_flash =
                    Some((animation.session_id.clone(), Instant::now()));
                self.native_sidebar.scroll_animation = None;
            }
            window.request_animation_frame();
            cx.notify();
        }
    }

    pub(crate) fn reveal_native_session_bounds(
        &mut self,
        session_id: &str,
        bounds: Bounds<Pixels>,
        scale: f32,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.native_sidebar.pending_scroll_offset.is_some()
            || self
                .native_sidebar
                .pending_reveal
                .as_ref()
                .is_none_or(|request| request.session_id != session_id)
        {
            return;
        }
        self.native_sidebar.pending_reveal = None;
        let viewport = self.native_sidebar.scroll.bounds();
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
                session_id: session_id.to_owned(),
            });
        }
        window.request_animation_frame();
        cx.notify();
    }
}

/// How far the list must scroll so `bounds` sits inside `viewport`, clear of a pinned project
/// header at its top and with some room around it; zero when it already does.
pub(crate) fn reveal_delta(viewport: Bounds<Pixels>, bounds: Bounds<Pixels>, scale: f32) -> Pixels {
    let pinned_height = px(30.0 * scale);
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
