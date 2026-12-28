//! From the setting to the name, and from the name to the end.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::Engine as _;
use futures::StreamExt as _;
use futures::future::{Either, select};
use ghostex_hey_ghostex::by_itself::{ByItself, STILL_TALKING};
use ghostex_hey_ghostex::words::{self, Ending};
use ghostex_hey_ghostex::{Heard, SURE};
use gpui::{AppContext as _, Context, Task};
use serde_json::json;

use super::chats::Chats;
use super::drawing::Tool;
use super::floating::Redraw;
use super::front_window;
use super::listening::{Event, Listening};
use super::said::{Before, Said};
use super::saved::Saved;
use super::send::Request;
use super::state::{OVER_PAUSE, Outgoing, Picked, Stage, Talk};
use super::{pen, screens, send, typing};
use crate::GhostexGpuiApp;
use crate::app::ghostex_capture::platform;
use crate::app::voice_agent::{microphones, recorder};
use crate::shared_settings;

const TICK: Duration = Duration::from_millis(100);
/// The user's answer to "Who is this for?" is complete.
const CHOICE_PAUSE: Duration = Duration::from_millis(600);
/// Words that answer nothing are forgotten after this long, so the next ones count on their own.
const ANSWER_OVER: Duration = Duration::from_secs(2);
/// A message that a pause ended isn't sent while a voice may still say "no". When its words don't
/// come for this long, the user is asked.
const NO_ANSWER: Duration = Duration::from_secs(10);
/// How long the microphone waits for that answer; the buttons stay.
const CHOICE_BY_VOICE: Duration = Duration::from_secs(60);
/// "Cancel" on its own, then this long.
const CANCEL_PAUSE: Duration = Duration::from_millis(1200);
/// A cancelled request with fewer words is kept in Past recordings only.
const LEAST_REMEMBERED: usize = 4;
/// "Undo" or "bring back the last one", then this long.
const BACK_PAUSE: Duration = Duration::from_millis(1500);
/// Nothing said after the name: it was a mistake.
const NOTHING_SAID: Duration = Duration::from_secs(6);
/// A noise, but no words, for this long.
const NO_WORDS: Duration = Duration::from_secs(25);
/// Neither a word nor a drawing for this long, and no pause ended the message (by_itself.rs): the
/// user went away. Nothing is sent.
const FORGOTTEN: Duration = Duration::from_secs(120);
/// Longer than anything said in one go.
const LONGEST: Duration = Duration::from_secs(10 * 60);
/// After a pause this long the card looks up where the words so far would go.
pub(super) const LOOK_AHEAD: Duration = Duration::from_millis(900);
/// Below this the microphone hears silence (Dictate's `QUIET_LEVEL`).
const QUIET_LEVEL: f32 = 0.25;
/// Ghostex has started by then.
const WARM_UP_AFTER: Duration = Duration::from_secs(5);
const CHECK_TIMEOUT: Duration = Duration::from_secs(25);
/// Hex checks a name in about 0.3 s, and takes seconds when its model has to load first.
const HEX_IS_SLOW: Duration = Duration::from_millis(500);
const TRANSCRIBE_TIMEOUT: Duration = Duration::from_secs(120);
const NOTE_FOR: Duration = Duration::from_secs(6);
/// After a pause nobody waits for the message to go, so the small model has at least this long.
const FIND_CHAT: Duration = Duration::from_secs(5);

impl GhostexGpuiApp {
    /// Called once the app entity exists, in the window that leads.
    pub(crate) fn initialize_hey_ghostex(&mut self, cx: &mut Context<Self>) {
        self.hey_ghostex.saved = Saved::load();
        self.hey_ghostex.redraw = Some(cx.new(|_| Redraw));
        self.hey_ghostex.ink = Some(cx.new(|_| Redraw));
        let settings = shared_settings::shared_sidebar_settings_snapshot();
        self.hey_ghostex_settings_changed(&settings, cx);
        self.keep_hey_ghostex_in_rail_once(cx);
        self.send_hey_ghostex_left_over(cx);
    }

    pub(crate) fn hey_ghostex_settings_changed(
        &mut self,
        settings: &shared_settings::SharedSidebarSettingsSnapshot,
        cx: &mut Context<Self>,
    ) {
        let was_on = self.hey_ghostex.on;
        self.hey_ghostex.on = settings.hey_ghostex_enabled() && platform::supported();
        if self.hey_ghostex.on && !was_on {
            platform::start_frontmost_tracking();
        }
        if self.hey_ghostex.microphone != microphones::chosen() {
            // Another microphone: `sync` opens it.
            self.hey_ghostex.listening = None;
        }
        if self.hey_ghostex.on {
            self.end_hey_ghostex_note(cx);
        }
        self.sync_hey_ghostex_shortcut(settings, cx);
        self.sync_hey_ghostex(cx);
    }

    /// Opens or closes the microphone and the tab to match the setting, the pause and setup.
    ///
    /// CDXC:HeyGhostex 2026-12-24 DECISION: User, asked what happens to a message that can still be undone when Hey Ghostex is paused or turned off: "Do not send it. The words stay in Past recordings." The card used to go away while the message stayed in `Saved::waiting`, and it went to the coordinator at Ghostex's next start. Quitting is different (`release_hey_ghostex`): that message still goes out at the next start.
    pub(super) fn sync_hey_ghostex(&mut self, cx: &mut Context<Self>) {
        let hey = &self.hey_ghostex;
        let listen = hey.setup.is_some() || (hey.on && !hey.saved.paused);
        let talk = hey.talk.as_ref();
        if !listen && talk.is_some_and(|talk| talk.typed.is_some() && talk.recording.is_some()) {
            // It gets no more sound: what was said is written down, and the user types on.
            self.toggle_hey_ghostex_microphone(cx);
        }
        let hey = &mut self.hey_ghostex;
        if !listen {
            let listened = hey.listening.take().is_some();
            hey.events = None;
            hey.warm_up = None;
            hey.problem = None;
            hey.checking = false;
            // What was typed has nothing to do with the microphone. What was spoken in the same card
            // and waits for a "no" does: nobody would hear it.
            let typed = hey.talk.as_ref().is_some_and(|talk| {
                let typing = matches!(talk.stage, Stage::Talking) || talk.words_were_typed;
                talk.typed.is_some() && (typing || !listened)
            });
            self.drop_held_hey_ghostex();
            if !typed {
                self.cancel_hey_ghostex(cx);
            }
        } else if hey.listening.is_none() {
            let (events, mut heard) = futures::channel::mpsc::unbounded();
            let threshold = hey
                .saved
                .threshold
                .unwrap_or(ghostex_hey_ghostex::THRESHOLD);
            hey.microphone = microphones::chosen();
            hey.listening = Some(Listening::start(threshold, events));
            hey.warm_up = Some(warm_up_hex(cx));
            hey.events = Some(cx.spawn(async move |this, cx| {
                while let Some(event) = heard.next().await {
                    if this
                        .update(cx, |app, cx| app.hey_ghostex_heard(event, cx))
                        .is_err()
                    {
                        break;
                    }
                }
            }));
        }
        self.tell_rails_about_hey_ghostex(cx);
        if self.hey_ghostex.on || self.hey_ghostex.tab.note {
            self.open_hey_ghostex_tab(cx);
        } else {
            self.close_hey_ghostex_tab(cx);
        }
        self.redraw_hey_ghostex(cx);
    }

    /// The window that leads is closing or Ghostex quits: the microphone closes now. A message that
    /// can still be undone is kept for the next start (`send_hey_ghostex_left_over`), so the talk ends here
    /// and not as a pause.
    pub(crate) fn release_hey_ghostex(&mut self, cx: &mut Context<Self>) {
        self.hey_ghostex.on = false;
        self.hey_ghostex.tab.note = false;
        super::shortcut::unregister();
        self.hey_ghostex.shortcut = String::new();
        self.hey_ghostex.shortcut_presses = None;
        self.hey_ghostex.setup = None;
        self.hey_ghostex.held = None;
        self.end_hey_ghostex_talk(cx);
        self.hey_ghostex.card.close(cx);
        self.sync_hey_ghostex(cx);
    }

    /// A click on the tab.
    pub(super) fn toggle_hey_ghostex_pause(&mut self, cx: &mut Context<Self>) {
        self.hey_ghostex.saved.paused = !self.hey_ghostex.saved.paused;
        self.hey_ghostex.saved.save();
        self.sync_hey_ghostex(cx);
    }

    fn hey_ghostex_heard(&mut self, event: Event, cx: &mut Context<Self>) {
        match event {
            Event::Microphone(opened) => {
                self.hey_ghostex.deaf = opened.is_err();
                self.hey_ghostex.problem = opened.err();
                self.tell_rails_about_hey_ghostex(cx);
                self.redraw_hey_ghostex(cx);
            }
            Event::Voice => cx
                .background_executor()
                .spawn(async { wake_hex() })
                .detach(),
            Event::Try(heard) => self.hey_ghostex_setup_heard(heard, cx),
            Event::Name {
                heard,
                began,
                early,
            } => {
                let scale = self.hey_ghostex_scale();
                self.hey_ghostex.early = early.map(|mut early| {
                    early.scale = scale;
                    early
                });
                self.check_hey_ghostex_name(heard, began, cx)
            }
        }
    }

    /// Hex says whether it was really the name. Meanwhile the tab lights up.
    ///
    /// CDXC:HeyGhostex 2026-12-24 WHY: while Hex loads its model after a start, this took seconds in
    /// which nothing showed and drawings were lost. So when Hex is slow and the listener has no doubt,
    /// the pen is there before Hex answers, and goes again if it wasn't the name. Not otherwise: the
    /// listener alone is wrong about four times in an hour of talk near it, and once when it has no
    /// doubt.
    fn check_hey_ghostex_name(
        &mut self,
        heard: Heard,
        sound_began: Instant,
        cx: &mut Context<Self>,
    ) {
        // Talking already. While a message can still be undone or moved, a new one may start.
        let busy = self.hey_ghostex.talk.as_ref().is_some_and(|talk| {
            matches!(talk.stage, Stage::Talking | Stage::Finishing { .. })
                || talk.recording.is_some() && !matches!(talk.stage, Stage::Going { .. })
        });
        if busy || !self.hey_ghostex.on {
            self.hey_ghostex.early = None;
            self.hey_ghostex_listen_again();
            return;
        }
        self.hey_ghostex.checking = true;
        self.redraw_hey_ghostex(cx);
        let like = self.hey_ghostex.saved.like.clone();
        let executor = cx.background_executor().clone();
        let scale = self.hey_ghostex_scale();
        let slow = executor.timer(HEX_IS_SLOW);
        let sure = heard.score >= SURE && self.hey_ghostex.talk.is_none();
        // The last message's card doesn't belong in the pictures: they are taken once it is gone.
        let screens = if self.hey_ghostex.talk.is_some() || self.hey_ghostex.card.is_open() {
            Vec::new()
        } else {
            screens::all(scale, cx)
        };
        cx.spawn(async move |this, cx| {
            let away = crate::app::gx_store::computer_presence::read(&executor)
                .await
                .away;
            if away {
                let _ = this.update(cx, |app, cx| {
                    app.hey_ghostex_was_not_named(None, cx);
                });
                return;
            }
            let checked = executor.spawn(async move { what_hex_heard(&heard, &like) });
            // The pictures to draw on are taken meanwhile, so the pen is there with the answer.
            let front = executor.spawn(async { front_window::describe() });
            let (front, shots) = futures::join!(front, pen::pictures(screens, scale, &executor));
            let mut shown = None;
            let mut there = Some((front, shots));
            let checked = match select(checked, slow).await {
                Either::Left((checked, _)) => checked,
                Either::Right((_, checked)) => {
                    if let Some((front, shots)) = there.take_if(|_| sure) {
                        let began = this.update(cx, |app, cx| {
                            app.begin_hey_ghostex_talk(front, shots, sound_began, cx)
                        });
                        shown = began.ok().flatten();
                    }
                    checked.await
                }
            };
            let _ = this.update(cx, |app, cx| {
                let on_screen = app.hey_ghostex.talk.as_ref().map(|talk| talk.began);
                // Closed by the user before Hex answered.
                if there.is_none() && (shown.is_none() || on_screen != shown) {
                    app.hey_ghostex.checking = false;
                    return app.redraw_hey_ghostex(cx);
                }
                match checked {
                    Ok(answer) if answer["named"] == true => {
                        app.hey_ghostex.checking = false;
                        app.hey_ghostex.problem = None;
                        if let Some((front, shots)) = there {
                            app.begin_hey_ghostex_talk(front, shots, sound_began, cx);
                        }
                        app.hey_ghostex_was_named(cx);
                    }
                    Ok(_) => app.hey_ghostex_was_not_named(None, cx),
                    Err(problem) => app.hey_ghostex_was_not_named(Some(problem), cx),
                }
            });
        })
        .detach();
    }

    pub(super) fn hey_ghostex_listen_again(&self) {
        if let Some(listening) = &self.hey_ghostex.listening {
            listening.back();
        }
    }

    fn hey_ghostex_was_not_named(&mut self, problem: Option<String>, cx: &mut Context<Self>) {
        self.hey_ghostex.checking = false;
        self.hey_ghostex.early = None;
        if problem.is_some() {
            self.hey_ghostex.problem = problem;
        }
        if self
            .hey_ghostex
            .talk
            .as_ref()
            .is_some_and(|talk| talk.unchecked)
        {
            self.close_hey_ghostex_talk(cx);
        }
        self.hey_ghostex_listen_again();
        self.redraw_hey_ghostex(cx);
    }

    /// It was the name: what was said since is recorded.
    fn hey_ghostex_was_named(&mut self, cx: &mut Context<Self>) {
        let Some(recording) = self.record_hey_ghostex() else {
            return self.end_hey_ghostex_talk(cx);
        };
        let now = Instant::now();
        if let Some(talk) = self.hey_ghostex.talk.as_mut() {
            talk.recording = Some(recording);
            talk.unchecked = false;
            (talk.began, talk.changed, talk.written, talk.loud) = (now, now, now, now);
        }
        // Its answer is for the talk that began now.
        self.ask_about_hey_ghostex_chats(cx);
        self.hey_ghostex_tools_take_keys(cx);
        self.redraw_hey_ghostex(cx);
    }

    /// The card and the pen, and nothing recorded yet. Answers when it began.
    fn begin_hey_ghostex_talk(
        &mut self,
        front: String,
        shots: Vec<pen::Shot>,
        sound_began: Instant,
        cx: &mut Context<Self>,
    ) -> Option<Instant> {
        // Turned off meanwhile.
        self.hey_ghostex.listening.as_ref()?;
        // What the user says next may be "undo".
        self.hold_hey_ghostex_message(cx);
        self.close_hey_ghostex_talk(cx);
        self.start_hey_ghostex_stage(Stage::Talking, front, cx);
        self.hide_hey_ghostex_tab(cx);
        let talk = self.hey_ghostex.talk.as_mut()?;
        talk.unchecked = true;
        talk.sound_began = sound_began;
        let began = talk.began;
        if shots.is_empty() {
            self.hey_ghostex_pen(cx);
        } else {
            self.open_hey_ghostex_screens(shots, cx);
        }
        self.redraw_hey_ghostex(cx);
        Some(began)
    }

    /// The name, while the card listens for "change": the listener hears no name then, so what is
    /// being recorded goes on as the next request. The message on the card goes out in its time.
    fn hey_ghostex_named_again(&mut self, cx: &mut Context<Self>) {
        let heard = self
            .hey_ghostex
            .talk
            .as_mut()
            .map(|talk| (talk.recording.take(), talk.sound_began, talk.loud));
        let front = front_window::describe();
        self.hold_hey_ghostex_message(cx);
        self.close_hey_ghostex_talk(cx);
        self.start_hey_ghostex_stage(Stage::Talking, front, cx);
        self.hide_hey_ghostex_tab(cx);
        self.ask_about_hey_ghostex_chats(cx);
        if let (Some(talk), Some(heard)) = (self.hey_ghostex.talk.as_mut(), heard) {
            (talk.recording, talk.sound_began, talk.loud) = heard;
        }
        self.hey_ghostex_pen(cx);
        self.redraw_hey_ghostex(cx);
    }

    pub(super) fn start_hey_ghostex_stage(
        &mut self,
        stage: Stage,
        front: String,
        cx: &mut Context<Self>,
    ) {
        let now = Instant::now();
        let Chats {
            targets,
            looks,
            used,
            open,
        } = self.hey_ghostex_chats();
        // Ghostex's own window has the keyboard: the chat in it is what the user looks at.
        let on_screen = open.filter(|_| cx.active_window().is_some());
        self.hey_ghostex.card.keyboard = false;
        self.hey_ghostex.card.sent = false;
        self.hey_ghostex.talk = Some(Talk {
            stage,
            recording: None,
            typed: None,
            writing: None,
            words_were_typed: false,
            deaf: None,
            unchecked: false,
            sound_began: now,
            words: String::new(),
            began: now,
            wait: send::wait(),
            picked_wait: send::picked_wait(),
            by_itself: ByItself::new(send::pause()),
            by_pause: false,
            touched: now,
            pointed: false,
            mouse: None,
            answered: String::new(),
            went_on: false,
            doubt: false,
            finished: None,
            due: None,
            going_to: None,
            at_once: false,
            change: false,
            changed: now,
            written: now,
            spoken: now,
            caught_up: false,
            heard_to: Duration::ZERO,
            loud: now,
            spoke_up: None,
            drawings: Vec::new(),
            pictures: Vec::new(),
            next_id: 1,
            tool: Tool::Arrow,
            draws: false,
            placed: Default::default(),
            asking: Vec::new(),
            front,
            targets,
            looks,
            used,
            about: HashMap::new(),
            likely: None,
            on_screen,
            shown: None,
            pick: None,
            looks_ahead: 0,
            screens: Vec::new(),
            pen_round: 0,
            stroke: None,
            opening_pen: false,
            no_pen: false,
            _tick: self.hey_ghostex_ticker(cx),
        });
    }

    /// Everything heard since the name, and from now on, goes into a recording.
    pub(super) fn record_hey_ghostex(&mut self) -> Option<recorder::ActiveRecording> {
        let listening = self.hey_ghostex.listening.as_ref()?;
        match recorder::ActiveRecording::start_fed() {
            Ok((recording, sound)) => {
                listening.record(sound);
                Some(recording)
            }
            Err(error) => {
                listening.back();
                self.hey_ghostex.problem = Some(error.message());
                None
            }
        }
    }

    fn hey_ghostex_ticker(&self, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                if this.update(cx, |app, cx| app.hey_ghostex_tick(cx)).is_err() {
                    break;
                }
            }
        })
    }

    fn hey_ghostex_tick(&mut self, cx: &mut Context<Self>) {
        let Some(talk) = self.hey_ghostex.talk.as_mut() else {
            return;
        };
        if talk.unchecked {
            return self.redraw_hey_ghostex(cx);
        }
        if talk.types() {
            return self.look_ahead_of_typing(cx);
        }
        let now = Instant::now();
        let sound = talk
            .recording
            .as_ref()
            .map(|recording| (recording.level(), recording.live_words()));
        if let Some((level, heard)) = sound {
            if level >= QUIET_LEVEL {
                talk.voice(now);
            }
            let said = match talk.stage {
                Stage::Talking => words::without_name(&heard.text, &self.hey_ghostex.saved.like),
                _ => heard.text.as_str(),
            };
            talk.caught_up = !heard.until.is_zero() && talk.sound_began + heard.until >= talk.loud;
            let said = match (&talk.typed, &talk.stage) {
                (Some(before), Stage::Talking) => typing::joined(before, &words::sentence(said)),
                _ => words::sentence(said),
            };
            let news = said != talk.words;
            if news {
                talk.words = said;
                talk.written = now;
                if let Some(by_itself) = &mut talk.by_itself {
                    by_itself.again();
                }
                // CDXC:HeyGhostex 2026-12-26 WHY: the countdown began when Hex had written the last word, so on a busy computer a message went out 8 to 10 seconds after it was spoken instead of 5. Hex says how far into the sound it was when it wrote them, silence included: a new word was spoken after the sound it had before, and not after the last sound of a voice.
                talk.spoken = if heard.until.is_zero() {
                    now
                } else {
                    let from = talk.sound_began + talk.heard_to.min(heard.until);
                    let spoken = talk.loud.clamp(from, talk.sound_began + heard.until);
                    spoken.clamp(talk.began.min(now), now)
                };
                talk.changed = match talk.stage {
                    Stage::Talking => talk.spoken,
                    _ => now,
                };
            }
            talk.heard_to = heard.until;
            if matches!(talk.stage, Stage::Talking) {
                talk.guess_places(heard.until);
                if news {
                    talk.place_drawings();
                }
            }
        }
        self.ask_for_hey_ghostex_drawings(cx);
        let Some(talk) = self.hey_ghostex.talk.as_mut() else {
            return;
        };
        let quiet = talk.quiet(now);
        if matches!(talk.stage, Stage::Talking)
            && quiet >= BACK_PAUSE
            && now - talk.loud >= STILL_TALKING
            && talk.drawings.is_empty()
            && talk.stroke.is_none()
        {
            let said = match words::ending(&talk.words) {
                Ending::Over(before) => before,
                _ => &talk.words,
            };
            let said = said.to_string();
            if self.hey_ghostex_asks_back(&said) {
                return self.bring_back_hey_ghostex(&said, cx);
            }
        }
        let Some(talk) = self.hey_ghostex.talk.as_mut() else {
            return;
        };
        let pause_is_over = matches!(talk.stage, Stage::Talking) && talk.pause_is_over(now);
        let picked_is_over =
            matches!(talk.stage, Stage::Choosing { .. }) && talk.picked_is_over(now);
        match &talk.stage {
            Stage::Talking => {
                let nothing =
                    talk.words.is_empty() && talk.drawings.is_empty() && talk.stroke.is_none();
                match talk.ending() {
                    Ending::Over(_)
                        if words::over_and_send(&talk.words)
                            && matches!(
                                talk.pick.as_ref().and_then(|pick| pick.answer.as_ref()),
                                Some(Picked::One(_))
                            ) =>
                    {
                        self.skip_hey_ghostex_wait(cx)
                    }
                    // Drawing the last arrow takes longer than saying it.
                    Ending::Over(_) if talk.stroke.is_some() => talk.changed = now,
                    // A voice that goes on is heard before its words are written.
                    Ending::Over(before)
                        if quiet >= talk.over_pause()
                            && (now - talk.loud >= STILL_TALKING
                                || now - talk.written >= 2 * OVER_PAUSE) =>
                    {
                        if before.is_empty() && talk.drawings.is_empty() {
                            self.end_hey_ghostex_talk(cx);
                        } else {
                            self.finish_hey_ghostex_talk(now - quiet, cx);
                        }
                    }
                    // The answer is there by the time the pause is over.
                    Ending::Over(before) => {
                        let before = before.to_string();
                        self.pick_hey_ghostex_target(&before, cx);
                    }
                    Ending::Cancel if quiet >= CANCEL_PAUSE => self.cancel_hey_ghostex(cx),
                    Ending::Open if nothing && now - talk.began >= NOTHING_SAID => {
                        // CDXC:HeyGhostex 2026-12-26 WHY: words take a moment to be written, and on a very busy computer longer than this. The card used to take that for a mistaken start and close, and what was said was lost.
                        let quiet = now - talk.loud >= NOTHING_SAID;
                        let most = if talk.caught_up { NO_WORDS } else { FORGOTTEN };
                        if quiet && talk.caught_up || now - talk.began >= most {
                            self.end_hey_ghostex_talk(cx);
                        }
                    }
                    _ if now - talk.began >= LONGEST
                        || (quiet >= FORGOTTEN
                            && talk.stroke.is_none()
                            && talk
                                .drawings
                                .last()
                                .is_none_or(|last| now - last.drawn >= FORGOTTEN)) =>
                    {
                        let detail = if talk.words.is_empty() {
                            "Nothing was sent."
                        } else {
                            "Nothing was sent. What you said is in Past recordings."
                        };
                        self.end_hey_ghostex_talk(cx);
                        self.hey_ghostex_note("I stopped listening", detail, cx);
                    }
                    Ending::Open if pause_is_over => {
                        talk.by_pause = true;
                        self.finish_hey_ghostex_talk(now, cx);
                    }
                    // Its chat is there by the time the pause is over.
                    Ending::Open if talk.by_itself.is_some_and(|pause| pause.at().is_some()) => {
                        let said = talk.words.clone();
                        self.pick_hey_ghostex_target(&said, cx);
                    }
                    Ending::Open if quiet >= LOOK_AHEAD && talk.wants_a_look() => {
                        let said = talk.words.clone();
                        talk.looks_ahead += 1;
                        self.pick_hey_ghostex_target(&said, cx);
                    }
                    _ => {}
                }
            }
            // The time is up, and the small model still hasn't said which chat.
            Stage::Finishing { message: Some(_) } if talk.due.is_some_and(|due| now >= due) => {
                return self.go_on_with_hey_ghostex(cx);
            }
            Stage::Choosing { since, .. }
                if talk.recording.is_some() && now - *since >= CHOICE_BY_VOICE =>
            {
                // A "no" would not be heard any more.
                talk.by_itself = None;
                self.stop_hey_ghostex_choice(cx);
            }
            Stage::Choosing {
                targets, picked, ..
            } => {
                let picked = *picked;
                let said = words::after_answered(&talk.words, &talk.answered);
                let refuses = words::wants_change(said) || words::refuses(said);
                // After a pause the user may only be going on, and most names are words like others.
                let chosen = |said: &str| {
                    if talk.by_pause && !words::is_short_answer(said) {
                        words::answers(said, targets)
                            .or_else(|| words::called(said, &talk.targets))
                            .cloned()
                    } else {
                        words::chosen(said, targets)
                            .or_else(|| words::called(said, &talk.targets))
                            .or_else(|| words::named(said, &talk.targets))
                            .cloned()
                    }
                };
                let never_heard_out = talk
                    .by_itself
                    .and_then(|wait| wait.at())
                    .is_some_and(|at| now >= at + NO_ANSWER);
                if never_heard_out {
                    talk.by_itself = None;
                }
                let more = quiet < CHOICE_PAUSE
                    || !talk.answered_in_full(now)
                    || words::stops_short(said) && quiet < ANSWER_OVER;
                if words::ending(said) == Ending::Cancel && quiet >= CANCEL_PAUSE {
                    self.cancel_hey_ghostex(cx);
                } else if !said.is_empty() && more {
                    // Perhaps there is more to come.
                } else if words::goes_ahead(said) {
                    self.confirm_hey_ghostex(picked, cx);
                } else if let Some(target) = (!refuses)
                    .then(|| chosen(said).or_else(|| chosen(words::after_no(said))))
                    .flatten()
                {
                    talk.answered = talk.words.clone();
                    self.choose_hey_ghostex_target(target, true, cx);
                } else if words::says_something(said) {
                    // "No", or something else that is no yes: from now on the user is asked.
                    talk.by_itself = None;
                    talk.went_on |= talk.by_pause && !refuses;
                    if refuses || quiet >= ANSWER_OVER {
                        talk.answered = talk.words.clone();
                    }
                } else if picked_is_over {
                    self.confirm_hey_ghostex(picked, cx);
                }
            }
            Stage::Going { .. }
                if words::after_name_as(&talk.words, &self.hey_ghostex.saved.like, true)
                    .is_some() =>
            {
                return self.hey_ghostex_named_again(cx);
            }
            Stage::Going { message, at } => {
                let (at, by_pause) = (*at, talk.by_pause);
                let said = Some(talk.words.as_str()).filter(|said| !said.is_empty());
                // "Don't" may become "don't send it", and "send it" may become "send it to the Website
                // Coordinator". After an "over" a "no" counts as it is once the time is up.
                let full = talk.answered_in_full(now);
                let whole = full || !by_pause && now >= at;
                let answer = said.filter(|said| {
                    quiet >= CHOICE_PAUSE
                        && whole
                        && (quiet >= ANSWER_OVER || !words::stops_short(said))
                });
                let refuses = |said: &str| words::wants_change(said) || words::refuses(said);
                let other = answer
                    .filter(|said| full && !refuses(said))
                    .and_then(|said| {
                        words::called(said, &talk.targets)
                            .or_else(|| words::called(words::after_no(said), &talk.targets))
                            .filter(|target| target.id != message.target)
                            .cloned()
                    });
                // Not while a word may be "change".
                let heard_out =
                    talk.sound().silent_to(at, now) && (said.is_none() || answer.is_some());
                let waited = now.saturating_duration_since(at);
                let hanging = said.is_some_and(words::stops_short) && quiet < ANSWER_OVER;
                if answer
                    .is_some_and(|said| refuses(said) || by_pause && words::says_something(said))
                {
                    talk.answered = talk.words.clone();
                }
                if answer.is_some_and(|said| words::ending(said) == Ending::Cancel) {
                    self.cancel_hey_ghostex(cx);
                } else if answer.is_some_and(words::only_waits) {
                    self.keep_hey_ghostex_back(false, cx);
                } else if answer.is_some_and(refuses) {
                    self.undo_hey_ghostex(cx);
                } else if full && answer.is_some_and(words::goes_ahead) {
                    self.send_hey_ghostex_now(true, cx);
                } else if let Some(target) = other {
                    self.undo_hey_ghostex(cx);
                    self.choose_hey_ghostex_target(target, true, cx);
                } else if by_pause && answer.is_some_and(words::says_something) {
                    // Nobody said "over", so whoever goes on talking may not be done.
                    self.keep_hey_ghostex_back(true, cx);
                } else if by_pause && talk.pointed {
                    talk.count_again();
                } else if by_pause && waited >= NO_ANSWER {
                    self.keep_hey_ghostex_back(false, cx);
                } else if now >= at
                    && (heard_out || !by_pause && !hanging && waited >= send::HEAR_OUT)
                {
                    // Sent without a word: Ghostex offers the way back, as after "send it".
                    self.send_hey_ghostex_now(by_pause, cx);
                }
            }
            Stage::Note { until, .. } if now >= *until => self.end_hey_ghostex_talk(cx),
            Stage::Moving { until, .. } if now >= *until => self.fade_hey_ghostex_card(cx),
            _ => {}
        }
        if let Some(talk) = self.hey_ghostex.talk.as_mut() {
            talk.note_going_to(now);
        }
        self.redraw_hey_ghostex(cx);
    }

    /// Has Hex write down what was said before each new drawing.
    fn ask_for_hey_ghostex_drawings(&mut self, cx: &mut Context<Self>) {
        let like = &self.hey_ghostex.saved.like;
        let Some(talk) = self.hey_ghostex.talk.as_mut() else {
            return;
        };
        let Some(recording) = &talk.recording else {
            return;
        };
        let began = talk.began;
        let sound = recording.sound();
        for drawing in &mut talk.drawings {
            if !matches!(drawing.said, Said::Waiting) || drawing.at > sound {
                continue;
            }
            drawing.said = Said::Asked;
            let (id, like) = (drawing.id, like.clone());
            // Read now: the file is gone soon after the last word.
            let before = Before::read(recording.path(), drawing.at);
            let said = cx
                .background_executor()
                .spawn(async move { before.map_or(Said::Unknown, |before| before.said(&like)) });
            talk.asking.push(cx.spawn(async move |this, cx| {
                let said = said.await;
                let _ = this.update(cx, |app, cx| {
                    let talk = app.hey_ghostex.talk.as_mut();
                    let Some(talk) = talk.filter(|talk| talk.began == began) else {
                        return;
                    };
                    let drawing = talk.drawings.iter_mut().find(|drawing| drawing.id == id);
                    if let Some(drawing) = drawing {
                        drawing.said = said;
                        talk.place_drawings();
                        app.redraw_hey_ghostex(cx);
                    }
                });
            }));
        }
    }

    /// ✕ or "cancel". What was said stays in Past recordings, as a cancelled dictation does.
    pub(super) fn cancel_hey_ghostex(&mut self, cx: &mut Context<Self>) {
        self.forget_hey_ghostex_message();
        self.end_hey_ghostex_talk(cx);
    }

    /// Takes everything off the screen and waits for the name again.
    pub(super) fn end_hey_ghostex_talk(&mut self, cx: &mut Context<Self>) {
        self.hey_ghostex.early = None;
        if self.hey_ghostex.talk.is_some() {
            self.close_hey_ghostex_talk(cx);
            self.hey_ghostex_listen_again();
        }
    }

    /// The message is on its way: the card has nothing more to say.
    ///
    /// CDXC:HeyGhostex 2026-12-26 DECISION: User: "after I send it like stays on screen for a while. I don't like that." It fades out at once. It used to say "Going to …" until the chat had it, and then "… has it" with Move and Open for eight seconds. A message that couldn't be sent brings the card back (`hey_ghostex_failed`).
    pub(super) fn fade_hey_ghostex_card(&mut self, cx: &mut Context<Self>) {
        self.hey_ghostex.card.sent = true;
        self.end_hey_ghostex_talk(cx);
    }

    /// Ends the talk, and its card goes (`card_window.rs`); the listener goes on with what it was doing.
    pub(super) fn close_hey_ghostex_talk(&mut self, cx: &mut Context<Self>) {
        self.keep_typed_hey_ghostex();
        self.close_hey_ghostex_screens(cx);
        self.take_hey_ghostex_keyboard(cx);
        let Some(mut talk) = self.hey_ghostex.talk.take() else {
            return;
        };
        if let Some(recording) = talk.recording.take() {
            // Words worth keeping are kept like a cancelled dictation's; a mistaken start isn't.
            let talked = matches!(talk.stage, Stage::Talking);
            let keep = (talked || talk.goes_on()) && !talk.words.is_empty();
            let request = keep.then(|| Request::new(&talk.words, &talk));
            let at = chrono::Utc::now().timestamp_millis();
            let put_away = cx
                .background_executor()
                .spawn(async move { put_away(recording, request) });
            cx.spawn(async move |this, cx| {
                // An "undo" that was misheard and cancelled is not what "the last one" means.
                if let Some(message) = put_away.await.filter(|message| {
                    talked
                        && (!message.pictures.is_empty()
                            || message.text.split_whitespace().count() >= LEAST_REMEMBERED)
                }) {
                    let _ = this.update(cx, |app, _| app.remember_hey_ghostex(&message, at, false));
                }
            })
            .detach();
        }
        self.show_hey_ghostex_tab(cx);
        self.redraw_hey_ghostex(cx);
    }

    /// "Over", or the Send button: the words are written down and go to a chat. The time to undo it
    /// counts from `done`, the last word or the press.
    pub(super) fn finish_hey_ghostex_talk(&mut self, done: Instant, cx: &mut Context<Self>) {
        // An arrow drawn just now.
        self.ask_for_hey_ghostex_drawings(cx);
        self.hey_ghostex.early = None;
        let Some(talk) = self.hey_ghostex.talk.as_mut() else {
            return;
        };
        if talk.types() {
            return self.send_typed_hey_ghostex(cx);
        }
        let asking = std::mem::take(&mut talk.asking);
        let typed = talk.typed.clone().unwrap_or_default();
        let Some(recording) = talk.recording.take() else {
            return;
        };
        let by_pause = talk.by_pause;
        talk.stage = Stage::Finishing { message: None };
        talk.due = Some(
            done + talk.wait.max(if talk.by_pause {
                FIND_CHAT
            } else {
                Duration::ZERO
            }),
        );
        let live = talk.words.clone();
        let began = talk.began;
        // Asked while the final words are written down, unless "over" asked already.
        let before = match words::ending(&live) {
            Ending::Over(before) => before.to_string(),
            _ => live.clone(),
        };
        if !before.is_empty() {
            self.pick_hey_ghostex_target(&before, cx);
        }
        if by_pause {
            // Nobody said "over": a "no", or whatever the user goes on with, is heard from now on.
            if let Some(talk) = self.hey_ghostex.talk.as_mut() {
                (talk.finished, talk.by_itself) = (Some(live.clone()), None);
            }
            self.listen_for_hey_ghostex_choice(cx);
        } else {
            self.hey_ghostex_listen_again();
        }
        self.leave_hey_ghostex_screens(cx);
        let written = cx
            .background_executor()
            .spawn(async move { write_down(recording) });
        cx.spawn(async move |this, cx| {
            let written = written.await;
            futures::future::join_all(asking).await;
            let _ = this.update(cx, |app, cx| {
                // Hex wrote these words already while they were spoken; the final ones are better.
                let text = match written.text {
                    Some(text) => typing::joined(&typed, &text),
                    None => live,
                };
                // Cancelled meanwhile, and perhaps another one began.
                if app
                    .hey_ghostex
                    .talk
                    .as_ref()
                    .is_some_and(|talk| talk.began == began)
                {
                    app.compose_hey_ghostex(text, written.recording, cx);
                }
            });
        })
        .detach();
        self.redraw_hey_ghostex(cx);
    }

    /// Listens for which chat the user names. What is being recorded for that already goes on.
    ///
    /// CDXC:HeyGhostex 2026-12-28 WHY: after a pause one recording goes from the end of the message to the answer. There used to be none while the final words were written down, and a new one when the chat changed, so a "no" said just then was lost and the message went.
    pub(super) fn listen_for_hey_ghostex_choice(&mut self, cx: &mut Context<Self>) {
        let Some(talk) = self.hey_ghostex.talk.as_mut() else {
            return;
        };
        if talk.recording.is_some() {
            return;
        }
        let now = Instant::now();
        // What was typed is the message, and no answer.
        talk.words = String::new();
        (talk.changed, talk.written, talk.touched) = (now, now, now);
        (talk.sound_began, talk.spoken) = (now, now);
        (talk.heard_to, talk.answered) = (Duration::ZERO, String::new());
        (talk.pointed, talk.mouse) = (false, None);
        // Who types turned no microphone on.
        if talk.words_were_typed {
            return;
        }
        let began = talk.began;
        let spoke_in_the_card = talk.typed.is_some();
        if self.hey_ghostex.listening.is_some() {
            let recording = self.record_hey_ghostex();
            if let Some(talk) = self.hey_ghostex.talk.as_mut() {
                talk.recording = recording;
            }
            return;
        }
        // Nobody listens for the name: the microphone was turned on in the card.
        if !spoke_in_the_card {
            return;
        }
        let opened = cx
            .background_executor()
            .spawn(async { recorder::ActiveRecording::start_live() });
        cx.spawn(async move |this, cx| {
            let Ok(recording) = opened.await else {
                return;
            };
            let left = this.update(cx, |app, _| {
                let talk = app.hey_ghostex.talk.as_mut();
                let talk = talk.filter(|talk| {
                    talk.began == began
                        && talk.recording.is_none()
                        && matches!(
                            talk.stage,
                            Stage::Finishing { .. } | Stage::Going { .. } | Stage::Choosing { .. }
                        )
                });
                let Some(talk) = talk else {
                    return Some(recording);
                };
                let now = Instant::now();
                (talk.sound_began, talk.spoken) = (now, now);
                talk.recording = Some(recording);
                None
            });
            if let Ok(Some(recording)) = left {
                let gone = cx.background_executor();
                gone.spawn(async move { recording.finish().forget() })
                    .detach();
            }
        })
        .detach();
    }

    /// The user answered, or doesn't: the microphone waits for the name again.
    pub(super) fn stop_hey_ghostex_choice(&mut self, cx: &mut Context<Self>) {
        if let Some(talk) = self.hey_ghostex.talk.as_mut()
            && let Some(recording) = talk.recording.take()
        {
            let request = talk.goes_on().then(|| Request::new(&talk.words, talk));
            talk.went_on = false;
            cx.background_executor()
                .spawn(async move { put_away(recording, request) })
                .detach();
        }
        self.hey_ghostex_listen_again();
    }

    pub(super) fn hey_ghostex_note(&mut self, title: &str, detail: &str, cx: &mut Context<Self>) {
        let note = Stage::Note {
            title: title.to_string(),
            detail: detail.to_string(),
            until: Instant::now() + NOTE_FOR,
        };
        let hears = |talk: &Talk| talk.recording.is_some();
        if self.hey_ghostex.talk.as_ref().is_some_and(hears) {
            // It says to say the name again.
            self.stop_hey_ghostex_choice(cx);
        }
        match self.hey_ghostex.talk.as_mut() {
            Some(talk) => talk.stage = note,
            None => self.start_hey_ghostex_stage(note, String::new(), cx),
        }
        self.show_hey_ghostex_tab(cx);
        self.show_hey_ghostex_card(cx);
    }
}

/// Opens Hex and has it load its model, so the first "Hey Ghostex" isn't slower than the others.
fn warm_up_hex(cx: &mut Context<GhostexGpuiApp>) -> Task<()> {
    cx.spawn(async move |this, cx| {
        cx.background_executor().timer(WARM_UP_AFTER).await;
        let silence = Heard {
            score: 0.0,
            sound: vec![0; ghostex_hey_ghostex::SAMPLE_RATE],
        };
        let warmed = cx
            .background_executor()
            .spawn(async move { what_hex_heard(&silence, &[]) })
            .await;
        if let Err(problem) = warmed {
            let _ = this.update(cx, |app, cx| {
                app.hey_ghostex.problem = Some(problem);
                app.redraw_hey_ghostex(cx);
            });
        }
    })
}

/// So Hex checks the name in a third of a second: after a quiet while it needs two.
fn wake_hex() {
    let _ = recorder::rpc_waiting(
        "heyGhostexCheck",
        json!({"wake": true}),
        CHECK_TIMEOUT,
        Duration::ZERO,
    );
}

/// Has Hex check the name: `{named, text}`.
pub(super) fn what_hex_heard(heard: &Heard, like: &[String]) -> Result<serde_json::Value, String> {
    let bytes: Vec<u8> = heard.sound.iter().flat_map(|s| s.to_le_bytes()).collect();
    recorder::rpc_waiting(
        "heyGhostexCheck",
        json!({
            "sound": base64::engine::general_purpose::STANDARD.encode(bytes),
            "sure": heard.score >= SURE,
            "like": like,
        }),
        CHECK_TIMEOUT,
        Duration::ZERO,
    )
}

/// A finished recording as gxserver has it.
#[derive(Default)]
pub(super) struct Written {
    recording: Option<String>,
    pub(super) text: Option<String>,
}

/// Hands gxserver a finished recording and answers its text.
pub(super) fn write_down(recording: recorder::ActiveRecording) -> Written {
    let recording = recording.finish();
    let Ok(kept) = recorder::upload(&recording, None) else {
        return Written::default();
    };
    let id = kept["id"].as_str().unwrap_or(&recording.id).to_string();
    let answer = recorder::rpc(
        "transcribeDictation",
        json!({"id": id, "onThisComputer": true}),
        TRANSCRIBE_TIMEOUT,
    );
    Written {
        recording: Some(id),
        text: answer.ok().and_then(|answer| {
            let text = answer["dictation"]["text"].as_str()?;
            (!text.trim().is_empty()).then(|| text.to_string())
        }),
    }
}

/// Ends a recording nobody waits for: kept as a cancelled dictation with what `request` says of it,
/// or forgotten here and in gxserver, which got its first pieces.
fn put_away(recording: recorder::ActiveRecording, request: Option<Request>) -> Option<Outgoing> {
    let mut recording = recording.finish();
    let Some(request) = request else {
        recording.forget();
        let _ = recorder::rpc_waiting(
            "deleteDictation",
            json!({"id": recording.id}),
            Duration::from_secs(5),
            Duration::ZERO,
        );
        return None;
    };
    recording.dismiss();
    let kept = recorder::upload(&recording, None);
    request
        .into_message(kept.is_ok().then_some(recording.id))
        .ok()
}

/// A picture GPUI draws, from an image in memory.
pub(super) fn render_image(image: &image::RgbaImage) -> Arc<gpui::RenderImage> {
    let mut bgra = image.clone();
    for pixel in bgra.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    Arc::new(gpui::RenderImage::new(vec![image::Frame::new(bgra)]))
}
