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

mod cua_driver;
mod driver;
pub(crate) mod panel;

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use crate::app::mac_permissions::WalkFrom;
use futures::StreamExt as _;
use ghostex_gx_core::FreefallCommandOp;
use ghostex_gx_protocol::freefall::{
    FreefallConfirm as WireConfirm, FreefallDesktopReport, FreefallDesktopState,
    FreefallError as WireError, FreefallRow as WireRow,
};
use ghostex_gx_protocol::mac_permissions::MacPermissionId;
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
/// Maximum remote text instructions queued while Freefall finishes starting.
const MAX_PENDING_REMOTE_TEXT: usize = 10;
/// How often the words of a sentence still being spoken are published.
const PARTIAL_PUBLISH_EVERY: Duration = Duration::from_millis(250);
/// The longest a remote client's hold to talk keeps the microphone open.
const REMOTE_TALK_LIMIT: Duration = Duration::from_secs(60);

fn next_desktop_instance_id() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    format!("desktop-{}-{n}", std::process::id())
}

/// Human-readable status shared by the desktop panel header and remote state snapshots.
pub(super) fn status_text_for(
    phase: &FreefallPhase,
    label: Option<&str>,
    live: bool,
    muted: bool,
    listening: bool,
) -> String {
    match phase {
        FreefallPhase::Off => String::new(),
        FreefallPhase::Checking | FreefallPhase::Starting => "Starting".to_string(),
        FreefallPhase::NeedsInstall { .. } => "Not installed".to_string(),
        FreefallPhase::Installing { .. } => "Installing".to_string(),
        FreefallPhase::Failed { .. } => "Stopped".to_string(),
        FreefallPhase::On => match label {
            // In Ask the helper's idle "Listening" only means it waits for a request.
            Some("Listening") if !live && !listening => "Ready".to_string(),
            Some(label) if !label.is_empty() && label != "Idle" => label.to_string(),
            _ if live && muted => "Muted".to_string(),
            _ if live => "Listening".to_string(),
            _ if listening => "Listening".to_string(),
            _ => "Ready".to_string(),
        },
    }
}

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

/// A step Freefall asks about before it does it (a send, a delete, a purchase). The desktop panel
/// (on a Mac, Freefall's own overlay) and remote clients can answer it.
#[derive(Clone, Debug)]
pub(crate) struct FreefallConfirm {
    pub(crate) id: String,
    pub(crate) summary: String,
}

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
    /// Redraws the panel when the Cua driver notice changes (cua_driver.rs).
    cua_driver_shared: Option<gpui::Subscription>,
    /// Why Live can't start (its model's provider has no key), from gxserver.
    live_key_missing: Option<String>,
    /// The task last shown, so the repeated updates of one task add one line.
    last_task: Option<String>,
    driver: Option<Driver>,
    /// Counts each turn on, so events of an earlier run are dropped.
    generation: u64,
    pub(crate) panel: Option<Entity<panel::FreefallPanel>>,
    /// Unique identifier for this window's Freefall controller, paired with `report_seq` so
    /// gxserver orders remote state snapshots cleanly.
    desktop_instance_id: String,
    report_seq: u64,
    report_in_flight: bool,
    report_pending: Option<Value>,
    /// Optional Live/Ask override requested by a remote `start` or `sendText` command.
    start_live_override: Option<bool>,
    /// Optional input-mode override requested by a remote `start` command.
    input_mode_override: Option<String>,
    /// Remote text instructions queued while Freefall finishes starting.
    pending_remote_text: Vec<String>,
    /// Counts the talk button's presses, so a remote press nobody let go of ends only itself.
    talk_press: u64,
    /// When the words of a sentence still being spoken were last published.
    partial_published_at: Option<Instant>,
}

impl Default for Freefall {
    fn default() -> Self {
        Self {
            phase: FreefallPhase::default(),
            live: false,
            muted: false,
            listening: false,
            input_mode: String::new(),
            allow_drive: false,
            background_available: false,
            label: None,
            rows: Vec::new(),
            partial: None,
            missing_permissions: Vec::new(),
            level: 0.0,
            confirm: None,
            cua_driver_shared: None,
            live_key_missing: None,
            last_task: None,
            driver: None,
            generation: 0,
            panel: None,
            desktop_instance_id: next_desktop_instance_id(),
            report_seq: 0,
            report_in_flight: false,
            report_pending: None,
            start_live_override: None,
            input_mode_override: None,
            pending_remote_text: Vec::new(),
            talk_press: 0,
            partial_published_at: None,
        }
    }
}

impl Freefall {
    pub(crate) fn active(&self) -> bool {
        self.phase != FreefallPhase::Off
    }

    /// It is on, and macOS still refused something when its helper started.
    pub(crate) fn waits_for_macos(&self) -> bool {
        self.phase == FreefallPhase::On && !self.missing_permissions.is_empty()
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

    /// The remote text still waiting for the start won't be sent: one line says so, as the phone
    /// has already emptied its field.
    fn drop_pending_remote_text(&mut self) {
        let unsent = std::mem::take(&mut self.pending_remote_text);
        if !unsent.is_empty() {
            self.push(RowKind::Note, format!("Not sent: {}", unsent.join(" / ")));
        }
    }

    fn wire_row(row: &FreefallRow) -> WireRow {
        let (kind, ok) = match row.kind {
            RowKind::You => ("you", None),
            RowKind::Freefall => ("freefall", None),
            RowKind::Step { ok } => ("step", Some(ok)),
            RowKind::Note => ("note", None),
        };
        WireRow {
            kind: kind.to_string(),
            text: row.text.clone(),
            ok,
        }
    }

    fn remote_snapshot(&self) -> Value {
        let (phase, error, install_version, install_step) = match &self.phase {
            FreefallPhase::Off => ("off", None, None, None),
            FreefallPhase::Checking => ("checking", None, None, None),
            FreefallPhase::NeedsInstall { version } => {
                ("needsInstall", None, Some(version.clone()), None)
            }
            FreefallPhase::Installing { step } => ("installing", None, None, Some(step.clone())),
            FreefallPhase::Starting => ("starting", None, None, None),
            FreefallPhase::On => ("on", None, None, None),
            FreefallPhase::Failed { message, lines } => (
                "failed",
                Some(WireError {
                    message: message.clone(),
                    lines: lines.clone(),
                }),
                None,
                None,
            ),
        };
        let report = FreefallDesktopReport {
            desktop_instance_id: Some(self.desktop_instance_id.clone()),
            desktop_seq: self.report_seq,
            state: FreefallDesktopState {
                phase: phase.to_string(),
                status_text: status_text_for(
                    &self.phase,
                    self.label.as_deref(),
                    self.live,
                    self.muted,
                    self.listening,
                ),
                live: self.live,
                muted: self.muted,
                listening: self.listening,
                input_mode: self.input_mode.clone(),
                allow_drive: self.allow_drive,
                background_available: self.background_available,
                live_key_missing: self.live_key_missing.clone(),
                label: self.label.clone(),
                missing_permissions: self
                    .missing_permissions
                    .iter()
                    .map(|p| (*p).to_string())
                    .collect(),
                rows: self.rows.iter().map(Self::wire_row).collect(),
                partial: self.partial.as_ref().map(Self::wire_row),
                confirm: self.confirm.as_ref().map(|c| WireConfirm {
                    id: c.id.clone(),
                    summary: c.summary.clone(),
                }),
                error,
                install_version,
                install_step,
            },
        };
        serde_json::to_value(report).unwrap_or(Value::Null)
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
    /// Publishes the latest live Freefall state to gxserver so remote clients watching
    /// `freefallStateChanged` stay in sync. Coalesces rapid updates onto one ordered request loop.
    fn publish_freefall_remote_state(&mut self, cx: &mut gpui::Context<Self>) {
        self.freefall.report_seq = self.freefall.report_seq.saturating_add(1);
        let mut params = client_params();
        if let Some(obj) = params.as_object_mut() {
            obj.insert("state".into(), self.freefall.remote_snapshot());
        }
        self.freefall.report_pending = Some(params);
        if self.freefall.report_in_flight {
            return;
        }
        self.freefall.report_in_flight = true;
        let background = cx.background_executor().clone();
        cx.spawn(async move |app, cx| {
            loop {
                let next = app
                    .update(cx, |app, _| app.freefall.report_pending.take())
                    .ok()
                    .flatten();
                let Some(params) = next else {
                    let _ = app.update(cx, |app, _| {
                        app.freefall.report_in_flight = false;
                    });
                    break;
                };
                let _ = background
                    .spawn(async move {
                        gpui_gxserver_rpc_result("/api/reportFreefallState", &params, READ_TIMEOUT)
                    })
                    .await;
            }
        })
        .detach();
    }

    /// The rail's Freefall button: turns Freefall on, or off when it is on.
    pub(crate) fn toggle_freefall(&mut self, cx: &mut gpui::Context<Self>) {
        if self.freefall.active() {
            self.turn_freefall_off(cx);
        } else {
            self.turn_freefall_on(cx);
        }
    }

    pub(crate) fn turn_freefall_on(&mut self, cx: &mut gpui::Context<Self>) {
        self.turn_freefall_on_with_options(None, None, cx);
    }

    fn turn_freefall_on_with_options(
        &mut self,
        start_live_override: Option<bool>,
        input_mode_override: Option<String>,
        cx: &mut gpui::Context<Self>,
    ) {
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
        self.freefall.start_live_override = start_live_override;
        self.freefall.input_mode_override = input_mode_override;
        self.freefall.pending_remote_text.clear();
        self.publish_freefall_remote_state(cx);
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
        self.freefall.partial = None;
        self.freefall.label = None;
        self.freefall.level = 0.0;
        self.freefall.panel = None;
        self.freefall.start_live_override = None;
        self.freefall.input_mode_override = None;
        self.freefall.pending_remote_text.clear();
        self.publish_freefall_remote_state(cx);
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
                self.publish_freefall_remote_state(cx);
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
                self.freefall.drop_pending_remote_text();
                self.freefall.phase = FreefallPhase::NeedsInstall {
                    version: text(install, "version"),
                };
                self.publish_freefall_remote_state(cx);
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
        self.publish_freefall_remote_state(cx);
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

    /// The panel's Allow, on a Mac: what macOS still refuses Freefall.
    pub(crate) fn allow_freefall_on_mac(&mut self, cx: &mut gpui::Context<Self>) {
        let missing = &self.freefall.missing_permissions;
        let mut ids = Vec::new();
        if missing.iter().any(|name| *name != "Microphone") {
            ids.push(MacPermissionId::Freefall);
        }
        if missing.contains(&"Microphone") {
            ids.push(MacPermissionId::Microphone);
        }
        self.allow_mac_permissions(ids, WalkFrom::Notice(MacPermissionId::Freefall), cx);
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
        self.freefall.partial = None;
        self.freefall.start_live_override = None;
        self.freefall.input_mode_override = None;
        self.freefall.drop_pending_remote_text();
        self.publish_freefall_remote_state(cx);
        cx.notify();
    }

    fn start_freefall(&mut self, generation: u64, cx: &mut gpui::Context<Self>) {
        self.freefall.phase = FreefallPhase::Starting;
        self.publish_freefall_remote_state(cx);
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
                    let allow_drive = started["allowDrive"].as_bool().unwrap_or(false);
                    let target_app = started["targetApp"].as_str().map(str::to_string);
                    let bg_available = background_available(target_app.is_some());
                    let default_input_mode = text(&started, "inputMode");
                    let input_mode = match app.freefall.input_mode_override.take().as_deref() {
                        Some("dry-run") => "dry-run".to_string(),
                        Some("drive") if allow_drive => "drive".to_string(),
                        Some("background") if bg_available => "background".to_string(),
                        _ => default_input_mode,
                    };
                    let live_requested = match app.freefall.start_live_override.take() {
                        Some(live) => live,
                        None => started["startIn"].as_str() != Some("ask"),
                    };
                    let launch = DriverLaunch {
                        path,
                        brain_url: text(&started, "brainUrl"),
                        input_mode,
                        allow_drive,
                        target_app,
                        live_model: text(&started, "liveModel"),
                        owner_token: text(&started, "ownerToken"),
                        start_live: live_requested && started["liveKeyMissing"].is_null(),
                    };
                    app.freefall.live_key_missing =
                        started["liveKeyMissing"].as_str().map(str::to_string);
                    if live_requested && let Some(missing) = app.freefall.live_key_missing.clone() {
                        app.freefall.push(RowKind::Note, missing);
                    }
                    app.freefall.live = launch.start_live;
                    app.freefall.muted = false;
                    app.freefall.input_mode = launch.input_mode.clone();
                    app.freefall.allow_drive = launch.allow_drive;
                    app.freefall.background_available = bg_available;
                    match Driver::spawn(&launch) {
                        Ok((driver, receiver)) => {
                            app.freefall.driver = Some(driver);
                            app.publish_freefall_remote_state(cx);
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
        let mut connected_now = false;
        let state = &mut self.freefall;
        match event["ev"].as_str().unwrap_or_default() {
            "status" => match event["state"].as_str() {
                Some("connected") => {
                    state.phase = FreefallPhase::On;
                    connected_now = true;
                }
                Some("disconnected") if state.phase == FreefallPhase::On => {
                    let message =
                        format!("Freefall lost its connection ({}).", text(event, "reason"));
                    self.freefall_failed(message, Vec::new(), cx);
                    return;
                }
                _ => return,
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
                    // Every publish sends the whole state to each client: words still being
                    // spoken go out a few times a second.
                    if state
                        .partial_published_at
                        .is_some_and(|at| at.elapsed() < PARTIAL_PUBLISH_EVERY)
                    {
                        cx.notify();
                        return;
                    }
                    state.partial_published_at = Some(Instant::now());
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
            "level" => {
                state.level = event["level"].as_f64().unwrap_or(0.0) as f32;
                cx.notify();
                return;
            }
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
        if connected_now {
            self.check_cua_driver(cx);
            // A Start sent again while it was starting, after the start read the first one.
            if let Some(mode) = self.freefall.input_mode_override.take()
                && mode != self.freefall.input_mode
                && (mode != "background" || self.freefall.background_available)
            {
                self.set_freefall_input_mode(&mode, cx);
            }
            if let Some(live) = self.freefall.start_live_override.take()
                && live != self.freefall.live
            {
                self.set_freefall_live(live, cx);
            }
            let queued = std::mem::take(&mut self.freefall.pending_remote_text);
            for line in queued {
                let _ = self.send_freefall_text(&line, cx);
            }
        }
        self.publish_freefall_remote_state(cx);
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
            self.publish_freefall_remote_state(cx);
            cx.notify();
            return;
        }
        self.freefall.live = live;
        self.freefall_send(json!({ "cmd": "live", "on": live }));
        self.publish_freefall_remote_state(cx);
        cx.notify();
    }

    /// The panel menu's Dry run / Background / Drive.
    pub(crate) fn set_freefall_input_mode(&mut self, mode: &str, cx: &mut gpui::Context<Self>) {
        if mode == "drive" && !self.freefall.allow_drive {
            return;
        }
        self.freefall.input_mode = mode.to_string();
        self.freefall_send(json!({ "cmd": "mode", "mode": mode }));
        self.publish_freefall_remote_state(cx);
        cx.notify();
    }

    pub(crate) fn set_freefall_talking(&mut self, down: bool, cx: &mut gpui::Context<Self>) {
        self.freefall.listening = down;
        self.freefall.talk_press = self.freefall.talk_press.wrapping_add(1);
        self.freefall_send(json!({ "cmd": "talk", "down": down }));
        self.publish_freefall_remote_state(cx);
        cx.notify();
    }

    pub(crate) fn set_freefall_muted(&mut self, muted: bool, cx: &mut gpui::Context<Self>) {
        self.freefall.muted = muted;
        self.freefall_send(json!({ "cmd": "mute", "on": muted }));
        self.publish_freefall_remote_state(cx);
        cx.notify();
    }

    /// The panel's Stop: the current task stops; Freefall stays on.
    pub(crate) fn stop_freefall_task(&mut self, cx: &mut gpui::Context<Self>) {
        self.freefall_send(json!({ "cmd": "stop" }));
        self.publish_freefall_remote_state(cx);
        cx.notify();
    }

    /// The panel's Allow / Don't allow on a step Freefall asked about.
    pub(crate) fn answer_freefall_confirm(&mut self, approved: bool, cx: &mut gpui::Context<Self>) {
        if let Some(confirm) = self.freefall.confirm.take() {
            self.freefall_send(json!({ "cmd": "confirm", "id": confirm.id, "approved": approved }));
            self.publish_freefall_remote_state(cx);
            cx.notify();
        }
    }

    /// A task typed into the panel or sent remotely.
    pub(crate) fn send_freefall_text(&mut self, text: &str, cx: &mut gpui::Context<Self>) -> bool {
        if self.freefall.phase != FreefallPhase::On {
            return false;
        }
        self.freefall.push(RowKind::You, text);
        self.freefall_send(json!({ "cmd": "text", "text": text }));
        self.publish_freefall_remote_state(cx);
        cx.notify();
        true
    }

    /// Answers gxserver's internal `freefallCommand` renderer command (`/api/freefallCommand`).
    /// If Freefall is active in another open workspace window, routes to that window directly.
    pub(crate) fn answer_freefall_renderer_command(
        &mut self,
        op: FreefallCommandOp,
        cx: &mut gpui::Context<Self>,
    ) -> Value {
        if !self.freefall.active() {
            for other in crate::app::workspace_windows::other_workspace_window_apps(cx.entity_id())
            {
                if other.read(cx).freefall.active() {
                    return other.update(cx, |app, cx| app.perform_freefall_remote_command(op, cx));
                }
            }
        }
        self.perform_freefall_remote_command(op, cx)
    }

    fn freefall_remote_accepted(&self) -> Value {
        json!({
            "ok": true,
            "accepted": true,
            "state": self.freefall.remote_snapshot(),
        })
    }

    fn freefall_remote_refused(&self, code: &'static str, message: impl Into<String>) -> Value {
        json!({
            "ok": true,
            "accepted": false,
            "code": code,
            "message": message.into(),
            "state": self.freefall.remote_snapshot(),
        })
    }

    fn perform_freefall_remote_command(
        &mut self,
        op: FreefallCommandOp,
        cx: &mut gpui::Context<Self>,
    ) -> Value {
        match op {
            FreefallCommandOp::Status => self.freefall_remote_accepted(),
            FreefallCommandOp::Start {
                start_in,
                input_mode,
            } => {
                if !freefall_on() {
                    return self.freefall_remote_refused(
                        "turnedOff",
                        "Freefall is turned off in Settings > Extensions.",
                    );
                }
                match self.freefall.phase {
                    FreefallPhase::On => {
                        if start_in.as_deref() == Some("live")
                            && let Some(missing) = self.freefall.live_key_missing.clone()
                        {
                            return self.freefall_remote_refused("missingKey", missing);
                        }
                        if let Some(mode) = input_mode.as_deref() {
                            if mode == "drive" && !self.freefall.allow_drive {
                                return self.freefall_remote_refused(
                                    "driveNotAllowed",
                                    "Drive mode isn't enabled. Allow it in Settings > Extensions > Freefall on this computer.",
                                );
                            }
                            if mode == "background" && !self.freefall.background_available {
                                return self.freefall_remote_refused(
                                    "invalidParams",
                                    "Background mode isn't available with this computer's current Freefall settings.",
                                );
                            }
                        }
                        if let Some(start_in) = start_in.as_deref() {
                            self.set_freefall_live(start_in == "live", cx);
                        }
                        if let Some(mode) = input_mode.as_deref() {
                            self.set_freefall_input_mode(mode, cx);
                        }
                        self.freefall_remote_accepted()
                    }
                    FreefallPhase::Checking | FreefallPhase::Starting => {
                        if let Some(start_in) = start_in.as_deref() {
                            self.freefall.start_live_override = Some(start_in == "live");
                        }
                        if let Some(mode) = input_mode {
                            self.freefall.input_mode_override = Some(mode);
                        }
                        self.freefall_remote_accepted()
                    }
                    FreefallPhase::Installing { .. } => self.freefall_remote_accepted(),
                    FreefallPhase::Off
                    | FreefallPhase::NeedsInstall { .. }
                    | FreefallPhase::Failed { .. } => {
                        let start_live = start_in.as_deref().map(|value| value == "live");
                        self.turn_freefall_on_with_options(start_live, input_mode, cx);
                        self.freefall_remote_accepted()
                    }
                }
            }
            FreefallCommandOp::TurnOff => {
                self.turn_freefall_off(cx);
                self.freefall_remote_accepted()
            }
            FreefallCommandOp::Stop => {
                if self.freefall.phase != FreefallPhase::On {
                    return self.freefall_remote_refused(
                        "notRunning",
                        "Freefall isn't running right now.",
                    );
                }
                self.stop_freefall_task(cx);
                self.freefall_remote_accepted()
            }
            FreefallCommandOp::SendText {
                text,
                auto_start,
                start_in,
            } => {
                if !freefall_on() {
                    return self.freefall_remote_refused(
                        "turnedOff",
                        "Freefall is turned off in Settings > Extensions.",
                    );
                }
                match self.freefall.phase {
                    FreefallPhase::On => {
                        self.send_freefall_text(&text, cx);
                        self.freefall_remote_accepted()
                    }
                    FreefallPhase::Checking | FreefallPhase::Starting => {
                        if self.freefall.pending_remote_text.len() >= MAX_PENDING_REMOTE_TEXT {
                            return self.freefall_remote_refused(
                                "notRunning",
                                "Freefall is still starting. Try again in a moment.",
                            );
                        }
                        self.freefall.pending_remote_text.push(text);
                        self.freefall_remote_accepted()
                    }
                    FreefallPhase::NeedsInstall { .. } => self.freefall_remote_refused(
                        "notInstalled",
                        "Freefall isn't installed yet. Install it in Settings > Extensions > Freefall.",
                    ),
                    FreefallPhase::Installing { .. } => self.freefall_remote_refused(
                        "notInstalled",
                        "Freefall is still installing. Try again once it finishes.",
                    ),
                    FreefallPhase::Off | FreefallPhase::Failed { .. } => {
                        if !auto_start {
                            return self.freefall_remote_refused(
                                "notRunning",
                                "Freefall isn't running. Turn it on first.",
                            );
                        }
                        // Default remote text auto-starts to Ask mode so sending text from a phone
                        // does not unexpectedly open the computer's room microphone in Live mode.
                        let start_live = Some(start_in.as_deref() == Some("live"));
                        self.turn_freefall_on_with_options(start_live, None, cx);
                        self.freefall.pending_remote_text.push(text);
                        self.freefall_remote_accepted()
                    }
                }
            }
            FreefallCommandOp::SetLive { live } => {
                if self.freefall.phase != FreefallPhase::On {
                    return self.freefall_remote_refused(
                        "notRunning",
                        "Freefall isn't running right now.",
                    );
                }
                if live && let Some(missing) = self.freefall.live_key_missing.clone() {
                    return self.freefall_remote_refused("missingKey", missing);
                }
                self.set_freefall_live(live, cx);
                self.freefall_remote_accepted()
            }
            FreefallCommandOp::SetInputMode { input_mode } => {
                if self.freefall.phase != FreefallPhase::On {
                    return self.freefall_remote_refused(
                        "notRunning",
                        "Freefall isn't running right now.",
                    );
                }
                if input_mode == "drive" && !self.freefall.allow_drive {
                    return self.freefall_remote_refused(
                        "driveNotAllowed",
                        "Drive mode isn't enabled. Allow it in Settings > Extensions > Freefall on this computer.",
                    );
                }
                if input_mode == "background" && !self.freefall.background_available {
                    return self.freefall_remote_refused(
                        "invalidParams",
                        "Background mode isn't available with this computer's current Freefall settings.",
                    );
                }
                self.set_freefall_input_mode(&input_mode, cx);
                self.freefall_remote_accepted()
            }
            FreefallCommandOp::SetMuted { muted } => {
                if self.freefall.phase != FreefallPhase::On {
                    return self.freefall_remote_refused(
                        "notRunning",
                        "Freefall isn't running right now.",
                    );
                }
                self.set_freefall_muted(muted, cx);
                self.freefall_remote_accepted()
            }
            FreefallCommandOp::SetTalking { down } => {
                if self.freefall.phase != FreefallPhase::On {
                    return self.freefall_remote_refused(
                        "notRunning",
                        "Freefall isn't running right now.",
                    );
                }
                if self.freefall.live {
                    return self.freefall_remote_refused(
                        "invalidParams",
                        "Hold to talk is only used in Ask mode.",
                    );
                }
                self.set_freefall_talking(down, cx);
                if down {
                    // A client that went away never lets go: the microphone closes by itself.
                    let press = self.freefall.talk_press;
                    cx.spawn(async move |app, cx| {
                        cx.background_executor().timer(REMOTE_TALK_LIMIT).await;
                        let _ = app.update(cx, |app, cx| {
                            if app.freefall.talk_press == press && app.freefall.listening {
                                app.set_freefall_talking(false, cx);
                            }
                        });
                    })
                    .detach();
                }
                self.freefall_remote_accepted()
            }
            FreefallCommandOp::AnswerConfirm { id, approved } => {
                if self.freefall.phase != FreefallPhase::On {
                    return self.freefall_remote_refused(
                        "confirmExpired",
                        "That confirmation is no longer waiting.",
                    );
                }
                match &self.freefall.confirm {
                    None => self.freefall_remote_refused(
                        "confirmExpired",
                        "That confirmation is no longer waiting.",
                    ),
                    Some(current) if current.id != id => self.freefall_remote_refused(
                        "confirmMismatch",
                        "A different confirmation is waiting now.",
                    ),
                    Some(_) => {
                        self.answer_freefall_confirm(approved, cx);
                        self.freefall_remote_accepted()
                    }
                }
            }
            FreefallCommandOp::Install => {
                if !freefall_on() {
                    return self.freefall_remote_refused(
                        "turnedOff",
                        "Freefall is turned off in Settings > Extensions.",
                    );
                }
                match self.freefall.phase {
                    FreefallPhase::Off | FreefallPhase::Failed { .. } => {
                        self.freefall.generation += 1;
                        self.install_freefall(cx);
                    }
                    FreefallPhase::NeedsInstall { .. } => {
                        self.install_freefall(cx);
                    }
                    _ => {}
                }
                self.freefall_remote_accepted()
            }
            FreefallCommandOp::Retry => {
                if !freefall_on() {
                    return self.freefall_remote_refused(
                        "turnedOff",
                        "Freefall is turned off in Settings > Extensions.",
                    );
                }
                self.retry_freefall(cx);
                self.freefall_remote_accepted()
            }
        }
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
