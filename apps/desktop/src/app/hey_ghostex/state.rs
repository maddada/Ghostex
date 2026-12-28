//! What Hey Ghostex keeps while it runs.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ghostex_hey_ghostex::by_itself::{ByItself, Sound};
use ghostex_hey_ghostex::guess::Used;
use ghostex_hey_ghostex::words::{self, Ending, Target};
use gpui::{Entity, Pixels, Point, Task, px};
use serde::{Deserialize, Serialize};

use super::back::{Held, Shown};
use super::card_window::CardWindow;
use super::chats::Look;
use super::drawing::{Drawing, Picture, Stroke, Tool};
use super::early::Early;
use super::floating::Redraw;
use super::listening::Listening;
use super::pen::PenScreen;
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

/// From the name to the end.
pub(super) struct Talk {
    pub(super) stage: Stage,
    pub(super) recording: Option<ActiveRecording>,
    /// It began with the shortcut (`typing.rs`): what was there before the microphone was turned on.
    pub(super) typed: Option<String>,
    /// What was said is still being written down, and whether Enter was pressed meanwhile.
    pub(super) writing: Option<bool>,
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
    /// How long the chat that is picked waits for a "no", as the setting was; zero for a "send it".
    pub(super) picked_wait: Duration,
    /// What goes on without a word now: the end of the message after a pause, or sending it to the
    /// chat that is picked.
    pub(super) by_itself: Option<ByItself>,
    /// A pause ended the message, and not "over", Enter or a click.
    pub(super) by_pause: bool,
    /// When the user last typed, drew or pressed something.
    pub(super) touched: Instant,
    /// The mouse moved over the card while the message waits there to be sent.
    pub(super) pointed: bool,
    /// Where the mouse was seen over the card first: it may only rest where the card came up.
    pub(super) mouse: Option<Point<Pixels>>,
    /// The words said to the picked chat that were answered already.
    pub(super) answered: String,
    /// The user went on with something that is no answer. It isn't in the message, so it is kept in
    /// Past recordings.
    pub(super) went_on: bool,
    /// The message ends in a "cancel" that may have been meant.
    pub(super) doubt: bool,
    /// What a pause ended, while it is written down for good and `words` has the answer already.
    pub(super) finished: Option<String>,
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
    /// The same as `changed`, by the sound, also for an answer.
    pub(super) spoken: Instant,
    /// Hex has written, or found empty, everything up to the last sound of a voice.
    pub(super) caught_up: bool,
    /// How far into the sound the words written so far reach.
    pub(super) heard_to: Duration,
    /// When the microphone last heard something that isn't silence.
    pub(super) loud: Instant,
    /// When the voice went on after the last pause.
    pub(super) spoke_up: Option<Instant>,
    pub(super) drawings: Vec<Drawing>,
    pub(super) pictures: Vec<Picture>,
    /// For the next `Drawing` or `Picture`.
    pub(super) next_id: u32,
    pub(super) tool: Tool,
    /// Keys choose a tool. While the user types they go into the text, until Tab or a press on the
    /// screen.
    pub(super) draws: bool,
    /// Up to where in the recording the words went last, and how many there were.
    pub(super) placed: (Duration, usize),
    /// Hex writing down what was said before a drawing.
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
        // "over" and "cancel" are commands only when they are spoken.
        let typed = self.typed.as_ref().map_or(0, |typed| typed.trim().len());
        if self.typed.is_some() && (self.types() || self.words.trim().len() <= typed) {
            return Ending::Open;
        }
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
    /// drawing was made, it moves on with the words.
    pub(super) fn guess_places(&mut self, until: Duration) {
        let said = words::count(&self.words);
        let (from, had) = self.placed;
        let had = had.min(said);
        for drawing in self.drawings.iter_mut().filter(|drawing| drawing.at > from) {
            let share = if drawing.at >= until {
                1.0
            } else {
                (drawing.at - from).as_secs_f32() / (until - from).as_secs_f32()
            };
            drawing.after = had + ((said - had) as f32 * share).round() as usize;
        }
        self.placed = (until, said);
    }

    /// Puts the drawings where Hex says they belong, in the words as they are now.
    pub(super) fn place_drawings(&mut self) {
        for drawing in &mut self.drawings {
            if let Some(after) = drawing.said.count_in(&self.words) {
                drawing.after = after;
            }
        }
    }

    /// What by_itself.rs goes by.
    pub(super) fn sound(&self) -> Sound {
        Sound {
            word: self.spoken,
            loud: self.loud,
            written: self.sound_began + self.heard_to,
        }
    }

    /// The pause that ends a message without "over" is over. It begins with the first word, and again
    /// with every other one, and with everything the user types, draws or presses.
    pub(super) fn pause_is_over(&mut self, now: Instant) -> bool {
        if self.stroke.is_some() || self.opening_pen {
            self.touched = now;
        }
        let typed = self.typed.as_deref().unwrap_or_default().trim_end();
        let said = self.words.strip_prefix(typed).unwrap_or_default();
        let open = words::says_something(said) && self.ending() == Ending::Open;
        let drawn = self.drawings.last().map(|last| last.drawn);
        let since = self.changed.max(self.touched);
        let since = drawn.map_or(since, |drawn| since.max(drawn));
        let sound = self.sound();
        let Some(pause) = &mut self.by_itself else {
            return false;
        };
        if !open {
            pause.again();
            return false;
        }
        pause.over(&sound, since, now)
    }

    /// The chat that is picked had its time for a "no".
    pub(super) fn picked_is_over(&mut self, now: Instant) -> bool {
        let since = self.changed.max(self.touched);
        let sound = self.sound();
        let pointed = self.pointed;
        let Some(wait) = &mut self.by_itself else {
            return false;
        };
        if pointed {
            wait.again();
            return false;
        }
        wait.over_all_seen(&sound, since, now)
    }

    /// The user went on with something that is no answer, or was about to when the card closed.
    pub(super) fn goes_on(&self) -> bool {
        let said = words::after_answered(&self.words, &self.answered);
        self.went_on
            || self.by_pause
                && !matches!(self.stage, Stage::Talking)
                && words::says_something(said)
                && !words::goes_ahead(said)
                && !words::wants_change(said)
                && !words::refuses(said)
                && words::ending(said) != Ending::Cancel
                && words::called(said, &self.targets).is_none()
    }

    /// The answer to the picked chat is complete. Words come in pieces, so after "don't" the "send it"
    /// may be on its way.
    pub(super) fn answered_in_full(&self, now: Instant) -> bool {
        self.sound().silent_to(self.changed, now)
    }

    /// The mouse is over the card, at `at`, or no more.
    pub(super) fn point(&mut self, at: Option<Point<Pixels>>) {
        if !matches!(self.stage, Stage::Choosing { .. } | Stage::Going { .. }) {
            return;
        }
        let Some(at) = at else {
            if std::mem::replace(&mut self.pointed, false) {
                self.touch();
            }
            return;
        };
        let from = *self.mouse.get_or_insert(at);
        let moved = (at.x - from.x).abs().max((at.y - from.y).abs()) > px(3.0);
        self.pointed |= moved;
    }

    /// How long the countdown of a message on its way is.
    pub(super) fn count_of_going(&self) -> Duration {
        // Without that wait nothing goes by itself (`go_on_with_hey_ghostex`).
        if self.by_pause && !self.picked_wait.is_zero() {
            self.picked_wait
        } else {
            self.wait
        }
    }

    /// A message that goes without a word has its whole time again.
    pub(super) fn count_again(&mut self) {
        let whole = self.count_of_going();
        if let (true, Stage::Going { at, .. }) = (self.by_pause, &mut self.stage) {
            *at = Instant::now() + whole;
        }
    }

    /// The user is at it: whatever would go by itself waits again.
    pub(super) fn touch(&mut self) {
        self.touched = Instant::now();
        self.count_again();
        if let Some(by_itself) = &mut self.by_itself {
            by_itself.again();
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
    /// The words it was asked with, and how much was drawn: what is pointed at counts too.
    pub(super) words: String,
    pub(super) drawings: usize,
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
    /// The user has to say which. `guess` is the chat the small model would take, by its id, and
    /// `likely` that the words speak for it more than for any other.
    Ask {
        guess: Option<String>,
        likely: bool,
    },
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
    /// It was about to go by itself, and the user spoke. `went_on`: with something else than an
    /// answer, which isn't in the message.
    Held { went_on: bool },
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
    /// The words, with `[Image #n]` and `(mark n)` where something was drawn.
    pub(super) text: String,
    /// Said to the agent under the words, and not shown to the user.
    pub(super) note: String,
    /// Its recording in gxserver.
    pub(super) recording: Option<String>,
    pub(super) pictures: Vec<(u32, PathBuf)>,
    pub(super) request_id: String,
}
