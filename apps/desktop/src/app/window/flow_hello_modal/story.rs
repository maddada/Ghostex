//! What the picture shows at each moment, as plain numbers: Classic with one chat and its tabs, the
//! tabs growing into panes side by side, the strip moving along, and a chat clicked in the sidebar
//! taking a place. picture.rs draws it. Everything moves on a spring like Flow's own
//! (`ghostex_islands_core::spring::GEOM`), slowed down so it can be followed.

use ghostex_islands_core::spring::{GEOM, Params, Spring};

/// Seconds: one telling, and the fade back to its first moment.
pub(super) const LENGTH: f32 = 12.4;
/// It is told this often, then rests on the end, so a window left open draws nothing more.
pub(super) const ROUNDS: u32 = 3;

const SLOW: Params = Params {
    response: 0.78,
    damping: GEOM.damping,
};

/// Moments, in seconds.
const TAB_CLICK: f32 = 1.9;
pub(super) const OPENS_OUT: f32 = 3.3;
const SLIDES: f32 = 5.9;
const ROW_CLICK: f32 = 8.7;
const FADES: f32 = LENGTH - 0.45;
const BACK: f32 = 0.35;
/// How long before a click its pointer sets off, and how long after it the pointer stays.
const REACH: f32 = 1.0;
const LINGER: f32 = 0.55;

/// The stretches in which something moves; between them no frame is drawn.
const MOVES: [(f32, f32); 5] = [
    (0.0, BACK),
    (TAB_CLICK - REACH, TAB_CLICK + LINGER + 0.3),
    (OPENS_OUT, OPENS_OUT + 1.3),
    (SLIDES, SLIDES + 1.3),
    (ROW_CLICK - REACH, ROW_CLICK + LINGER + 0.8),
];

/// What the line under the picture says: the window's name, and the sentence.
pub(super) const LINES: [(&str, &str); 4] = [
    (
        "Classic",
        "One chat at a time, the others wait behind tabs.",
    ),
    ("Flow", "The same chats, side by side."),
    ("Flow", "Swipe or scroll sideways to get to the next one."),
    (
        "Flow",
        "Click a chat in the sidebar and it takes this place.",
    ),
];

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Goal {
    /// The second tab in Classic.
    Tab,
    /// The last chat's row in the sidebar.
    Row,
}

#[derive(Clone, Copy)]
pub(super) struct Pointer {
    pub goal: Goal,
    /// How far it came, 0 to 1.
    pub near: f32,
    pub opacity: f32,
    /// The ring of its click, 0 to 1; none outside it.
    pub click: Option<f32>,
}

pub(super) struct Moment {
    /// How far Classic's second chat has replaced the first.
    pub switched: f32,
    /// 0 is Classic, 1 is Flow.
    pub flow: f32,
    /// How far the strip has moved along, 0 to 1.
    pub along: f32,
    /// How far the clicked chat has taken the place.
    pub taken: f32,
    pub pointer: Option<Pointer>,
    pub line: usize,
    pub line_opacity: f32,
    /// Of the whole picture, at the seam of two tellings.
    pub opacity: f32,
}

/// How far something is that set off at `start`, 0 to 1 (a hair over it on the way).
pub(super) fn sprung(t: f32, start: f32) -> f32 {
    if t <= start {
        return 0.0;
    }
    let mut spring = Spring::unit(0.0, SLOW);
    spring.to(1.0);
    spring.step(t - start);
    spring.value
}

pub(super) fn ramp(t: f32, start: f32, length: f32) -> f32 {
    ((t - start) / length).clamp(0.0, 1.0)
}

fn smooth(x: f32) -> f32 {
    x * x * (3.0 - 2.0 * x)
}

fn pointer(t: f32, goal: Goal, click: f32) -> Option<Pointer> {
    let since = t - (click - REACH);
    if !(0.0..=REACH + LINGER + 0.3).contains(&since) {
        return None;
    }
    let ring = t - click;
    Some(Pointer {
        goal,
        near: smooth(ramp(t, click - REACH, REACH - 0.15)),
        opacity: ramp(t, click - REACH, 0.2) * (1.0 - ramp(t, click + LINGER, 0.3)),
        click: (0.0..=0.5).contains(&ring).then_some(ring / 0.5),
    })
}

/// The moment `t` seconds in.
pub(super) fn at(t: f32) -> Moment {
    let turns = [0.0, OPENS_OUT, SLIDES, ROW_CLICK - REACH];
    let line = turns.iter().rposition(|turn| t >= *turn).unwrap_or(0);
    let line_opacity = match line {
        0 => 1.0,
        line => ramp(t, turns[line], 0.3),
    };
    Moment {
        switched: ramp(t, TAB_CLICK + 0.05, 0.16),
        flow: sprung(t, OPENS_OUT),
        along: sprung(t, SLIDES),
        taken: ramp(t, ROW_CLICK + 0.05, 0.3),
        pointer: pointer(t, Goal::Tab, TAB_CLICK).or_else(|| pointer(t, Goal::Row, ROW_CLICK)),
        line,
        line_opacity,
        opacity: ramp(t, 0.0, BACK).min(1.0 - ramp(t, FADES, LENGTH - FADES)),
    }
}

/// Where the last telling rests, and all of the picture there is under Reduce Motion: the chats
/// side by side.
pub(super) fn still() -> Moment {
    Moment {
        line: 1,
        line_opacity: 1.0,
        opacity: 1.0,
        ..at(FADES - 0.1)
    }
}

/// The moment after `played` seconds, and how long nothing changes after it: `Some(0.0)` while
/// something moves, `None` once it rests for good.
pub(super) fn playing(played: f32) -> (Moment, Option<f32>) {
    let end = LENGTH * ROUNDS as f32 - (LENGTH - FADES);
    if played >= end {
        return (still(), None);
    }
    let t = played % LENGTH;
    let mut moves = MOVES.iter().copied().chain([(FADES, LENGTH)]);
    let wait = match moves.find(|(_, stop)| t < *stop) {
        Some((start, _)) => (start - t).max(0.0),
        None => 0.0,
    };
    (at(t), Some(wait.min(end - played)))
}
