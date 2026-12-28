//! Nothing said is lost: Undo, "bring back the last one", and moving a message that already arrived.
//!
//! CDXC:HeyGhostex 2026-12-24 DECISION: User (Q2766, "Back to the list, all there"): Undo used to throw the message away. It opens the list again, with the words and the pictures, to send it somewhere else.
//!
//! CDXC:HeyGhostex 2026-12-24 DECISION: User (Q2767): the last one comes back by voice ("Hey Ghostex, bring back the last one", or "undo"), and Settings › Dictation › Past recordings shows the pictures and has a Send to button.
//!
//! CDXC:HeyGhostex 2026-12-24 DECISION: User (Q2768, "Move it"): when the wrong chat has read it, one button moves it: the other chat gets it all, and the wrong one is told to drop it. Since 2026-12-26 the card is gone once a message is sent (`fade_hey_ghostex_card`), so it is said ("Hey Ghostex, move it to …"), and a message sent early has the button on Ghostex's own toast.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ghostex_hey_ghostex::by_itself::ByItself;
use ghostex_hey_ghostex::{guess, words};
use gpui::{AppContext as _, Context, Pixels, Point, RenderImage, Task};
use serde_json::{Value, json};

use super::chats::MOST_LISTED;
use super::floating::Redraw;
use super::state::{Last, Outgoing, Pick, Picked, Stage, Why};
use super::{card, flow, picture};
use crate::GhostexGpuiApp;
use crate::app::ghostex_capture::platform;
use crate::app::voice_agent::recorder;

/// The words of a message and its pictures, small, for the card.
pub(super) struct Shown {
    /// As in `Outgoing`.
    pub(super) text: String,
    pub(super) pictures: Vec<(u32, Arc<RenderImage>)>,
}

/// A message whose time to undo goes on while the user is saying the next thing, which may be "undo".
pub(super) struct Held {
    message: Outgoing,
    /// It goes without a word, so Ghostex offers the way back.
    by_itself: bool,
    _timer: Task<()>,
}

/// What the microphone heard of the answer so far, for the list that opens meanwhile.
struct Answering {
    recording: recorder::ActiveRecording,
    sound_began: Instant,
    heard_to: Duration,
    words: String,
    answered: String,
    /// `changed`, `written`, `spoken` and `loud`.
    times: (Instant, Instant, Instant, Instant),
    mouse: (bool, Option<Point<Pixels>>),
}

/// The card's pictures are sharp on every screen.
const PREVIEW_SCALE: f32 = 2.0;
const NOTE_TIMEOUT: Duration = Duration::from_secs(10);

/// Keeps `message` with its recording in gxserver, for Past recordings. Blocking.
pub(super) fn keep_request(message: &Outgoing) {
    let Some(id) = &message.recording else {
        return;
    };
    let pictures: Vec<Value> = message
        .pictures
        .iter()
        .map(|(number, path)| json!({"number": number, "path": path}))
        .collect();
    note(json!({
        "id": id,
        "request": {"text": message.text, "note": message.note, "pictures": pictures},
    }));
}

fn note(params: Value) {
    let _ = recorder::rpc("noteDictationRequest", params, NOTE_TIMEOUT);
}

impl GhostexGpuiApp {
    /// Remembers `message` as the last thing said, unless something newer was said meanwhile.
    pub(super) fn remember_hey_ghostex(&mut self, message: &Outgoing, at: i64, sent: bool) {
        let saved = &mut self.hey_ghostex.saved;
        if saved.last.as_ref().is_some_and(|last| last.at > at) {
            return;
        }
        saved.last = Some(Last {
            message: message.clone(),
            at,
            sent,
        });
        saved.save();
    }

    /// `message` arrived: Past recordings says where.
    pub(super) fn note_hey_ghostex_sent(&self, message: &Outgoing, cx: &mut Context<Self>) {
        let Some(id) = message.recording.clone() else {
            return;
        };
        let title = message.title.clone();
        cx.background_executor()
            .spawn(async move { note(json!({"id": id, "sentTo": title})) })
            .detach();
    }

    /// Something else is about to take the card: a message that can still be undone keeps the
    /// time it has left and then goes out by itself.
    pub(super) fn hold_hey_ghostex_message(&mut self, cx: &mut Context<Self>) {
        let Some(talk) = self.hey_ghostex.talk.as_ref() else {
            return;
        };
        let Stage::Going { message, at } = &talk.stage else {
            return;
        };
        let by_itself = talk.by_pause;
        let (message, left) = (
            message.clone(),
            at.saturating_duration_since(Instant::now()),
        );
        self.send_held_hey_ghostex(cx);
        self.hey_ghostex.held = Some(Held {
            message,
            by_itself,
            _timer: cx.spawn(async move |this, cx| {
                cx.background_executor().timer(left).await;
                let _ = this.update(cx, |app, cx| app.send_held_hey_ghostex(cx));
            }),
        });
    }

    pub(super) fn send_held_hey_ghostex(&mut self, cx: &mut Context<Self>) {
        if let Some(held) = self.hey_ghostex.held.take() {
            self.hand_over_hey_ghostex(held.message, None, held.by_itself, cx);
        }
    }

    /// A pause: a held message is not sent either.
    pub(super) fn drop_held_hey_ghostex(&mut self) {
        if self.hey_ghostex.held.take().is_some() {
            self.hey_ghostex.saved.waiting = None;
            self.hey_ghostex.saved.save();
        }
    }

    /// Change, and "Another chat" after a failure.
    pub(super) fn undo_hey_ghostex(&mut self, cx: &mut Context<Self>) {
        let (message, why) = match self.hey_ghostex.talk.as_ref().map(|talk| &talk.stage) {
            Some(Stage::Going { message, .. }) => (message.clone(), Why::Back),
            Some(Stage::Failed { message, from, .. }) => (
                message.clone(),
                from.clone().map_or(Why::Back, |from| Why::Moving(from)),
            ),
            _ => return,
        };
        self.hey_ghostex.saved.waiting = None;
        self.hey_ghostex.saved.save();
        self.ask_where_hey_ghostex_goes(message, why, cx);
    }

    /// The user said to wait, or went on talking, while the message was about to go without a word. Its
    /// chat wasn't wrong, so it stays the one that is picked.
    pub(super) fn keep_hey_ghostex_back(&mut self, went_on: bool, cx: &mut Context<Self>) {
        let Some(talk) = self.hey_ghostex.talk.as_mut() else {
            return;
        };
        let Stage::Going { message, .. } = &talk.stage else {
            return;
        };
        let mut message = message.clone();
        talk.pick = Some(Pick {
            words: message.text.clone(),
            drawings: talk.drawings.len(),
            answer: Some(Picked::Ask {
                guess: Some(std::mem::take(&mut message.target)),
                likely: false,
            }),
            _asking: Task::ready(()),
        });
        self.hey_ghostex.saved.waiting = None;
        self.hey_ghostex.saved.save();
        self.ask_where_hey_ghostex_goes(message, Why::Held { went_on }, cx);
    }

    /// Move on the toast of a message that was sent early.
    pub(super) fn move_hey_ghostex(&mut self, message: Outgoing, cx: &mut Context<Self>) {
        self.hold_hey_ghostex_message(cx);
        self.ask_where_hey_ghostex_goes(message.clone(), Why::Moving(message), cx);
    }

    /// What "bring back the last one" is about: the message that can still be undone, else the last
    /// one there was.
    fn last_hey_ghostex(&self) -> Option<(Outgoing, Why)> {
        if let Some(held) = &self.hey_ghostex.held {
            return Some((held.message.clone(), Why::Back));
        }
        let last = self.hey_ghostex.saved.last.as_ref()?;
        let why = if last.sent {
            Why::Moving(last.message.clone())
        } else {
            Why::Back
        };
        Some((last.message.clone(), why))
    }

    /// Whether `said`, everything since the name, asks for the last message back. "Move it to the
    /// left" is a request like any other: only a chat's name after "to" counts.
    pub(super) fn hey_ghostex_asks_back(&self, said: &str) -> bool {
        let Some(talk) = self.hey_ghostex.talk.as_ref() else {
            return false;
        };
        words::asks_back(said).is_some_and(|to| {
            self.last_hey_ghostex().is_some()
                && (to.is_empty() || words::called(to, &talk.targets).is_some())
        })
    }

    pub(super) fn bring_back_hey_ghostex(&mut self, said: &str, cx: &mut Context<Self>) {
        let Some((message, why)) = self.last_hey_ghostex() else {
            return;
        };
        let to = self.hey_ghostex.talk.as_mut().and_then(|talk| {
            // These words are no request to keep.
            talk.words.clear();
            talk.pick = None;
            let to = words::asks_back(said).filter(|to| !to.is_empty())?;
            words::called(to, &talk.targets).cloned()
        });
        self.hey_ghostex.held = None;
        self.hey_ghostex.saved.waiting = None;
        self.hey_ghostex.saved.save();
        self.ask_where_hey_ghostex_goes(message, why, cx);
        if let Some(to) = to {
            self.choose_hey_ghostex_target(to, true, cx);
        }
    }

    /// Settings › Dictation › Past recordings › Send to: `{id, text, request?}`.
    pub(crate) fn send_dictation_with_hey_ghostex(
        &mut self,
        dictation: &serde_json::Map<String, Value>,
        cx: &mut Context<Self>,
    ) {
        let text = |value: Option<&Value>| {
            let text = value.and_then(Value::as_str).unwrap_or_default();
            text.trim().to_string()
        };
        let request = dictation
            .get("request")
            .filter(|request| request.is_object());
        let mut message = Outgoing {
            recording: Some(text(dictation.get("id"))).filter(|id| !id.is_empty()),
            text: text(dictation.get("text")),
            note: "(Dictated earlier, so a word may be misheard.)".to_string(),
            request_id: uuid::Uuid::new_v4().to_string(),
            ..Default::default()
        };
        if let Some(request) = request {
            message.text = text(request.get("text"));
            message.note = text(request.get("note"));
            message.pictures = request["pictures"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|picture| {
                    let number = picture["number"].as_u64()? as u32;
                    Some((number, PathBuf::from(picture["path"].as_str()?)))
                })
                // Deleted from the screenshots folder meanwhile.
                .filter(|(_, path)| path.is_file())
                .collect();
        }
        if message.text.is_empty() && message.pictures.is_empty() {
            return;
        }
        if !platform::supported() {
            return self.dispatch_gpui_app_modal_toast(
                "warning",
                "Can't show the list here",
                "This desktop session has no place for the card. Copy the words instead.",
                cx,
            );
        }
        if self.hey_ghostex.redraw.is_none() {
            // Another window than the one that listens.
            self.hey_ghostex.redraw = Some(cx.new(|_| Redraw));
        }
        self.hold_hey_ghostex_message(cx);
        self.ask_where_hey_ghostex_goes(message, Why::Again, cx);
        self.give_hey_ghostex_keyboard(cx);
    }

    /// Opens the list of chats for `message`.
    pub(super) fn ask_where_hey_ghostex_goes(
        &mut self,
        message: Outgoing,
        why: Why,
        cx: &mut Context<Self>,
    ) {
        // The card only shows something else.
        let keyboard = self.hey_ghostex.card.keyboard && self.hey_ghostex.talk.is_some();
        let talk = self.hey_ghostex.talk.as_ref();
        let typed = talk.and_then(|talk| talk.typed.clone());
        let by_pause = talk.is_some_and(|talk| talk.by_pause);
        let words_were_typed = talk.is_some_and(|talk| talk.words_were_typed);
        let (on_screen, (asked, likely)) = match self.hey_ghostex.talk.as_mut() {
            Some(talk) => (
                talk.on_screen.take(),
                match talk.pick.take().and_then(|pick| pick.answer) {
                    Some(Picked::Ask { guess, likely }) => (guess, likely),
                    _ => (None, false),
                },
            ),
            None => Default::default(),
        };
        // The user may be answering right now.
        let answers = self
            .hey_ghostex
            .talk
            .as_mut()
            .filter(|talk| matches!(talk.stage, Stage::Finishing { .. } | Stage::Going { .. }))
            .and_then(|talk| Some((talk.recording.take()?, talk)))
            .map(|(recording, talk)| Answering {
                recording,
                sound_began: talk.sound_began,
                heard_to: talk.heard_to,
                words: std::mem::take(&mut talk.words),
                answered: std::mem::take(&mut talk.answered),
                times: (talk.changed, talk.written, talk.spoken, talk.loud),
                mouse: (talk.pointed, talk.mouse),
            });
        if answers.is_some() {
            self.close_hey_ghostex_talk(cx);
        } else {
            self.end_hey_ghostex_talk(cx);
        }
        self.start_hey_ghostex_stage(Stage::Finishing { message: None }, String::new(), cx);
        self.hey_ghostex.card.keyboard = keyboard;
        let Some(talk) = self.hey_ghostex.talk.as_mut() else {
            return;
        };
        talk.on_screen = on_screen.or(talk.on_screen.take());
        talk.typed = typed;
        talk.by_pause = by_pause;
        talk.words_were_typed = words_were_typed;
        if let Some(answers) = answers {
            talk.answered = answers.answered;
            talk.went_on = matches!(why, Why::Held { went_on: true });
            (talk.recording, talk.words) = (Some(answers.recording), answers.words);
            (talk.sound_began, talk.heard_to) = (answers.sound_began, answers.heard_to);
            (talk.changed, talk.written, talk.spoken, talk.loud) = answers.times;
            (talk.pointed, talk.mouse) = answers.mouse;
        }
        let began = talk.began;
        let had_it = match &why {
            Why::Moving(from) => Some(from.target.clone()),
            _ => None,
        };
        let (mut targets, used): (Vec<_>, Vec<_>) = talk
            .targets
            .iter()
            .cloned()
            .zip(talk.used.iter().copied())
            .filter(|(target, _)| Some(&target.id) != had_it.as_ref())
            .enumerate()
            // The chat the card named is always there.
            .filter(|(row, (target, _))| *row < MOST_LISTED || Some(&target.id) == asked.as_ref())
            .map(|(_, target)| target)
            .unzip();
        if targets.is_empty() {
            return self.hey_ghostex_note(
                "There is no chat to send it to",
                "Start one in Ghostex first. What you said is in Past recordings.",
                cx,
            );
        }
        // What the words are about, when the small model said so in time; nobody waits for it.
        let asked = targets
            .iter()
            .position(|target| Some(&target.id) == asked.as_ref());
        let guess = guess::guess(&message.text, &targets, &used, talk.on_screen.as_deref());
        // The card named that chat already, or the user picked it: no guess takes its place.
        let named = asked.filter(|_| matches!(why, Why::Held { .. }));
        // Change: it was the wrong one, so another one is picked.
        let picked = guess
            .map(|guess| asked.filter(|_| !guess.sure).unwrap_or(guess.index))
            .map(|guess| named.unwrap_or(guess))
            .or(named)
            .filter(|index| targets[*index].id != message.target)
            .or_else(|| targets.iter().position(|other| other.id != message.target))
            .unwrap_or(0);
        // CDXC:HeyGhostex 2026-12-28 DECISION: User, of the list with a chat picked: "if I don't say anything, just send it to the one you picked automatically". Only where the words or the small model speak for that chat. With no more to go by than which one was used last, it asks, and so it does for a message the user took back.
        let clear = matches!(why, Why::Unsure)
            && (likely && asked.is_some() || guess.is_some_and(|guess| guess.sure));
        talk.by_itself = ByItself::new(talk.picked_wait).filter(|_| clear);
        // On top, where it can't be missed.
        targets[..=picked].rotate_right(1);
        let (text, pictures) = (message.text.clone(), message.pictures.clone());
        talk.shown = Some(Shown {
            text,
            pictures: Vec::new(),
        });
        talk.stage = Stage::Choosing {
            targets,
            picked: 0,
            message,
            since: Instant::now(),
            why,
        };
        self.listen_for_hey_ghostex_choice(cx);
        self.show_hey_ghostex_card(cx);
        if keyboard {
            self.give_hey_ghostex_keyboard(cx);
        }
        let small = cx.background_executor().spawn(async move {
            pictures
                .into_iter()
                .filter_map(|(number, path)| {
                    let picture = image::open(path).ok()?.to_rgba8();
                    let small = picture::shrink(&picture, card::PREVIEW, PREVIEW_SCALE);
                    Some((number, flow::render_image(&small)))
                })
                .collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let small = small.await;
            let _ = this.update(cx, |app, cx| {
                let talk = app.hey_ghostex.talk.as_mut();
                if let Some(shown) = talk
                    .filter(|talk| talk.began == began)
                    .and_then(|talk| talk.shown.as_mut())
                {
                    shown.pictures = small;
                    app.redraw_hey_ghostex(cx);
                }
            });
        })
        .detach();
    }

    /// Tells the chat that got `message` by mistake to drop it.
    pub(super) fn tell_hey_ghostex_to_drop(
        &self,
        message: &Outgoing,
    ) -> impl Future<Output = Result<(), String>> + use<> {
        let began: String = message.text.chars().take(160).collect();
        self.deliver_hey_ghostex(&Outgoing {
            target: message.target.clone(),
            title: message.title.clone(),
            text: format!(
                "This message reached you by mistake, please drop it: \u{201c}{began}\u{2026}\u{201d}\n\n\
                 It was spoken with Hey Ghostex and meant for another chat, which has it now. Stop any \
                 work you started for it. If you already changed something, say what in one or two \
                 sentences and leave it as it is."
            ),
            request_id: format!("{}-drop", message.request_id),
            ..Default::default()
        })
    }
}
