//! How long an Undo can still be pressed, and the bar that shows it.
//!
//! CDXC:AppModal 2026-12-30 DECISION:
//! User, of the toast with Undo: "let's please show the timer here on this toast that has undo", then of the ring that stood there first: "remove the circle around the undo. Make it just a bar at the bottom, and only show the undo icon button if I hover over". On the Live page "Sidebar Undo toast: a bar instead of the circle" they picked the bar for every Undo that runs out, also in both Catch ups and on the phone. With the pointer on the toasts the countdown stops and goes on from the same second when it leaves (picked before, as "pause"); it stops on every toast then, as none leaves (window/toast/stay.rs). What goes out or becomes final at the end never waits for the pointer, so its bar keeps running (`UndoClock::on_time`). Unsend keeps its ring with seconds (native_chat/unsend.rs).
//!
//! SEE-ALSO: apps/mobile/app/src/components/common/CountdownBar.tsx draws the same bar on the phone.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyElement, Bounds, ContentMask, Hsla, IntoElement, ParentElement as _, Pixels, Styled as _,
    canvas, div, fill, point, px, size,
};
use web_time::Instant;

use crate::app::helpers::ThrottledAnimationExt as _;

const COUNTDOWN_BAR_HEIGHT: f32 = 2.0;

/// The time an Undo has left. Its clones are one clock, so the toast's bar, what closes the toast
/// and Cmd+Z all go by the same time, also when the pointer stops it.
#[derive(Clone, Default)]
pub(crate) struct UndoClock {
    on_time: bool,
    time: Rc<Cell<Time>>,
}

#[derive(Clone, Copy, Default)]
struct Time {
    total: Duration,
    left: Duration,
    /// Since when `left` runs down; `None` while it stands still.
    since: Option<Instant>,
}

impl UndoClock {
    /// The clock of an Undo that is too late once the time is over, whatever the pointer does.
    pub(crate) fn on_time() -> Self {
        Self {
            on_time: true,
            ..Self::default()
        }
    }

    /// One that is on its way already, for a notice that is drawn from what its owner knows.
    pub(crate) fn running(total: Duration, left: Duration) -> Self {
        let clock = Self::on_time();
        clock.time.set(Time {
            total: total.max(left),
            left,
            since: Some(Instant::now()),
        });
        clock
    }

    pub(crate) fn start(&self, total: Duration) {
        self.time.set(Time {
            total,
            left: total,
            since: Some(Instant::now()),
        });
    }

    pub(crate) fn left(&self) -> Duration {
        let time = self.time.get();
        let gone = time.since.map_or(Duration::ZERO, |since| since.elapsed());
        time.left.saturating_sub(gone)
    }

    /// Whether it is too late now, for an Undo that ends on time.
    pub(crate) fn is_over(&self) -> bool {
        self.on_time && !self.time.get().total.is_zero() && self.left().is_zero()
    }

    /// Whether it runs on under the pointer.
    pub(crate) fn runs_on(&self) -> bool {
        self.on_time && !self.is_over()
    }

    /// Stops it while the pointer is on its toast, unless it ends on time.
    pub(crate) fn hold(&self, held: bool) {
        let time = self.time.get();
        if self.on_time || time.total.is_zero() || held == time.since.is_none() {
            return;
        }
        self.time.set(Time {
            left: self.left(),
            since: (!held).then(Instant::now),
            ..time
        });
    }

    /// What is left of it, from 1 down to 0.
    fn share(&self) -> f32 {
        let total = self.time.get().total.as_secs_f32().max(0.001);
        let left = self.left().as_secs_f32();
        let left = if crate::app::helpers::gpui_macos_reduce_motion_enabled() {
            left.ceil()
        } else {
            left
        };
        (left / total).clamp(0.0, 1.0)
    }

    /// The bar along the bottom edge of its parent, which is `relative`. `radius` is the
    /// parent's rounding inside its border.
    pub(crate) fn bar(&self, radius: Pixels, ink: Hsla) -> AnyElement {
        let clock = self.clone();
        let bar = div().absolute().inset_0();
        let draw = move |bar: gpui::Div| bar.child(countdown_bar(clock.share(), radius, ink));
        if self.time.get().since.is_none() {
            // Nothing to redraw until the pointer leaves, which draws the toast anew.
            return draw(bar).into_any_element();
        }
        bar.with_throttled_animation("undo-countdown", Duration::from_secs(1), move |bar, _| {
            draw(bar)
        })
        .counting_down(self.left())
        .into_any_element()
    }
}

/// `share` of the line along the bottom of its parent, over its whole track. Both are the bottom of
/// the parent's own rounded shape, so the corners stay round.
fn countdown_bar(share: f32, radius: Pixels, ink: Hsla) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            for (share, color) in [(1.0, ink.opacity(0.07)), (share, ink.opacity(0.5))] {
                let line = Bounds {
                    origin: point(bounds.left(), bounds.bottom() - px(COUNTDOWN_BAR_HEIGHT)),
                    size: size(bounds.size.width * share, px(COUNTDOWN_BAR_HEIGHT)),
                };
                window.with_content_mask(Some(ContentMask { bounds: line }), |window| {
                    window.paint_quad(fill(bounds, color).corner_radii(radius));
                });
            }
        },
    )
    .size_full()
}
