//! Hex's speech model: Hex is opened with no window and downloads the model itself (its own
//! checksum check, and it carries on after a stop). Ghostex asks its command line how far it is.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::{Run, Stop};
use crate::managed_tools::{
    download::Scratch,
    hex::{self, Found},
    platform::{self, Os},
    run as command,
};
use crate::voice_agent::speech::hex as local_api;

const ENGLISH: (&str, u64) = ("parakeet_unified_en", 731_357_568);
const EUROPEAN: (&str, u64) = ("parakeet_v3", 739_000_000);
/// Languages Parakeet v3 transcribes besides English.
const EUROPEAN_LANGUAGES: [&str; 24] = [
    "bg", "cs", "da", "de", "el", "es", "et", "fi", "fr", "hr", "hu", "it", "lt", "lv", "mt", "nl",
    "pl", "pt", "ro", "ru", "sk", "sl", "sv", "uk",
];

const COMMAND_TIMEOUT: Duration = Duration::from_secs(30);
const OPEN_TIMEOUT: Duration = Duration::from_secs(45);
const POLL: Duration = Duration::from_millis(500);
/// A download that doesn't grow for this long means the network is gone, whatever Hex says.
const STALLED: Duration = Duration::from_secs(40);

/// The model for the language the user dictates in: English unless they picked another one the
/// European model knows. Auto stays with English; Hex's own settings have the rest.
fn model_for(language: Option<&str>) -> (&'static str, u64) {
    match language {
        Some(code) if EUROPEAN_LANGUAGES.contains(&code) => EUROPEAN,
        _ => ENGLISH,
    }
}

pub(super) fn size_for(language: Option<&str>) -> u64 {
    model_for(language).1
}

/// Hex's command line, with the environment a graphical program needs and none of a session's own.
fn cli(home: &Path) -> Option<Command> {
    let Some(Found::Current { path, .. }) = hex::find(home) else {
        return None;
    };
    let program: PathBuf = match platform::os() {
        Os::Mac => {
            let contents = path.join("Contents");
            let name = hex::plist_value(&contents.join("Info.plist"), "CFBundleExecutable")?;
            contents.join("MacOS").join(name)
        }
        _ => path,
    };
    Some(hex::hex_command(&program))
}

/// `hex <args> --json`'s answer; `None` when it didn't answer in time or with JSON.
fn ask(home: &Path, args: &[&str]) -> Option<Value> {
    let mut command = cli(home)?;
    command.args(args).arg("--json");
    let output = command::output_within(command, COMMAND_TIMEOUT).ok()?;
    serde_json::from_str(output.stdout.trim()).ok()
}

/// Settings a Hex that Ghostex installed starts with: no Dock icon, and the microphone released
/// while nobody dictates in Hex. A Hex the user already had keeps its own. It doesn't start with
/// the computer: that is off until asked for on macOS and Windows, and linux.rs keeps it off.
pub(super) fn quiet_first_start(home: &Path) {
    let mut settings = json!({ "release_microphone_while_idle": true });
    if platform::os() == Os::Mac {
        settings["show_dock_icon"] = json!(false);
    }
    if let Ok(scratch) = Scratch::new() {
        let file = scratch.0.join("settings.json");
        if std::fs::write(&file, settings.to_string()).is_ok() {
            ask(home, &["settings", "apply", &file.to_string_lossy()]);
        }
    }
}

/// Whether Hex can transcribe. A closed Hex counts when its model files are there.
pub(super) fn ready(home: &Path, saved_model: Option<&str>) -> bool {
    if local_api::can_transcribe_now(home, saved_model) {
        return true;
    }
    if hex_answers(home) {
        return false;
    }
    std::fs::read_dir(hex::support_dir(home).join("models"))
        .into_iter()
        .flatten()
        .flatten()
        .any(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            name.ends_with(".gguf.verified.json") && !name.starts_with("silero")
        })
}

fn hex_answers(home: &Path) -> bool {
    !matches!(
        local_api::state(home),
        local_api::State::NotRunning | local_api::State::NotInstalled { .. }
    )
}

/// Opens Hex and has it download the model, until it can transcribe.
pub(super) fn prepare(home: &Path, language: Option<&str>, run: &Run) -> Result<(), Stop> {
    open(home, run)?;
    if local_api::can_transcribe_now(home, None) {
        return Ok(());
    }
    let (id, size) = model_for(language);
    // A stopped download goes on from what Hex kept, so the bar doesn't fall back first.
    run.update(|state| state.model = (state.model.0.min(size), size));
    let mut asked = false;
    let mut grew = (0u64, Instant::now());
    loop {
        if let Err(stop) = run.check() {
            ask(home, &["model", "cancel"]);
            return Err(stop);
        }
        let model = ask(home, &["status"])
            .map(|mut status| status["model"].take())
            .unwrap_or_default();
        let preparing = model["preparing"].is_string();
        let bytes = model["downloaded_bytes"].as_u64().unwrap_or(0);
        if bytes > 0 {
            run.model_bytes(bytes, size);
        }
        if bytes != grew.0 {
            grew = (bytes, Instant::now());
        }
        if model["installed"] == true && !preparing && local_api::can_transcribe_now(home, None) {
            return Ok(());
        }
        if !preparing {
            match model["error"].as_str().filter(|_| asked) {
                // The release service answers when the computer is online.
                Some(error) => {
                    super::fetch::manifest()?;
                    return Err(Stop::failed(
                        "model",
                        "Hex couldn't download its speech model. Try again in a few minutes.",
                    )
                    .detail(error));
                }
                None if !asked => {
                    ask(home, &["model", "install", id]);
                    asked = true;
                    grew.1 = Instant::now();
                }
                None => {}
            }
        }
        if grew.1.elapsed() > STALLED {
            grew.1 = Instant::now();
            // Hex waits for minutes on a connection the network dropped. Asked again, it goes on
            // from its partial file. A whole file is only being checked or loaded: that waits.
            if preparing && bytes < size - size / 100 {
                ask(home, &["model", "cancel"]);
                asked = false;
            }
            super::fetch::manifest()?;
        }
        run.pause(POLL).or_else(|stop| {
            ask(home, &["model", "cancel"]);
            Err(stop)
        })?;
    }
}

/// Opens Hex with no window and waits until it answers.
fn open(home: &Path, run: &Run) -> Result<(), Stop> {
    if hex_answers(home) {
        return Ok(());
    }
    if !hex::open_in_background(home) {
        return Err(Stop::failed(
            "open",
            "Hex is installed, but it needs a desktop to open on. Sign in on that computer, then try again.",
        ));
    }
    let started = Instant::now();
    while !hex_answers(home) {
        run.pause(POLL)?;
        if started.elapsed() > OPEN_TIMEOUT {
            return Err(Stop::failed(
                "open",
                "Hex is installed, but it didn't open. Try again.",
            ));
        }
    }
    Ok(())
}

/// Quits a running Hex; `false` when it is still there (it is recording, or finishing something).
pub(super) fn quit(home: &Path) -> bool {
    if !hex_answers(home) {
        return true;
    }
    ask(home, &["quit"]);
    let started = Instant::now();
    while hex_answers(home) {
        if started.elapsed() > Duration::from_secs(15) {
            return false;
        }
        std::thread::sleep(POLL);
    }
    true
}
