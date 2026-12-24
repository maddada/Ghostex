//! From the setting to the name, and from the name to the end.

use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::Engine as _;
use futures::StreamExt as _;
use ghostex_hey_ghostex::words::{self, Ending};
use ghostex_hey_ghostex::{Heard, SURE};
use gpui::{AppContext as _, Context, Task};
use serde_json::json;

use super::card_window::CardWindow;
use super::floating::Redraw;
use super::front_window;
use super::listening::{Event, Listening};
use super::saved::Saved;
use super::state::{Stage, Talk};
use super::{pen, screens};
use crate::GhostexGpuiApp;
use crate::app::ghostex_capture::platform;
use crate::app::voice_agent::{microphones, recorder};
use crate::shared_settings;

const TICK: Duration = Duration::from_millis(100);
/// "Over", then this long without another word, sends it.
pub(super) const OVER_PAUSE: Duration = Duration::from_secs(3);
/// A voice heard this recently may be saying more.
const STILL_TALKING: Duration = Duration::from_millis(700);
/// The user's answer to "Which project is this for?" is complete.
const CHOICE_PAUSE: Duration = Duration::from_millis(600);
/// How long the microphone waits for that answer; the buttons stay.
const CHOICE_BY_VOICE: Duration = Duration::from_secs(60);
/// "Cancel" on its own, then this long.
const CANCEL_PAUSE: Duration = Duration::from_millis(1200);
/// Nothing said after the name: it was a mistake.
const NOTHING_SAID: Duration = Duration::from_secs(6);
/// A noise, but no words, for this long.
const NO_WORDS: Duration = Duration::from_secs(25);
/// Neither a word nor a circle for this long: the user went away without saying "over". Nothing is
/// sent without it, or the Send button.
const FORGOTTEN: Duration = Duration::from_secs(120);
/// Longer than anything said in one go.
const LONGEST: Duration = Duration::from_secs(10 * 60);
/// Below this the microphone hears silence (Dictate's `QUIET_LEVEL`).
const QUIET_LEVEL: f32 = 0.25;
/// Ghostex has started by then.
const WARM_UP_AFTER: Duration = Duration::from_secs(5);
const CHECK_TIMEOUT: Duration = Duration::from_secs(25);
const TRANSCRIBE_TIMEOUT: Duration = Duration::from_secs(120);
const NOTE_FOR: Duration = Duration::from_secs(6);

impl GhostexGpuiApp {
    /// Called once the app entity exists, in the window that leads.
    pub(crate) fn initialize_hey_ghostex(&mut self, cx: &mut Context<Self>) {
        self.hey_ghostex.saved = Saved::load();
        self.hey_ghostex.redraw = Some(cx.new(|_| Redraw));
        let settings = shared_settings::shared_sidebar_settings_snapshot();
        self.hey_ghostex_settings_changed(&settings, cx);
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
        self.sync_hey_ghostex(cx);
    }

    /// Opens or closes the microphone and the tab to match the setting, the pause and setup.
    pub(super) fn sync_hey_ghostex(&mut self, cx: &mut Context<Self>) {
        let hey = &mut self.hey_ghostex;
        let listen = hey.setup.is_some() || (hey.on && !hey.saved.paused);
        if !listen {
            hey.listening = None;
            hey.events = None;
            hey.warm_up = None;
            hey.problem = None;
            hey.checking = false;
            self.end_hey_ghostex_talk(cx);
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
        if self.hey_ghostex.on {
            self.open_hey_ghostex_tab(cx);
        } else {
            self.close_hey_ghostex_tab(cx);
        }
        self.redraw_hey_ghostex(cx);
    }

    /// The window that leads is closing or Ghostex quits: the microphone closes now.
    pub(crate) fn release_hey_ghostex(&mut self, cx: &mut Context<Self>) {
        self.hey_ghostex.on = false;
        self.hey_ghostex.setup = None;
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
                self.hey_ghostex.problem = opened.err();
                self.redraw_hey_ghostex(cx);
            }
            Event::Voice => cx
                .background_executor()
                .spawn(async { wake_hex() })
                .detach(),
            Event::Try(heard) => self.hey_ghostex_setup_heard(heard, cx),
            Event::Name(heard) => self.check_hey_ghostex_name(heard, cx),
        }
    }

    /// Hex says whether it was really the name. Meanwhile the tab lights up.
    fn check_hey_ghostex_name(&mut self, heard: Heard, cx: &mut Context<Self>) {
        // Talking already. While a message can still be undone, a new one may start.
        let busy = self.hey_ghostex.talk.as_ref().is_some_and(|talk| {
            !matches!(
                talk.stage,
                Stage::Going { .. } | Stage::Note { .. } | Stage::Failed { .. }
            )
        });
        if busy || !self.hey_ghostex.on {
            self.hey_ghostex_listen_again();
            return;
        }
        self.hey_ghostex.checking = true;
        self.redraw_hey_ghostex(cx);
        let like = self.hey_ghostex.saved.like.clone();
        let executor = cx.background_executor().clone();
        let scale = self.hey_ghostex_scale();
        // The last message's card doesn't belong in the pictures: they are taken once it is gone.
        let screens = match self.hey_ghostex.talk {
            Some(_) => Vec::new(),
            None => screens::all(scale, cx),
        };
        cx.spawn(async move |this, cx| {
            let away = crate::app::gx_store::computer_presence::read(&executor)
                .await
                .away;
            let (front, checked, shots) = if away {
                (String::new(), Ok(json!({"named": false})), Vec::new())
            } else {
                // The pictures to draw on are taken meanwhile, so the pen is there with the answer.
                let shots = pen::pictures(screens, scale, &executor);
                let checked = executor.spawn(async move {
                    (front_window::describe(), what_hex_heard(&heard, &like))
                });
                let ((front, checked), shots) = futures::join!(checked, shots);
                (front, checked, shots)
            };
            let _ = this.update(cx, |app, cx| {
                app.hey_ghostex.checking = false;
                match checked {
                    Ok(answer) if answer["named"] == true => {
                        app.hey_ghostex.problem = None;
                        app.begin_hey_ghostex_talk(front, shots, cx);
                    }
                    Ok(_) => {
                        app.hey_ghostex_listen_again();
                    }
                    Err(problem) => {
                        app.hey_ghostex.problem = Some(problem);
                        app.hey_ghostex_listen_again();
                    }
                }
                app.redraw_hey_ghostex(cx);
            });
        })
        .detach();
    }

    pub(super) fn hey_ghostex_listen_again(&self) {
        if let Some(listening) = &self.hey_ghostex.listening {
            listening.back();
        }
    }

    fn begin_hey_ghostex_talk(
        &mut self,
        front: String,
        shots: Vec<pen::Shot>,
        cx: &mut Context<Self>,
    ) {
        // The one before that could still be undone goes out now.
        self.send_hey_ghostex_now(cx);
        self.close_hey_ghostex_talk(cx);
        let Some(recording) = self.record_hey_ghostex() else {
            return;
        };
        self.start_hey_ghostex_stage(Stage::Talking, front, cx);
        self.hide_hey_ghostex_tab(cx);
        if let Some(talk) = self.hey_ghostex.talk.as_mut() {
            talk.recording = Some(recording);
        }
        if shots.is_empty() {
            self.hey_ghostex_pen(cx);
        } else {
            self.open_hey_ghostex_screens(shots, cx);
        }
        self.redraw_hey_ghostex(cx);
    }

    pub(super) fn start_hey_ghostex_stage(
        &mut self,
        stage: Stage,
        front: String,
        cx: &mut Context<Self>,
    ) {
        let now = Instant::now();
        self.hey_ghostex.talk = Some(Talk {
            stage,
            recording: None,
            words: String::new(),
            began: now,
            changed: now,
            loud: now,
            paused_after: None,
            circles: Vec::new(),
            placed: Default::default(),
            front,
            targets: self.hey_ghostex_targets(),
            pick: None,
            screens: Vec::new(),
            pen_round: 0,
            stroke: None,
            opening_pen: false,
            no_pen: false,
            window: CardWindow::default(),
            card_height: None,
            _tick: self.hey_ghostex_ticker(cx),
        });
    }

    /// Everything heard since the name, and from now on, goes into a recording.
    fn record_hey_ghostex(&mut self) -> Option<recorder::ActiveRecording> {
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
            if words::sentence(said) != talk.words {
                talk.words = words::sentence(said);
                talk.changed = now;
            }
            if matches!(talk.stage, Stage::Talking) {
                talk.place_circles(heard.until);
            }
        }
        let quiet = talk.quiet(now);
        match &talk.stage {
            Stage::Talking => {
                let nothing =
                    talk.words.is_empty() && talk.circles.is_empty() && talk.stroke.is_none();
                match talk.ending() {
                    // Drawing the last circle takes longer than saying it.
                    Ending::Over(_) if talk.stroke.is_some() => talk.changed = now,
                    // A voice that goes on is heard before its words are written.
                    Ending::Over(before)
                        if quiet >= OVER_PAUSE
                            && (now - talk.loud >= STILL_TALKING || quiet >= 2 * OVER_PAUSE) =>
                    {
                        if before.is_empty() && talk.circles.is_empty() {
                            self.end_hey_ghostex_talk(cx);
                        } else {
                            self.finish_hey_ghostex_talk(cx);
                        }
                    }
                    // The answer is there by the time the pause is over.
                    Ending::Over(before) => {
                        let before = before.to_string();
                        self.pick_hey_ghostex_target(&before, cx);
                    }
                    Ending::Cancel if quiet >= CANCEL_PAUSE => self.cancel_hey_ghostex(cx),
                    Ending::Open if nothing && now - talk.began >= NOTHING_SAID => {
                        // Words take a moment to be written: a voice that is still going is given time.
                        if now - talk.loud >= NOTHING_SAID || now - talk.began >= NO_WORDS {
                            self.end_hey_ghostex_talk(cx);
                        }
                    }
                    _ if now - talk.began >= LONGEST
                        || (quiet >= FORGOTTEN
                            && talk.stroke.is_none()
                            && talk
                                .circles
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
                    _ => {}
                }
            }
            Stage::Choosing { since, .. }
                if talk.recording.is_some() && now - *since >= CHOICE_BY_VOICE =>
            {
                self.stop_hey_ghostex_choice(cx);
            }
            Stage::Choosing { targets, .. } => {
                if words::ending(&talk.words) == Ending::Cancel && quiet >= CANCEL_PAUSE {
                    self.cancel_hey_ghostex(cx);
                } else if quiet < CHOICE_PAUSE {
                } else if let Some(target) = words::chosen(&talk.words, targets)
                    .or_else(|| words::named(&talk.words, &talk.targets))
                    .cloned()
                {
                    self.choose_hey_ghostex_target(target, cx);
                }
            }
            Stage::Going { at, .. } if now >= *at => self.send_hey_ghostex_now(cx),
            Stage::Note { until, .. } if now >= *until => self.end_hey_ghostex_talk(cx),
            _ => {}
        }
        self.redraw_hey_ghostex(cx);
    }

    /// ✕, Undo or "cancel". What was said stays in Past recordings, as a cancelled dictation does.
    pub(super) fn cancel_hey_ghostex(&mut self, cx: &mut Context<Self>) {
        self.forget_hey_ghostex_message();
        self.end_hey_ghostex_talk(cx);
    }

    /// Takes everything off the screen and waits for the name again.
    pub(super) fn end_hey_ghostex_talk(&mut self, cx: &mut Context<Self>) {
        if self.hey_ghostex.talk.is_some() {
            self.close_hey_ghostex_talk(cx);
            self.hey_ghostex_listen_again();
        }
    }

    /// Takes the talk off the screen; the listener goes on with what it was doing.
    pub(super) fn close_hey_ghostex_talk(&mut self, cx: &mut Context<Self>) {
        self.close_hey_ghostex_screens(cx);
        let Some(mut talk) = self.hey_ghostex.talk.take() else {
            return;
        };
        talk.window.close(cx);
        if let Some(recording) = talk.recording.take() {
            // Words worth keeping are kept like a cancelled dictation's; a mistaken start isn't.
            let keep = matches!(talk.stage, Stage::Talking) && !talk.words.is_empty();
            cx.background_executor()
                .spawn(async move { put_away(recording, keep) })
                .detach();
        }
        self.show_hey_ghostex_tab(cx);
        self.redraw_hey_ghostex(cx);
    }

    /// "Over", or the Send button: the words are written down and go to a coordinator.
    pub(super) fn finish_hey_ghostex_talk(&mut self, cx: &mut Context<Self>) {
        let Some(talk) = self.hey_ghostex.talk.as_mut() else {
            return;
        };
        let Some(recording) = talk.recording.take() else {
            return;
        };
        talk.stage = Stage::Finishing { message: None };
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
        self.close_hey_ghostex_screens(cx);
        self.hey_ghostex_listen_again();
        self.show_hey_ghostex_card(cx);
        let written = cx
            .background_executor()
            .spawn(async move { write_down(recording) });
        cx.spawn(async move |this, cx| {
            let written = written.await;
            let _ = this.update(cx, |app, cx| {
                // Hex wrote these words already while they were spoken; the final ones are better.
                let text = written.unwrap_or(live);
                // Cancelled meanwhile, and perhaps another one began.
                if app
                    .hey_ghostex
                    .talk
                    .as_ref()
                    .is_some_and(|talk| talk.began == began)
                {
                    app.compose_hey_ghostex(text, cx);
                }
            });
        })
        .detach();
        self.redraw_hey_ghostex(cx);
    }

    /// Listens for which coordinator the user names.
    pub(super) fn listen_for_hey_ghostex_choice(&mut self) {
        let recording = self.record_hey_ghostex();
        if let Some(talk) = self.hey_ghostex.talk.as_mut() {
            talk.words = String::new();
            talk.changed = Instant::now();
            talk.recording = recording;
        }
    }

    /// The user answered, or doesn't: the microphone waits for the name again.
    pub(super) fn stop_hey_ghostex_choice(&mut self, cx: &mut Context<Self>) {
        let recording = self
            .hey_ghostex
            .talk
            .as_mut()
            .and_then(|talk| talk.recording.take());
        if let Some(recording) = recording {
            cx.background_executor()
                .spawn(async move { put_away(recording, false) })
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

/// Hands gxserver a finished recording and answers its text.
fn write_down(recording: recorder::ActiveRecording) -> Option<String> {
    let recording = recording.finish();
    let kept = recorder::upload(&recording, None).ok()?;
    let id = kept["id"].as_str().unwrap_or(&recording.id).to_string();
    let answer = recorder::rpc(
        "transcribeDictation",
        json!({"id": id, "onThisComputer": true}),
        TRANSCRIBE_TIMEOUT,
    )
    .ok()?;
    answer["dictation"]["text"]
        .as_str()
        .map(str::to_string)
        .filter(|text| !text.trim().is_empty())
}

/// Ends a recording nobody waits for: kept as a cancelled dictation, or forgotten here and in
/// gxserver, which got its first pieces.
fn put_away(recording: recorder::ActiveRecording, keep: bool) {
    let mut recording = recording.finish();
    if keep {
        recording.dismiss();
        let _ = recorder::upload(&recording, None);
    } else {
        recording.forget();
        let _ = recorder::rpc_waiting(
            "deleteDictation",
            json!({"id": recording.id}),
            Duration::from_secs(5),
            Duration::ZERO,
        );
    }
}

/// A picture GPUI draws, from an image in memory.
pub(super) fn render_image(image: &image::RgbaImage) -> Arc<gpui::RenderImage> {
    let mut bgra = image.clone();
    for pixel in bgra.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    Arc::new(gpui::RenderImage::new(vec![image::Frame::new(bgra)]))
}
