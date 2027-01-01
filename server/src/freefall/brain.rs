//! Freefall's brain: `python -m freefall.cli serve` from Freefall's own folder, on a free local
//! port, with the model the user picked in Settings > Extensions > Freefall and the saved keys as its
//! environment (never arguments or files). One brain at a time; it is started again when the
//! model or a key changed, and it exits with gxserver: it is started with
//! `FREEFALL_EXIT_WITH_APP=1` and quits when its stdin, which gxserver holds, closes.
//!
//! CDXC:Freefall 2026-12-24 WHY: since 0.3 a brain takes Drive, confirmations and the Live model only from the app that started it, which proves a token both got at start (neither ever sends it). gxserver makes the token, gives it to the brain in its environment and to the desktop in `/api/startFreefall`'s answer, which passes it to its helper the same way. Another program on this computer that finds the port gets no session at all.

use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::{install, keys};
use crate::paths::GxserverPaths;
use crate::platform::process::NoConsoleWindow as _;

pub(super) const MODEL_SETTING: &str = "freefallModel";
pub(super) const CUSTOM_MODEL_SETTING: &str = "freefallCustomModel";
pub(super) const DECIDER_SETTING: &str = "freefallDecider";
pub(super) const LIVE_MODEL_SETTING: &str = "freefallLiveModel";
pub(super) const INPUT_MODE_SETTING: &str = "freefallInputMode";
pub(super) const ALLOW_DRIVE_SETTING: &str = "freefallAllowDrive";
pub(super) const TARGET_APP_SETTING: &str = "freefallTargetApp";
pub(super) const START_IN_SETTING: &str = "freefallStartIn";

const DEFAULT_MODEL: &str = "openrouter:anthropic/claude-haiku-5.5";
const DEFAULT_DECIDER: &str = "openai:gpt-6-luna";
const DEFAULT_LIVE_MODEL: &str = "gemini-live:gemini-live-1";
/// How long a starting brain has to answer on its port.
const READY_TIMEOUT: Duration = Duration::from_secs(30);

/// A `vendor:model` string a brain takes: a known vendor, then letters, digits and `.-_/:@`.
fn valid_spec(spec: &str) -> bool {
    let Some((vendor, model)) = spec.split_once(':') else {
        return false;
    };
    const VENDORS: [&str; 14] = [
        "openai",
        "openai-realtime",
        "anthropic",
        "gemini",
        "gemini-live",
        "gemini-computer-use",
        "openrouter",
        "ollama",
        "lmstudio",
        "vllm",
        "openai-compatible",
        "structured",
        "jev",
        "qwen",
    ];
    VENDORS.contains(&vendor)
        && !model.is_empty()
        && model.len() <= 200
        && model
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-._/:@".contains(c))
}

fn text<'a>(settings: &'a Value, key: &str) -> Option<&'a str> {
    settings
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

/// What a Freefall session runs with, from the settings file.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct Launch {
    pub(super) model: String,
    pub(super) decider: String,
    pub(super) live_model: String,
}

impl Launch {
    pub(super) fn read(settings: &Value) -> Result<Self, String> {
        let model = match text(settings, MODEL_SETTING).unwrap_or(DEFAULT_MODEL) {
            "custom" => text(settings, CUSTOM_MODEL_SETTING)
                .ok_or("Type a model in Settings > Extensions > Freefall, or pick one of the listed models.")?,
            model => model,
        }
        .to_string();
        if !valid_spec(&model) {
            return Err(format!(
                "\"{model}\" isn't a model Freefall knows. Write it as provider:model, such as openrouter:anthropic/claude-haiku-5.5."
            ));
        }
        let decider = match text(settings, DECIDER_SETTING).unwrap_or(DEFAULT_DECIDER) {
            "local" => "local".to_string(),
            "structured" => format!("structured:{model}"),
            decider if valid_spec(decider) => decider.to_string(),
            _ => DEFAULT_DECIDER.to_string(),
        };
        let live_model = text(settings, LIVE_MODEL_SETTING)
            .filter(|spec| valid_spec(spec))
            .unwrap_or(DEFAULT_LIVE_MODEL)
            .to_string();
        Ok(Self {
            model,
            decider,
            live_model,
        })
    }
}

struct Running {
    child: Child,
    port: u16,
    launch: Launch,
    /// A fingerprint of the keys it was started with (never kept on disk).
    keys: u64,
    owner_token: String,
}

/// A brain that answers: its address, and the token its helper proves it was started with.
pub(super) struct Ready {
    pub(super) url: String,
    pub(super) owner_token: String,
}

/// 32 random bytes as hex. Never logged or kept on disk.
fn new_owner_token() -> String {
    use rand::Rng as _;
    let mut bytes = [0u8; 32];
    rand::rng().fill_bytes(&mut bytes);
    hex::encode(bytes)
}

fn running() -> &'static Mutex<Option<Running>> {
    static RUNNING: OnceLock<Mutex<Option<Running>>> = OnceLock::new();
    RUNNING.get_or_init(Default::default)
}

fn fingerprint(keys: &[(&'static str, String)]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    keys.hash(&mut hasher);
    hasher.finish()
}

fn free_port() -> Result<u16, String> {
    TcpListener::bind("127.0.0.1:0")
        .and_then(|listener| listener.local_addr())
        .map(|address| address.port())
        .map_err(|error| format!("Couldn't find a free port for Freefall: {error}"))
}

fn log_path(paths: &GxserverPaths) -> PathBuf {
    install::root(paths).join("brain.log")
}

/// Why Live can't start, when the live model's provider has no key: the brain only finds out
/// when Live starts, and its error then reaches the panel as a stopped helper.
pub(super) fn live_key_missing(paths: &GxserverPaths, launch: &Launch) -> Option<String> {
    let (vendor, name) = match launch.live_model.split_once(':').map(|(vendor, _)| vendor) {
        Some("gemini-live") => ("GEMINI_API_KEY", "a Gemini"),
        Some("openai-realtime") => ("OPENAI_API_KEY", "an OpenAI"),
        _ => return None,
    };
    let (keys, _) = keys::brain_keys(paths);
    (!keys.iter().any(|(env, _)| *env == vendor)).then(|| {
        format!(
            "Live needs {name} API key. Add one in Settings > Extensions > Freefall, or use Ask."
        )
    })
}

/// The brain's address, starting it (or starting it again with new settings or keys) first.
/// Blocking: waits up to `READY_TIMEOUT` for a new brain to answer.
pub(super) fn ensure(paths: &GxserverPaths, launch: &Launch) -> Result<Ready, String> {
    let (keys, problems) = keys::brain_keys(paths);
    if keys.is_empty()
        && !launch.model.starts_with("ollama:")
        && !launch.model.starts_with("lmstudio:")
    {
        let mut message =
            "Freefall needs an API key for its model. Add one in Settings > Extensions > Freefall."
                .to_string();
        if let Some(problem) = problems.first() {
            message = problem.clone();
        }
        return Err(message);
    }
    let print = fingerprint(&keys);
    let mut slot = running()
        .lock()
        .map_err(|_| "Freefall is busy.".to_string())?;
    if let Some(current) = slot.as_mut() {
        let alive = matches!(current.child.try_wait(), Ok(None));
        if alive && current.launch == *launch && current.keys == print {
            return Ok(Ready {
                url: url(current.port),
                owner_token: current.owner_token.clone(),
            });
        }
        let _ = current.child.kill();
        let _ = current.child.wait();
        *slot = None;
    }
    let port = free_port()?;
    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log_path(paths))
        .map_err(|error| format!("Couldn't open Freefall's log: {error}"))?;
    let log_err = log
        .try_clone()
        .map_err(|error| format!("Couldn't open Freefall's log: {error}"))?;
    let port_text = port.to_string();
    let owner_token = new_owner_token();
    let mut command = Command::new(install::brain_python(paths));
    command
        .args([
            "-m",
            "freefall.cli",
            "serve",
            "--host",
            "127.0.0.1",
            "--port",
            &port_text,
            "--provider",
            &launch.model,
            "--decider",
            &launch.decider,
        ])
        .current_dir(install::brain_cwd(paths))
        .env("FREEFALL_LIVE_PROVIDER", &launch.live_model)
        .env("FREEFALL_EXIT_WITH_APP", "1")
        .env("FREEFALL_OWNER_TOKEN", &owner_token)
        .env("PYTHONUNBUFFERED", "1")
        .env(
            "FREEFALL_APP_KEYS",
            keys.iter()
                .map(|(name, _)| *name)
                .collect::<Vec<_>>()
                .join(","),
        )
        .stdin(Stdio::piped())
        .stdout(Stdio::from(log))
        .stderr(Stdio::from(log_err))
        .no_console_window();
    for (name, value) in &keys {
        command.env(name, value);
    }
    let mut child = command
        .spawn()
        .map_err(|error| format!("Couldn't start Freefall: {error}"))?;
    let address = SocketAddr::from(([127, 0, 0, 1], port));
    let started = Instant::now();
    loop {
        if TcpStream::connect_timeout(&address, Duration::from_millis(200)).is_ok() {
            break;
        }
        if let Ok(Some(status)) = child.try_wait() {
            return Err(format!(
                "Freefall stopped while starting ({status}). Its log is {}.",
                log_path(paths).display()
            ));
        }
        if started.elapsed() > READY_TIMEOUT {
            let _ = child.kill();
            let _ = child.wait();
            return Err("Freefall took too long to start.".to_string());
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    *slot = Some(Running {
        child,
        port,
        launch: launch.clone(),
        keys: print,
        owner_token: owner_token.clone(),
    });
    Ok(Ready {
        url: url(port),
        owner_token,
    })
}

fn url(port: u16) -> String {
    format!("ws://127.0.0.1:{port}/v1/session")
}

/// Stops the brain, if one runs.
pub(super) fn stop() {
    if let Ok(mut slot) = running().lock() {
        if let Some(mut current) = slot.take() {
            let _ = current.child.kill();
            let _ = current.child.wait();
        }
    }
}

/// `brain` in `/api/readFreefall`.
pub(super) fn client_view() -> Value {
    let Ok(mut slot) = running().lock() else {
        return json!({"running": false});
    };
    match slot.as_mut() {
        Some(current) => match current.child.try_wait() {
            Ok(None) => json!({"running": true, "model": current.launch.model}),
            _ => json!({"running": false}),
        },
        None => json!({"running": false}),
    }
}
