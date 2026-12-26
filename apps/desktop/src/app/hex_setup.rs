//! Setting up dictation with Hex: opens the dialog, starts the setup on the shown computer's
//! gxserver and follows it, then asks for the microphone and lets the user try it. The setup
//! carries on in gxserver while the dialog is hidden; the ring around the chat's microphone shows
//! how far it is, and a press on it brings the dialog back.
//! SEE-ALSO: apps/desktop/src/app/window/hex_setup_modal.rs (the dialog and its DECISION),
//! server/src/managed_tools/hex_setup/ (the setup), apps/mobile/app/src/voice/hexSetup.ts (the
//! phone's dialog).

use std::time::Duration;

use futures::channel::oneshot;
use gpui::{AppContext as _, Context, Entity, Subscription, Task};
use serde_json::{Value, json};

use crate::GhostexGpuiApp;
use crate::app::core::*;
use crate::app::helpers::board_gxserver::gxserver_health_and_daemon::*;
use crate::app::helpers::os_cli::notifications::*;
use crate::app::helpers::os_cli::open_target::*;
use crate::app::hotkeys::*;
use crate::app::model::GpuiAppModalKind;
use crate::app::model::app_modal_kind::*;
use crate::app::voice_agent::microphones::{self, MicrophoneAccess};
use crate::app::voice_agent::{
    Dictate, DictateEvent, DictatePhase, MICROPHONE_REFUSED, refresh_engine, set_hex_setup_percent,
};
use crate::app::window::agent_update_password_modal::*;
use crate::app::window::hex_setup_modal::*;
use crate::app::window::native_modal_kit::side_list_choice::*;
use crate::prelude::*;

const ENDPOINT: &str = "/api/managedTools";
const HEX_SITE: &str = "https://anoma.ly/hex/";
const ASK_TIMEOUT: Duration = Duration::from_secs(20);
/// How often a running setup is read.
const FOLLOW: Duration = Duration::from_millis(400);
/// How long the dialog waits for gxserver's first answer before it opens anyway.
const OPEN_WAIT: Duration = Duration::from_millis(400);
/// How often a refused microphone is looked at again.
const MICROPHONE_CHECK: Duration = Duration::from_secs(1);

const KIND: GpuiAppModalKind = GpuiAppModalKind::HexSetup;

/// What the dialog shows once gxserver's part is over.
#[derive(Clone, Debug, Default, PartialEq)]
enum Stage {
    /// gxserver's answer decides.
    #[default]
    Setup,
    AskingMicrophone,
    MicrophoneOff,
    Try {
        note: Option<String>,
    },
    /// `words` is what the try heard.
    Ready {
        words: Option<String>,
    },
}

/// The setup this app follows, and its dialog's state.
#[derive(Default)]
pub(crate) struct HexSetup {
    /// The other computer it runs on; `None` for this one.
    machine: Option<String>,
    /// gxserver's last answer (`hex_setup::view`).
    view: Option<Value>,
    /// Why gxserver couldn't be asked.
    error: Option<String>,
    stage: Stage,
    follow: Option<Task<()>>,
    microphone: Option<Task<()>>,
    dictate: Option<(Entity<Dictate>, [Subscription; 2])>,
}

impl HexSetup {
    fn running(&self) -> bool {
        self.view
            .as_ref()
            .is_some_and(|view| view["running"] == true)
    }

    fn step(&self, cx: &gpui::App) -> HexSetupStep {
        match &self.stage {
            Stage::Setup => match (&self.view, &self.error) {
                (_, Some(error)) => HexSetupStep::Failed(HexSetupFailure {
                    message: error.clone(),
                    ..HexSetupFailure::default()
                }),
                (Some(view), None) => setup_step(view, self.machine.is_none()),
                (None, None) => HexSetupStep::Intro {
                    bytes: None,
                    asks_microphone: self.asks_microphone(),
                },
            },
            Stage::AskingMicrophone => HexSetupStep::Microphone,
            Stage::MicrophoneOff => {
                let (sentence, settings) = microphone_off_words();
                HexSetupStep::MicrophoneOff { sentence, settings }
            }
            Stage::Try { note } => {
                let dictate = self.dictate.as_ref().map(|(dictate, _)| dictate.read(cx));
                HexSetupStep::Try {
                    state: match dictate.map(Dictate::phase) {
                        Some(DictatePhase::Starting | DictatePhase::Recording) => {
                            HexSetupTry::Recording
                        }
                        Some(DictatePhase::Transcribing) => HexSetupTry::Transcribing,
                        _ => HexSetupTry::Idle,
                    },
                    level: dictate
                        .and_then(|dictate| dictate.levels().back().copied())
                        .unwrap_or(0.0),
                    heard: dictate
                        .map(|dictate| dictate.heard().to_string())
                        .unwrap_or_default(),
                    note: note.clone(),
                }
            }
            Stage::Ready { words } => HexSetupStep::Ready {
                words: words.clone(),
                hotkey: hotkey_words(),
            },
        }
    }

    fn asks_microphone(&self) -> bool {
        self.machine.is_none() && microphones::access() == MicrophoneAccess::NotAsked
    }
}

fn part(value: &Value) -> HexSetupPart {
    match value["state"].as_str() {
        Some("running") => HexSetupPart::Running,
        Some("done") => HexSetupPart::Done,
        _ => HexSetupPart::Waiting,
    }
}

fn download(value: &Value) -> HexSetupDownload {
    HexSetupDownload {
        part: part(value),
        bytes: value["bytes"].as_u64().unwrap_or(0),
        total: value["totalBytes"].as_u64().unwrap_or(0),
    }
}

/// The dialog's step for gxserver's answer.
fn setup_step(view: &Value, local: bool) -> HexSetupStep {
    let progress = HexSetupProgress {
        app: download(&view["app"]),
        check: part(&view["check"]),
        model: download(&view["model"]),
    };
    let phase = view["phase"].as_str().unwrap_or_default();
    if view["running"] == true {
        return if view["waitingForNetwork"] == true {
            HexSetupStep::Offline(progress)
        } else {
            HexSetupStep::Working(progress)
        };
    }
    if view["supported"] == false && view["installed"] != true {
        return HexSetupStep::Failed(HexSetupFailure {
            code: "unsupported".to_string(),
            message: view["unsupportedReason"]
                .as_str()
                .unwrap_or("Hex has no version for it.")
                .to_string(),
            ..HexSetupFailure::default()
        });
    }
    if phase == "failed" {
        let failure = &view["failure"];
        let text = |key: &str| failure[key].as_str().map(str::to_string);
        return HexSetupStep::Failed(HexSetupFailure {
            code: text("code").unwrap_or_default(),
            message: text("message")
                .unwrap_or_else(|| "Something went wrong. Try again.".to_string()),
            detail: text("detail"),
            parts: failure["parts"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|part| part.as_str().map(str::to_string))
                .collect(),
            command: text("command"),
        });
    }
    if view["ready"] == true {
        // The moment before the microphone's step, or another computer's end.
        return HexSetupStep::Ready {
            words: None,
            hotkey: None,
        };
    }
    if phase == "stopped" || view["saved"] == true || view["installed"] == true {
        return HexSetupStep::Unfinished {
            progress,
            saved: view["saved"] == true,
        };
    }
    HexSetupStep::Intro {
        bytes: Some(progress.app.total + progress.model.total),
        asks_microphone: local && microphones::access() == MicrophoneAccess::NotAsked,
    }
}

/// How far a running setup is, 0 to 99.
fn percent(view: &Value) -> Option<u8> {
    if view["running"] != true {
        return None;
    }
    let (app, model) = (download(&view["app"]), download(&view["model"]));
    let total = (app.total + model.total).max(1);
    Some(((app.bytes + model.bytes) * 100 / total).min(99) as u8)
}

/// Where to allow the microphone, and the button that opens that place.
pub(crate) fn microphone_off_words() -> (String, Option<&'static str>) {
    if cfg!(target_os = "macos") {
        (
            "Turn on Ghostex in System Settings, then come back. This dialog notices by itself."
                .to_string(),
            Some("Open System Settings"),
        )
    } else if cfg!(target_os = "windows") {
        (
            "Turn on microphone access and Let desktop apps access your microphone in Windows Settings, then come back. This dialog notices by itself.".to_string(),
            Some("Open Windows Settings"),
        )
    } else {
        (
            "Your account may not use the sound devices. Signing in at the desktop allows it; otherwise add your account to the audio group.".to_string(),
            None,
        )
    }
}

/// The Dictate hotkey as the last step names it ("hold ⌃⌥Space"), or `None` without one.
fn hotkey_words() -> Option<String> {
    let chord = crate::app::hotkeys::gpui_configured_hotkey_label("toggleDictation")?;
    let mode = crate::shared_settings::shared_sidebar_settings_snapshot();
    let mode = mode
        .object()
        .get("dictateHotkeyMode")
        .and_then(Value::as_str);
    Some(match mode {
        Some("toggle") => format!("press {chord}"),
        _ => format!("hold {chord}"),
    })
}

impl GhostexGpuiApp {
    /// Opens the dialog for `machine` (`None`: this computer) where its setup is now: what Hex is,
    /// a running setup's progress, what a stopped one kept, or what went wrong.
    pub(crate) fn open_hex_setup(&mut self, machine: Option<String>, cx: &mut Context<Self>) {
        if self.hex_setup.machine != machine {
            set_hex_setup_percent(None);
            self.hex_setup = HexSetup {
                machine,
                ..HexSetup::default()
            };
        }
        self.hex_setup.stage = Stage::Setup;
        self.hex_setup.error = None;
        if self.hex_setup.running() {
            // Its answers keep coming.
            self.show_hex_setup_dialog(cx);
            return;
        }
        self.hex_setup.view = None;
        self.follow_hex_setup(json!({ "action": "setupState" }), true, cx);
    }

    fn hex_setup_open(&self) -> bool {
        self.native_app_modal_kind() == Some(KIND)
    }

    fn hex_setup_content(&self, cx: &gpui::App) -> HexSetupContent {
        HexSetupContent {
            step: self.hex_setup.step(cx),
            computer: self
                .hex_setup
                .machine
                .as_deref()
                .map(crate::app::remote_conn::settings_rpc::machine_name),
        }
    }

    fn show_hex_setup_dialog(&mut self, cx: &mut Context<Self>) {
        let content = self.hex_setup_content(cx);
        let palette = self.gpui_native_dialog_palette();
        let host = self.native_app_modal_host(cx, |app, command, cx| {
            app.handle_hex_setup_command(command, cx);
        });
        self.open_native_app_modal(
            KIND,
            HEX_SETUP_MODAL_WIDTH,
            HEX_SETUP_MODAL_INITIAL_HEIGHT,
            move |window, cx| {
                cx.new(|cx| GpuiHexSetupModalWindow::new(content, palette, host, window, cx))
            },
            cx,
        );
    }

    fn push_hex_setup(&mut self, cx: &mut Context<Self>) {
        if !self.hex_setup_open() {
            return;
        }
        let content = self.hex_setup_content(cx);
        self.update_native_app_modal(
            KIND,
            cx,
            |modal: &mut GpuiHexSetupModalWindow, _window, cx| modal.set_content(content, cx),
        );
    }

    /// One request to the shown computer's gxserver.
    fn ask_hex_setup(
        &mut self,
        mut params: Value,
        cx: &mut Context<Self>,
    ) -> oneshot::Receiver<Result<Value, String>> {
        params["tool"] = json!("hex");
        let (sender, receiver) = oneshot::channel();
        match self.hex_setup.machine.clone() {
            Some(machine) => self.run_settings_remote_gxserver_rpc(
                machine,
                ENDPOINT.to_string(),
                params,
                ASK_TIMEOUT,
                Box::new(move |result, _| {
                    let _ = sender.send(result);
                }),
                cx,
            ),
            None => cx
                .background_executor()
                .spawn(async move {
                    let _ = sender.send(gpui_gxserver_rpc_result(ENDPOINT, &params, ASK_TIMEOUT));
                })
                .detach(),
        }
        receiver
    }

    /// Sends `first`, then reads the setup until it no longer runs. `opens` opens the dialog on the
    /// first answer, or after [`OPEN_WAIT`] without one.
    fn follow_hex_setup(&mut self, first: Value, opens: bool, cx: &mut Context<Self>) {
        let mut answer = self.ask_hex_setup(first, cx);
        self.hex_setup.follow = Some(cx.spawn(async move |app, cx| {
            if opens {
                let waited = cx.background_executor().timer(OPEN_WAIT);
                match futures::future::select(answer, waited).await {
                    futures::future::Either::Left((result, _)) => {
                        let goes_on = app.update(cx, |app, cx| {
                            // The dialog comes first, so a ready Hex goes on to the microphone.
                            app.hex_setup.view = result.as_ref().ok().and_then(|r| r.clone().ok());
                            app.show_hex_setup_dialog(cx);
                            app.take_hex_setup_answer(flatten(result), cx)
                        });
                        if !matches!(goes_on, Ok(true)) {
                            return;
                        }
                        cx.background_executor().timer(FOLLOW).await;
                        let Ok(next) = app.update(cx, |app, cx| {
                            app.ask_hex_setup(json!({ "action": "setupState" }), cx)
                        }) else {
                            return;
                        };
                        answer = next;
                    }
                    futures::future::Either::Right((_, pending)) => {
                        let _ = app.update(cx, |app, cx| app.show_hex_setup_dialog(cx));
                        answer = pending;
                    }
                }
            }
            loop {
                let result = flatten(answer.await);
                if !matches!(
                    app.update(cx, |app, cx| app.take_hex_setup_answer(result, cx)),
                    Ok(true)
                ) {
                    return;
                }
                cx.background_executor().timer(FOLLOW).await;
                let Ok(next) = app.update(cx, |app, cx| {
                    app.ask_hex_setup(json!({ "action": "setupState" }), cx)
                }) else {
                    return;
                };
                answer = next;
            }
        }));
    }

    /// gxserver's answer; true while the setup still runs.
    fn take_hex_setup_answer(
        &mut self,
        result: Result<Value, String>,
        cx: &mut Context<Self>,
    ) -> bool {
        let was_running = self.hex_setup.running();
        let view = match result {
            Ok(view) => view,
            // A lost answer (gxserver restarting, a computer out of reach for a moment).
            Err(_) if was_running => return true,
            Err(error) => {
                self.hex_setup.error = Some(match self.hex_setup.machine.as_deref() {
                    // Older gxservers have no setup.
                    Some(machine) if error.contains("Unknown tool action") => format!(
                        "Update Ghostex on {}, then try again.",
                        crate::app::remote_conn::settings_rpc::machine_name(machine)
                    ),
                    _ => error,
                });
                self.push_hex_setup(cx);
                return false;
            }
        };
        let running = view["running"] == true;
        let ready = view["ready"] == true;
        // A cancelled setup needs no notice: whoever pressed Cancel knows.
        let failed = view["phase"] == "failed";
        let shown_before = self.hex_setup.view.as_ref().and_then(percent);
        let shown = percent(&view);
        self.hex_setup.error = None;
        self.hex_setup.view = Some(view);
        if self.hex_setup.machine.is_none() {
            set_hex_setup_percent(shown);
        }
        if shown != shown_before || running != was_running {
            // The ring around the microphone, and Settings' Hex row.
            cx.refresh_windows();
            self.dispatch_open_gpui_app_modal_message(
                json!({
                    "type": "hexSetupState",
                    "machineId": self.hex_setup.machine,
                    "percent": shown,
                }),
                cx,
            );
        }
        if !running && ready && self.hex_setup.stage == Stage::Setup {
            self.finish_hex_setup(was_running, cx);
        } else if was_running && failed && !self.hex_setup_open() {
            self.dispatch_gpui_app_modal_toast(
                "error",
                "Dictation isn't set up yet",
                "Press the microphone in a chat to see why.",
                cx,
            );
        }
        self.push_hex_setup(cx);
        running
    }

    /// Hex can transcribe: the dialog goes on to the microphone, a hidden setup says it is done.
    fn finish_hex_setup(&mut self, was_running: bool, cx: &mut Context<Self>) {
        // The microphone is no longer greyed.
        let refreshed = cx.background_executor().spawn(async { refresh_engine() });
        cx.spawn(async move |_, cx| {
            refreshed.await;
            cx.update(|cx| cx.refresh_windows());
        })
        .detach();
        if self.hex_setup.machine.is_some() {
            self.hex_setup.stage = Stage::Ready { words: None };
        } else if self.hex_setup_open() {
            self.ask_hex_setup_microphone(cx);
        } else if was_running {
            self.dispatch_gpui_app_modal_toast(
                "success",
                "Dictation is ready",
                "Press the microphone in any chat, and talk.",
                cx,
            );
        }
    }

    fn ask_hex_setup_microphone(&mut self, cx: &mut Context<Self>) {
        match microphones::access() {
            MicrophoneAccess::Allowed => self.hex_setup.stage = Stage::Try { note: None },
            MicrophoneAccess::Refused => self.wait_for_hex_setup_microphone(cx),
            MicrophoneAccess::NotAsked => {
                self.hex_setup.stage = Stage::AskingMicrophone;
                let asked = cx
                    .background_executor()
                    .spawn(async { microphones::ask_access() });
                self.hex_setup.microphone = Some(cx.spawn(async move |app, cx| {
                    let allowed = asked.await;
                    let _ = app.update(cx, |app, cx| {
                        if app.hex_setup.stage != Stage::AskingMicrophone {
                            return;
                        }
                        if allowed {
                            app.hex_setup.stage = Stage::Try { note: None };
                        } else {
                            app.wait_for_hex_setup_microphone(cx);
                        }
                        app.push_hex_setup(cx);
                    });
                }));
            }
        }
    }

    /// The microphone is refused: says where to allow it, and goes on once it is.
    fn wait_for_hex_setup_microphone(&mut self, cx: &mut Context<Self>) {
        self.hex_setup.stage = Stage::MicrophoneOff;
        // Linux has no such switch to look at; its dialog has Try again.
        if microphones::access() != MicrophoneAccess::Refused {
            return;
        }
        self.hex_setup.microphone = Some(cx.spawn(async move |app, cx| {
            loop {
                cx.background_executor().timer(MICROPHONE_CHECK).await;
                let waits = app.update(cx, |app, cx| {
                    if app.hex_setup.stage != Stage::MicrophoneOff || !app.hex_setup_open() {
                        return false;
                    }
                    if microphones::access() == MicrophoneAccess::Refused {
                        return true;
                    }
                    app.hex_setup.stage = Stage::Try { note: None };
                    app.push_hex_setup(cx);
                    false
                });
                if !matches!(waits, Ok(true)) {
                    return;
                }
            }
        }));
    }

    fn toggle_hex_setup_try(&mut self, cx: &mut Context<Self>) {
        self.hex_setup.stage = Stage::Try { note: None };
        let dictate = match &self.hex_setup.dictate {
            Some((dictate, _)) => dictate.clone(),
            None => {
                let dictate = cx.new(|_| Dictate::new());
                let events = cx.subscribe(&dictate, |app, _, event, cx| {
                    if let DictateEvent::Text(text) = event {
                        let words = text.trim().to_string();
                        app.hex_setup.stage = Stage::Ready {
                            words: (!words.is_empty()).then_some(words),
                        };
                    }
                    app.push_hex_setup(cx);
                });
                let phases = cx.observe(&dictate, |app, dictate, cx| {
                    let failure = match dictate.read(cx).phase() {
                        DictatePhase::Failed { failure, .. }
                        | DictatePhase::Unavailable { failure }
                        | DictatePhase::Notice { failure } => Some(failure.clone()),
                        _ => None,
                    };
                    if let Some(failure) = failure
                        && matches!(app.hex_setup.stage, Stage::Try { .. })
                    {
                        if failure.code == MICROPHONE_REFUSED {
                            app.wait_for_hex_setup_microphone(cx);
                        } else {
                            app.hex_setup.stage = Stage::Try {
                                note: Some(failure.message),
                            };
                        }
                    }
                    app.push_hex_setup(cx);
                });
                self.hex_setup.dictate = Some((dictate.clone(), [events, phases]));
                dictate
            }
        };
        dictate.update(cx, |dictate, cx| dictate.toggle(cx));
        self.push_hex_setup(cx);
    }

    /// The dialog is gone; a recording made in it goes no further.
    fn close_hex_setup(&mut self, cx: &mut Context<Self>) {
        self.release_native_app_modal_window(KIND, cx);
        self.hex_setup.microphone = None;
        if let Some((dictate, _)) = self.hex_setup.dictate.take() {
            dictate.update(cx, |dictate, cx| dictate.cancel(cx));
        }
    }

    fn handle_hex_setup_command(&mut self, command: HexSetupCommand, cx: &mut Context<Self>) {
        match command {
            HexSetupCommand::Install => {
                self.follow_hex_setup(json!({ "action": "setup" }), false, cx)
            }
            HexSetupCommand::AddParts => {
                self.follow_hex_setup(json!({ "action": "setup", "addParts": true }), false, cx)
            }
            HexSetupCommand::Cancel => {
                self.close_hex_setup(cx);
                self.follow_hex_setup(json!({ "action": "setupCancel" }), false, cx);
            }
            HexSetupCommand::RemoveSaved => {
                self.close_hex_setup(cx);
                self.follow_hex_setup(json!({ "action": "setupForget" }), false, cx);
            }
            HexSetupCommand::Hide | HexSetupCommand::Close => self.close_hex_setup(cx),
            HexSetupCommand::CopyCommand => {
                let command = self
                    .hex_setup
                    .view
                    .as_ref()
                    .and_then(|view| view["failure"]["command"].as_str().map(str::to_string));
                if let Some(command) = command {
                    gpui_copy_to_clipboard(gpui::ClipboardItem::new_string(command), cx);
                    gpui_play_copy_sound();
                }
            }
            HexSetupCommand::OpenSite => gpui_open_external_url(HEX_SITE, cx),
            HexSetupCommand::ToggleMicrophone => self.toggle_hex_setup_try(cx),
            HexSetupCommand::OpenMicrophoneSettings => open_microphone_settings(cx),
            HexSetupCommand::SkipTry => {
                if let Some((dictate, _)) = self.hex_setup.dictate.take() {
                    dictate.update(cx, |dictate, cx| dictate.cancel(cx));
                }
                self.hex_setup.stage = Stage::Ready { words: None };
                self.push_hex_setup(cx);
            }
            HexSetupCommand::ChooseProvider | HexSetupCommand::DictationSettings => {
                self.close_hex_setup(cx);
                self.open_app_modal_from_bridge(
                    crate::app::native_chat::dictation::open_voice_models(),
                    cx,
                );
            }
        }
    }
}

fn flatten(result: Result<Result<Value, String>, oneshot::Canceled>) -> Result<Value, String> {
    result.unwrap_or_else(|_| Err("Ghostex's service didn't answer. Try again.".to_string()))
}

pub(crate) fn open_microphone_settings(cx: &gpui::App) {
    #[cfg(target_os = "macos")]
    gpui_open_external_url(
        "x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone",
        cx,
    );
    #[cfg(target_os = "windows")]
    gpui_open_external_url("ms-settings:privacy-microphone", cx);
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let _ = cx;
}
