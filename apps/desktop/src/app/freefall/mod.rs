//! Freefall mode: the rail's Freefall button turns it on and off, and while it is on a small panel
//! under the work area header shows what Freefall hears and does, with a menu that switches
//! between Live and Ask and between Dry run, Background and Drive (panel.rs). gxserver installs
//! Freefall and runs its brain with the saved keys (server/src/freefall/); this app runs the driver
//! that captures the screen and the microphone and acts (driver.rs), so macOS asks Ghostex for
//! those permissions; on Linux and Windows that is the fork's `freefall-linux control` or
//! `freefall-windows control`, which also send their confirmations here for the panel to ask.
//! Freefall is by Walid Boulanouar and contributors, MIT license.
//!
//! CDXC:Freefall 2026-12-15 DECISION: User: "show it as a new button in the rail i can click to activate this mode (similar ui to the voice agent we already have)"; Q1656 (note): "do both default to live allow switching to the non-live mode anytime from the dialog (should be a smal dropdown or setting button that shows dropdown there". The panel is drawn inside the main window (CDXC:Theming 2026-11-29), at the voice panel's place; its menu holds the Live/Ask switch and the input mode.
//! SEE-ALSO: server/src/freefall/mod.rs (the user's decisions on install and platform), packages/settings-catalog/src/pages/freefall.rs, packages/gx-core/src/sidebar_rail.rs (`freefall`).

mod driver;
pub(crate) mod panel;

use std::time::Duration;

use futures::StreamExt as _;
use gpui::{AppContext as _, Entity};
use serde_json::{Value, json};

use crate::GhostexGpuiApp;
use crate::app::helpers::gpui_gxserver_rpc_result;
use driver::{Driver, DriverLaunch};

const READ_TIMEOUT: Duration = Duration::from_secs(10);
/// Starting waits for a new brain to answer (gxserver gives it 30 seconds).
const START_TIMEOUT: Duration = Duration::from_secs(45);
/// How often an install in progress is read.
const INSTALL_POLL: Duration = Duration::from_millis(1200);
/// The panel keeps this many lines.
const MAX_ROWS: usize = 200;

/// Whether this build can run Freefall: a Mac, or x86_64 Linux (Hyprland and sway) and x86_64
/// Windows through Ghostex's fork (gxserver's install says so). Matches
/// server/src/freefall/feature.rs.
pub(crate) const PLATFORM_SUPPORTED: bool = cfg!(target_os = "macos")
    || cfg!(all(target_os = "linux", target_arch = "x86_64"))
    || cfg!(all(windows, target_arch = "x86_64"));

/// The params of Freefall's routes: on Windows the desktop says so, because a gxserver running in
/// WSL is a Linux build and would otherwise install and start the Linux helper.
pub(crate) fn client_params() -> Value {
    if cfg!(windows) {
        json!({ "client": "windows" })
    } else {
        json!({})
    }
}

/// Whether Background can act: not on Linux (window-only capture isn't in the fork's Linux build),
/// and on Windows only inside the one app of Keep to one app (UI Automation and window messages).
fn background_available(target_app: bool) -> bool {
    !cfg!(target_os = "linux") && (!cfg!(windows) || target_app)
}

/// The helper's path as gxserver answered it, for this computer: a Windows desktop whose gxserver
/// runs in WSL gets a path inside the distribution, which it runs through `\\wsl.localhost\`.
fn local_driver_path(path: String) -> Result<String, String> {
    #[cfg(windows)]
    if crate::windows_terminal_backend::current_preference()
        == crate::windows_terminal_backend::WindowsTerminalBackendPreference::Wsl
        && path.starts_with('/')
    {
        return crate::windows_terminal_backend::windows_path_for_wsl_path(std::path::Path::new(
            &path,
        ))
        .map(|path| path.display().to_string())
        .map_err(|error| format!("Couldn't find Freefall's helper in WSL: {error}"));
    }
    Ok(path)
}

/// Whether this build can run Freefall and its built-in extension is on (Settings > Extensions,
/// off by default).
pub(crate) fn freefall_on() -> bool {
    PLATFORM_SUPPORTED
        && ghostex_settings_catalog::built_in_extensions::on_with(
            ghostex_settings_catalog::built_in_extensions::FREEFALL,
            |key| {
                crate::shared_settings::shared_sidebar_settings_snapshot()
                    .object()
                    .get(key)
                    .and_then(Value::as_bool)
            },
        )
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) enum FreefallPhase {
    #[default]
    Off,
    /// Reading whether Freefall is installed.
    Checking,
    /// Not installed: the panel asks before installing.
    NeedsInstall {
        version: String,
    },
    Installing {
        step: String,
    },
    /// Starting the brain and the driver.
    Starting,
    On,
    /// Something stopped it; the panel says what and offers Try again.
    Failed {
        message: String,
        lines: Vec<String>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RowKind {
    You,
    Freefall,
    Step { ok: bool },
    Note,
}

#[derive(Clone, Debug)]
pub(crate) struct FreefallRow {
    pub(crate) kind: RowKind,
    pub(crate) text: String,
}

/// A step Freefall asks about before it does it (a send, a delete, a purchase). On a Mac Freefall's
/// own overlay asks; on Linux the panel does.
#[derive(Clone, Debug)]
pub(crate) struct FreefallConfirm {
    pub(crate) id: String,
    pub(crate) summary: String,
}

#[derive(Default)]
pub(crate) struct Freefall {
    pub(crate) phase: FreefallPhase,
    /// Live: Freefall listens the whole time; otherwise Ask (hold to talk or type).
    pub(crate) live: bool,
    pub(crate) muted: bool,
    /// Ask: the talk button is held.
    pub(crate) listening: bool,
    pub(crate) input_mode: String,
    pub(crate) allow_drive: bool,
    /// Whether the panel's menu offers Background (see `background_available`).
    pub(crate) background_available: bool,
    /// What Freefall says it is doing (Listening, Thinking, Working, Waiting for you).
    pub(crate) label: Option<String>,
    pub(crate) rows: Vec<FreefallRow>,
    /// The words heard so far of a sentence still being spoken.
    pub(crate) partial: Option<FreefallRow>,
    /// The permissions macOS has not given Ghostex yet.
    pub(crate) missing_permissions: Vec<&'static str>,
    pub(crate) level: f32,
    pub(crate) confirm: Option<FreefallConfirm>,
    /// Why Live can't start (its model's provider has no key), from gxserver.
    live_key_missing: Option<String>,
    /// The task last shown, so the repeated updates of one task add one line.
    last_task: Option<String>,
    driver: Option<Driver>,
    /// Counts each turn on, so events of an earlier run are dropped.
    generation: u64,
    pub(crate) panel: Option<Entity<panel::FreefallPanel>>,
}

impl Freefall {
    pub(crate) fn active(&self) -> bool {
        self.phase != FreefallPhase::Off
    }

    fn push(&mut self, kind: RowKind, text: impl Into<String>) {
        let text = text.into();
        if text.trim().is_empty() {
            return;
        }
        self.rows.push(FreefallRow { kind, text });
        let excess = self.rows.len().saturating_sub(MAX_ROWS);
        self.rows.drain(..excess);
    }
}

fn text(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

impl GhostexGpuiApp {
    /// The rail's Freefall button: turns Freefall on, or off when it is on.
    pub(crate) fn toggle_freefall(&mut self, cx: &mut gpui::Context<Self>) {
        if self.freefall.active() {
            self.turn_freefall_off(cx);
        } else {
            self.turn_freefall_on(cx);
        }
    }

    pub(crate) fn turn_freefall_on(&mut self, cx: &mut gpui::Context<Self>) {
        if !freefall_on() {
            return;
        }
        self.freefall.generation += 1;
        self.freefall.phase = FreefallPhase::Checking;
        self.freefall.rows.clear();
        self.freefall.last_task = None;
        self.freefall.partial = None;
        self.freefall.label = None;
        self.freefall.confirm = None;
        cx.notify();
        self.read_freefall_install(self.freefall.generation, cx);
    }

    pub(crate) fn turn_freefall_off(&mut self, cx: &mut gpui::Context<Self>) {
        self.freefall.generation += 1;
        if let Some(driver) = self.freefall.driver.take() {
            driver.quit();
        }
        let was_running = matches!(
            self.freefall.phase,
            FreefallPhase::On | FreefallPhase::Starting
        );
        self.freefall.phase = FreefallPhase::Off;
        self.freefall.listening = false;
        self.freefall.confirm = None;
        self.freefall.level = 0.0;
        self.freefall.panel = None;
        if was_running {
            cx.background_executor()
                .spawn(async move {
                    let _ = gpui_gxserver_rpc_result("/api/stopFreefall", &json!({}), READ_TIMEOUT);
                })
                .detach();
        }
        cx.notify();
    }

    /// Reads whether Freefall is installed, then starts it, asks to install it, or follows an
    /// install already running.
    fn read_freefall_install(&mut self, generation: u64, cx: &mut gpui::Context<Self>) {
        let background = cx.background_executor().clone();
        cx.spawn(async move |app, cx| {
            let read = background
                .spawn(async move {
                    gpui_gxserver_rpc_result("/api/readFreefall", &client_params(), READ_TIMEOUT)
                })
                .await;
            let _ = app.update(cx, |app, cx| {
                if app.freefall.generation != generation {
                    return;
                }
                match read {
                    Err(message) => app.freefall_failed(message, Vec::new(), cx),
                    Ok(state) => app.freefall_install_state(generation, &state, cx),
                }
            });
        })
        .detach();
    }

    fn freefall_install_state(
        &mut self,
        generation: u64,
        state: &Value,
        cx: &mut gpui::Context<Self>,
    ) {
        let install = &state["install"];
        match install["state"].as_str().unwrap_or_default() {
            "installed" => self.start_freefall(generation, cx),
            "installing" => {
                self.freefall.phase = FreefallPhase::Installing {
                    step: text(install, "step"),
                };
                cx.notify();
                cx.spawn(async move |app, cx| {
                    cx.background_executor().timer(INSTALL_POLL).await;
                    let _ = app.update(cx, |app, cx| {
                        if app.freefall.generation == generation {
                            app.read_freefall_install(generation, cx);
                        }
                    });
                })
                .detach();
            }
            "failed" => {
                let lines = install["lines"]
                    .as_array()
                    .map(|lines| {
                        lines
                            .iter()
                            .filter_map(|line| line.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default();
                self.freefall_failed(text(install, "message"), lines, cx);
            }
            _ => {
                self.freefall.phase = FreefallPhase::NeedsInstall {
                    version: text(install, "version"),
                };
                cx.notify();
            }
        }
    }

    /// The panel's Install button: the user agreed to the install it describes.
    pub(crate) fn install_freefall(&mut self, cx: &mut gpui::Context<Self>) {
        let generation = self.freefall.generation;
        self.freefall.phase = FreefallPhase::Installing {
            step: "Getting ready".to_string(),
        };
        cx.notify();
        let background = cx.background_executor().clone();
        cx.spawn(async move |app, cx| {
            let started = background
                .spawn(async move {
                    gpui_gxserver_rpc_result("/api/installFreefall", &client_params(), READ_TIMEOUT)
                })
                .await;
            let _ = app.update(cx, |app, cx| {
                if app.freefall.generation != generation {
                    return;
                }
                match started {
                    Err(message) => app.freefall_failed(message, Vec::new(), cx),
                    Ok(state) => app.freefall_install_state(generation, &state, cx),
                }
            });
        })
        .detach();
    }

    /// The panel's Try again.
    pub(crate) fn retry_freefall(&mut self, cx: &mut gpui::Context<Self>) {
        if let Some(driver) = self.freefall.driver.take() {
            driver.quit();
        }
        self.turn_freefall_on(cx);
    }

    fn freefall_failed(
        &mut self,
        message: String,
        lines: Vec<String>,
        cx: &mut gpui::Context<Self>,
    ) {
        if let Some(driver) = self.freefall.driver.take() {
            driver.quit();
        }
        self.freefall.phase = FreefallPhase::Failed { message, lines };
        self.freefall.listening = false;
        self.freefall.confirm = None;
        cx.notify();
    }

    fn start_freefall(&mut self, generation: u64, cx: &mut gpui::Context<Self>) {
        self.freefall.phase = FreefallPhase::Starting;
        cx.notify();
        let background = cx.background_executor().clone();
        cx.spawn(async move |app, cx| {
            let started = background
                .spawn(async move {
                    gpui_gxserver_rpc_result("/api/startFreefall", &client_params(), START_TIMEOUT)
                })
                .await;
            let receiver = app
                .update(cx, |app, cx| {
                    if app.freefall.generation != generation {
                        return None;
                    }
                    let started = match started {
                        Ok(started) => started,
                        Err(message) => {
                            app.freefall_failed(message, Vec::new(), cx);
                            return None;
                        }
                    };
                    let path = match local_driver_path(text(&started, "driverPath")) {
                        Ok(path) => path,
                        Err(message) => {
                            app.freefall_failed(message, Vec::new(), cx);
                            return None;
                        }
                    };
                    let launch = DriverLaunch {
                        path,
                        brain_url: text(&started, "brainUrl"),
                        input_mode: text(&started, "inputMode"),
                        allow_drive: started["allowDrive"].as_bool().unwrap_or(false),
                        target_app: started["targetApp"].as_str().map(str::to_string),
                        live_model: text(&started, "liveModel"),
                        start_live: started["startIn"].as_str() != Some("ask")
                            && started["liveKeyMissing"].is_null(),
                    };
                    app.freefall.live_key_missing =
                        started["liveKeyMissing"].as_str().map(str::to_string);
                    if started["startIn"].as_str() != Some("ask")
                        && let Some(missing) = app.freefall.live_key_missing.clone()
                    {
                        app.freefall.push(RowKind::Note, missing);
                    }
                    app.freefall.live = launch.start_live;
                    app.freefall.muted = false;
                    app.freefall.input_mode = launch.input_mode.clone();
                    app.freefall.allow_drive = launch.allow_drive;
                    app.freefall.background_available =
                        background_available(launch.target_app.is_some());
                    match Driver::spawn(&launch) {
                        Ok((driver, receiver)) => {
                            app.freefall.driver = Some(driver);
                            Some(receiver)
                        }
                        Err(message) => {
                            app.freefall_failed(message, Vec::new(), cx);
                            None
                        }
                    }
                })
                .ok()
                .flatten();
            let Some(mut receiver) = receiver else {
                return;
            };
            while let Some(event) = receiver.next().await {
                let alive = app
                    .update(cx, |app, cx| {
                        if app.freefall.generation != generation {
                            return false;
                        }
                        app.freefall_driver_event(&event, cx);
                        true
                    })
                    .unwrap_or(false);
                if !alive {
                    return;
                }
            }
            let _ = app.update(cx, |app, cx| {
                if app.freefall.generation == generation && app.freefall.active() {
                    app.freefall.driver = None;
                    app.freefall_failed("Freefall's helper stopped.".to_string(), Vec::new(), cx);
                }
            });
        })
        .detach();
    }

    fn freefall_driver_event(&mut self, event: &Value, cx: &mut gpui::Context<Self>) {
        let state = &mut self.freefall;
        match event["ev"].as_str().unwrap_or_default() {
            "status" => match event["state"].as_str() {
                Some("connected") => state.phase = FreefallPhase::On,
                Some("disconnected") if state.phase == FreefallPhase::On => {
                    let message =
                        format!("Freefall lost its connection ({}).", text(event, "reason"));
                    self.freefall_failed(message, Vec::new(), cx);
                    return;
                }
                _ => {}
            },
            "permissions" => {
                state.missing_permissions = [
                    ("screen", "Screen Recording"),
                    ("accessibility", "Accessibility"),
                    ("microphone", "Microphone"),
                ]
                .into_iter()
                .filter(|(key, _)| event[*key].as_bool() == Some(false))
                .map(|(_, name)| name)
                .collect();
            }
            "live" => {
                if let Some(error) = event["error"].as_str() {
                    state.push(RowKind::Note, error);
                }
            }
            "transcript" => {
                let kind = if event["role"].as_str() == Some("user") {
                    RowKind::You
                } else {
                    RowKind::Freefall
                };
                let line = FreefallRow {
                    kind,
                    text: text(event, "text"),
                };
                if event["final"].as_bool() == Some(true) {
                    state.partial = None;
                    state.push(line.kind, line.text);
                } else {
                    state.partial = Some(line);
                }
            }
            "label" => state.label = Some(text(event, "label")),
            "say" => state.push(RowKind::Freefall, text(event, "text")),
            "task" => {
                let id = text(event, "id");
                let started = matches!(event["state"].as_str(), Some("queued" | "active"));
                if started && state.last_task.as_deref() != Some(id.as_str()) {
                    state.last_task = Some(id);
                    state.push(RowKind::Note, text(event, "title"));
                }
            }
            "cmd" => {
                let ok = event["ok"].as_bool().unwrap_or(false);
                let mut line = text(event, "line");
                if let Some(error) = event["error"].as_str() {
                    line = format!("{line} ({error})");
                }
                state.push(RowKind::Step { ok }, line);
            }
            "error" => state.push(RowKind::Note, text(event, "message")),
            "level" => state.level = event["level"].as_f64().unwrap_or(0.0) as f32,
            "mode" => {
                state.input_mode = text(event, "mode");
                state.live = event["live"].as_bool().unwrap_or(state.live);
            }
            "confirm" => {
                state.confirm = Some(FreefallConfirm {
                    id: text(event, "id"),
                    summary: text(event, "summary"),
                });
            }
            "confirm_done" => {
                if state.confirm.as_ref().map(|c| c.id.as_str()) == event["id"].as_str() {
                    state.confirm = None;
                }
                if event["approved"].as_bool() != Some(true) {
                    state.push(RowKind::Note, "Not allowed, so it wasn't done.");
                }
            }
            "listening" => state.listening = event["on"].as_bool().unwrap_or(false),
            "muted" => state.muted = event["on"].as_bool().unwrap_or(false),
            _ => return,
        }
        cx.notify();
    }

    /// Sends one command to the running driver.
    fn freefall_send(&mut self, command: Value) {
        if let Some(driver) = self.freefall.driver.as_mut() {
            driver.send(&command);
        }
    }

    /// The panel menu's Live / Ask.
    pub(crate) fn set_freefall_live(&mut self, live: bool, cx: &mut gpui::Context<Self>) {
        if live && let Some(missing) = self.freefall.live_key_missing.clone() {
            if self.freefall.rows.last().map(|row| row.text.as_str()) != Some(missing.as_str()) {
                self.freefall.push(RowKind::Note, missing);
            }
            cx.notify();
            return;
        }
        self.freefall.live = live;
        self.freefall_send(json!({ "cmd": "live", "on": live }));
        cx.notify();
    }

    /// The panel menu's Dry run / Background / Drive.
    pub(crate) fn set_freefall_input_mode(&mut self, mode: &str, cx: &mut gpui::Context<Self>) {
        if mode == "drive" && !self.freefall.allow_drive {
            return;
        }
        self.freefall.input_mode = mode.to_string();
        self.freefall_send(json!({ "cmd": "mode", "mode": mode }));
        cx.notify();
    }

    pub(crate) fn set_freefall_talking(&mut self, down: bool, cx: &mut gpui::Context<Self>) {
        self.freefall.listening = down;
        self.freefall_send(json!({ "cmd": "talk", "down": down }));
        cx.notify();
    }

    pub(crate) fn set_freefall_muted(&mut self, muted: bool, cx: &mut gpui::Context<Self>) {
        self.freefall.muted = muted;
        self.freefall_send(json!({ "cmd": "mute", "on": muted }));
        cx.notify();
    }

    /// The panel's Stop: the current task stops; Freefall stays on.
    pub(crate) fn stop_freefall_task(&mut self, cx: &mut gpui::Context<Self>) {
        self.freefall_send(json!({ "cmd": "stop" }));
        cx.notify();
    }

    /// The panel's Allow / Don't allow on a step Freefall asked about.
    pub(crate) fn answer_freefall_confirm(&mut self, approved: bool, cx: &mut gpui::Context<Self>) {
        if let Some(confirm) = self.freefall.confirm.take() {
            self.freefall_send(json!({ "cmd": "confirm", "id": confirm.id, "approved": approved }));
            cx.notify();
        }
    }

    /// A task typed into the panel.
    pub(crate) fn send_freefall_text(&mut self, text: &str, cx: &mut gpui::Context<Self>) -> bool {
        if self.freefall.phase != FreefallPhase::On {
            return false;
        }
        self.freefall.push(RowKind::You, text);
        self.freefall_send(json!({ "cmd": "text", "text": text }));
        cx.notify();
        true
    }

    /// The panel, made the first time it shows; `None` while Freefall is off. Turned off in
    /// Settings while it runs, Freefall stops here.
    pub(crate) fn render_freefall_panel(
        &mut self,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) -> Option<gpui::AnyElement> {
        if !self.freefall.active() {
            return None;
        }
        if !freefall_on() {
            cx.defer_in(window, |app, _, cx| app.turn_freefall_off(cx));
            return None;
        }
        let panel = match &self.freefall.panel {
            Some(panel) => panel.clone(),
            None => {
                let app = cx.entity().downgrade();
                let panel = cx.new(|cx| panel::FreefallPanel::new(app, window, cx));
                self.freefall.panel = Some(panel.clone());
                panel
            }
        };
        panel.update(cx, |_, cx| cx.notify());
        Some(panel::panel_overlay(panel))
    }
}
