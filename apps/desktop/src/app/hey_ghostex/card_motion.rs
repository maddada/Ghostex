//! What makes the card flow: a part that shows something else fades from the one into the other.
//!
//! CDXC:HeyGhostex 2026-12-26 DECISION: User: "in the video ur showing me there's not transition between states please make Hey Ghostex floating ui super good please". Every state of the card flows into the next one, on the spring the Inbox and the panels move on (`panel_spring`), and each can turn around on the way. Nothing waits for it: a message goes out and a button works while things still move.

use ghostex_islands_core::spring::{FADE, Params, Spring};

use crate::app::panel_motion::{panel_motion_pace, panel_spring};

const GOES: f32 = 0.14;
/// What comes begins to show when this much of its way is over: by then what goes is gone, so two
/// texts are never read on top of each other.
const WAITS: f32 = 0.3;

pub(super) fn moves() -> Params {
    panel_spring()
}

pub(super) fn fades() -> Params {
    Params {
        response: FADE.response / panel_motion_pace(),
        ..FADE
    }
}

pub(super) fn goes() -> Params {
    Params {
        response: GOES / panel_motion_pace(),
        ..FADE
    }
}

/// Sends `spring` to `target`, or puts it there.
pub(super) fn send(spring: &mut Spring, target: f32, params: Params, still: bool) {
    spring.params = params;
    spring.to(target);
    if still {
        spring.snap(target);
    }
}

struct Layer<T> {
    what: T,
    shown: Spring,
}

/// A place on the card that shows one thing at a time.
pub(super) struct Swap<T> {
    layers: Vec<Layer<T>>,
    /// The last layer is there; otherwise nothing is.
    on: bool,
}

impl<T> Default for Swap<T> {
    fn default() -> Self {
        Self {
            layers: Vec::new(),
            on: false,
        }
    }
}

impl<T: PartialEq> Swap<T> {
    pub(super) fn show(&mut self, what: Option<T>, still: bool) {
        self.on = what.is_some();
        if let Some(what) = what {
            // One that is still fading out comes back from where it is.
            let had = self.layers.iter().position(|layer| layer.what == what);
            let shown = had.map_or_else(
                || Spring::unit(0.0, fades()),
                |at| self.layers.remove(at).shown,
            );
            self.layers.push(Layer { what, shown });
        }
        let last = self.layers.len().saturating_sub(1);
        for (index, layer) in self.layers.iter_mut().enumerate() {
            let on = self.on && index == last;
            let params = if on { fades() } else { goes() };
            send(&mut layer.shown, f32::from(on), params, still);
        }
        self.forget_gone();
    }

    /// Whether it still moves.
    pub(super) fn step(&mut self, dt: f32) -> bool {
        let mut moving = false;
        for layer in &mut self.layers {
            moving |= layer.shown.step(dt);
        }
        self.forget_gone();
        moving
    }

    fn forget_gone(&mut self) {
        self.layers
            .retain(|layer| layer.shown.target > 0.0 || !layer.shown.settled());
    }

    /// Each thing to draw, how much of it shows, and whether it is the one that is there.
    pub(super) fn layers(&self) -> impl Iterator<Item = (&T, f32, bool)> {
        let last = self.layers.len().saturating_sub(1);
        self.layers.iter().enumerate().map(move |(index, layer)| {
            let on = self.on && index == last;
            let way = layer.shown.value.clamp(0.0, 1.0);
            let shown = if on {
                ((way - WAITS) / (1.0 - WAITS)).max(0.0)
            } else {
                way * way
            };
            (&layer.what, shown, on)
        })
    }
}
