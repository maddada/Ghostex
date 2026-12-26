//! Turning Hey Ghostex on: Hex has to be there, the microphone allowed, and the user says the name
//! three times, which sets how sure the listener has to be (a voice it knows less well needs less).
//! SEE-ALSO: apps/desktop/src/app/window/hey_ghostex_setup_modal.rs (the dialog and its DECISION).

use std::time::{Duration, Instant};

use ghostex_gx_protocol::mac_permissions::MacPermissionId;
use ghostex_hey_ghostex::{Heard, words};
use gpui::{AppContext as _, Context, Task};
use serde_json::json;

use super::flow::what_hex_heard;
use crate::GhostexGpuiApp;
use crate::app::ghostex_capture::grab;
use crate::app::hex_setup::{microphone_off_words, open_microphone_settings};
use crate::app::model::GpuiAppModalKind;
use crate::app::voice_agent::microphones::{self, MicrophoneAccess};
use crate::app::voice_agent::recorder;
use crate::app::window::*;
use crate::shared_settings;

use ghostex_settings_catalog::help::HEY_GHOSTEX_SETTING as SETTING;
/// Hey Ghostex comes with its shortcut; Settings shows it right under the switch, to change it there.
const SHORTCUT_ON: &str = "heyGhostexShortcutOn";
const KIND: GpuiAppModalKind = GpuiAppModalKind::HeyGhostexSetup;
const TRIES: usize = 3;
/// Anything the listener is less sure of was not a try.
const LEAST: f32 = 0.12;
/// The share of the least sure try that is enough later.
const SHARE: f32 = 0.7;
/// Below this other words wake it too often.
const LOWEST: f32 = 0.2;
const LOOK_AGAIN: Duration = Duration::from_millis(500);
/// Even a quiet room is louder than this in a microphone that works.
const SILENCE: u32 = 8;
/// Nothing heard for this long: the dialog says what to try.
const HINT_AFTER: Duration = Duration::from_secs(9);
const ASK_TIMEOUT: Duration = Duration::from_secs(15);

pub(super) struct Setup {
    scores: Vec<f32>,
    step: HeyGhostexSetupStep,
    /// When something was heard last, or the step began.
    since: Instant,
    _look: Task<()>,
}

impl GhostexGpuiApp {
    /// The switch in Settings was turned on, or "Set up again" pressed (`again`). Someone who did the
    /// setup before gets Hey Ghostex back without it.
    pub(crate) fn open_hey_ghostex_setup(&mut self, again: bool, cx: &mut Context<Self>) {
        // The microphone is the lead window's.
        if self.forward_to_lead_window(cx, move |app, _window, cx| {
            app.open_hey_ghostex_setup(again, cx);
        }) {
            return;
        }
        let asked = cx.background_executor().spawn(async {
            let hex = recorder::rpc(
                "managedTools",
                json!({"tool": "hex", "action": "setupState"}),
                ASK_TIMEOUT,
            );
            let access = match microphones::access() {
                MicrophoneAccess::NotAsked => microphones::ask_access(),
                access => access == MicrophoneAccess::Allowed,
            };
            (hex.is_ok_and(|hex| hex["ready"] == true), access)
        });
        cx.spawn(async move |this, cx| {
            let (hex, microphone) = asked.await;
            let _ = this.update(cx, |app, cx| {
                if !hex {
                    return app.show_hey_ghostex_setup(HeyGhostexSetupStep::NeedsHex, cx);
                }
                if !microphone {
                    return app.show_hey_ghostex_setup(microphone_off(), cx);
                }
                if !again && app.hey_ghostex.saved.threshold.is_some() {
                    return app.turn_on_hey_ghostex(cx);
                }
                app.show_hey_ghostex_setup(say(0, None), cx);
            });
        })
        .detach();
    }

    fn show_hey_ghostex_setup(&mut self, step: HeyGhostexSetupStep, cx: &mut Context<Self>) {
        let listens = matches!(step, HeyGhostexSetupStep::Say { .. });
        if self.hey_ghostex.setup.is_none() {
            let look = cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(LOOK_AGAIN).await;
                    if !matches!(
                        this.update(cx, |app, cx| app.look_at_hey_ghostex_setup(cx)),
                        Ok(true)
                    ) {
                        break;
                    }
                }
            });
            self.hey_ghostex.setup = Some(Setup {
                scores: Vec::new(),
                step: step.clone(),
                since: Instant::now(),
                _look: look,
            });
            let palette = self.gpui_native_dialog_palette();
            let host = self.native_app_modal_host(cx, |app, command, cx| {
                app.handle_hey_ghostex_setup(command, cx);
            });
            self.open_native_app_modal(
                KIND,
                HEY_GHOSTEX_SETUP_MODAL_WIDTH,
                HEY_GHOSTEX_SETUP_MODAL_INITIAL_HEIGHT,
                move |window, cx| {
                    cx.new(|cx| {
                        GpuiHeyGhostexSetupModalWindow::new(step, palette, host, window, cx)
                    })
                },
                cx,
            );
        } else {
            self.set_hey_ghostex_setup_step(step, cx);
        }
        if listens {
            // A listener of its own: it tells how sure it was of every try.
            self.hey_ghostex.listening = None;
            self.sync_hey_ghostex(cx);
            if let Some(listening) = &self.hey_ghostex.listening {
                listening.measure();
            }
        }
    }

    fn set_hey_ghostex_setup_step(&mut self, step: HeyGhostexSetupStep, cx: &mut Context<Self>) {
        let Some(setup) = self.hey_ghostex.setup.as_mut() else {
            return;
        };
        if setup.step == step {
            return;
        }
        setup.step = step.clone();
        self.update_native_app_modal(
            KIND,
            cx,
            |modal: &mut GpuiHeyGhostexSetupModalWindow, _window, cx| modal.set_step(step, cx),
        );
    }

    /// Goes on by itself once the user allowed something, and gives a hint when nothing is heard.
    /// False once the dialog is gone.
    fn look_at_hey_ghostex_setup(&mut self, cx: &mut Context<Self>) -> bool {
        let gone = self.native_app_modal_kind() != Some(KIND);
        let deaf = self.hey_ghostex.deaf;
        let (microphone, silent) = match &self.hey_ghostex.listening {
            Some(listening) => (listening.microphone(), listening.loudest() <= SILENCE),
            None => (None, false),
        };
        let Some(setup) = self.hey_ghostex.setup.as_ref() else {
            return false;
        };
        let waited = setup.since.elapsed();
        if gone && waited > LOOK_AGAIN {
            self.end_hey_ghostex_setup(cx);
            return false;
        }
        match &setup.step {
            HeyGhostexSetupStep::MicrophoneOff {
                settings: Some(_), ..
            } => {
                if microphones::access() == MicrophoneAccess::Allowed {
                    self.show_hey_ghostex_setup(say(0, None), cx);
                }
            }
            HeyGhostexSetupStep::Say { .. } if deaf => {
                self.hey_ghostex.listening = None;
                let refused = microphones::access() != MicrophoneAccess::Allowed;
                let step = if refused || cfg!(target_os = "linux") {
                    microphone_off()
                } else {
                    microphone_fails(
                        "{microphone} doesn't start or keeps stopping. Choose another one, then turn this on again.",
                        microphone,
                    )
                };
                self.set_hey_ghostex_setup_step(step, cx);
            }
            HeyGhostexSetupStep::Say { hint: None, .. } if silent && waited >= HINT_AFTER => {
                self.hey_ghostex.listening = None;
                let step = microphone_fails(
                    "{microphone} sends only silence. Unmute it or choose another one, then turn this on again.",
                    microphone,
                );
                self.set_hey_ghostex_setup_step(step, cx);
            }
            HeyGhostexSetupStep::Say {
                heard, hint: None, ..
            } if waited >= HINT_AFTER => {
                let hint = match &microphone {
                    Some(name) => ghostex_i18n::tr_args(
                        "I can't hear it yet. Say it a little louder, close to {microphone}.",
                        &[("microphone", name)],
                    ),
                    None => {
                        ghostex_i18n::tr("I can't hear it yet. Say it a little louder.").to_string()
                    }
                };
                let step = say(*heard, Some(hint));
                self.set_hey_ghostex_setup_step(step, cx);
            }
            HeyGhostexSetupStep::Screen if grab::screen_access(false) => {
                self.finish_hey_ghostex_setup(cx)
            }
            _ => {}
        }
        true
    }

    pub(super) fn hey_ghostex_setup_heard(&mut self, said: Heard, cx: &mut Context<Self>) {
        let score = said.score;
        let Some(setup) = self.hey_ghostex.setup.as_mut() else {
            return;
        };
        if score < LEAST || !matches!(setup.step, HeyGhostexSetupStep::Say { .. }) {
            return;
        }
        if setup.scores.is_empty() {
            self.hey_ghostex.saved.like.clear();
        }
        setup.scores.push(score);
        setup.since = Instant::now();
        let heard = setup.scores.len();
        let least = setup.scores.iter().copied().fold(1.0, f32::min);
        self.learn_hey_ghostex_writing(said, cx);
        if heard < TRIES {
            return self.set_hey_ghostex_setup_step(say(heard, None), cx);
        }
        self.hey_ghostex.saved.threshold =
            Some((least * SHARE).clamp(LOWEST, ghostex_hey_ghostex::THRESHOLD));
        self.hey_ghostex.saved.paused = false;
        self.hey_ghostex.saved.save();
        if grab::screen_access(false) {
            self.finish_hey_ghostex_setup(cx);
        } else {
            self.set_hey_ghostex_setup_step(HeyGhostexSetupStep::Screen, cx);
        }
    }

    /// Remembers how Hex writes the name in this user's voice, when it is nothing like the name.
    fn learn_hey_ghostex_writing(&self, said: Heard, cx: &mut Context<Self>) {
        let heard = cx
            .background_executor()
            .spawn(async move { what_hex_heard(&said, &[]) });
        cx.spawn(async move |this, cx| {
            let Ok(heard) = heard.await else {
                return;
            };
            let text = heard["text"]
                .as_str()
                .unwrap_or_default()
                .trim()
                .to_string();
            if text.is_empty() || words::after_name(&text).is_some() {
                return;
            }
            let _ = this.update(cx, |app, _| {
                let saved = &mut app.hey_ghostex.saved;
                if !saved.like.contains(&text) {
                    saved.like.push(text);
                    saved.save();
                }
            });
        })
        .detach();
    }

    fn finish_hey_ghostex_setup(&mut self, cx: &mut Context<Self>) {
        self.set_hey_ghostex_setup_step(HeyGhostexSetupStep::Ready, cx);
        self.turn_on_hey_ghostex(cx);
    }

    fn turn_on_hey_ghostex(&mut self, cx: &mut Context<Self>) {
        // Opened anew with the new threshold.
        self.hey_ghostex.listening = None;
        let on = shared_settings::shared_sidebar_settings_snapshot().hey_ghostex_enabled();
        if on {
            return self.sync_hey_ghostex(cx);
        }
        self.handle_gpui_app_modal_update_settings_patch_message(
            &json!({
                "patch": { SETTING: true, SHORTCUT_ON: true },
                "source": "heyGhostex:setup",
                "type": "updateSettingsPatch",
            }),
            cx,
        );
    }

    fn end_hey_ghostex_setup(&mut self, cx: &mut Context<Self>) {
        if self.hey_ghostex.setup.take().is_some() {
            self.release_native_app_modal_window(KIND, cx);
            self.hey_ghostex.listening = None;
            self.sync_hey_ghostex(cx);
        }
    }

    fn handle_hey_ghostex_setup(
        &mut self,
        command: HeyGhostexSetupCommand,
        cx: &mut Context<Self>,
    ) {
        match command {
            HeyGhostexSetupCommand::Close => self.end_hey_ghostex_setup(cx),
            HeyGhostexSetupCommand::SetUpHex => {
                self.end_hey_ghostex_setup(cx);
                self.open_hex_setup(None, cx);
            }
            HeyGhostexSetupCommand::TryMicrophone => self.show_hey_ghostex_setup(say(0, None), cx),
            HeyGhostexSetupCommand::OpenMicrophoneSettings => open_microphone_settings(cx),
            HeyGhostexSetupCommand::ChooseMicrophone => {
                self.end_hey_ghostex_setup(cx);
                self.open_gpui_settings_tab_from_new_thread_picker("dictation", cx);
            }
            HeyGhostexSetupCommand::AllowScreen => {
                self.allow_mac_permission_here(MacPermissionId::Screenshots, cx)
            }
            HeyGhostexSetupCommand::SkipScreen => self.finish_hey_ghostex_setup(cx),
        }
    }
}

fn say(heard: usize, hint: Option<String>) -> HeyGhostexSetupStep {
    HeyGhostexSetupStep::Say {
        heard,
        of: TRIES,
        hint,
    }
}

fn microphone_fails(sentence: &'static str, microphone: Option<String>) -> HeyGhostexSetupStep {
    let microphone = microphone.unwrap_or_else(|| ghostex_i18n::tr("Your microphone").to_string());
    HeyGhostexSetupStep::MicrophoneFails {
        sentence: ghostex_i18n::tr_args(sentence, &[("microphone", &microphone)]),
    }
}

fn microphone_off() -> HeyGhostexSetupStep {
    let (sentence, settings) = microphone_off_words();
    HeyGhostexSetupStep::MicrophoneOff { sentence, settings }
}
