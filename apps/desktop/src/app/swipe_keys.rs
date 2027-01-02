//! Keys held to get around: with them down a swipe or a mouse wheel moves Flow, or goes from Space
//! to Space, instead of scrolling what is under the pointer. Which keys is Settings > Hotkeys >
//! Swipe and scroll (packages/settings-catalog/src/swipe_keys.rs).
//!
//! CDXC:Hotkeys 2026-12-24 DECISION:
//! The user: "i want to do something like holding alt + 2 finger swipe to always do the navigation / and for mouse users alt + scroll = going between different lanes (vertical scroll) and alt + shift + scroll goes sideways / also we have swipe left/right in the sidebar to go between profiles but we can do cmd + shift + ctrl / ctrl + alt + shift to go between different profiles even when not on the sideabr when swping sideways on trackpad / also we need to be able to change those modifierts in a section in settings / cuz right now i scroll in the chat instead of scroll the actual flow canvas". Profiles are Spaces.
//!
//! CDXC:Hotkeys 2026-12-24 WHY: who has a gesture is settled when it begins and stays so until its coasting is over, whatever the keys do meanwhile: without that the rest of a swipe scrolled the chat as soon as Option was let go, and Option pressed while a chat still coasted threw the lanes about.

use gpui::{
    Context, DispatchPhase, IntoElement, Modifiers, ScrollDelta, ScrollEvent, Styled as _,
    TouchPhase, Window,
};
use std::time::Duration;
use web_time::Instant;

use crate::GhostexGpuiApp;
use ghostex_settings_catalog::Platform;
use ghostex_settings_catalog::swipe_keys::{self, HeldKeys};

/// A wheel's notches move on by one each, this far apart at least. A pause this long ends a spin.
const STEP_APART: Duration = Duration::from_millis(160);
/// The parts of one notch add up over pauses shorter than this: a wheel with fine steps can be
/// turned slowly.
const PARTS_APART: Duration = Duration::from_millis(500);
/// A spin without a pause goes no further than this.
const MOST_STEPS: u8 = 3;
/// A wheel that scrolls smoothly has moved a notch after so many points, the first one sooner.
const SMOOTH_NOTCH: f32 = 120.0;
const FIRST_SMOOTH_NOTCH: f32 = 10.0;
/// So much of a notch is all of it: its parts don't always add up to the last digit.
pub(crate) const WHOLE_NOTCH: f32 = 0.98;
/// So many points at once, straight along one side, are a wheel where the system does not say.
const WHEEL_JUMP: f32 = 50.0;

/// Whose a swipe or a spin of the wheel is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Owner {
    /// As without any keys.
    #[default]
    UnderPointer,
    #[cfg(not(ghostex_web))]
    Flow {
        /// A wheel moves along the lane instead of from lane to lane.
        along: bool,
    },
    Spaces,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    /// Fingers came down, or the first of a swipe where the system does not say so.
    SwipeBegins,
    SwipeGoesOn,
    Wheel,
}

#[derive(Default)]
struct Spin {
    owner: Owner,
    /// Whether it turns to the side, and 1 or -1.
    way: (bool, f32),
    /// How far it turned since the last step, in lines or points.
    turned: f32,
    steps: u8,
}

#[derive(Default)]
pub(crate) struct SwipeKeys {
    /// Whose the last swipe is, its coasting included.
    swipe: Owner,
    spin: Spin,
    spun_at: Option<Instant>,
    stepped_at: Option<Instant>,
    /// Where the system does not tell a wheel from fingers: when the last event came, whether that
    /// was a wheel, and whether it says when fingers come down.
    heard_at: Option<Instant>,
    wheel: bool,
    tells: bool,
}

fn passed(since: Option<Instant>, now: Instant) -> bool {
    since.is_none_or(|since| now.duration_since(since) >= STEP_APART)
}

impl SwipeKeys {
    fn part_of(&mut self, event: &ScrollEvent) -> Part {
        #[cfg(not(ghostex_web))]
        if let Some(phases) = crate::cef::current_scroll_wheel_phases() {
            return match event.touch_phase {
                _ if phases == (0, 0) => Part::Wheel,
                TouchPhase::Started => Part::SwipeBegins,
                _ => Part::SwipeGoesOn,
            };
        }
        let now = Instant::now();
        let fresh = passed(self.heard_at.replace(now), now);
        if event.touch_phase == TouchPhase::Started {
            self.wheel = false;
            self.tells = true;
            return Part::SwipeBegins;
        }
        if fresh {
            self.wheel = match event.delta {
                // Also a small part of one: a wheel with finer steps sends a notch in parts.
                ScrollDelta::Lines(_) => true,
                ScrollDelta::Pixels(delta) => {
                    let (x, y) = (delta.x.as_f32().abs(), delta.y.as_f32().abs());
                    x.min(y) == 0.0 && x.max(y) >= WHEEL_JUMP
                }
            };
        }
        match self.wheel {
            true => Part::Wheel,
            false if fresh && !self.tells => Part::SwipeBegins,
            false => Part::SwipeGoesOn,
        }
    }

    /// The wheel turned by `turn`. Returns whether that is a step.
    fn step(&mut self, to_the_side: bool, turn: f32, notch: f32) -> bool {
        let spin = &mut self.spin;
        let way = (to_the_side, turn.signum());
        if way != spin.way {
            spin.way = way;
            spin.turned = 0.0;
            spin.steps = 0;
        }
        spin.turned += turn.abs();
        let now = Instant::now();
        if spin.turned < notch || spin.steps == MOST_STEPS || !passed(self.stepped_at, now) {
            return false;
        }
        spin.turned = 0.0;
        spin.steps += 1;
        self.stepped_at = Some(now);
        true
    }
}

fn held(keys: &Modifiers) -> HeldKeys {
    HeldKeys {
        cmd: keys.platform,
        ctrl: keys.control,
        alt: keys.alt,
        shift: keys.shift,
    }
}

impl GhostexGpuiApp {
    /// Hears every scroll in the window before anything drawn in it does. It takes no room and is
    /// the first thing in the window, under everything.
    pub(crate) fn swipe_keys_listener(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let app = cx.weak_entity();
        gpui::canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture
                        && app
                            .update(cx, |app, cx| app.scroll_with_keys(event, window, cx))
                            .unwrap_or(false)
                    {
                        window.prevent_default();
                        cx.stop_propagation();
                    }
                });
            },
        )
        .absolute()
        .size_0()
    }

    /// Returns whether it got around, so nothing in the window may scroll by it.
    fn scroll_with_keys(
        &mut self,
        event: &ScrollEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        // The dialog drawn in the window has every swipe.
        #[cfg(not(ghostex_web))]
        if self.in_window_modal.is_some() {
            return false;
        }
        match self.swipe_keys.part_of(event) {
            Part::Wheel => return self.turn_wheel_with_keys(event, window, cx),
            Part::SwipeBegins => self.swipe_keys.swipe = self.swipe_owner(event, false, window, cx),
            Part::SwipeGoesOn => {}
        }
        match self.swipe_keys.swipe {
            Owner::UnderPointer => return false,
            #[cfg(not(ghostex_web))]
            Owner::Flow { .. } => {
                if let Some(stage) = self.islands_strip() {
                    stage.update(cx, |stage, cx| stage.keyed_swipe(event, window, cx));
                }
            }
            Owner::Spaces => {
                self.swipe_native_space(event, cx);
            }
        }
        true
    }

    fn turn_wheel_with_keys(
        &mut self,
        event: &ScrollEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let now = Instant::now();
        let before = self.swipe_keys.spun_at.replace(now);
        if passed(before, now) {
            let owner = self.swipe_owner(event, true, window, cx);
            let last = &self.swipe_keys.spin;
            let notch_goes_on = last.owner == owner
                && last.steps == 0
                && before.is_some_and(|before| now.duration_since(before) < PARTS_APART);
            self.swipe_keys.spin = Spin {
                owner,
                way: last.way,
                turned: if notch_goes_on { last.turned } else { 0.0 },
                steps: 0,
            };
        }
        let owner = self.swipe_keys.spin.owner;
        if owner == Owner::UnderPointer {
            return false;
        }
        let (x, y, notch) = match event.delta {
            ScrollDelta::Lines(delta) => {
                let sideways = delta.x.abs() > delta.y.abs();
                let notch = crate::terminal_wheel::lines_per_notch(sideways);
                (delta.x, delta.y, notch * WHOLE_NOTCH)
            }
            ScrollDelta::Pixels(delta) => {
                let first = self.swipe_keys.spin.steps == 0;
                let notch = if first {
                    FIRST_SMOOTH_NOTCH
                } else {
                    SMOOTH_NOTCH
                };
                (delta.x.as_f32(), delta.y.as_f32(), notch)
            }
        };
        let to_the_side = x.abs() > y.abs();
        let turn = if to_the_side { x } else { y };
        if turn == 0.0 || !self.swipe_keys.step(to_the_side, turn, notch) {
            return true;
        }
        let on = turn < 0.0;
        match owner {
            Owner::UnderPointer => {}
            #[cfg(not(ghostex_web))]
            Owner::Flow { along } => {
                // macOS turns a wheel to the side while Shift is held; without it the user did.
                let along = along || (to_the_side && !event.modifiers.shift);
                if let Some(stage) = self.islands_strip() {
                    stage.update(cx, |stage, cx| stage.keyed_step(along, on, window, cx));
                }
            }
            Owner::Spaces => self.step_to_next_native_space(on, cx),
        }
        true
    }

    /// Whose a swipe or a spin is that begins with this event, by the keys held now.
    fn swipe_owner(
        &self,
        event: &ScrollEvent,
        wheel: bool,
        window: &Window,
        cx: &Context<Self>,
    ) -> Owner {
        let held = held(&event.modifiers);
        if held == HeldKeys::default() {
            return Owner::UnderPointer;
        }
        let settings = crate::shared_settings::shared_sidebar_settings_snapshot();
        let settings = settings.object();
        let keys = |key: &str| {
            swipe_keys::held(Platform::current(), key, |key| {
                Some(settings.get(key)?.as_str()?.to_string())
            })
        };
        #[cfg(not(ghostex_web))]
        if self.islands_can_be_swiped(event.position, window, cx) {
            let around = keys(swipe_keys::FLOW_KEY);
            let along = keys(swipe_keys::FLOW_SIDEWAYS_KEY) == Some(held);
            if around == Some(held) {
                return Owner::Flow { along: false };
            }
            // Fingers go every way with the one pair of keys, so the other is only theirs too.
            if along && (wheel || around.is_some()) {
                return Owner::Flow { along: true };
            }
        }
        if keys(swipe_keys::SPACES_KEY) == Some(held) && self.swipeable_spaces(cx).is_some() {
            return Owner::Spaces;
        }
        #[cfg(ghostex_web)]
        let _ = (wheel, window);
        Owner::UnderPointer
    }
}
