//! What the picture shows at each moment, as plain numbers. It is told in steps, one way of getting
//! around in each: Classic's tabs growing into panes side by side (only for someone who comes from
//! Classic), then the swipes, a chat opened beside, one dragged out, and the New pane button.
//! scene.rs and gesture.rs draw it. Everything moves on a spring like Flow's own
//! (`ghostex_islands_core::spring::GEOM`), slowed down so it can be followed.

use ghostex_islands_core::spring::{GEOM, Params, Spring};

/// It is told this often, then rests, so a window left open draws nothing more.
const ROUNDS: u32 = 2;
/// The seam of two tellings: out at the end, in at the start.
const FADES: f32 = 0.45;
const BACK: f32 = 0.35;
/// The words of a step come in.
const WORDS: f32 = 0.3;

const SLOW: Params = Params {
    response: 0.78,
    damping: GEOM.damping,
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Step {
    /// One chat and its tabs.
    Classic,
    /// The same chats as panes.
    SideBySide,
    /// Two fingers sideways over the panes.
    Sideways,
    /// Two fingers up on a title bar, and down again.
    Projects,
    /// Option-click in the sidebar.
    Beside,
    /// A chat dragged out of the sidebar.
    DragOut,
    /// The New pane button, and a view picked in the empty pane it opens.
    NewPane,
    /// Two fingers sideways on the sidebar.
    Spaces,
}

/// Moments, in seconds since their step began.
const TAB_CLICK: f32 = 1.9;
const SWIPE: f32 = 1.5;
const SWIPE_BACK: f32 = 3.9;
const ROW_CLICK: f32 = 1.9;
const PICKED_UP: f32 = 1.5;
const AT_THE_GAP: f32 = 2.9;
const LET_GO: f32 = 3.5;
const BUTTON_CLICK: f32 = 1.7;
const CARD_PICK: f32 = 4.0;
/// How long fingers slide.
const SLIDE: f32 = 0.55;
/// How long a pointer is on its way to its first place, and to the next one.
const REACH: f32 = 1.0;
const ON: f32 = 0.8;
/// How long it stays after the last thing it did.
const LINGER: f32 = 0.6;
const RING: f32 = 0.5;
/// A spring is at rest after this long.
const SETTLED: f32 = 1.4;

impl Step {
    fn length(self) -> f32 {
        match self {
            Self::Classic => 3.6,
            Self::SideBySide => 2.7,
            Self::Sideways => 4.2,
            Self::Projects => 6.4,
            Self::Beside => 4.6,
            Self::DragOut => 5.8,
            Self::NewPane => 6.2,
            Self::Spaces => 4.4,
        }
    }

    /// The stretches in which something moves; between them no frame is drawn.
    fn moves(self) -> &'static [(f32, f32)] {
        match self {
            Self::Classic => &[(0.0, BACK), (TAB_CLICK - REACH, TAB_CLICK + LINGER + WORDS)],
            Self::SideBySide => &[(0.0, SETTLED)],
            Self::Sideways | Self::Spaces => &[(0.0, SWIPE + SETTLED)],
            Self::Projects => &[(0.0, SWIPE_BACK + SETTLED)],
            Self::Beside => &[(0.0, ROW_CLICK + SETTLED)],
            Self::DragOut => &[(0.0, LET_GO + LINGER + WORDS)],
            Self::NewPane => &[(0.0, CARD_PICK + LINGER + WORDS)],
        }
    }

    /// What it looks like when nothing may move: the state at one moment, with the hand of another.
    fn stands_at(self) -> (f32, f32) {
        let end = self.length() - 0.1;
        match self {
            Self::Classic => (end, 0.0),
            Self::SideBySide => (end, 0.0),
            Self::Sideways | Self::Spaces => (end, SWIPE + SLIDE * 0.5),
            Self::Projects => (SWIPE_BACK - 0.1, SWIPE + SLIDE * 0.5),
            Self::Beside => (end, ROW_CLICK + 0.1),
            Self::DragOut => (LET_GO - 0.05, LET_GO - 0.05),
            Self::NewPane => (CARD_PICK - 0.05, CARD_PICK - 0.05),
        }
    }
}

/// Where a pointer goes.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Goal {
    /// Where it shows up.
    Aside,
    /// The second tab in Classic.
    Tab,
    /// The middle of the panes.
    Pane,
    /// The title bar of the pane you are in.
    Bar,
    /// The row of the chat that is opened beside.
    BesideRow,
    /// The row of the chat that is dragged out, and where it lands.
    DragRow,
    Gap,
    NewPaneButton,
    /// Files, in the pane it opens.
    ViewCard,
    Sidebar,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Way {
    Left,
    Up,
    Down,
}

/// The hand: a pointer, and what the fingers do.
#[derive(Clone, Copy)]
pub(super) struct Hand {
    pub from: Goal,
    pub to: Goal,
    /// How far it came, 0 to 1.
    pub near: f32,
    pub opacity: f32,
    /// The ring of its click, 0 to 1; none outside it.
    pub click: Option<f32>,
    /// Option (Alt) is held: 0 to 1.
    pub key: Option<f32>,
    /// Two fingers on the touchpad: which way they go, and how far they are.
    pub fingers: Option<(Way, f32)>,
    /// It has the dragged chat.
    pub carries: bool,
}

pub(super) struct Moment {
    /// How far Classic's second chat has replaced the first.
    pub switched: f32,
    /// 0 is Classic, 1 is Flow.
    pub flow: f32,
    /// Panes stand still beside each other from here on.
    pub in_panes: bool,
    /// How far each camera move is: along the strip, to the pane that opened beside, to the one that
    /// was dragged out, and to the view.
    pub along: f32,
    pub beside: f32,
    pub room: f32,
    pub view: f32,
    /// The dragged chat stands in the room it was given.
    pub placed: f32,
    /// 0 is the first project, 1 the second.
    pub project: f32,
    /// 0 is the first Space, 1 the next.
    pub space: f32,
    /// How much each of the first project's panes is the one you are in, in the order they get it.
    pub focus: [f32; 5],
    /// The title bars are pointed out.
    pub bars: f32,
    /// The New pane button is lit.
    pub pressed: f32,
    /// The empty pane shows what was picked in it.
    pub picked: f32,
    pub hand: Option<Hand>,
    pub step: Step,
    pub words: f32,
    /// Of the whole picture, at the seam of two tellings.
    pub opacity: f32,
}

/// How far something is `since` it set off, 0 to 1 (a hair over it on the way).
fn sprung(since: f32) -> f32 {
    if since <= 0.0 {
        return 0.0;
    }
    if since > 2.0 * SETTLED {
        return 1.0;
    }
    let mut spring = Spring::unit(0.0, SLOW);
    spring.to(1.0);
    spring.step(since);
    spring.value
}

fn ramp(t: f32, start: f32, length: f32) -> f32 {
    ((t - start) / length).clamp(0.0, 1.0)
}

fn smooth(x: f32) -> f32 {
    x * x * (3.0 - 2.0 * x)
}

/// A pointer that comes to each goal at its moment and is gone some time after `last`.
fn pointer(t: f32, goals: &[(Goal, f32)], clicks: &[f32], last: f32) -> Option<Hand> {
    let sets_off = goals.first()?.1 - REACH;
    if !(sets_off..=last + LINGER + 0.3).contains(&t) {
        return None;
    }
    let next = goals.iter().position(|(_, there)| t < *there);
    let next = next.unwrap_or(goals.len() - 1);
    let (to, there) = goals[next];
    let (from, way) = match next {
        0 => (Goal::Aside, REACH),
        next => (goals[next - 1].0, ON),
    };
    let ring = clicks.iter().map(|click| t - click);
    Some(Hand {
        from,
        to,
        near: smooth(ramp(t, there - way, way - 0.15)),
        opacity: ramp(t, sets_off, 0.2) * (1.0 - ramp(t, last + LINGER, 0.3)),
        click: ring
            .filter(|ring| (0.0..=RING).contains(ring))
            .last()
            .map(|ring| ring / RING),
        key: None,
        fingers: None,
        carries: false,
    })
}

/// A pointer at rest while two fingers slide on the touchpad.
fn swipe(t: f32, goal: Goal, slides: &[(f32, Way)]) -> Option<Hand> {
    let last = slides.last()?.0 + SLIDE;
    let hand = pointer(t, &[(goal, SWIPE - 0.3)], &[], last)?;
    let now = slides.iter().rposition(|(start, _)| t >= *start - 0.6);
    let (start, way) = slides[now.unwrap_or(0)];
    let far = smooth(ramp(t, start, SLIDE));
    Some(Hand {
        fingers: Some((way, far)),
        ..hand
    })
}

fn hand(step: Step, t: f32) -> Option<Hand> {
    match step {
        Step::Classic => pointer(t, &[(Goal::Tab, TAB_CLICK)], &[TAB_CLICK], TAB_CLICK),
        Step::SideBySide => None,
        Step::Sideways => swipe(t, Goal::Pane, &[(SWIPE, Way::Left)]),
        Step::Projects => swipe(t, Goal::Bar, &[(SWIPE, Way::Up), (SWIPE_BACK, Way::Down)]),
        Step::Spaces => swipe(t, Goal::Sidebar, &[(SWIPE, Way::Left)]),
        Step::Beside => {
            let goals = [(Goal::BesideRow, ROW_CLICK - 0.2)];
            let hand = pointer(t, &goals, &[ROW_CLICK], ROW_CLICK)?;
            let held = ramp(t, ROW_CLICK - 0.7, 0.15) * (1.0 - ramp(t, ROW_CLICK + 0.35, 0.15));
            Some(Hand {
                key: Some(held),
                ..hand
            })
        }
        Step::DragOut => {
            let goals = [(Goal::DragRow, PICKED_UP - 0.2), (Goal::Gap, AT_THE_GAP)];
            let mut hand = pointer(t, &goals, &[], LET_GO)?;
            // It takes its time with the chat in hand.
            if t >= PICKED_UP - 0.2 {
                hand.near = smooth(ramp(t, PICKED_UP, AT_THE_GAP - PICKED_UP));
            }
            hand.carries = (PICKED_UP..LET_GO).contains(&t);
            Some(hand)
        }
        Step::NewPane => {
            let goals = [
                (Goal::NewPaneButton, BUTTON_CLICK),
                (Goal::ViewCard, CARD_PICK - 0.1),
            ];
            pointer(t, &goals, &[BUTTON_CLICK, CARD_PICK], CARD_PICK)
        }
    }
}

/// The steps told to one user, each with the second it begins at.
pub(super) struct Story {
    steps: Vec<(Step, f32)>,
    length: f32,
}

impl Story {
    /// `from_classic`: for someone who knows Classic. `spaces`: they have Spaces on.
    pub(super) fn new(from_classic: bool, spaces: bool) -> Self {
        let mut length = 0.0;
        let told = [
            (Step::Classic, from_classic),
            (Step::SideBySide, true),
            (Step::Sideways, true),
            (Step::Projects, true),
            (Step::Beside, true),
            (Step::DragOut, true),
            (Step::NewPane, true),
            (Step::Spaces, spaces),
        ];
        let steps = told.into_iter().filter(|(_, told)| *told);
        let steps = steps.map(|(step, _)| {
            let start = length;
            length += step.length();
            (step, start)
        });
        Self {
            steps: steps.collect(),
            length,
        }
    }

    pub(super) fn steps(&self) -> impl Iterator<Item = Step> + '_ {
        self.steps.iter().map(|(step, _)| *step)
    }

    /// The second `step` begins at.
    pub(super) fn start(&self, step: Step) -> f32 {
        let found = self.steps.iter().find(|(told, _)| *told == step);
        found.map_or(0.0, |(_, start)| *start)
    }

    /// The step `by` places on from `step`, and `step` itself at either end.
    pub(super) fn beside(&self, step: Step, by: i32) -> Step {
        let at = self.steps.iter().position(|(told, _)| *told == step);
        let to = at.unwrap_or(0) as i32 + by;
        let to = to.clamp(0, self.steps.len() as i32 - 1);
        self.steps[to as usize].0
    }

    /// Seconds since `step` began at `t`; below 0 before it, and when it isn't told.
    fn since(&self, step: Step, t: f32) -> f32 {
        let found = self.steps.iter().find(|(told, _)| *told == step);
        found.map_or(f32::MIN, |(_, start)| t - start)
    }

    /// The moment `t` seconds in.
    fn at(&self, t: f32) -> Moment {
        let now = self.steps.iter().rev().find(|(_, start)| t >= *start);
        let (step, start) = *now.unwrap_or(&self.steps[0]);
        let local = t - start;
        let from_classic = self.steps[0].0 == Step::Classic;
        let since = |step: Step, moment: f32| self.since(step, t) - moment;
        let done = |step: Step, moment: f32| ramp(since(step, moment), 0.0, 0.25);
        let goes_to = [
            1.0,
            done(Step::Sideways, SWIPE + 0.2),
            done(Step::Beside, ROW_CLICK),
            done(Step::DragOut, LET_GO),
            done(Step::NewPane, BUTTON_CLICK),
        ];
        let mut focus = goes_to;
        for (index, weight) in focus.iter_mut().enumerate() {
            *weight *= 1.0 - goes_to.get(index + 1).unwrap_or(&0.0);
        }
        Moment {
            switched: match from_classic {
                true => ramp(since(Step::Classic, TAB_CLICK), 0.05, 0.16),
                false => 1.0,
            },
            flow: match from_classic {
                true => sprung(since(Step::SideBySide, 0.0)),
                false => 1.0,
            },
            in_panes: !from_classic || since(Step::SideBySide, SETTLED) >= 0.0,
            along: sprung(since(Step::Sideways, SWIPE)),
            beside: sprung(since(Step::Beside, ROW_CLICK + 0.05)),
            room: sprung(since(Step::DragOut, AT_THE_GAP - 0.45)),
            view: sprung(since(Step::NewPane, BUTTON_CLICK + 0.05)),
            picked: ramp(since(Step::NewPane, CARD_PICK), 0.1, 0.2),
            placed: ramp(since(Step::DragOut, LET_GO), 0.0, 0.2),
            project: sprung(since(Step::Projects, SWIPE))
                - sprung(since(Step::Projects, SWIPE_BACK)),
            space: sprung(since(Step::Spaces, SWIPE)),
            focus,
            bars: match step {
                Step::Projects => {
                    ramp(local, 0.4, 0.3) * (1.0 - ramp(local, SWIPE_BACK + 1.1, 0.3))
                }
                _ => 0.0,
            },
            pressed: match step {
                Step::NewPane => {
                    ramp(local, BUTTON_CLICK - 0.2, 0.15) * (1.0 - ramp(local, BUTTON_CLICK, 0.25))
                }
                _ => 0.0,
            },
            hand: hand(step, local),
            step,
            words: match start > 0.0 {
                true => ramp(local, 0.0, WORDS),
                false => 1.0,
            },
            opacity: ramp(t, 0.0, BACK).min(1.0 - ramp(t, self.length - FADES, FADES)),
        }
    }

    /// `step` while nothing may move.
    pub(super) fn still(&self, step: Step) -> Moment {
        let (state, moment) = step.stands_at();
        Moment {
            hand: hand(step, moment).map(|hand| Hand {
                opacity: 1.0,
                click: None,
                ..hand
            }),
            words: 1.0,
            opacity: 1.0,
            ..self.at(self.start(step) + state)
        }
    }

    /// The moment after `played` seconds, and how long nothing changes after it: `Some(0.0)` while
    /// something moves, `None` once it rests for good.
    pub(super) fn playing(&self, played: f32) -> (Moment, Option<f32>) {
        let end = self.length * ROUNDS as f32 - FADES;
        if played >= end {
            return (self.still(Step::SideBySide), None);
        }
        let t = played % self.length;
        let steps = self.steps.iter();
        let mut moves = steps
            .flat_map(|(step, start)| {
                step.moves()
                    .iter()
                    .map(move |(a, b)| (start + a, start + b))
            })
            .chain([(self.length - FADES, self.length)]);
        let wait = match moves.find(|(_, stop)| t < *stop) {
            Some((start, _)) => (start - t).max(0.0),
            None => 0.0,
        };
        let mut moment = self.at(t);
        if played < BACK {
            // It is there when the window opens.
            moment.opacity = 1.0;
        }
        (moment, Some(wait.min(end - played)))
    }

    /// The step told after `played` seconds.
    pub(super) fn step_at(&self, played: f32) -> Step {
        match played >= self.length * ROUNDS as f32 - FADES {
            true => Step::SideBySide,
            false => self.at(played % self.length).step,
        }
    }
}
