//! Windows virtual audio cable detection and setup guidance.

use std::{
    sync::Mutex,
    time::{Duration, Instant},
};

use super::{MicActionOutcome, MicDriverStatus};

const WINDOWS_VBCABLE_URL: &str = "https://vb-audio.com/Cable/";

fn match_windows_virtual_cable<'a>(device_names: &'a [String]) -> Option<&'a str> {
    const CANDIDATES: &[&str] = &[
        "Ghostex Microphone",
        "CABLE Input",
        "VB-Audio",
        "Voicemeeter Input",
        // Not "Virtual Audio" alone: NVIDIA's driver lists a device of that name with no microphone.
        "Virtual Audio Cable",
    ];
    CANDIDATES.iter().find_map(|needle| {
        device_names
            .iter()
            .find(|name| name.contains(needle))
            .map(String::as_str)
    })
}

fn enumerate_audio_endpoints() -> Vec<String> {
    use crate::platform::process::{background_command, run_bounded, Keep, RunLimits};
    static LAST: Mutex<Option<(Instant, Vec<String>)>> = Mutex::new(None);
    // Asked about every ten seconds while someone watches, and PowerShell takes about one.
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, devices)) = last.as_ref() {
        if at.elapsed() < Duration::from_secs(60) {
            return devices.clone();
        }
    }
    let mut command = background_command("powershell.exe");
    command.args([
        "-NoProfile",
        "-NonInteractive",
        "-Command",
        "Get-CimInstance Win32_SoundDevice | Select-Object -ExpandProperty Name",
    ]);
    let limits = RunLimits {
        timeout: Duration::from_secs(5),
        stdin: None,
        stdout: Keep::Head(64 * 1024),
        stderr: Keep::Head(0),
    };
    let Ok(output) = run_bounded(command, limits) else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    let devices: Vec<String> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();
    *last = Some((Instant::now(), devices.clone()));
    devices
}

pub(super) fn status() -> MicDriverStatus {
    let devices = enumerate_audio_endpoints();
    let found = match_windows_virtual_cable(&devices).map(str::to_string);
    let ready = found.is_some();
    let is_ghostex = found
        .as_deref()
        .is_some_and(|name| name.contains("Ghostex Microphone"));
    MicDriverStatus {
        platform: "windows".to_string(),
        backend: if is_ghostex {
            "ghostex-driver".to_string()
        } else if ready {
            "virtual-cable".to_string()
        } else {
            "none".to_string()
        },
        ready,
        device_name: found.clone(),
        driver_installed: is_ghostex,
        driver_loaded: is_ghostex,
        driver_bundled: false,
        installed_version: None,
        bundled_version: None,
        update_available: false,
        fallback_device: (!is_ghostex).then_some(found).flatten(),
        pipewire_fifo: None,
        install_hint: (!ready).then(|| {
            "Install VB-CABLE (free virtual audio cable) so apps on this PC can receive your phone microphone; Ghostex will detect it automatically."
                .to_string()
        }),
        setup_url: (!ready).then(|| WINDOWS_VBCABLE_URL.to_string()),
    }
}

pub(super) fn install() -> MicActionOutcome {
    let current = status();
    if current.ready {
        return MicActionOutcome {
            outcome: "installed".into(),
            message: format!(
                "Virtual microphone is ready via {}.",
                current.device_name.as_deref().unwrap_or("virtual cable")
            ),
            status: current,
        };
    }
    MicActionOutcome {
        outcome: "unsupported".into(),
        message: format!(
            "Windows requires a WHQL-signed kernel audio driver. Install VB-CABLE from {WINDOWS_VBCABLE_URL} and Ghostex will detect it automatically."
        ),
        status: current,
    }
}

pub(super) fn uninstall() -> MicActionOutcome {
    MicActionOutcome {
        outcome: "unsupported".into(),
        message: "Remove third-party virtual audio cables from Windows Settings -> Apps.".into(),
        status: status(),
    }
}
