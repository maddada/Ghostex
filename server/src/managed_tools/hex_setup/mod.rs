//! Setting up dictation with Hex in one go: Hex itself, then its speech model, until Hex can
//! transcribe. One run per computer, followed by every client (`/api/managedTools`, tool `hex`):
//!
//! - `setup` starts it or carries on after a stop or a failure (`addParts` also lets it add the
//!   Linux system parts it named, through the computer's own password prompt);
//! - `setupState` reads it ([`view`]);
//! - `setupCancel` stops it and keeps what was downloaded;
//! - `setupForget` deletes what a stopped setup kept.
//!
//! CDXC:Dictate 2026-12-24 DECISION: The user approved one dialog that does everything (Q2459 "Build it"), started by pressing Install, with no Touch ID, Windows Hello or password prompt of Ghostex's own (Q2460 "Install is enough"): Ghostex downloads the maker's official file, checks it before anything runs, downloads the speech model and ends with the user talking. Supersedes the 2026-11-08 decision to run the website's install commands after a Touch ID prompt. Only a missing Linux system part asks for a password, and the system asks for it.
//!
//! CDXC:Dictate 2026-12-24 WHY: nothing this runs is taken from the network on trust: the app is checked by SHA-256 and by its maker's signature on each system, and the Linux install script is a reviewed copy compiled in (`install-linux.sh`), not one downloaded each time.
//! SEE-ALSO: apps/desktop/src/app/hex_setup.rs (the desktop dialog), apps/mobile/app/src/voice/hexSetup.ts (the phone's).

mod fetch;
mod linux;
mod mac;
mod model;
mod remove;
mod windows;

use std::path::Path;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use serde_json::{json, Value};

use super::hex::{self, Found};
use super::jobs::{Log, INSTALL_LOCK};
use super::platform::{self, Os};
use crate::paths::GxserverPaths;

pub(crate) use remove::{removable_bytes, remove};

/// How long an offline setup waits before it tries again by itself.
const OFFLINE_RETRY: Duration = Duration::from_secs(5);

/// Where a run is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Idle,
    /// Downloading Hex.
    App,
    /// Checking the download and putting it in place.
    Check,
    /// The system's package manager adds what Hex needs (Linux).
    Parts,
    /// Hex opens and downloads its speech model.
    Model,
    Ready,
    Failed,
    Stopped,
}

impl Phase {
    fn id(self) -> &'static str {
        match self {
            Phase::Idle => "idle",
            Phase::App => "app",
            Phase::Check => "check",
            Phase::Parts => "parts",
            Phase::Model => "model",
            Phase::Ready => "ready",
            Phase::Failed => "failed",
            Phase::Stopped => "stopped",
        }
    }

    fn running(self) -> bool {
        matches!(
            self,
            Phase::App | Phase::Check | Phase::Parts | Phase::Model
        )
    }
}

/// Why a setup can't go on: a code the dialogs draw, a sentence, and the exact reason for Details.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Failure {
    code: &'static str,
    message: String,
    detail: Option<String>,
    /// The packages a Linux computer lacks (`missingParts`).
    parts: Vec<String>,
    /// The command that adds them, when no password prompt can show on that computer.
    command: Option<String>,
}

/// What ends a step early.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Stop {
    Cancelled,
    Offline(String),
    Failed(Box<Failure>),
}

impl Stop {
    fn failed(code: &'static str, message: impl Into<String>) -> Self {
        Stop::Failed(Box::new(Failure {
            code,
            message: message.into(),
            ..Failure::default()
        }))
    }

    /// The download isn't what Hex's maker published; it is already deleted.
    fn unverified(detail: impl Into<String>) -> Self {
        Stop::failed(
            "unverified",
            "The file didn't match what Hex's maker published, so Ghostex deleted it. Nothing was installed.",
        )
        .detail(detail)
    }

    fn detail(mut self, detail: impl Into<String>) -> Self {
        if let Stop::Failed(failure) = &mut self {
            failure.detail = Some(detail.into());
        }
        self
    }

    /// One sentence, for the Tools and Updates lists, which have no dialog.
    fn sentence(&self) -> String {
        match self {
            Stop::Cancelled => "Hex's setup was stopped.".to_string(),
            Stop::Offline(_) => {
                "Hex couldn't be downloaded. Check the internet connection and try again."
                    .to_string()
            }
            Stop::Failed(failure) => match &failure.command {
                Some(command) => format!("{} Run this in a terminal: {command}", failure.message),
                None => failure.message.clone(),
            },
        }
    }
}

struct State {
    phase: Phase,
    /// The run's number: a run that was replaced writes nothing anymore.
    run: u64,
    cancel: bool,
    /// Offline, waiting for the network to come back.
    waiting: bool,
    app: (u64, u64),
    app_done: bool,
    model: (u64, u64),
    failure: Option<Failure>,
}

struct Shared {
    state: Mutex<State>,
    changed: Condvar,
}

fn shared() -> &'static Shared {
    static SHARED: OnceLock<Shared> = OnceLock::new();
    SHARED.get_or_init(|| Shared {
        state: Mutex::new(State {
            phase: Phase::Idle,
            run: 0,
            cancel: false,
            waiting: false,
            app: (0, 0),
            app_done: false,
            model: (0, 0),
            failure: None,
        }),
        changed: Condvar::new(),
    })
}

fn state() -> MutexGuard<'static, State> {
    shared()
        .state
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// One run's handle: what its steps report to and ask whether to go on.
#[derive(Clone)]
pub(crate) struct Run {
    /// `None` for the Tools and Updates lists' own install, which shows its log instead.
    number: Option<u64>,
    log: Log,
}

impl Run {
    fn update(&self, change: impl FnOnce(&mut State)) {
        let mut state = state();
        if self.number == Some(state.run) {
            change(&mut state);
        }
    }

    fn phase(&self, phase: Phase) {
        self.update(|state| {
            state.phase = phase;
            state.waiting = false;
        });
    }

    fn app_bytes(&self, have: u64, total: u64) {
        self.update(|state| {
            state.app = (have, total);
            state.waiting = false;
        });
    }

    fn model_bytes(&self, have: u64, total: u64) {
        self.update(|state| {
            state.model = (have.min(total), total);
            state.waiting = false;
        });
    }

    /// `Err(Cancelled)` once the user stopped this run.
    fn check(&self) -> Result<(), Stop> {
        let state = state();
        match self.number {
            Some(number) if number != state.run || state.cancel => Err(Stop::Cancelled),
            _ => Ok(()),
        }
    }

    /// Waits `duration`, or until the run is stopped or the user pressed Try again.
    fn pause(&self, duration: Duration) -> Result<(), Stop> {
        let state = state();
        if self.number.is_some() {
            let _ = shared().changed.wait_timeout(state, duration);
        } else {
            drop(state);
            std::thread::sleep(duration);
        }
        self.check()
    }
}

/// Starts the setup, or carries on after a stop or a failure; a waiting one tries again at once.
/// `language` is the one the user dictates in, `None` for Auto.
pub(crate) fn start(paths: &GxserverPaths, language: Option<String>, add_parts: bool) {
    let number = {
        let mut state = state();
        if state.phase.running() {
            // Continue, pressed before a cancelled step had ended: that run carries on.
            state.cancel = false;
            shared().changed.notify_all();
            return;
        }
        state.run += 1;
        state.phase = Phase::App;
        state.cancel = false;
        state.waiting = false;
        // The view counts what is saved; a refused download left nothing.
        state.app.0 = 0;
        state.failure = None;
        state.run
    };
    let run = Run {
        number: Some(number),
        log: Log::new(|_| {}),
    };
    let home = paths.home_dir.clone();
    let work = move || {
        let mut add_parts = add_parts;
        let result = loop {
            match attempt(&home, language.as_deref(), add_parts, &run) {
                Err(Stop::Offline(_)) => {
                    run.update(|state| state.waiting = true);
                    if let Err(stop) = run.pause(OFFLINE_RETRY) {
                        break Err(stop);
                    }
                    add_parts = false;
                }
                result => break result,
            }
        };
        run.update(|state| {
            state.waiting = false;
            match result {
                Ok(()) => state.phase = Phase::Ready,
                Err(Stop::Failed(failure)) => {
                    state.phase = Phase::Failed;
                    state.failure = Some(*failure);
                }
                Err(_) => state.phase = Phase::Stopped,
            }
        });
        super::tools::forget_latest(super::tools::ToolId::Hex);
    };
    tokio::task::spawn_blocking(work);
}

/// Everything from nothing to a Hex that can transcribe. Each step looks at what is already there,
/// so a retry goes on where the last one ended.
fn attempt(home: &Path, language: Option<&str>, add_parts: bool, run: &Run) -> Result<(), Stop> {
    let app_there = matches!(hex::find(home), Some(Found::Current { .. }));
    if !app_there {
        install_app(home, add_parts, run)?;
        remove::mark_installed_by_setup();
        // Before Hex first opens, so its Dock icon and microphone never show up by themselves.
        model::quiet_first_start(home);
    }
    run.update(|state| state.app_done = true);
    run.check()?;
    run.phase(Phase::Model);
    model::prepare(home, language, run)
}

/// Downloads, checks and installs the newest Hex. The Tools and Updates lists use it too, for an
/// install and an update alike.
fn install_app(home: &Path, add_parts: bool, run: &Run) -> Result<(), Stop> {
    hex::supported().map_err(|reason| Stop::failed("unsupported", reason))?;
    run.phase(Phase::App);
    let manifest = fetch::manifest()?;
    match platform::os() {
        Os::Mac => mac::install(&manifest, home, run),
        Os::Linux => linux::install(&manifest, home, add_parts, run),
        Os::Windows => windows::install(&manifest, run),
    }
}

/// The Tools and Updates lists' Install and Update.
pub(crate) fn install_from_list(home: &Path, log: &Log) -> Result<(), String> {
    if state().phase.running() {
        return Err("Hex is already being set up. Wait for it to finish.".to_string());
    }
    let run = Run {
        number: None,
        log: log.clone(),
    };
    log.line("Downloading Hex from its maker (anoma.ly).");
    let fresh = hex::find(home).is_none();
    install_app(home, true, &run).map_err(|stop| {
        if let Stop::Failed(failure) = &stop {
            if let Some(detail) = &failure.detail {
                log.line(detail);
            }
        }
        stop.sentence()
    })?;
    if fresh {
        remove::mark_installed_by_setup();
        model::quiet_first_start(home);
    }
    log.line("Hex is installed.");
    Ok(())
}

/// Runs `work` while no other tool installs (they share folders and package managers).
fn alone<T>(work: impl FnOnce() -> T) -> T {
    let _turn = INSTALL_LOCK.blocking_lock();
    work()
}

/// `log`, and a copy of everything written to it.
fn recording_log(log: &Log) -> (Log, Arc<Mutex<String>>) {
    let said = Arc::new(Mutex::new(String::new()));
    let (heard, job_log) = (said.clone(), log.clone());
    let log = Log::new(move |chunk| {
        if let Ok(mut said) = heard.lock() {
            said.push_str(&chunk);
        }
        job_log.chunk(chunk);
    });
    (log, said)
}

/// The last lines a program printed, as one sentence.
fn last_words(said: &str) -> String {
    let lines: Vec<&str> = said
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    lines[lines.len().saturating_sub(3)..].join(" ")
}

/// Stops the setup; what it downloaded stays for the next one.
pub(crate) fn cancel() {
    let mut state = state();
    if state.phase.running() {
        state.cancel = true;
        shared().changed.notify_all();
    }
}

/// Deletes what a stopped setup kept: the unfinished download, and a Hex this setup installed that
/// never got its speech model.
pub(crate) fn forget(home: &Path) -> Result<(), String> {
    if state().phase.running() {
        return Err("Hex is still being set up. Press Cancel first.".to_string());
    }
    let unfinished = remove::installed_by_setup() && !model::ready(home, None);
    for entry in std::fs::read_dir(fetch::saved_dir())
        .into_iter()
        .flatten()
        .flatten()
    {
        if entry.path().extension().is_some_and(|ext| ext == "part") {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    if unfinished {
        remove(home, &Log::new(|_| {}))?;
    }
    start_over();
    Ok(())
}

/// Nothing is installed or saved anymore: the next setup starts from its first step.
fn start_over() {
    let mut state = state();
    if state.phase.running() {
        return;
    }
    state.phase = Phase::Idle;
    state.app = (0, 0);
    state.app_done = false;
    state.model = (0, 0);
    state.failure = None;
}

/// About how large Hex's download is here, until the manifest says it exactly (3.9.1's sizes).
fn app_size() -> u64 {
    match (platform::os(), platform::arch()) {
        (Os::Mac, _) => 48_921_132,
        (Os::Windows, Some(platform::Arch::Arm64)) => 30_681_496,
        (Os::Windows, _) => 35_015_840,
        (Os::Linux, Some(platform::Arch::Arm64)) => 132_674_376,
        (Os::Linux, _) => 151_335_264,
    }
}

/// How far a running setup is, 0 to 99; `None` while none runs.
pub(crate) fn percent() -> Option<u8> {
    let state = state();
    if !state.phase.running() {
        return None;
    }
    let app_total = if state.app.1 > 0 {
        state.app.1
    } else {
        app_size()
    };
    let app = if state.app_done {
        app_total
    } else {
        state.app.0
    };
    let model_total = if state.model.1 > 0 {
        state.model.1
    } else {
        model::size_for(None)
    };
    let share = (app + state.model.0) * 100 / (app_total + model_total).max(1);
    Some(share.min(99) as u8)
}

/// What the dialogs draw.
pub(crate) fn view(home: &Path, language: Option<&str>) -> Value {
    let unsupported = hex::supported().err();
    let found = hex::find(home);
    let installed = matches!(found, Some(Found::Current { .. }));
    let ready = installed && model::ready(home, None);
    let saved = fetch::saved_bytes();
    // Hex was removed outside Ghostex after a setup had finished.
    if !installed && state().phase == Phase::Ready {
        start_over();
    }
    let state = state();
    let running = state.phase.running();
    let app_total = if state.app.1 > 0 {
        state.app.1
    } else {
        app_size()
    };
    let app_done = installed && (state.app_done || !running);
    let app_have = if app_done {
        app_total
    } else {
        state.app.0.max(saved)
    };
    let model_total = if state.model.1 > 0 {
        state.model.1
    } else {
        model::size_for(language)
    };
    let model_have = if ready { model_total } else { state.model.0 };
    let step = |done: bool, active: bool| {
        if done {
            "done"
        } else if active {
            "running"
        } else {
            "waiting"
        }
    };
    json!({
        "phase": state.phase.id(),
        "running": running,
        "waitingForNetwork": state.waiting,
        "supported": unsupported.is_none(),
        "unsupportedReason": unsupported,
        "installed": installed,
        "ready": ready,
        // `setupForget` has something to delete.
        "saved": !running && !ready && (saved > 0 || (installed && remove::installed_by_setup())),
        "app": {
            "state": step(app_done || state.phase == Phase::Check, state.phase == Phase::App),
            "bytes": app_have,
            "totalBytes": app_total,
        },
        "check": {
            "state": step(app_done, matches!(state.phase, Phase::Check | Phase::Parts)),
        },
        "model": {
            "state": step(ready, state.phase == Phase::Model),
            "bytes": model_have,
            "totalBytes": model_total,
        },
        "failure": state.failure.as_ref().map(|failure| json!({
            "code": failure.code,
            "message": failure.message,
            "detail": failure.detail,
            "parts": failure.parts,
            "command": failure.command,
        })),
    })
}
