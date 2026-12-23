//! Linux PipeWire / PulseAudio userspace virtual microphone (`module-pipe-source`, no root).

use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Mutex,
};

use crate::paths::GxserverPaths;

use super::{MicActionOutcome, MicDriverStatus};

const LINUX_SOURCE_NAME: &str = "ghostex_phone_mic";
const LINUX_SOURCE_DESCRIPTION: &str = "Ghostex Microphone";
const LINUX_FIFO_FILENAME: &str = "ghostex-mic.fifo";
const LINUX_MODULE_STATE_FILE: &str = "remote-screen-mic-module";

#[derive(Clone, Debug)]
struct LinuxPipeSource {
    module_id: u32,
    fifo_path: PathBuf,
}

static LINUX_PIPE: Mutex<Option<LinuxPipeSource>> = Mutex::new(None);

fn build_linux_pactl_load_args(fifo_path: &Path) -> Vec<String> {
    vec![
        "load-module".to_string(),
        "module-pipe-source".to_string(),
        format!("source_name={LINUX_SOURCE_NAME}"),
        format!("file={}", fifo_path.display()),
        "format=s16le".to_string(),
        "rate=48000".to_string(),
        "channels=1".to_string(),
        format!("source_properties=device.description=\"{LINUX_SOURCE_DESCRIPTION}\""),
    ]
}

fn linux_fifo_path(paths: &GxserverPaths) -> PathBuf {
    if let Some(runtime_dir) = std::env::var_os("XDG_RUNTIME_DIR") {
        let dir = PathBuf::from(runtime_dir).join("ghostex");
        if std::fs::create_dir_all(&dir).is_ok() {
            return dir.join(LINUX_FIFO_FILENAME);
        }
    }
    paths.app_state_dir.join(LINUX_FIFO_FILENAME)
}

fn parse_pactl_module_id(stdout: &str) -> Option<u32> {
    stdout.trim().parse::<u32>().ok()
}

fn linux_source_listed(pactl_short_sources: &str) -> bool {
    pactl_short_sources
        .lines()
        .any(|line| line.split_whitespace().nth(1) == Some(LINUX_SOURCE_NAME))
}

fn pactl_output(args: &[&str]) -> Result<String, String> {
    let output = Command::new("pactl")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("pactl unavailable ({e})"))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_string())
    }
}

fn pactl_available() -> bool {
    pactl_output(&["info"]).is_ok()
}

fn source_is_loaded() -> bool {
    pactl_output(&["list", "short", "sources"])
        .map(|out| linux_source_listed(&out))
        .unwrap_or(false)
}

fn state_file(paths: &GxserverPaths) -> PathBuf {
    paths.app_state_dir.join(LINUX_MODULE_STATE_FILE)
}

pub(super) fn ensure_pipe_source(paths: &GxserverPaths) -> Result<PathBuf, String> {
    let mut guard = LINUX_PIPE.lock().unwrap_or_else(|e| e.into_inner());
    let fifo = linux_fifo_path(paths);
    if let Some(existing) = guard.as_ref() {
        if existing.fifo_path.exists() && source_is_loaded() {
            return Ok(existing.fifo_path.clone());
        }
    }
    if !pactl_available() {
        return Err(
            "PipeWire/PulseAudio (pactl) is not running in this desktop session.".to_string(),
        );
    }
    // Unload any stale persisted module before reloading cleanly.
    if let Ok(prev) = std::fs::read_to_string(state_file(paths)) {
        if let Some(prev_id) = parse_pactl_module_id(&prev) {
            let _ = pactl_output(&["unload-module", &prev_id.to_string()]);
        }
        let _ = std::fs::remove_file(state_file(paths));
    }
    if !source_is_loaded() && fifo.exists() {
        let _ = std::fs::remove_file(&fifo);
    }
    let args = build_linux_pactl_load_args(&fifo);
    let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let stdout = pactl_output(&arg_refs)?;
    let module_id = parse_pactl_module_id(&stdout)
        .ok_or_else(|| format!("Unexpected pactl module id: {}", stdout.trim()))?;
    let _ = std::fs::create_dir_all(&paths.app_state_dir);
    let _ = std::fs::write(state_file(paths), format!("{module_id}\n"));
    *guard = Some(LinuxPipeSource {
        module_id,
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
    let persisted_id = std::fs::read_to_string(state_file(paths))
        .ok()
        .and_then(|s| parse_pactl_module_id(&s));
    let target = guard.take();
    let module_id = target.as_ref().map(|s| s.module_id).or(persisted_id);
    if let Some(id) = module_id {
        let _ = pactl_output(&["unload-module", &id.to_string()]);
    }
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
    let loaded = has_pactl && source_is_loaded();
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
            "Install PipeWire (pipewire-pulse) or PulseAudio with pactl to expose a virtual microphone without root."
                .to_string()
        }),
        setup_url: None,
    }
}

pub(super) fn install(paths: &GxserverPaths) -> MicActionOutcome {
    match ensure_pipe_source(paths) {
        Ok(fifo) => MicActionOutcome {
            outcome: "installed".into(),
            message: format!(
                "Ghostex Microphone PipeWire source is active ({}).",
                fifo.display()
            ),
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
        message: "Ghostex Microphone PipeWire source was unloaded.".into(),
        status: status(paths),
    }
}
