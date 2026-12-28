//! From the words to a chat: which one, the time to undo it, and the message.

use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use ghostex_gx_chat_core::composer::unsend;
use ghostex_gx_core::{MachineId, SessionKey};
use ghostex_hey_ghostex::guess;
use ghostex_hey_ghostex::words::{self, Target};
use gpui::{Context, Task, WeakEntity};
use serde_json::json;

use super::back::{self, Shown};
use super::drawing::Unmade;
use super::state::{Outgoing, Pick, Picked, Stage, Talk, Why};
use super::typing;
use crate::GhostexGpuiApp;
use crate::app::ghostex_capture::{save, send};
use crate::app::gx_store::{gx_rpc, gx_rpc_with_timeout};
use crate::app::model::GpuiRemoteGxserverRequestTarget;
use crate::app::screenshot_mode::masked_string;
use crate::app::window::toast::{
    GpuiAppToast, GpuiAppToastAction, GpuiAppToastLevel, GpuiChatUndoToast,
};

/// How long a message can be undone while Unsend is off.
const WAIT_WITHOUT_UNSEND: Duration = Duration::from_secs(5);
/// A voice in the last moment holds the message back this long at the most.
pub(super) const HEAR_OUT: Duration = Duration::from_millis(1500);
/// A small model looks for a chat's name in the words. After this long the user picks.
const PICK_TIMEOUT: Duration = Duration::from_secs(12);
/// The most chats that model reads.
const MOST_ASKED: usize = 80;
/// Long enough to read a name.
const MOVING_FOR: Duration = Duration::from_millis(1500);
/// After a start, a computer may need this long to be connected again.
const LEFT_OVER_TRIES: u32 = 24;
const LEFT_OVER_EVERY: Duration = Duration::from_secs(5);

/// How long a message can be undone, counted from the last word.
///
/// CDXC:HeyGhostex 2026-12-26 DECISION: User: "I want to reduce the time it takes for Hey Ghost text thingy to send the message to 5 seconds or it should be the same time that I have for unsend basically". One value for both, Settings › Chat › Unsend for; 5 seconds while Unsend is off. The pause after "over" and writing the words down are part of it. Supersedes the 10 seconds of 2026-12-24 (Q2472), which began after those. The message waits here that long, because a chat that got it has started on it.
/// SEE-ALSO: packages/gx-chat-core/src/composer/unsend.rs.
pub(super) fn wait() -> Duration {
    let settings = crate::shared_settings::shared_sidebar_settings_snapshot();
    match unsend::wait_from_settings(settings.object()) {
        0 => WAIT_WITHOUT_UNSEND,
        ms => Duration::from_millis(ms),
    }
}

/// How long a pause ends a message; zero while only "over" does.
pub(super) fn pause() -> Duration {
    crate::shared_settings::shared_sidebar_settings_snapshot().hey_ghostex_pause()
}

/// How long the chat that is picked waits for a "no"; zero while it waits for "send it".
pub(super) fn picked_wait() -> Duration {
    crate::shared_settings::shared_sidebar_settings_snapshot().hey_ghostex_picked_wait()
}

type Remote = Option<GpuiRemoteGxserverRequestTarget>;

/// What the user said and drew, ready to become a message once its pictures are files.
pub(super) struct Request {
    text: String,
    note: String,
    pictures: Vec<Unmade>,
}

impl Request {
    /// `said` is without the name and the "over".
    pub(super) fn new(said: &str, talk: &Talk) -> Self {
        let pieces = talk.pieces(|drawing| drawing.said.count_in(said).unwrap_or(drawing.after));
        let marks: Vec<Vec<u32>> = talk
            .pictures
            .iter()
            .map(|picture| talk.mark_numbers(picture.id))
            .collect();
        let front = if talk.front.is_empty() {
            String::new()
        } else {
            format!(" On screen: {}.", talk.front)
        };
        Self {
            text: words::name_pictures(&words::with_pieces(said, &pieces), &marks),
            note: if talk.words_were_typed {
                format!("(Typed with Hey Ghostex.{front})")
            } else {
                format!("(Spoken with Hey Ghostex, so a word may be misheard.{front})")
            },
            pictures: talk.unmade_pictures(),
        }
    }

    /// Saves the pictures, and keeps it all with its recording. Blocking.
    pub(super) fn into_message(self, recording: Option<String>) -> Result<Outgoing, String> {
        let pictures = self
            .pictures
            .into_iter()
            .zip(1..)
            .map(|(picture, number)| Ok((number, save::save_png(&picture.make(), true)?)))
            .collect::<Result<Vec<(u32, PathBuf)>, String>>()?;
        let message = Outgoing {
            text: self.text,
            note: self.note,
            recording,
            pictures,
            request_id: uuid::Uuid::new_v4().to_string(),
            ..Default::default()
        };
        back::keep_request(&message);
        Ok(message)
    }
}

impl GhostexGpuiApp {
    /// Asks which chat `words` are for, while the user may still go on talking.
    pub(super) fn pick_hey_ghostex_target(&mut self, words: &str, cx: &mut Context<Self>) {
        let Some(talk) = self.hey_ghostex.talk.as_mut() else {
            return;
        };
        let drawings = talk.drawings.len();
        let asked = talk.pick.as_ref();
        if asked.is_some_and(|pick| pick.words == words && pick.drawings == drawings) {
            return;
        }
        let sure = guess::guess(words, &talk.targets, &talk.used, talk.on_screen.as_deref())
            .filter(|guess| guess.sure)
            .and_then(|guess| talk.targets.get(guess.index));
        let answer = match (sure, talk.targets.as_slice()) {
            (Some(target), _) => Some(Picked::One(target.clone())),
            (None, [only]) => Some(Picked::One(only.clone())),
            // Only pictures: there is nothing to pick by.
            (None, _) if words.trim().is_empty() => Some(Picked::Ask {
                guess: None,
                likely: false,
            }),
            _ => None,
        };
        if let Some(answer) = &answer {
            talk.likely = match answer {
                Picked::One(target) => Some(target.clone()),
                Picked::Ask { .. } => None,
            };
        }
        let asking = if answer.is_some() {
            Task::ready(())
        } else {
            let mut asked: Vec<&Target> = talk.targets.iter().collect();
            asked.sort_by_key(|target| !target.coordinator);
            let asked = asked.into_iter().take(MOST_ASKED);
            let mut pointed: Vec<&str> = Vec::new();
            for drawing in &talk.drawings {
                if !drawing.window.is_empty() && !pointed.contains(&drawing.window.as_str()) {
                    pointed.push(&drawing.window);
                }
            }
            let learned = self.hey_ghostex.saved.learned.iter();
            let learned: Vec<_> = learned
                .map(|learned| json!({"said": learned.said, "id": learned.chat}))
                .collect();
            let request = json!({
                "text": words,
                "screen": talk.front,
                "pointed": pointed,
                "learned": learned,
                "targets": asked.map(|target| json!({
                    "id": target.id,
                    "title": target.title,
                    "project": target.project,
                    "computer": target.computer,
                    "coordinator": target.coordinator,
                    "main": target.main,
                    "lane": target.lane,
                    "leads": target.leads,
                    "about": talk.about.get(&target.id),
                    "open": talk.on_screen.as_ref() == Some(&target.id),
                })).collect::<Vec<_>>(),
            });
            cx.spawn(async move |this, cx| {
                let answer =
                    gx_rpc_with_timeout(None, "/api/heyGhostexPick", request, PICK_TIMEOUT).await;
                let picked = answer.ok();
                let guess = picked.as_ref().and_then(|answer| answer["guess"].as_str());
                let likely = picked
                    .as_ref()
                    .is_some_and(|answer| answer["likely"] == true);
                let picked = picked.as_ref().and_then(|answer| answer["pick"].as_str());
                let _ = this.update(cx, |app, cx| {
                    if let Some(talk) = app.hey_ghostex.talk.as_mut()
                        && let Some(pick) = talk.pick.as_mut()
                    {
                        let picked = picked
                            .and_then(|id| talk.targets.iter().find(|target| target.id == id));
                        talk.likely = picked.cloned();
                        pick.answer = Some(match picked {
                            Some(target) => Picked::One(target.clone()),
                            None => Picked::Ask {
                                guess: guess.map(str::to_string),
                                likely,
                            },
                        });
                    }
                    app.hey_ghostex_late_answer(cx);
                });
            })
        };
        talk.pick = Some(Pick {
            words: words.to_string(),
            drawings,
            answer,
            _asking: asking,
        });
        self.redraw_hey_ghostex(cx);
    }

    /// The final words are there: makes them a message, with the pictures where they were drawn.
    pub(super) fn compose_hey_ghostex(
        &mut self,
        text: String,
        recording: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(talk) = self.hey_ghostex.talk.as_ref() else {
            return;
        };
        let said = typing::spoken(talk, &text, &self.hey_ghostex.saved.like).trim();
        let said = match talk.typed {
            Some(_) => said.to_string(),
            None => words::sentence(said),
        };
        let nothing = said.is_empty() || talk.by_pause && !words::says_something(&said);
        if nothing && talk.pictures.is_empty() {
            return self.hey_ghostex_note(
                "I didn't catch that",
                "Say \u{201c}Hey Ghostex\u{201d} to try again.",
                cx,
            );
        }
        if talk.targets.is_empty() {
            return self.hey_ghostex_note(
                "There is no chat yet",
                "Start one in Ghostex first. What you said is in Past recordings.",
                cx,
            );
        }
        // Asked already with the words as they were spoken; a name that only the final words have counts.
        let named = guess::guess(&said, &talk.targets, &talk.used, None)
            .filter(|guess| guess.sure)
            .and_then(|guess| talk.targets.get(guess.index).cloned());
        let asked = talk.pick.is_some();
        let words = match &named {
            Some(target) => words::without_address(&said, target, talk.pictures.is_empty()),
            None => &said,
        };
        let request = Request::new(words, talk);
        let doubt = talk.by_pause && words::ends_in_cancel(&said);
        if let Some(talk) = self.hey_ghostex.talk.as_mut() {
            talk.doubt = doubt;
        }
        match (named, asked) {
            (None, true) => {}
            (Some(target), true) => {
                if let Some(talk) = self.hey_ghostex.talk.as_mut() {
                    // A new one, so a late answer about the words as they were spoken is dropped.
                    talk.pick = Some(Pick {
                        words: said.clone(),
                        drawings: talk.drawings.len(),
                        answer: Some(Picked::One(target)),
                        _asking: Task::ready(()),
                    });
                }
            }
            (_, false) => self.pick_hey_ghostex_target(&said, cx),
        }
        let Some(began) = self.hey_ghostex.talk.as_ref().map(|talk| talk.began) else {
            return;
        };
        let at = chrono::Utc::now().timestamp_millis();
        let saved = cx
            .background_executor()
            .spawn(async move { request.into_message(recording) });
        cx.spawn(async move |this, cx| {
            let saved = saved.await;
            let _ = this.update(cx, |app, cx| {
                if let Ok(message) = &saved {
                    app.remember_hey_ghostex(message, at, false);
                }
                let Some(talk) = app.hey_ghostex.talk.as_mut() else {
                    return;
                };
                // Cancelled meanwhile, and perhaps another one began.
                if talk.began != began {
                    return;
                }
                match saved {
                    Ok(message) => {
                        if let Stage::Finishing { message: ready } = &mut talk.stage {
                            *ready = Some(message);
                        }
                        app.go_on_with_hey_ghostex(cx);
                    }
                    Err(problem) => {
                        app.hey_ghostex_note("Couldn't save the pictures", &problem, cx)
                    }
                }
            });
        })
        .detach();
    }

    /// Goes on once both the message and the chat are there.
    pub(super) fn go_on_with_hey_ghostex(&mut self, cx: &mut Context<Self>) {
        self.redraw_hey_ghostex(cx);
        let Some(talk) = self.hey_ghostex.talk.as_mut() else {
            return;
        };
        // No chat is known yet, as when a request is typed fast: the list would ask what the small model
        // is about to say, so it has until the message is due. After a pause nobody said "over", and what
        // the first words were for isn't enough.
        let likely = talk
            .likely
            .clone()
            .filter(|_| !talk.by_pause || talk.at_once);
        let unknown = talk.pick.as_ref().is_some_and(Pick::waits) && likely.is_none();
        let early = talk.due.is_some_and(|due| Instant::now() < due);
        if unknown && early && !talk.change {
            return;
        }
        let Stage::Finishing { message } = &mut talk.stage else {
            return;
        };
        let Some(message) = message.take() else {
            return;
        };
        // The small model still reads the last words, and nobody waits for it: it goes where the card
        // said it would, or the list is there. `hey_ghostex_late_answer` has the rest.
        let picked = talk.pick.as_ref().and_then(|pick| pick.answer.clone());
        let ask = Picked::Ask {
            guess: None,
            likely: false,
        };
        let picked = picked.unwrap_or_else(|| likely.map_or(ask, Picked::One));
        if let Picked::One(target) = &picked
            && talk.change
        {
            let mut message = message;
            aim(&mut message, target.clone());
            return self.ask_where_hey_ghostex_goes(message, Why::Back, cx);
        }
        let why = if talk.doubt && !talk.at_once {
            Why::Held { went_on: false }
        } else {
            Why::Unsure
        };
        match picked {
            // Nobody said "over", and without a word it goes nowhere: it waits for "send it".
            Picked::One(target)
                if talk.by_pause && !talk.at_once && (talk.doubt || talk.picked_wait.is_zero()) =>
            {
                talk.pick = Some(Pick {
                    words: message.text.clone(),
                    drawings: talk.drawings.len(),
                    answer: Some(Picked::Ask {
                        guess: Some(target.id),
                        likely: true,
                    }),
                    _asking: Task::ready(()),
                });
                self.ask_where_hey_ghostex_goes(message, why, cx)
            }
            Picked::One(target) => self.send_hey_ghostex_to(target, message, cx),
            Picked::Ask { .. } => self.ask_where_hey_ghostex_goes(message, why, cx),
        }
    }

    /// The small model read all the words while the message was on its way already, to the chat the
    /// words before them belong to. When it now says another one, that one gets the message, with the
    /// whole time to undo it.
    fn hey_ghostex_late_answer(&mut self, cx: &mut Context<Self>) {
        let Some(talk) = self.hey_ghostex.talk.as_mut() else {
            return;
        };
        let Stage::Going { message, .. } = &talk.stage else {
            return self.go_on_with_hey_ghostex(cx);
        };
        let mut message = message.clone();
        match talk.pick.as_ref().and_then(|pick| pick.answer.clone()) {
            Some(Picked::One(target)) if target.id != message.target => {
                talk.due = None;
                self.send_hey_ghostex_to(target, message, cx);
            }
            Some(Picked::Ask { .. }) => {
                self.hey_ghostex.saved.waiting = None;
                self.hey_ghostex.saved.save();
                // Not a wrong one: it can still be the best guess.
                message.target.clear();
                self.ask_where_hey_ghostex_goes(message, Why::Unsure, cx);
            }
            _ => {}
        }
    }

    /// `heard`: the user said which one, and may have been misheard.
    pub(super) fn choose_hey_ghostex_target(
        &mut self,
        target: Target,
        heard: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(talk) = self.hey_ghostex.talk.as_mut() else {
            return;
        };
        let Stage::Choosing {
            message,
            why,
            targets,
            ..
        } = &mut talk.stage
        else {
            return;
        };
        // The best guess is on top of the list. After Change even that one is a correction.
        let corrected = match why {
            Why::Unsure | Why::Held { .. } => {
                targets.first().is_some_and(|guess| guess.id != target.id)
            }
            Why::Back | Why::Moving(_) => message.target != target.id,
            Why::Again => false,
        };
        let (mut message, why) = (std::mem::take(message), why.clone());
        // The user knows better than an answer that comes now.
        talk.pick = None;
        // A name can be misheard, and nobody said "over": whoever goes on talking still stops it.
        talk.by_pause &= heard;
        if corrected {
            self.hey_ghostex.saved.learn(&message.text, &target.id);
        }
        self.stop_hey_ghostex_choice(cx);
        let Why::Moving(from) = why else {
            return self.send_hey_ghostex_to(target, message, cx);
        };
        if from.target == target.id {
            return self.end_hey_ghostex_talk(cx);
        }
        // At once: the wrong chat is at work on it.
        aim(&mut message, target);
        if heard && let Some(talk) = self.hey_ghostex.talk.as_mut() {
            talk.stage = Stage::Moving {
                message: message.clone(),
                until: Instant::now() + MOVING_FOR,
            };
            self.redraw_hey_ghostex(cx);
        } else {
            self.fade_hey_ghostex_card(cx);
        }
        self.hand_over_hey_ghostex(message, Some(from), false, cx);
    }

    fn send_hey_ghostex_to(
        &mut self,
        target: Target,
        mut message: Outgoing,
        cx: &mut Context<Self>,
    ) {
        // The one before it, whose time to undo the user talked through.
        self.send_held_hey_ghostex(cx);
        aim(&mut message, target);
        self.hey_ghostex.saved.waiting = Some(message.clone());
        self.hey_ghostex.saved.save();
        let Some(talk) = self.hey_ghostex.talk.as_mut() else {
            return;
        };
        if talk.at_once {
            self.fade_hey_ghostex_card(cx);
            return self.hand_over_hey_ghostex(message, None, true, cx);
        }
        let now = Instant::now();
        let at = match talk.due {
            // The user learns only now that it is about to go, and where to.
            _ if talk.by_pause => now + talk.count_of_going(),
            Some(due) => {
                talk.name_going_to(Some(message.target.clone()), now);
                talk.goes_at(due)
            }
            // Picked from the list.
            None => now + talk.wait,
        };
        if talk.shown.is_none() {
            let previews = talk.pictures.iter().map(|picture| picture.preview.clone());
            talk.shown = Some(Shown {
                text: message.text.clone(),
                pictures: (1..).zip(previews).collect(),
            });
        }
        talk.stage = Stage::Going { message, at };
        // "Change", or another chat's name.
        self.listen_for_hey_ghostex_choice(cx);
        self.show_hey_ghostex_tab(cx);
        self.show_hey_ghostex_card(cx);
    }

    /// "Send it", Enter or a click on the chat that is picked: that was the look at where it goes, so
    /// no countdown follows. The toast still offers to move it.
    pub(super) fn confirm_hey_ghostex(&mut self, row: usize, cx: &mut Context<Self>) {
        let Some(talk) = self.hey_ghostex.talk.as_mut() else {
            return;
        };
        let Stage::Choosing {
            targets, picked, ..
        } = &talk.stage
        else {
            return;
        };
        let Some(target) = targets.get(row).cloned() else {
            return;
        };
        talk.at_once = row == *picked;
        self.choose_hey_ghostex_target(target, false, cx);
    }

    /// Change: the list comes at once, or as soon as the words are written down.
    pub(super) fn change_hey_ghostex(&mut self, cx: &mut Context<Self>) {
        let Some(talk) = self.hey_ghostex.talk.as_mut() else {
            return;
        };
        match talk.stage {
            Stage::Going { .. } => {
                self.undo_hey_ghostex(cx);
                self.give_hey_ghostex_keyboard(cx);
            }
            Stage::Talking | Stage::Finishing { .. } => {
                talk.change = true;
                self.hey_ghostex.card.keyboard = true;
                if matches!(talk.stage, Stage::Talking) {
                    self.finish_hey_ghostex_talk(Instant::now(), cx);
                } else {
                    self.go_on_with_hey_ghostex(cx);
                }
            }
            _ => {}
        }
    }

    /// A click on the countdown, wherever it is by now.
    pub(super) fn skip_hey_ghostex_wait(&mut self, cx: &mut Context<Self>) {
        let Some(talk) = self.hey_ghostex.talk.as_mut() else {
            return;
        };
        match talk.stage {
            Stage::Talking => {
                talk.at_once = true;
                self.finish_hey_ghostex_talk(Instant::now(), cx);
            }
            Stage::Finishing { .. } => talk.at_once = true,
            _ => self.send_hey_ghostex_now(true, cx),
        }
    }

    /// The time to undo it is over, or the user asked for it now (`early`).
    pub(super) fn send_hey_ghostex_now(&mut self, early: bool, cx: &mut Context<Self>) {
        let (message, from) = match self.hey_ghostex.talk.as_ref().map(|talk| &talk.stage) {
            Some(Stage::Going { message, .. }) => (message.clone(), None),
            Some(Stage::Failed { message, from, .. }) => (message.clone(), from.clone()),
            _ => return,
        };
        self.fade_hey_ghostex_card(cx);
        self.hand_over_hey_ghostex(message, from, early, cx);
    }

    /// Hands `message` over, and takes it away from the chat that has it by mistake. Sent `early`,
    /// Ghostex itself still offers the way back.
    pub(super) fn hand_over_hey_ghostex(
        &mut self,
        message: Outgoing,
        from: Option<Outgoing>,
        early: bool,
        cx: &mut Context<Self>,
    ) {
        let sending = self.deliver_hey_ghostex(&message);
        cx.spawn(async move |this, cx| {
            if let Err(problem) = sending.await {
                let _ = this.update(cx, |app, cx| {
                    app.hey_ghostex_failed(message, from, problem, cx);
                });
                return;
            }
            let telling = this.update(cx, |app, cx| {
                app.hey_ghostex_sent(&message, cx);
                if early {
                    app.offer_to_move_hey_ghostex(message, cx);
                }
                from.as_ref().map(|from| app.tell_hey_ghostex_to_drop(from))
            });
            let (Ok(Some(telling)), Some(from)) = (telling, from) else {
                return;
            };
            if telling.await.is_err() {
                let title = format!("Couldn't tell {}", from.title);
                let _ = this.update(cx, |app, cx| {
                    app.dispatch_gpui_app_modal_toast(
                        "warning",
                        &title,
                        "It still has the message you moved. Tell it to drop it.",
                        cx,
                    );
                });
            }
        })
        .detach();
    }

    fn hey_ghostex_sent(&mut self, message: &Outgoing, cx: &mut Context<Self>) {
        let saved = &mut self.hey_ghostex.saved;
        if saved
            .waiting
            .as_ref()
            .is_some_and(|waiting| waiting.request_id == message.request_id)
        {
            saved.waiting = None;
        }
        saved.save();
        self.remember_hey_ghostex(message, chrono::Utc::now().timestamp_millis(), true);
        self.note_hey_ghostex_sent(message, cx);
    }

    /// Sent before the time to undo it was over: that long, a toast in Ghostex can still move it.
    fn offer_to_move_hey_ghostex(&mut self, message: Outgoing, cx: &mut Context<Self>) {
        let app = cx.weak_entity();
        self.upsert_gpui_app_toast(
            GpuiAppToast {
                id: "gpui-hey-ghostex-sent".to_string(),
                copy_text: None,
                level: GpuiAppToastLevel::Success,
                title: format!("Sent to {}", masked_string(message.title.clone())),
                description: None,
                action: Some(GpuiAppToastAction::ChatUndo(Box::new(GpuiChatUndoToast {
                    chat: WeakEntity::new_invalid(),
                    command: json!({ "heyGhostexMove": message.request_id }),
                    label: Some("Move".to_string()),
                    run: Some(Rc::new(move |cx| {
                        let _ = app.update(cx, |app, cx| {
                            app.move_hey_ghostex(message.clone(), cx);
                            app.give_hey_ghostex_keyboard(cx);
                        });
                    })),
                }))),
                loading: false,
                persistent: false,
                duration_ms: wait().as_millis() as u64,
                epoch: 0,
            },
            cx,
        );
    }

    fn hey_ghostex_failed(
        &mut self,
        message: Outgoing,
        from: Option<Outgoing>,
        problem: String,
        cx: &mut Context<Self>,
    ) {
        // The user knows now that it wasn't sent, so the next start doesn't send it either.
        let saved = &mut self.hey_ghostex.saved;
        if saved
            .waiting
            .as_ref()
            .is_some_and(|waiting| waiting.request_id == message.request_id)
        {
            saved.waiting = None;
            saved.save();
        }
        if matches!(
            self.hey_ghostex.talk.as_ref().map(|talk| &talk.stage),
            Some(Stage::Moving { .. })
        ) {
            self.end_hey_ghostex_talk(cx);
        }
        if self.hey_ghostex.talk.is_some() {
            // The user is saying the next thing already: Ghostex itself tells.
            let title = format!("Couldn't send to {}", message.title);
            return self.dispatch_gpui_app_modal_toast("warning", &title, &problem, cx);
        }
        let failed = Stage::Failed {
            message,
            from,
            problem,
        };
        self.start_hey_ghostex_stage(failed, String::new(), cx);
        self.show_hey_ghostex_card(cx);
    }

    /// ✕, a pause and turning it off: the message is not sent after all. "Bring back the last one"
    /// still has it.
    pub(super) fn forget_hey_ghostex_message(&mut self) {
        let undone = matches!(
            self.hey_ghostex.talk.as_ref().map(|talk| &talk.stage),
            Some(Stage::Going { .. } | Stage::Failed { .. })
        );
        if undone {
            self.hey_ghostex.saved.waiting = None;
            self.hey_ghostex.saved.save();
        }
    }

    /// Ghostex quit while it could still be undone: the message goes out now. Not while Hey Ghostex is paused
    /// or off: then it was stopped, not cut off by the quit (`sync_hey_ghostex`).
    pub(super) fn send_hey_ghostex_left_over(&mut self, cx: &mut Context<Self>) {
        let Some(message) = self.hey_ghostex.saved.waiting.clone() else {
            return;
        };
        // One without a recording was typed.
        let spoken = message.recording.is_some();
        if spoken && (self.hey_ghostex.saved.paused || !self.hey_ghostex.on) {
            self.hey_ghostex.saved.waiting = None;
            self.hey_ghostex.saved.save();
            return;
        }
        cx.spawn(async move |this, cx| {
            let mut problem = String::new();
            for _ in 0..LEFT_OVER_TRIES {
                cx.background_executor().timer(LEFT_OVER_EVERY).await;
                let Ok(sending) = this.update(cx, |app, _| app.deliver_hey_ghostex(&message))
                else {
                    return;
                };
                match sending.await {
                    Ok(()) => {
                        let _ = this.update(cx, |app, cx| app.hey_ghostex_sent(&message, cx));
                        return;
                    }
                    Err(error) => problem = error,
                }
            }
            let _ = this.update(cx, |app, cx| {
                app.hey_ghostex_failed(message, None, problem, cx)
            });
        })
        .detach();
    }

    pub(super) fn deliver_hey_ghostex(
        &self,
        message: &Outgoing,
    ) -> impl Future<Output = Result<(), String>> + use<> {
        let key = SessionKey::parse_sidebar_session_id(&message.target);
        let remote: Result<Remote, String> = match key.as_ref().map(|key| &key.machine) {
            None => Err("That chat is gone.".to_string()),
            Some(MachineId::Local) => Ok(None),
            Some(MachineId::Remote(id)) => self
                .gpui_remote_gxserver_request_target(id)
                .map(Some)
                .ok_or_else(|| "Its computer isn't connected.".to_string()),
        };
        let message = message.clone();
        async move {
            let (Some(key), remote) = (key, remote?) else {
                return Err("That chat is gone.".to_string());
            };
            let pictures =
                send::upload_images(&remote, &key.project_id, &key.session_id, &message.pictures)
                    .await?;
            let text = match message.note.is_empty() {
                true => message.text.clone(),
                false => format!("{}\n\n{}", message.text, message.note),
            };
            gx_rpc(
                remote,
                "/api/sendSessionChatMessage",
                json!({
                    "projectId": key.project_id,
                    "sessionId": key.session_id,
                    "text": send::compose(text.trim(), &pictures),
                    // The same on every try, so a message that did arrive isn't sent twice.
                    "sendRequestId": message.request_id,
                }),
            )
            .await
            .map(|_| ())
            .map_err(|error| error.message)
        }
    }
}

/// Another chat gets it as a message of its own: a chat takes the same id only once.
fn aim(message: &mut Outgoing, target: Target) {
    if !message.target.is_empty() && message.target != target.id {
        message.request_id = uuid::Uuid::new_v4().to_string();
    }
    message.target = target.id;
    message.title = target.title;
}
