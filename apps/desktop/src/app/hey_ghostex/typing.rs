//! Hey Ghostex by its shortcut: the card opens with a field to type in, and the microphone stays off
//! until it is pressed.
//!
//! CDXC:HeyGhostex 2026-12-26 DECISION: User (Q3004, "The microphone is off, and you type"): "we need hotkey for hey ghostex. and we need to type when we do it from hotkey (goes into typing right away)". It works while Ghostex doesn't listen for the name, too. The card takes the keyboard here, which it never does by itself after the name: the user pressed a key to type.

use std::time::Instant;

use futures::StreamExt as _;
use ghostex_hey_ghostex::words;
use gpui::Context;

use super::drawing::Drawing;
use super::front_window;
use super::shortcut;
use super::state::{Stage, Talk};
use crate::GhostexGpuiApp;
use crate::app::ghostex_capture::platform;
use crate::app::voice_agent::recorder;
use crate::settings_modal::tabs::hey_ghostex_shortcut;
use crate::shared_settings::SharedSidebarSettingsSnapshot;

/// Said after `before`.
pub(super) fn joined(before: &str, said: &str) -> String {
    let said = said.trim();
    match before.trim_end() {
        "" => said.to_string(),
        before if said.is_empty() => before.to_string(),
        before => format!("{before} {said}"),
    }
}

/// The final words of what was said after `before`, without the name.
///
/// CDXC:HeyGhostex 2026-12-28 WHY: the live words hide the name, but it came back with the final ones for who clicked the microphone and said it out of habit. Nothing heard the name here, so only a sure one goes: `words::without_name` would also take "He goes to".
pub(super) fn joined_final(before: &str, said: &str, like: &[String]) -> String {
    match words::after_name_as(said.trim(), like, false) {
        Some(rest) => joined(before, &words::sentence(rest)),
        None => joined(before, said),
    }
}

impl Talk {
    /// What was drawn while the microphone was on has its number in the text from now on.
    fn type_drawings(&mut self) {
        let words = &self.words;
        let after = |drawing: &Drawing| drawing.said.count_in(words).unwrap_or(drawing.after);
        let pieces: Vec<(String, usize)> = self
            .drawings
            .iter()
            .filter(|drawing| !drawing.typed && drawing.number > 0)
            .map(|drawing| (words::mark_piece(drawing.number), after(drawing)))
            .collect();
        self.words = words::with_pieces(words, &pieces);
        for drawing in &mut self.drawings {
            drawing.typed = drawing.number > 0;
        }
    }

    /// The field takes keys: the card is for typing, and the microphone is off.
    pub(super) fn types(&self) -> bool {
        self.typed.is_some() && self.recording.is_none() && matches!(self.stage, Stage::Talking)
    }
}

impl GhostexGpuiApp {
    /// Follows the shortcut's settings. The answer of the system is kept for Settings to show.
    pub(super) fn sync_hey_ghostex_shortcut(
        &mut self,
        settings: &SharedSidebarSettingsSnapshot,
        cx: &mut Context<Self>,
    ) {
        let wanted = settings
            .hey_ghostex_shortcut()
            .filter(|_| platform::supported())
            .unwrap_or_default();
        if self.hey_ghostex.shortcut == wanted {
            return;
        }
        self.hey_ghostex.shortcut = wanted.clone();
        self.hey_ghostex.shortcut_presses = None;
        shortcut::unregister();
        hey_ghostex_shortcut::tell(None);
        if wanted.is_empty() {
            return;
        }
        let keystroke = crate::app::hotkeys::gpui_keystroke_from_shared_hotkey(&wanted);
        let registered = keystroke
            .ok_or(shortcut::Refused::Key)
            .and_then(|keystroke| shortcut::register(&keystroke));
        let mut presses = match registered {
            Ok(presses) => presses,
            Err(refused) => return hey_ghostex_shortcut::tell(Some(Err(refused))),
        };
        hey_ghostex_shortcut::tell(Some(Ok(wanted)));
        platform::start_frontmost_tracking();
        self.hey_ghostex.shortcut_presses = Some(cx.spawn(async move |this, cx| {
            while presses.next().await.is_some() {
                if this
                    .update(cx, |app, cx| app.type_to_hey_ghostex(cx))
                    .is_err()
                {
                    break;
                }
            }
        }));
    }

    /// The shortcut, and Start on the pill: the card, ready to type in.
    ///
    /// CDXC:HeyGhostex 2026-12-28 DECISION: User: "I want for [Hey Ghostex], in the actual UI that we have on the side of the screen, a button I can click there in order to make it start recording so I don't need to say [Hey Ghostex] all the time. And then I can type, you know, or I click on the mic to use the mic basically instead of typing". So Start opens the same card as the shortcut, with the microphone off until its button is clicked, also while listening for the name is paused. Asked, the user picked this over opening the microphone at once.
    pub(super) fn type_to_hey_ghostex(&mut self, cx: &mut Context<Self>) {
        // The setup hears the user say the name.
        if self.hey_ghostex.setup.is_some() {
            return;
        }
        let busy = self
            .hey_ghostex
            .talk
            .as_ref()
            .is_some_and(|talk| matches!(talk.stage, Stage::Talking | Stage::Finishing { .. }));
        if busy {
            return self.give_hey_ghostex_keyboard(cx);
        }
        let front = front_window::describe();
        self.hold_hey_ghostex_message(cx);
        self.close_hey_ghostex_talk(cx);
        self.start_hey_ghostex_stage(Stage::Talking, front, cx);
        self.hide_hey_ghostex_tab(cx);
        self.ask_about_hey_ghostex_chats(cx);
        let unsent = std::mem::take(&mut self.hey_ghostex.unsent);
        if let Some(talk) = self.hey_ghostex.talk.as_mut() {
            talk.typed = Some(String::new());
            talk.words = unsent;
        }
        self.hey_ghostex.card.keyboard = true;
        self.show_hey_ghostex_card(cx);
        self.redraw_hey_ghostex(cx);
    }

    /// The field changed.
    pub(super) fn hey_ghostex_typed(&mut self, text: String, cx: &mut Context<Self>) {
        let talk = self.hey_ghostex.talk.as_mut().filter(|talk| talk.types());
        let Some(talk) = talk.filter(|talk| talk.words != text) else {
            return;
        };
        talk.words = text;
        talk.touch();
        talk.changed = Instant::now();
        self.redraw_hey_ghostex(cx);
    }

    /// The microphone button: what is said goes behind what is there. Pressed again, the words can be
    /// typed in.
    pub(super) fn toggle_hey_ghostex_microphone(&mut self, cx: &mut Context<Self>) {
        let talk = self.hey_ghostex.talk.as_mut();
        let Some(talk) =
            talk.filter(|talk| talk.typed.is_some() && matches!(talk.stage, Stage::Talking))
        else {
            return;
        };
        talk.touch();
        if let Some(recording) = talk.recording.take() {
            let began = talk.began;
            let before = talk.typed.clone().unwrap_or_default();
            let live = talk.words.clone();
            talk.typed = Some(String::new());
            talk.writing = Some(false);
            self.hey_ghostex_listen_again();
            self.give_hey_ghostex_keyboard(cx);
            let written = cx
                .background_executor()
                .spawn(async move { super::flow::write_down(recording) });
            cx.spawn(async move |this, cx| {
                let written = written.await;
                let _ = this.update(cx, |app, cx| {
                    let talk = app.hey_ghostex.talk.as_mut();
                    let mut talk = talk.filter(|talk| talk.began == began);
                    let sends = talk.as_mut().and_then(|talk| talk.writing.take());
                    let talk = talk.filter(|talk| talk.types());
                    let nothing = written.text.is_none() && live == before;
                    if nothing && let Some(talk) = talk {
                        let problem = "I couldn't write that down. It's in Past recordings.";
                        talk.deaf = Some(problem.to_string());
                        return app.redraw_hey_ghostex(cx);
                    }
                    let Some(talk) = talk else {
                        return;
                    };
                    // The final words are better, unless the user changed the others by now.
                    if let Some(text) = written.text.filter(|_| talk.words == live) {
                        talk.words = joined_final(&before, &text, &app.hey_ghostex.saved.like);
                    }
                    talk.type_drawings();
                    app.redraw_hey_ghostex(cx);
                    if sends == Some(true) {
                        app.send_typed_hey_ghostex(cx);
                    }
                });
            })
            .detach();
            return;
        }
        if self.hey_ghostex.listening.is_some() {
            let recording = self.record_hey_ghostex();
            let recording = recording.ok_or(self.hey_ghostex.problem.clone());
            return self.hey_ghostex_talks_now(recording, cx);
        }
        // The Mac asks for the microphone the first time, and this waits for the answer.
        let began = talk.began;
        let opened = cx
            .background_executor()
            .spawn(async { recorder::ActiveRecording::start_live() });
        cx.spawn(async move |this, cx| {
            let opened = opened.await.map_err(|error| Some(error.message()));
            let _ = this.update(cx, |app, cx| {
                let talk = app.hey_ghostex.talk.as_ref();
                if talk.is_some_and(|talk| talk.began == began && talk.types()) {
                    app.hey_ghostex_talks_now(opened, cx);
                } else if let Ok(recording) = opened {
                    // Sent or closed meanwhile: nothing was meant to be recorded.
                    let gone = cx.background_executor();
                    gone.spawn(async move { recording.finish().forget() })
                        .detach();
                }
            });
        })
        .detach();
    }

    /// The microphone is open, or why it isn't.
    fn hey_ghostex_talks_now(
        &mut self,
        recording: Result<recorder::ActiveRecording, Option<String>>,
        cx: &mut Context<Self>,
    ) {
        let now = Instant::now();
        let Some(talk) = self.hey_ghostex.talk.as_mut() else {
            return;
        };
        match recording {
            Ok(recording) => {
                talk.deaf = None;
                talk.typed = Some(talk.words.clone());
                talk.placed = Default::default();
                talk.recording = Some(recording);
                talk.sound_began = now;
                (talk.changed, talk.written, talk.loud) = (now, now, now);
                (talk.touched, talk.spoken) = (now, now);
                talk.heard_to = Default::default();
            }
            Err(problem) => {
                talk.deaf = Some(problem.unwrap_or("The microphone doesn't work.".into()));
            }
        }
        self.redraw_hey_ghostex(cx);
    }

    /// Enter: what was typed goes to a chat, as it is.
    pub(super) fn send_typed_hey_ghostex(&mut self, cx: &mut Context<Self>) {
        let Some(talk) = self.hey_ghostex.talk.as_mut() else {
            return;
        };
        if let Some(sends) = &mut talk.writing {
            // It goes out with what was said.
            *sends = true;
            return;
        }
        let text = talk.words.trim().to_string();
        if text.is_empty() && talk.pictures.is_empty() {
            return;
        }
        talk.words_were_typed = true;
        talk.stage = Stage::Finishing { message: None };
        talk.due = Some(Instant::now() + super::flow::FIND_CHAT);
        if text.is_empty() {
            // It was for words that are gone.
            talk.pick = None;
        } else {
            self.pick_hey_ghostex_target(&text, cx);
        }
        self.leave_hey_ghostex_screens(cx);
        self.hey_ghostex_tools_leave_keys(cx);
        self.compose_hey_ghostex(text, None, cx);
        self.redraw_hey_ghostex(cx);
    }

    /// The card is closed before what was typed went out: it is there again the next time.
    pub(super) fn keep_typed_hey_ghostex(&mut self) {
        let talk = self.hey_ghostex.talk.as_ref();
        let talking = |talk: &&Talk| talk.typed.is_some() && matches!(talk.stage, Stage::Talking);
        if let Some(talk) = talk.filter(talking) {
            // The pictures go, so their numbers do too.
            let numbers = talk.drawings.iter().filter(|drawing| drawing.typed);
            self.hey_ghostex.unsent = numbers.fold(talk.words.clone(), |words, drawing| {
                words::without_piece(&words, &words::mark_piece(drawing.number))
            });
        }
    }

    /// Asks where the words so far would go, once the user stops typing for a moment.
    pub(super) fn look_ahead_of_typing(&mut self, cx: &mut Context<Self>) {
        let talk = self.hey_ghostex.talk.as_mut();
        let Some(talk) = talk.filter(|talk| {
            talk.types() && talk.changed.elapsed() >= super::flow::LOOK_AHEAD && talk.wants_a_look()
        }) else {
            return;
        };
        talk.looks_ahead += 1;
        let said = talk.words.trim().to_string();
        self.pick_hey_ghostex_target(&said, cx);
    }
}

/// What the user gave: a request that was typed keeps every word, "over" too.
pub(super) fn spoken<'a>(talk: &Talk, text: &'a str, like: &[String]) -> &'a str {
    if let Some(typed) = &talk.typed {
        return match words::ending(text) {
            // Said after the typing, so nothing typed is missing without it.
            words::Ending::Over(before)
                if !talk.words_were_typed && before.trim().len() >= typed.trim().len() =>
            {
                before
            }
            _ => text,
        };
    }
    let said = words::without_name(text, like);
    match words::ending(said) {
        words::Ending::Over(before) => before,
        _ => said,
    }
}
