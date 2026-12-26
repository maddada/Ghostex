//! What Hey Ghostex keeps while it runs.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ghostex_hey_ghostex::guess::Used;
use ghostex_hey_ghostex::words::{self, Ending, Target};
use gpui::{Entity, Pixels, Point, RenderImage, Task};
use image::RgbaImage;
use serde::{Deserialize, Serialize};

use super::back::{Held, Shown};
use super::card_window::CardWindow;
use super::chats::Look;
use super::early::Early;
use super::floating::Redraw;
use super::listening::Listening;
use super::pen::PenScreen;
use super::said::Said;
use super::saved::Saved;
use super::setup::Setup;
use super::tab::Tab;
use crate::app::voice_agent::recorder::ActiveRecording;

/// How long after a word was spoken it may take until it is written.
const WRITING: Duration = Duration::from_millis(1500);
const A_PAUSE: Duration = Duration::from_millis(1000);
const ONE_WORD: Duration = Duration::from_millis(1200);
/// A message goes to no chat whose name wasn't on the card for this long.
const READ_WHERE: Duration = Duration::from_secs(2);
/// CDXC:HeyGhostex 2026-12-26 WHY: it was three seconds. It is part of the time a message can be undone (`send::wait`), so a longer pause leaves less of that time with the chat's name and Change on the card.
pub(super) const OVER_PAUSE: Duration = Duration::from_secs(2);

#[derive(Default)]
pub(crate) struct HeyGhostex {
    /// The setting.
    pub(super) on: bool,
    pub(super) saved: Saved,
    pub(super) listening: Option<Listening>,
    /// The microphone it was started with, to start again when another is picked.
    pub(super) microphone: Option<String>,
    pub(super) events: Option<Task<()>>,
    pub(super) warm_up: Option<Task<()>>,
    /// Why it can't hear the user, said by the tab.
    pub(super) problem: Option<String>,
    /// The microphone doesn't open or keeps stopping.
    pub(super) deaf: bool,
    /// The name was heard and Hex is checking it.
    pub(super) checking: bool,
    /// Follows the mouse until the pen is there, once the name was heard.
    pub(super) early: Option<Early>,
    pub(super) tab: Tab,
    pub(super) redraw: Option<Entity<Redraw>>,
    /// For the pictures that are drawn on.
    pub(super) ink: Option<Entity<Redraw>>,
    pub(super) card: CardWindow,
    pub(super) talk: Option<Talk>,
    pub(super) held: Option<Held>,
    pub(super) setup: Option<Setup>,
    /// The shortcut to type, as the settings have it, and who waits for it.
    pub(super) shortcut: String,
    pub(super) shortcut_presses: Option<Task<()>>,
    /// Typed, and closed before it was sent.
    pub(super) unsent: String,
}

/// A line of the pen, in points from the corner of its screen in `Talk::screens`.
pub(super) struct Stroke {
    pub(super) screen: usize,
    pub(super) points: Vec<Point<Pixels>>,
    pub(super) began: Instant,
}

/// One circle: a number, its picture, and where in the sentence it was drawn.
pub(super) struct Circle {
    pub(super) number: u32,
    /// The pictures of the screens it was drawn on (`Talk::pen_round`) and which of them.
    pub(super) round: u32,
    pub(super) screen: usize,
    /// In points from the screen's corner. Several when a second stroke went over the first.
    pub(super) strokes: Vec<Vec<Point<Pixels>>>,
    /// How many words had been said when it was drawn: a guess until `said` tells.
    pub(super) after: usize,
    /// Where in the recording that was: halfway through drawing it, which is when it is spoken of.
    pub(super) at: Duration,
    pub(super) said: Said,
    pub(super) drawn: Instant,
    /// The app and the window it is in, "Chrome — Ghostex website".
    pub(super) window: String,
    pub(super) picture: Arc<RgbaImage>,
    pub(super) preview: Arc<RenderImage>,
}

/// From the name to the end.
pub(super) struct Talk {
    pub(super) stage: Stage,
    pub(super) recording: Option<ActiveRecording>,
    /// It began with the shortcut (`typing.rs`): what was there before the microphone was turned on.
    pub(super) typed: Option<String>,
    /// Sent with the microphone off.
    pub(super) words_were_typed: bool,
    /// Why the microphone doesn't open.
    pub(super) deaf: Option<String>,
    /// Hex isn't done checking the name: the pen is there, and nothing is recorded yet.
    pub(super) unchecked: bool,
    /// When the first sound of the recording was heard.
    pub(super) sound_began: Instant,
    /// What was said so far, without the name.
    pub(super) words: String,
    pub(super) began: Instant,
    /// How long a message can be undone (`send::wait`), as the setting was when the talk began.
    pub(super) wait: Duration,
    /// When the message goes out, once the user is done talking.
    pub(super) due: Option<Instant>,
    /// The chat the card says it goes to, by its id, and since when.
    pub(super) going_to: Option<(String, Instant)>,
    /// A click on the countdown: it goes out as soon as its words and its chat are there.
    pub(super) at_once: bool,
    /// Change was pressed before the message was ready: the list comes, whatever the words say.
    pub(super) change: bool,
    /// When the last words were spoken, at the latest, and when they appeared here.
    pub(super) changed: Instant,
    pub(super) written: Instant,
    /// Hex has written, or found empty, everything up to the last sound of a voice.
    pub(super) caught_up: bool,
    /// How far into the sound the words written so far reach.
    pub(super) heard_to: Duration,
    /// When the microphone last heard something that isn't silence.
    pub(super) loud: Instant,
    /// When the voice went on after the last pause.
    pub(super) spoke_up: Option<Instant>,
    pub(super) circles: Vec<Circle>,
    /// Up to where in the recording the words went last, and how many there were.
    pub(super) placed: (Duration, usize),
    /// Hex writing down what was said before a circle.
    pub(super) asking: Vec<Task<()>>,
    /// The app and window that were in front.
    pub(super) front: String,
    /// The chats there were when the talk began, in the order of the list, and what a row shows of
    /// each.
    pub(super) targets: Vec<Target>,
    pub(super) looks: HashMap<String, Look>,
    /// When each of `targets` was last used.
    pub(super) used: Vec<Used>,
    /// What each chat works on, by its id, as its computer tells it (`chats::ask_about`).
    pub(super) about: HashMap<String, Vec<String>>,
    /// The chat the words so far are for, shown while the user still talks.
    pub(super) likely: Option<Target>,
    /// The chat that was open when Ghostex itself was in front.
    pub(super) on_screen: Option<String>,
    /// The message the user picks a chat for.
    pub(super) shown: Option<Shown>,
    pub(super) pick: Option<Pick>,
    /// How often the small model was asked before the user was done.
    pub(super) looks_ahead: u32,
    /// The screens being drawn on; empty while the mouse is free.
    pub(super) screens: Vec<PenScreen>,
    /// Counts the times the pen was picked up: the screen may have changed in between.
    pub(super) pen_round: u32,
    /// Being drawn.
    pub(super) stroke: Option<Stroke>,
    /// The pictures of the screens are being taken.
    pub(super) opening_pen: bool,
    /// This computer gives no pictures of its screen.
    pub(super) no_pen: bool,
    pub(super) _tick: Task<()>,
}

/// The small model is asked this often while the user talks, and each time about this many words
/// more: it costs a little of the user's plan.
const LOOKS_AHEAD: u32 = 4;
const WORDS_AHEAD: usize = 5;

impl Talk {
    /// Enough was said since the small model was asked last to ask it again.
    pub(super) fn wants_a_look(&self) -> bool {
        let asked = match &self.pick {
            Some(pick) if pick.waits() => return false,
            Some(pick) => words::count(&pick.words),
            None => 0,
        };
        self.looks_ahead < LOOKS_AHEAD && words::count(&self.words) >= asked + WORDS_AHEAD
    }

    /// Hex writes no full stop before a "cancel" said after a pause, so the sound tells: a voice
    /// this short after a pause said one word.
    pub(super) fn ending(&self) -> Ending<'_> {
        let alone = self
            .spoke_up
            .is_some_and(|since| self.loud - since <= ONE_WORD);
        words::ending_with(&self.words, alone)
    }

    /// A voice was heard.
    pub(super) fn voice(&mut self, now: Instant) {
        if now - self.loud >= A_PAUSE {
            self.spoke_up = Some(now);
        }
        self.loud = now;
    }

    /// The words go up to `until` in the recording now. Until Hex tells what had been said when a
    /// circle was drawn, it moves on with the words.
    pub(super) fn guess_circles(&mut self, until: Duration) {
        let said = words::count(&self.words);
        let (from, had) = self.placed;
        let had = had.min(said);
        for circle in self.circles.iter_mut().filter(|circle| circle.at > from) {
            let share = if circle.at >= until {
                1.0
            } else {
                (circle.at - from).as_secs_f32() / (until - from).as_secs_f32()
            };
            circle.after = had + ((said - had) as f32 * share).round() as usize;
        }
        self.placed = (until, said);
    }

    /// Puts the circles where Hex says they belong, in the words as they are now.
    pub(super) fn place_circles(&mut self) {
        for circle in &mut self.circles {
            if let Some(after) = circle.said.count_in(&self.words) {
                circle.after = after;
            }
        }
    }

    /// How long nothing was said. The last words are written about a second after they were spoken;
    /// a room that is quiet by then counts from the end of the voice.
    pub(super) fn quiet(&self, now: Instant) -> Duration {
        let written = now - self.changed;
        written.max((now - self.loud).min(written + WRITING))
    }

    /// Notes which chat the card names while the countdown runs.
    pub(super) fn note_going_to(&mut self, now: Instant) {
        let counting = match self.stage {
            Stage::Talking => matches!(self.ending(), Ending::Over(_)),
            Stage::Finishing { .. } => true,
            _ => return,
        };
        let named = match self.pick.as_ref().and_then(|pick| pick.answer.as_ref()) {
            Some(Picked::One(target)) if counting => Some(target.id.clone()),
            _ => None,
        };
        self.name_going_to(named, now);
    }

    pub(super) fn name_going_to(&mut self, named: Option<String>, now: Instant) {
        if self.going_to.as_ref().map(|(id, _)| id) != named.as_ref() {
            self.going_to = named.map(|id| (id, now));
        }
    }

    /// When a message that is due at `due` goes out: its chat's name is on the card for a moment
    /// first, also when the words took long.
    pub(super) fn goes_at(&self, due: Instant) -> Instant {
        self.going_to.as_ref().map_or(due, |(_, since)| {
            due.max(*since + READ_WHERE.min(self.wait))
        })
    }

    /// "Over", then this long without another word, ends the talk.
    pub(super) fn over_pause(&self) -> Duration {
        OVER_PAUSE.min(self.wait)
    }
}

/// Which chat the words go to, looked up as soon as "over" is heard.
pub(super) struct Pick {
    /// The words it was asked with, and how many circles there were: what is circled counts too.
    pub(super) words: String,
    pub(super) circles: usize,
    pub(super) answer: Option<Picked>,
    pub(super) _asking: Task<()>,
}

impl Pick {
    /// The small model is still at it.
    pub(super) fn waits(&self) -> bool {
        self.answer.is_none()
    }
}

#[derive(Clone)]
pub(super) enum Picked {
    One(Target),
    /// The user has to say which. The chat the small model would take, by its id.
    Ask(Option<String>),
}

pub(super) enum Stage {
    Talking,
    /// Hex writes down the final words, and the chat is picked: `message` once it is written.
    Finishing {
        message: Option<Outgoing>,
    },
    /// The user says or clicks which one.
    Choosing {
        targets: Vec<Target>,
        /// The one "send it" sends to.
        picked: usize,
        message: Outgoing,
        since: Instant,
        why: Why,
    },
    /// On its way at `at`, unless Change is pressed.
    Going {
        message: Outgoing,
        at: Instant,
    },
    /// Moved by voice: where to, so a misheard name shows.
    Moving {
        message: Outgoing,
        until: Instant,
    },
    Failed {
        message: Outgoing,
        from: Option<Outgoing>,
        problem: String,
    },
    /// Something to read, gone at `until`.
    Note {
        title: String,
        detail: String,
        until: Instant,
    },
}

/// Why the user is asked where a message goes.
#[derive(Clone)]
pub(super) enum Why {
    /// The words didn't say.
    Unsure,
    /// It was undone, or never sent.
    Back,
    /// It is an old one, from Past recordings.
    Again,
    /// The wrong chat has it: the message as that one got it.
    Moving(Outgoing),
}

/// The last thing said with Hey Ghostex.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Last {
    pub(super) message: Outgoing,
    /// In milliseconds since the epoch.
    pub(super) at: i64,
    /// A chat has it.
    pub(super) sent: bool,
}

/// A message for a chat.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct Outgoing {
    /// The chat's sidebar session id, which names its computer too.
    pub(super) target: String,
    pub(super) title: String,
    /// The words, with `[Image #n]` where a circle was drawn.
    pub(super) text: String,
    /// Said to the agent under the words, and not shown to the user.
    pub(super) note: String,
    /// Its recording in gxserver.
    pub(super) recording: Option<String>,
    pub(super) pictures: Vec<(u32, PathBuf)>,
    pub(super) request_id: String,
}
