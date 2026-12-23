//! macOS virtual microphone status, signature verification, and administrator install/reload/uninstall.

use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::OnceLock,
    time::{Duration, Instant},
};

use serde_json::Value;

use super::signature::{
    build_macos_cert_kind_requirement, build_macos_codesign_requirement,
    build_macos_install_script, build_macos_reload_script, build_macos_uninstall_script,
    extract_failed_step, parse_codesign_policy, read_plist_short_version,
    validate_driver_bundle_structure, DriverSignaturePolicy, MACOS_DRIVER_INSTALL_PATH,
    MACOS_DRIVER_NAME,
};
use super::{MicActionOutcome, MicDriverStatus};

const MACOS_DRIVER_ENV_OVERRIDE: &str = "GHOSTEX_MICROPHONE_DRIVER";

const INSTALL_PROMPT: &str = "Ghostex needs administrator permission once to install Ghostex Microphone and restart sound on this Mac. Sound stops for a moment and calls or music will cut off.";
const RELOAD_PROMPT: &str = "Ghostex needs administrator permission once to restart sound so this Mac picks up Ghostex Microphone. Sound stops for a moment and calls or music will cut off.";
const UNINSTALL_PROMPT: &str = "Ghostex needs administrator permission once to remove Ghostex Microphone and restart sound on this Mac. Sound stops for a moment and calls or music will cut off.";

/// Shared plain-language hint when the driver is valid on disk under `/Library/Audio/Plug-Ins/HAL/`
/// but Core Audio has not loaded it yet.
pub(super) const INSTALLED_NEEDS_RELOAD_HINT: &str =
    "Installed, but this Mac has not picked it up yet. Click Restart sound in Settings > Devices > Remote screen: sound stops for a moment, so calls and music cut off and apps that were using sound may need reopening. If it still is not there afterwards, restart this Mac to finish.";

/// Outcome message returned after an install or Restart sound attempt when the driver is valid on
/// disk but this Mac still has not picked it up.
const STILL_NOT_LOADED_MESSAGE: &str =
    "Ghostex Microphone is installed, but this Mac still has not picked it up. Restart this Mac to finish.";

#[derive(Default)]
struct MacDeviceProbe {
    driver_loaded: bool,
    fallback_device: Option<String>,
}

/// Asks `ghostex-screen --ghostex-permissions=mic` whether CoreAudio currently exposes both
/// Ghostex Microphone devices and any third-party loopback fallback. Running in a fresh helper
/// process avoids linking CoreAudio into `gxserver` and always sees post-restart devices.
fn probe_coreaudio_devices() -> Option<MacDeviceProbe> {
    use crate::platform::process::{background_command, run_bounded, Keep, RunLimits};
    let binary = super::super::helper::helper_binary()?;
    let mut cmd = background_command(&binary);
    cmd.arg("--ghostex-permissions=mic");
    let output = run_bounded(
        cmd,
        RunLimits {
            timeout: Duration::from_secs(3),
            stdin: None,
            stdout: Keep::AtMost(8 * 1024),
            stderr: Keep::Head(256),
        },
    )
    .ok()?;
    if !output.status.success() {
        return None;
    }
    let value: Value = serde_json::from_slice(&output.stdout).ok()?;
    let driver_loaded = value.get("driverLoaded")?.as_bool()?;
    let fallback_device = value
        .get("fallbackDevice")
        .and_then(Value::as_str)
        .map(str::to_string);
    Some(MacDeviceProbe {
        driver_loaded,
        fallback_device,
    })
}

/// How long an install or a reload waits for Core Audio to list Ghostex Microphone: Core Audio's
/// own start, then the few seconds driver 1.0.1 takes to announce it.
const DRIVER_LOAD_WAIT: Duration =
    Duration::from_secs(10).saturating_add(super::input_route::GHOSTEX_MIC_ARRIVAL_DELAY);

fn wait_for_driver_loaded(want_loaded: bool) {
    if super::super::helper::helper_binary().is_none() {
        return;
    }
    let deadline = Instant::now() + DRIVER_LOAD_WAIT;
    while Instant::now() < deadline {
        if let Some(probe) = probe_coreaudio_devices() {
            if probe.driver_loaded == want_loaded {
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// Reads and cryptographically verifies the signing policy (`DeveloperId`, `AppleDevelopment`,
/// or `AdHocDevBuild`) directly from `exe`'s own macOS code signature.
pub(super) fn signature_policy_for_binary(exe: &Path) -> Result<DriverSignaturePolicy, String> {
    let exe = std::fs::canonicalize(exe).unwrap_or_else(|_| exe.to_path_buf());
    let output = Command::new("/usr/bin/codesign")
        .args(["-dv", "--verbose=4"])
        .arg(&exe)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("Could not inspect Ghostex code signature: {e}"))?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    let policy = parse_codesign_policy(&stderr)?;
    if let Some(cert_req) = build_macos_cert_kind_requirement(&policy)? {
        let verify = Command::new("/usr/bin/codesign")
            .args(["--verify", "--strict"])
            .arg(format!("-R={cert_req}"))
            .arg(&exe)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .map_err(|e| format!("Could not verify Ghostex code signature: {e}"))?;
        if !verify.status.success() {
            let err = String::from_utf8_lossy(&verify.stderr).trim().to_string();
            return Err(format!(
                "Running Ghostex binary failed its own signing check: {err}"
            ));
        }
    }
    Ok(policy)
}

pub(super) fn current_exe_signature_policy() -> Result<DriverSignaturePolicy, String> {
    static CACHED: OnceLock<DriverSignaturePolicy> = OnceLock::new();
    if let Some(policy) = CACHED.get() {
        return Ok(policy.clone());
    }
    let exe = std::env::current_exe()
        .map_err(|e| format!("Could not resolve running gxserver path: {e}"))?;
    let policy = signature_policy_for_binary(&exe)?;
    let _ = CACHED.set(policy.clone());
    Ok(policy)
}

pub(super) fn bundled_driver_path_for_policy(
    policy: Option<&DriverSignaturePolicy>,
) -> Option<PathBuf> {
    let allow_dev_overrides = matches!(policy, Some(DriverSignaturePolicy::AdHocDevBuild));
    // Only honor GHOSTEX_MICROPHONE_DRIVER in ad-hoc/unsigned dev builds, never in signed builds.
    if allow_dev_overrides {
        if let Some(override_path) = std::env::var_os(MACOS_DRIVER_ENV_OVERRIDE) {
            let p = PathBuf::from(override_path);
            if validate_driver_bundle_structure(&p).is_ok() {
                return Some(p);
            }
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        let exe = std::fs::canonicalize(&exe).unwrap_or(exe);
        // Prefer the enclosing app bundle's Contents/Resources/ (walks past helper sub-bundles
        // like GhostexServer.app to the outer app bundle).
        for ancestor in exe.ancestors() {
            if ancestor.extension().is_some_and(|e| e == "app") {
                let candidate = ancestor.join("Contents/Resources").join(MACOS_DRIVER_NAME);
                if validate_driver_bundle_structure(&candidate).is_ok() {
                    return Some(candidate);
                }
            }
        }
        if allow_dev_overrides {
            if let Some(bin_dir) = crate::ghostex_cli::launchers::package_bin_dir(&exe) {
                if let Some(pkg) = bin_dir.parent() {
                    let beside = pkg.join(MACOS_DRIVER_NAME);
                    if validate_driver_bundle_structure(&beside).is_ok() {
                        return Some(beside);
                    }
                }
            }
        }
    }
    // Only fall back to /Applications/Ghostex.app when its driver actually satisfies this
    // server's own signature policy (so a differently-signed local app never reports a
    // mismatched daily-app driver as installable).
    let app_fallback =
        PathBuf::from("/Applications/Ghostex.app/Contents/Resources").join(MACOS_DRIVER_NAME);
    if validate_driver_bundle_structure(&app_fallback).is_ok()
        && policy.is_some_and(|p| verify_codesign_with_policy(&app_fallback, p).is_ok())
    {
        return Some(app_fallback);
    }
    None
}

pub(super) fn verify_codesign_with_policy(
    bundle: &Path,
    policy: &DriverSignaturePolicy,
) -> Result<(), String> {
    let requirement = build_macos_codesign_requirement(policy)?;
    let output = Command::new("/usr/bin/codesign")
        .args(["--verify", "--deep", "--strict"])
        .arg(format!("-R={requirement}"))
        .arg(bundle)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("Could not verify driver signature: {e}"))?;
    if output.status.success() {
        Ok(())
    } else {
        let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
        Err(format!("Driver code signature verification failed: {err}"))
    }
}

fn installed_driver_is_valid(install_path: &Path, policy: Option<&DriverSignaturePolicy>) -> bool {
    if validate_driver_bundle_structure(install_path).is_err() {
        return false;
    }
    match policy {
        Some(policy) => verify_codesign_with_policy(install_path, policy).is_ok(),
        None => true,
    }
}

fn resolve_macos_driver_fields(
    driver_installed: bool,
    driver_loaded: bool,
    fallback_device: Option<String>,
) -> (String, bool, Option<String>, Option<String>) {
    if driver_loaded {
        (
            "ghostex-driver".to_string(),
            true,
            Some("Ghostex Microphone".to_string()),
            None,
        )
    } else if let Some(fb) = fallback_device {
        // Keep an existing working loopback device (e.g. BlackHole) usable while Ghostex
        // Microphone waits on sound restart, and attach the restart-sound hint when installed.
        let hint = if driver_installed {
            INSTALLED_NEEDS_RELOAD_HINT.to_string()
        } else {
            "Using existing loopback device. Install Ghostex Microphone for a dedicated input without a speaker entry."
                .to_string()
        };
        ("virtual-cable".to_string(), true, Some(fb), Some(hint))
    } else if driver_installed {
        (
            "ghostex-driver".to_string(),
            false,
            None,
            Some(INSTALLED_NEEDS_RELOAD_HINT.to_string()),
        )
    } else {
        (
            "none".to_string(),
            false,
            None,
            Some(
                "Install Ghostex Microphone so your phone can act as a real microphone on this Mac (one administrator prompt; sound stops for a moment)."
                    .to_string(),
            ),
        )
    }
}

pub(super) fn status() -> MicDriverStatus {
    let install_path = Path::new(MACOS_DRIVER_INSTALL_PATH);
    let policy = current_exe_signature_policy().ok();
    let driver_installed = installed_driver_is_valid(install_path, policy.as_ref());
    let MacDeviceProbe {
        driver_loaded,
        fallback_device,
    } = probe_coreaudio_devices().unwrap_or_default();

    let bundled_path = bundled_driver_path_for_policy(policy.as_ref());
    let driver_bundled = bundled_path.is_some();
    let installed_version = if driver_installed {
        read_plist_short_version(install_path)
    } else {
        None
    };
    let bundled_version = bundled_path.as_deref().and_then(read_plist_short_version);
    let update_available = match (&installed_version, &bundled_version) {
        (Some(inst), Some(bund)) => inst != bund,
        _ => false,
    };

    let (backend, ready, device_name, install_hint) =
        resolve_macos_driver_fields(driver_installed, driver_loaded, fallback_device.clone());

    MicDriverStatus {
        platform: "macos".to_string(),
        backend,
        ready,
        device_name,
        driver_installed,
        driver_loaded,
        driver_bundled,
        installed_version,
        bundled_version,
        update_available,
        fallback_device,
        pipewire_fifo: None,
        install_hint,
        setup_url: None,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum PrivilegedRunOutcome {
    Succeeded,
    Cancelled,
    Failed {
        message: String,
        failed_step: Option<String>,
    },
}

fn run_privileged(action: &str, script: &str, prompt: &str) -> PrivilegedRunOutcome {
    use crate::remote_access::macos_administrator::{
        run_as_administrator_or_osascript, AdministratorFallbackOutcome,
    };
    match run_as_administrator_or_osascript(script, prompt) {
        AdministratorFallbackOutcome::Succeeded => PrivilegedRunOutcome::Succeeded,
        AdministratorFallbackOutcome::Cancelled => PrivilegedRunOutcome::Cancelled,
        AdministratorFallbackOutcome::FailedDirect(detail) => {
            let log_detail = detail.as_deref().unwrap_or("no command output");
            super::super::helper::trail(&format!(
                "GhostexMicrophone.driver {action} failed: {log_detail}"
            ));
            let failed_step = detail.as_deref().and_then(extract_failed_step);
            let message = match detail {
                Some(detail) => {
                    format!("macOS did not allow the change or a driver step failed ({detail}).")
                }
                None => "macOS did not allow the change or the driver step failed.".to_string(),
            };
            PrivilegedRunOutcome::Failed {
                message,
                failed_step,
            }
        }
        AdministratorFallbackOutcome::LaunchFailed(error) => {
            super::super::helper::trail(&format!(
                "GhostexMicrophone.driver {action} prompt error: {error}"
            ));
            PrivilegedRunOutcome::Failed {
                message: format!("Could not open administrator prompt: {error}"),
                failed_step: None,
            }
        }
        AdministratorFallbackOutcome::FallbackFailed(detail) => {
            super::super::helper::trail(&format!(
                "GhostexMicrophone.driver {action} osascript failed: {detail}"
            ));
            let failed_step = extract_failed_step(&detail);
            PrivilegedRunOutcome::Failed {
                message: format!("Administrator step failed: {detail}"),
                failed_step,
            }
        }
    }
}

fn is_post_install_reload_step(step: Option<&str>) -> bool {
    matches!(step, Some("find-coreaudiod" | "reload-coreaudio"))
}

fn classify_install_outcome(
    run_result: PrivilegedRunOutcome,
    now: MicDriverStatus,
    was_loaded_before: bool,
) -> MicActionOutcome {
    match run_result {
        PrivilegedRunOutcome::Cancelled => MicActionOutcome {
            outcome: "cancelled".into(),
            message: "Driver installation was cancelled.".into(),
            status: now,
        },
        PrivilegedRunOutcome::Succeeded => {
            if now.driver_loaded {
                MicActionOutcome {
                    outcome: "installed".into(),
                    message: "Ghostex Microphone is installed and ready.".into(),
                    status: now,
                }
            } else if now.driver_installed {
                MicActionOutcome {
                    outcome: "reloadNeeded".into(),
                    message: STILL_NOT_LOADED_MESSAGE.into(),
                    status: now,
                }
            } else {
                MicActionOutcome {
                    outcome: "failed".into(),
                    message: "Ghostex Microphone could not be installed.".into(),
                    status: now,
                }
            }
        }
        PrivilegedRunOutcome::Failed {
            message,
            failed_step,
        } => {
            // Only the Core Audio reload steps (`find-coreaudiod`, `reload-coreaudio`) run after
            // the verified driver has been moved into /Library/Audio/Plug-Ins/HAL/. Every earlier
            // failure (refused password, copy, codesign, move, etc.) MUST stay `failed`,
            // regardless of any older driver already on disk or loaded.
            if is_post_install_reload_step(failed_step.as_deref()) {
                if now.driver_loaded && !was_loaded_before {
                    MicActionOutcome {
                        outcome: "installed".into(),
                        message: "Ghostex Microphone is installed and ready.".into(),
                        status: now,
                    }
                } else if now.driver_installed {
                    MicActionOutcome {
                        outcome: "reloadNeeded".into(),
                        message: STILL_NOT_LOADED_MESSAGE.into(),
                        status: now,
                    }
                } else {
                    MicActionOutcome {
                        outcome: "failed".into(),
                        message,
                        status: now,
                    }
                }
            } else {
                MicActionOutcome {
                    outcome: "failed".into(),
                    message,
                    status: now,
                }
            }
        }
    }
}

fn classify_reload_outcome(
    run_result: PrivilegedRunOutcome,
    now: MicDriverStatus,
) -> MicActionOutcome {
    match run_result {
        PrivilegedRunOutcome::Cancelled => MicActionOutcome {
            outcome: "cancelled".into(),
            message: "Restarting sound was cancelled.".into(),
            status: now,
        },
        PrivilegedRunOutcome::Succeeded => {
            if now.driver_loaded {
                MicActionOutcome {
                    outcome: "reloaded".into(),
                    message: "Sound restarted. Ghostex Microphone is ready.".into(),
                    status: now,
                }
            } else if now.driver_installed {
                MicActionOutcome {
                    outcome: "reloadNeeded".into(),
                    message: STILL_NOT_LOADED_MESSAGE.into(),
                    status: now,
                }
            } else {
                MicActionOutcome {
                    outcome: "failed".into(),
                    message: "Ghostex Microphone is not installed.".into(),
                    status: now,
                }
            }
        }
        PrivilegedRunOutcome::Failed {
            message,
            failed_step,
        } => {
            if is_post_install_reload_step(failed_step.as_deref()) {
                if now.driver_loaded {
                    MicActionOutcome {
                        outcome: "reloaded".into(),
                        message: "Sound restarted. Ghostex Microphone is ready.".into(),
                        status: now,
                    }
                } else if now.driver_installed {
                    MicActionOutcome {
                        outcome: "reloadNeeded".into(),
                        message: STILL_NOT_LOADED_MESSAGE.into(),
                        status: now,
                    }
                } else {
                    MicActionOutcome {
                        outcome: "failed".into(),
                        message,
                        status: now,
                    }
                }
            } else {
                MicActionOutcome {
                    outcome: "failed".into(),
                    message,
                    status: now,
                }
            }
        }
    }
}

pub(super) fn install() -> MicActionOutcome {
    let policy = match current_exe_signature_policy() {
        Ok(policy) => policy,
        Err(err) => {
            return MicActionOutcome {
                outcome: "failed".into(),
                message: err,
                status: status(),
            };
        }
    };
    let Some(bundle) = bundled_driver_path_for_policy(Some(&policy)) else {
        return MicActionOutcome {
            outcome: "failed".into(),
            message: "This Ghostex build does not include GhostexMicrophone.driver.".into(),
            status: status(),
        };
    };
    if let Err(err) = validate_driver_bundle_structure(&bundle)
        .and_then(|()| verify_codesign_with_policy(&bundle, &policy))
    {
        return MicActionOutcome {
            outcome: "failed".into(),
            message: err,
            status: status(),
        };
    }
    let script = match build_macos_install_script(&bundle, &policy) {
        Ok(s) => s,
        Err(err) => {
            return MicActionOutcome {
                outcome: "failed".into(),
                message: err,
                status: status(),
            };
        }
    };
    let was_loaded_before = probe_coreaudio_devices().is_some_and(|probe| probe.driver_loaded);
    super::super::helper::trail("installing GhostexMicrophone.driver (user admin prompt)");
    let run_result = run_privileged("install", &script, INSTALL_PROMPT);
    if matches!(run_result, PrivilegedRunOutcome::Succeeded) {
        // Wait briefly for coreaudiod to come back up and register both devices.
        wait_for_driver_loaded(true);
    }
    let outcome = classify_install_outcome(run_result, status(), was_loaded_before);
    if outcome.outcome == "reloadNeeded" {
        eprintln!(
            "[gxserver] GhostexMicrophone.driver is on disk and valid, but Core Audio did not register it within {}s",
            DRIVER_LOAD_WAIT.as_secs()
        );
        super::super::helper::trail(
            "GhostexMicrophone.driver installed on disk, waiting on Core Audio reload",
        );
    }
    outcome
}

pub(super) fn reload() -> MicActionOutcome {
    let install_path = Path::new(MACOS_DRIVER_INSTALL_PATH);
    let policy = current_exe_signature_policy().ok();
    if !installed_driver_is_valid(install_path, policy.as_ref()) {
        return MicActionOutcome {
            outcome: "failed".into(),
            message: "Ghostex Microphone is not installed yet. Install it first.".into(),
            status: status(),
        };
    }
    let script = build_macos_reload_script();
    super::super::helper::trail(
        "reloading Core Audio for GhostexMicrophone.driver (user admin prompt)",
    );
    let run_result = run_privileged("reload", &script, RELOAD_PROMPT);
    if matches!(run_result, PrivilegedRunOutcome::Succeeded) {
        wait_for_driver_loaded(true);
    }
    let outcome = classify_reload_outcome(run_result, status());
    if outcome.outcome == "reloadNeeded" {
        eprintln!(
            "[gxserver] Core Audio reload ran, but GhostexMicrophone.driver did not register within {}s",
            DRIVER_LOAD_WAIT.as_secs()
        );
        super::super::helper::trail(
            "Core Audio reload completed, but GhostexMicrophone.driver still not loaded",
        );
    }
    outcome
}

pub(super) fn uninstall() -> MicActionOutcome {
    if !Path::new(MACOS_DRIVER_INSTALL_PATH).exists() {
        return MicActionOutcome {
            outcome: "uninstalled".into(),
            message: "Ghostex Microphone is not installed.".into(),
            status: status(),
        };
    }
    let script = build_macos_uninstall_script();
    super::super::helper::trail("uninstalling GhostexMicrophone.driver (user admin prompt)");
    match run_privileged("uninstall", &script, UNINSTALL_PROMPT) {
        PrivilegedRunOutcome::Cancelled => MicActionOutcome {
            outcome: "cancelled".into(),
            message: "Driver removal was cancelled.".into(),
            status: status(),
        },
        PrivilegedRunOutcome::Failed { message, .. } => MicActionOutcome {
            outcome: "failed".into(),
            message,
            status: status(),
        },
        PrivilegedRunOutcome::Succeeded => {
            wait_for_driver_loaded(false);
            MicActionOutcome {
                outcome: "uninstalled".into(),
                message: "Ghostex Microphone was removed.".into(),
                status: status(),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::signature::MACOS_DRIVER_BUNDLE_ID;
    use super::*;

    fn macos_status(installed: bool, loaded: bool) -> MicDriverStatus {
        MicDriverStatus {
            platform: "macos".to_string(),
            backend: if installed || loaded {
                "ghostex-driver".to_string()
            } else {
                "none".to_string()
            },
            ready: loaded,
            driver_installed: installed,
            driver_loaded: loaded,
            driver_bundled: true,
            install_hint: (installed && !loaded).then(|| INSTALLED_NEEDS_RELOAD_HINT.to_string()),
            ..Default::default()
        }
    }

    fn failed_run(detail: &str) -> PrivilegedRunOutcome {
        PrivilegedRunOutcome::Failed {
            message: format!("macOS did not allow the change or a driver step failed ({detail})."),
            failed_step: extract_failed_step(detail),
        }
    }

    #[test]
    fn install_and_reload_distinguish_installed_needing_reload_from_install_failure() {
        // Driver copied and valid on disk, and ONLY `reload-coreaudio` failed or timed out:
        // must report `reloadNeeded` (never `failed` / never "Reinstall" / never "Core Audio").
        let installed_not_loaded = macos_status(true, false);
        let after_reload_err = classify_install_outcome(
            failed_run("exit 1: ghostex-mic-step-failed: reload-coreaudio (exit 1)"),
            installed_not_loaded.clone(),
            false,
        );
        assert_eq!(after_reload_err.outcome, "reloadNeeded");
        assert!(after_reload_err
            .message
            .contains("Restart this Mac to finish."));
        assert!(!after_reload_err.message.contains("Reinstall"));
        assert!(!after_reload_err.message.contains("Core Audio"));
        for prompt in [INSTALL_PROMPT, RELOAD_PROMPT, UNINSTALL_PROMPT] {
            assert!(!prompt.contains("Core Audio"), "{prompt}");
            assert!(prompt.contains("Sound stops for a moment"), "{prompt}");
        }

        let after_timeout = classify_install_outcome(
            PrivilegedRunOutcome::Succeeded,
            installed_not_loaded.clone(),
            false,
        );
        assert_eq!(after_timeout.outcome, "reloadNeeded");

        // Update over an already-loaded driver where `reload-coreaudio` fails: old driver is still
        // in memory, so report `reloadNeeded` rather than falsely claiming the update is active.
        let update_reload_failed = classify_install_outcome(
            failed_run("exit 1: ghostex-mic-step-failed: reload-coreaudio (exit 1)"),
            macos_status(true, true),
            true,
        );
        assert_eq!(update_reload_failed.outcome, "reloadNeeded");

        // Driver NOT on disk when admin step failed: genuine install failure.
        let missing = macos_status(false, false);
        let real_fail = classify_install_outcome(
            failed_run("exit 1: ghostex-mic-step-failed: codesign (exit 1)"),
            missing,
            false,
        );
        assert_eq!(real_fail.outcome, "failed");
        assert!(real_fail.message.contains("codesign"));

        // Good reload transitions cleanly to `reloaded` with ready status.
        let loaded = macos_status(true, true);
        let reloaded = classify_reload_outcome(PrivilegedRunOutcome::Succeeded, loaded);
        assert_eq!(reloaded.outcome, "reloaded");
        assert!(reloaded.status.driver_loaded);

        // Reload attempt that still didn't load stays `reloadNeeded`.
        let still_waiting =
            classify_reload_outcome(PrivilegedRunOutcome::Succeeded, installed_not_loaded);
        assert_eq!(still_waiting.outcome, "reloadNeeded");
    }

    #[test]
    fn fallback_device_stays_ready_with_reload_hint_when_driver_installed_not_loaded() {
        let (backend, ready, device_name, install_hint) =
            resolve_macos_driver_fields(true, false, Some("BlackHole 2ch".into()));
        assert!(
            ready,
            "fallback microphone must remain usable while driver waits on reload"
        );
        assert_eq!(backend, "virtual-cable");
        assert_eq!(device_name.as_deref(), Some("BlackHole 2ch"));
        assert!(
            install_hint
                .as_deref()
                .is_some_and(|h| h.contains("Restart sound")),
            "expected restart-sound hint beside fallback, got: {install_hint:?}"
        );
    }

    #[test]
    fn non_reload_failures_stay_failed_even_when_driver_is_already_on_disk_or_loaded() {
        let already_loaded = macos_status(true, true);
        let already_installed = macos_status(true, false);

        // Wrong password (AuthorizationCopyRights refused) during Update over a loaded driver
        // must fail visibly, never report "installed".
        let denied_update = classify_install_outcome(
            failed_run("AuthorizationCopyRights returned -60005"),
            already_loaded.clone(),
            true,
        );
        assert_eq!(denied_update.outcome, "failed", "{denied_update:?}");

        // Staging codesign failure during Update over an installed-not-loaded driver must fail,
        // never masquerade as reloadNeeded.
        let codesign_fail = classify_install_outcome(
            failed_run("exit 1: ghostex-mic-step-failed: codesign (exit 1)"),
            already_installed.clone(),
            false,
        );
        assert_eq!(codesign_fail.outcome, "failed", "{codesign_fail:?}");

        // Staging copy failure over a loaded driver must fail.
        let copy_fail = classify_install_outcome(
            failed_run("exit 1: ghostex-mic-step-failed: copy (exit 1)"),
            already_loaded.clone(),
            true,
        );
        assert_eq!(copy_fail.outcome, "failed", "{copy_fail:?}");

        // `find-coreaudiod` runs after the verified driver is already in HAL, so failing only
        // there means the driver is installed and needs a reload (never "Couldn't install").
        let pgrep_fail_install = classify_install_outcome(
            failed_run("exit 2: ghostex-mic-step-failed: find-coreaudiod (exit 2)"),
            already_installed.clone(),
            false,
        );
        assert_eq!(
            pgrep_fail_install.outcome, "reloadNeeded",
            "{pgrep_fail_install:?}"
        );

        // Denied password during Restart sound must also fail, never report reloadNeeded/reloaded.
        let denied_reload = classify_reload_outcome(
            failed_run("AuthorizationCopyRights returned -60005"),
            already_installed.clone(),
        );
        assert_eq!(denied_reload.outcome, "failed", "{denied_reload:?}");

        // `find-coreaudiod` during Restart sound with a valid driver on disk also stays
        // `reloadNeeded` (the driver is installed; restarting sound/Mac finishes setup).
        let pgrep_fail_reload = classify_reload_outcome(
            failed_run("exit 2: ghostex-mic-step-failed: find-coreaudiod (exit 2)"),
            already_installed,
        );
        assert_eq!(
            pgrep_fail_reload.outcome, "reloadNeeded",
            "{pgrep_fail_reload:?}"
        );
    }

    #[test]
    fn macos_codesign_policy_rejects_adhoc_driver_when_developer_id_required() {
        let dir =
            std::env::temp_dir().join(format!("ghostex-mic-sign-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let bundle = dir.join(MACOS_DRIVER_NAME);
        let macos_dir = bundle.join("Contents/MacOS");
        std::fs::create_dir_all(&macos_dir).unwrap();
        // Copy a tiny signed system Mach-O so `codesign --force --sign -` creates a real ad-hoc bundle.
        std::fs::copy("/usr/bin/true", macos_dir.join("GhostexMicrophone")).unwrap();
        std::fs::write(
            bundle.join("Contents/Info.plist"),
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleExecutable</key><string>GhostexMicrophone</string>
<key>CFBundleIdentifier</key><string>com.madda.ghostex.microphone.driver</string>
<key>CFBundlePackageType</key><string>BNDL</string>
<key>CFBundleShortVersionString</key><string>1.0.0</string>
</dict></plist>"#,
        )
        .unwrap();
        let sign = Command::new("/usr/bin/codesign")
            .args([
                "--force",
                "--deep",
                "--sign",
                "-",
                "--identifier",
                MACOS_DRIVER_BUNDLE_ID,
            ])
            .arg(&bundle)
            .output()
            .expect("codesign ad-hoc");
        assert!(sign.status.success(), "{sign:?}");

        // Under both Developer ID and Apple Development policies, an ad-hoc bundle MUST be rejected.
        let dev_id_policy = DriverSignaturePolicy::DeveloperId {
            team_id: "RELTEAM456".into(),
        };
        assert!(verify_codesign_with_policy(&bundle, &dev_id_policy).is_err());

        let apple_dev_policy = DriverSignaturePolicy::AppleDevelopment {
            team_id: "DEVTEAM123".into(),
        };
        assert!(verify_codesign_with_policy(&bundle, &apple_dev_policy).is_err());

        // Under AdHocDevBuild, matching bundle identifier passes.
        assert!(
            verify_codesign_with_policy(&bundle, &DriverSignaturePolicy::AdHocDevBuild).is_ok()
        );

        // Re-sign with a foreign identifier: even AdHocDevBuild MUST reject it.
        let foreign = Command::new("/usr/bin/codesign")
            .args([
                "--force",
                "--deep",
                "--sign",
                "-",
                "--identifier",
                "com.evil.other.driver",
            ])
            .arg(&bundle)
            .output()
            .expect("codesign foreign");
        assert!(foreign.status.success());
        assert!(
            verify_codesign_with_policy(&bundle, &DriverSignaturePolicy::AdHocDevBuild).is_err()
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn macos_status_probes_coreaudio_without_prompting() {
        let st = status();
        assert_eq!(st.platform, "macos");
        assert!(matches!(
            st.backend.as_str(),
            "ghostex-driver" | "virtual-cable" | "none"
        ));
    }
}
