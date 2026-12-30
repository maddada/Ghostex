//! How long an Undo can still be pressed, and the ring that shows it.
//!
//! CDXC:AppModal 2026-12-30 DECISION:
//! User, of the toast with Undo: "let's please show the timer here on this toast that has undo". Picked on the Live page "Undo toast countdown timer": the ring with seconds that Unsend shows beside a waiting message, on every Undo that runs out, and with the pointer on the toast the countdown stops and goes on from the same second when it leaves. What goes out or becomes final at the end never waits for the pointer, so its ring keeps running (`UndoClock::on_time`).
//!
//! SEE-ALSO: apps/mobile/app/src/components/common/CountdownRing.tsx draws the same ring on the phone.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyElement, Hsla, IntoElement as _, ParentElement as _, PathBuilder, Styled as _, canvas, div,
    point, px,
};
use web_time::Instant;

use crate::app::helpers::ThrottledAnimationExt as _;

pub(crate) const COUNTDOWN_RING_SIZE: f32 = 20.0;

/// The time an Undo has left. Its clones are one clock, so the toast's ring, what closes the toast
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

    /// What of the ring is left, and the seconds in it.
    fn reading(&self) -> (f32, u64) {
        let total = self.time.get().total.as_secs_f32().max(0.001);
        let left = self.left().as_secs_f32();
        let seconds = left.ceil().max(1.0);
        let share = if crate::app::helpers::gpui_macos_reduce_motion_enabled() {
            seconds / total
        } else {
            left / total
        };
        (share.clamp(0.0, 1.0), seconds as u64)
    }

    /// The ring with the seconds in it, for beside the word Undo.
    pub(crate) fn ring(&self, track: Hsla, color: Hsla) -> AnyElement {
        self.draw(track, color, true)
    }

    /// The ring alone, around an Undo that is an icon: it fills its parent.
    pub(crate) fn ring_around(&self, track: Hsla, color: Hsla) -> AnyElement {
        self.draw(track, color, false)
    }

    fn draw(&self, track: Hsla, color: Hsla, seconds: bool) -> AnyElement {
        let clock = self.clone();
        let ring = div()
            .flex_shrink_0()
            .size(px(COUNTDOWN_RING_SIZE))
            .flex()
            .items_center()
            .justify_center();
        let ring = if seconds {
            ring.relative()
                .text_size(px(11.0))
                .line_height(px(12.0))
                .font_weight(gpui::FontWeight::NORMAL)
                .text_color(color)
        } else {
            ring.absolute().top_0().left_0()
        };
        let draw = move |ring: gpui::Div| {
            let (share, left) = clock.reading();
            let ring = ring.child(countdown_arc(share, 1.5, track, color));
            if seconds {
                ring.child(left.to_string())
            } else {
                ring
            }
        };
        if self.time.get().since.is_none() {
            // Nothing to redraw until the pointer leaves, which draws the toast anew.
            return draw(ring).into_any_element();
        }
        ring.with_throttled_animation("undo-countdown", Duration::from_secs(1), move |ring, _| {
            draw(ring)
        })
        .counting_down(self.left())
        .into_any_element()
    }
}

/// A ring that empties clockwise from the top, `share` of it left, over its whole parent.
pub(crate) fn countdown_arc(share: f32, stroke: f32, track: Hsla, color: Hsla) -> AnyElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let radius = (bounds.size.width.as_f32() - stroke) / 2.0;
            let center = bounds.center();
            let mut arc = |share: f32, color: Hsla| {
                // Several arcs: one arc cannot say a whole turn.
                let at = |turn: f32| {
                    let angle = (turn - 0.25) * std::f32::consts::TAU;
                    point(
                        center.x + px(radius * angle.cos()),
                        center.y + px(radius * angle.sin()),
                    )
                };
                let mut path = PathBuilder::stroke(px(stroke));
                let from = 1.0 - share;
                path.move_to(at(from));
                let mut next = from;
                while next < 1.0 {
                    next = (next + 0.45).min(1.0);
                    path.arc_to(
                        point(px(radius), px(radius)),
                        px(0.0),
                        false,
                        true,
                        at(next),
                    );
                }
                if let Ok(path) = path.build() {
                    window.paint_path(path, color);
                }
            };
            arc(1.0, track);
            if share > 0.01 {
                arc(share, color);
            }
        },
    )
    .absolute()
    .inset_0()
    .size_full()
    .into_any_element()
}
