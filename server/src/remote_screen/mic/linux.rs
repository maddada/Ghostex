//! Linux PipeWire / PulseAudio userspace virtual microphone (`module-pipe-source`, no root).

use std::{
    path::{Path, PathBuf},
    sync::Mutex,
    time::Duration,
};

use crate::paths::GxserverPaths;

use super::{MicActionOutcome, MicDriverStatus};

const LINUX_SOURCE_PREFIX: &str = "ghostex_phone_mic";
const LINUX_SOURCE_DESCRIPTION: &str = "Ghostex Microphone";
const PACTL_TIMEOUT: Duration = Duration::from_secs(3);
const LINUX_MODULE_STATE_FILE: &str = "remote-screen-mic-module";

#[derive(Clone, Debug)]
struct LinuxPipeSource {
    fifo_path: PathBuf,
}

static LINUX_PIPE: Mutex<Option<LinuxPipeSource>> = Mutex::new(None);

/// This gxserver's own mark in the source's and the pipe's name, so two gxservers of one user (a
/// test server beside the real one) never unload or delete each other's microphone.
fn server_mark(paths: &GxserverPaths) -> String {
    use sha2::{Digest as _, Sha256};
    hex::encode(&Sha256::digest(paths.app_state_dir.as_os_str().as_encoded_bytes())[..4])
}

fn linux_source_name(paths: &GxserverPaths) -> String {
    format!("{LINUX_SOURCE_PREFIX}_{}", server_mark(paths))
}

/// `pactl` joins its arguments with spaces and the sound server splits them again, so the name with
/// a space needs both kinds of quotes (PipeWire and PulseAudio both read this form).
fn build_linux_pactl_load_args(source_name: &str, fifo_path: &Path) -> Vec<String> {
    vec![
        "load-module".to_string(),
        "module-pipe-source".to_string(),
        format!("source_name={source_name}"),
        format!("file={}", fifo_path.display()),
        "format=s16le".to_string(),
        "rate=48000".to_string(),
        "channels=1".to_string(),
        format!("source_properties=\"device.description='{LINUX_SOURCE_DESCRIPTION}'\""),
    ]
}

fn linux_fifo_path(paths: &GxserverPaths) -> PathBuf {
    let filename = format!("ghostex-mic-{}.fifo", server_mark(paths));
    if let Some(runtime_dir) = std::env::var_os("XDG_RUNTIME_DIR") {
        let dir = PathBuf::from(runtime_dir).join("ghostex");
        if std::fs::create_dir_all(&dir).is_ok() {
            return dir.join(filename);
        }
    }
    paths.app_state_dir.join(filename)
}

fn parse_pactl_module_id(stdout: &str) -> Option<u32> {
    stdout.trim().parse::<u32>().ok()
}

fn linux_source_listed(pactl_short_sources: &str, source_name: &str) -> bool {
    pactl_short_sources
        .lines()
        .any(|line| line.split_whitespace().nth(1) == Some(source_name))
}

/// This server's own pipe modules in `pactl list short modules` (id, name, arguments). The sound
/// server gives an id out again after it restarts, so a saved one alone may be somebody else's.
fn own_modules(pactl_short_modules: &str, source_name: &str) -> Vec<u32> {
    let argument = format!("source_name={source_name}");
    pactl_short_modules
        .lines()
        .filter(|line| line.split_whitespace().any(|word| word == argument))
        .filter_map(|line| line.split_whitespace().next()?.parse().ok())
        .collect()
}

fn unload_own_modules(paths: &GxserverPaths) {
    let Ok(modules) = pactl_output(&["list", "short", "modules"]) else {
        return;
    };
    for id in own_modules(&modules, &linux_source_name(paths)) {
        let _ = pactl_output(&["unload-module", &id.to_string()]);
    }
}

fn pactl_output(args: &[&str]) -> Result<String, String> {
    use crate::platform::process::{background_command, run_bounded, Keep, RunLimits, Unfinished};
    let mut command = background_command("pactl");
    command.args(args);
    let output = run_bounded(
        command,
        RunLimits {
            timeout: PACTL_TIMEOUT,
            stdin: None,
            stdout: Keep::Head(256 * 1024),
            stderr: Keep::Head(4 * 1024),
        },
    )
    .map_err(|error| match error {
        Unfinished::Start(error) => format!("pactl unavailable ({error})"),
        _ => "The sound server is not answering.".to_string(),
    })?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_string())
    }
}

fn pactl_available() -> bool {
    pactl_output(&["info"]).is_ok()
}

fn source_is_loaded(paths: &GxserverPaths) -> bool {
    pactl_output(&["list", "short", "sources"])
        .map(|out| linux_source_listed(&out, &linux_source_name(paths)))
        .unwrap_or(false)
}

fn state_file(paths: &GxserverPaths) -> PathBuf {
    paths.app_state_dir.join(LINUX_MODULE_STATE_FILE)
}

pub(super) fn ensure_pipe_source(paths: &GxserverPaths) -> Result<PathBuf, String> {
    let mut guard = LINUX_PIPE.lock().unwrap_or_else(|e| e.into_inner());
    let fifo = linux_fifo_path(paths);
    if let Some(existing) = guard.as_ref() {
        if existing.fifo_path.exists() && source_is_loaded(paths) {
            return Ok(existing.fifo_path.clone());
        }
    }
    if !pactl_available() {
        return Err(
            "PipeWire/PulseAudio (pactl) is not running in this desktop session.".to_string(),
        );
    }
    // One left by an earlier run (a crash), before loading a clean one.
    unload_own_modules(paths);
    let _ = std::fs::remove_file(state_file(paths));
    if fifo.exists() {
        let _ = std::fs::remove_file(&fifo);
    }
    let args = build_linux_pactl_load_args(&linux_source_name(paths), &fifo);
    let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let stdout = pactl_output(&arg_refs)?;
    let module_id = parse_pactl_module_id(&stdout)
        .ok_or_else(|| format!("Unexpected pactl module id: {}", stdout.trim()))?;
    let _ = std::fs::create_dir_all(&paths.app_state_dir);
    let _ = std::fs::write(state_file(paths), format!("{module_id}\n"));
    *guard = Some(LinuxPipeSource {
        fifo_path: fifo.clone(),
    });
    super::super::helper::trail(&format!(
        "loaded PipeWire/PulseAudio virtual microphone (module {module_id}, fifo {})",
        fifo.display()
    ));
    Ok(fifo)
}

pub(super) fn cleanup_pipe_source(paths: &GxserverPaths) {
    let mut guard = LINUX_PIPE.lock().unwrap_or_else(|e| e.into_inner());
    let target = guard.take();
    // Nothing of this server's to take down: a computer that never used the microphone is not asked.
    if target.is_none() && !state_file(paths).exists() {
        return;
    }
    unload_own_modules(paths);
    let _ = std::fs::remove_file(state_file(paths));
    let fifo = target
        .map(|s| s.fifo_path)
        .unwrap_or_else(|| linux_fifo_path(paths));
    if fifo.exists() {
        let _ = std::fs::remove_file(fifo);
    }
}

pub(super) fn status(paths: &GxserverPaths) -> MicDriverStatus {
    let has_pactl = pactl_available();
    let loaded = has_pactl && source_is_loaded(paths);
    let fifo = loaded.then(|| linux_fifo_path(paths).display().to_string());
    MicDriverStatus {
        platform: "linux".to_string(),
        backend: if has_pactl {
            "pipewire".to_string()
        } else {
            "none".to_string()
        },
        ready: has_pactl,
        device_name: has_pactl.then(|| LINUX_SOURCE_DESCRIPTION.to_string()),
        driver_installed: has_pactl,
        driver_loaded: loaded,
        driver_bundled: true,
        installed_version: None,
        bundled_version: None,
        update_available: false,
        fallback_device: None,
        pipewire_fifo: fifo,
        install_hint: (!has_pactl).then(|| {
            "Install PipeWire (the pipewire-pulse package) or PulseAudio with pactl, so apps on this computer can hear your phone."
                .to_string()
        }),
        setup_url: None,
    }
}

pub(super) fn install(paths: &GxserverPaths) -> MicActionOutcome {
    match ensure_pipe_source(paths) {
        Ok(_) => MicActionOutcome {
            outcome: "installed".into(),
            message: "Ghostex Microphone is ready.".into(),
            status: status(paths),
        },
        Err(err) => MicActionOutcome {
            outcome: "failed".into(),
            message: err,
            status: status(paths),
        },
    }
}

pub(super) fn uninstall(paths: &GxserverPaths) -> MicActionOutcome {
    cleanup_pipe_source(paths);
    MicActionOutcome {
        outcome: "uninstalled".into(),
        message: "Ghostex Microphone was removed.".into(),
        status: status(paths),
    }
}
