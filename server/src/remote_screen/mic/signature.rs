//! Bundle validation, macOS code-signature policy parsing/requirements, and atomic root
//! install/reload/uninstall shell scripts for `GhostexMicrophone.driver`.

use std::path::Path;

pub(super) const MACOS_DRIVER_NAME: &str = "GhostexMicrophone.driver";
pub(super) const MACOS_DRIVER_BUNDLE_ID: &str = "com.madda.ghostex.microphone.driver";
pub(super) const MACOS_DRIVER_INSTALL_DIR: &str = "/Library/Audio/Plug-Ins/HAL";
pub(super) const MACOS_DRIVER_INSTALL_PATH: &str =
    "/Library/Audio/Plug-Ins/HAL/GhostexMicrophone.driver";

pub(super) const STEP_FAILED_PREFIX: &str = "ghostex-mic-step-failed:";

/// Shell helper prepended to root driver scripts so every failed step writes its exact name and
/// exit status to stderr (captured into the gxserver log by `macos_administrator.rs`).
const STEP_HELPER: &str =
    "run_step() { __gx_step=\"$1\"; shift; \"$@\" || { __gx_rc=$?; echo \"ghostex-mic-step-failed: $__gx_step (exit $__gx_rc)\" >&2; return \"$__gx_rc\"; }; }";

/// Extracts the failing step name from the last `ghostex-mic-step-failed: <step> (exit N)` marker
/// in captured administrator command output. Returns `None` when the failure happened before any
/// step marker ran (for example, a refused password dialog).
pub(super) fn extract_failed_step(detail: &str) -> Option<String> {
    let (_, after) = detail.rsplit_once(STEP_FAILED_PREFIX)?;
    let step = after.split_whitespace().next()?;
    (!step.is_empty() && step.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
        .then(|| step.to_string())
}

// CDXC:RemoteScreen 2026-12-22 WHY: Two macOS traps broke Core Audio reload after installing or
// removing GhostexMicrophone.driver:
// 1. Since macOS 14.4, `launchctl kickstart -kp system/com.apple.audio.coreaudiod` is refused on
//    the system audio daemon (Apple Stack Exchange 187983, Apple Developer Forums 748228,
//    BlackHole #777).
// 2. `AuthorizationExecuteWithPrivileges` spawns the root shell with effective uid 0 and the
//    caller's real uid (e.g. 501). Apple's `killall` filters processes by `getuid()` (real uid)
//    unless real uid is 0 (apple-oss-distributions/shell_cmds `killall.c`), so `killall -9
//    coreaudiod` found no processes belonging to `_coreaudiod`, exited 1, and left the old
//    `coreaudiod` running without loading the installed plug-in.
// Finding `_coreaudiod`'s exact `coreaudiod` pid(s) via `/usr/bin/pgrep -u _coreaudiod -x
// coreaudiod` (which does not filter by caller uid) and signaling them with `/bin/kill -9` relies
// on `kill(2)`, which checks effective uid 0; launchd immediately respawns `coreaudiod` on demand
// and loads the HAL plug-in. pgrep exit 1 means no matching daemon is running (benign); exit >= 2
// is a real pgrep error and fails explicitly as `find-coreaudiod`.
pub(super) const MACOS_RELOAD_COREAUDIO_SCRIPT: &str =
    "{ __gx_pids=\"$(/usr/bin/pgrep -u _coreaudiod -x coreaudiod)\"; __gx_pgrep_rc=$?; \
     if [ \"$__gx_pgrep_rc\" -gt 1 ]; then echo \"ghostex-mic-step-failed: find-coreaudiod (exit $__gx_pgrep_rc)\" >&2; exit \"$__gx_pgrep_rc\"; fi; \
     if [ -n \"$__gx_pids\" ]; then /bin/kill -9 $__gx_pids || { __gx_rc=$?; echo \"ghostex-mic-step-failed: reload-coreaudio (exit $__gx_rc)\" >&2; exit \"$__gx_rc\"; }; fi; }";

/// Checks whether `bundle_dir` has the expected `GhostexMicrophone.driver` layout and Info.plist
/// bundle identifier. Does not execute anything inside the bundle.
pub(super) fn validate_driver_bundle_structure(bundle_dir: &Path) -> Result<(), String> {
    if !bundle_dir.is_dir() {
        return Err(format!(
            "Driver bundle does not exist: {}",
            bundle_dir.display()
        ));
    }
    let plist_path = bundle_dir.join("Contents/Info.plist");
    let binary_path = bundle_dir.join("Contents/MacOS/GhostexMicrophone");
    if !plist_path.is_file() {
        return Err(format!(
            "Driver bundle is missing Contents/Info.plist: {}",
            bundle_dir.display()
        ));
    }
    if !binary_path.is_file() {
        return Err(format!(
            "Driver bundle is missing Contents/MacOS/GhostexMicrophone: {}",
            bundle_dir.display()
        ));
    }
    let plist = std::fs::read_to_string(&plist_path)
        .map_err(|e| format!("Could not read driver Info.plist: {e}"))?;
    if !plist.contains(MACOS_DRIVER_BUNDLE_ID) {
        return Err(format!(
            "Driver Info.plist does not match expected bundle id {MACOS_DRIVER_BUNDLE_ID}"
        ));
    }
    Ok(())
}

/// Extracts `CFBundleShortVersionString` from a standard XML `Info.plist`.
pub(super) fn read_plist_short_version(bundle_dir: &Path) -> Option<String> {
    let text = std::fs::read_to_string(bundle_dir.join("Contents/Info.plist")).ok()?;
    let key = "<key>CFBundleShortVersionString</key>";
    let after = text.split_once(key)?.1;
    let start = after.find("<string>")? + "<string>".len();
    let rest = &after[start..];
    let end = rest.find("</string>")?;
    let version = rest[..end].trim();
    (!version.is_empty()).then(|| version.to_string())
}

/// Single-quotes a POSIX shell argument safely, refusing NUL bytes and control characters.
fn shell_single_quote(value: &str) -> Result<String, String> {
    if value.bytes().any(|b| b == 0 || b == b'\n' || b == b'\r') {
        return Err("Path contains invalid control characters.".into());
    }
    let escaped = value.replace('\'', "'\"'\"'");
    Ok(format!("'{escaped}'"))
}

/// Code-signature requirement policy applied when installing `GhostexMicrophone.driver` as root.
///
/// Mirrors the repository's Developer ID requirement pattern (`server/src/managed_tools/hex.rs`):
/// - Production / release Ghostex builds (`Developer ID Application`) pin Apple generic anchor,
///   Developer ID Application OIDs (`6.2.6` + `6.1.13`), exact driver bundle identifier, and the
///   exact Apple Team ID that signed the running `gxserver`.
/// - Local Apple-signed builds (`Apple Development`) pin Apple generic anchor, Apple WWDR + Apple
///   Development OIDs (`6.2.1` + `6.1.2`), exact driver bundle identifier, and the exact Apple
///   Team ID that signed the running `gxserver`. A release `DeveloperId` build still refuses any
///   development-signed driver.
/// - Ad-hoc signatures are permitted ONLY when the running `gxserver` binary itself is ad-hoc or
///   unsigned (a local development build), and still pin the driver's bundle identifier.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum DriverSignaturePolicy {
    DeveloperId { team_id: String },
    AppleDevelopment { team_id: String },
    AdHocDevBuild,
}

/// Extracts a valid Apple Developer Team ID (`TeamIdentifier=<10-char alnum>`) from `codesign -dv`
/// stderr output. Returns `None` for `"not set"` or malformed values.
pub(super) fn parse_codesign_team_id(codesign_dv_stderr: &str) -> Option<String> {
    for line in codesign_dv_stderr.lines() {
        let Some(raw) = line.trim().strip_prefix("TeamIdentifier=") else {
            continue;
        };
        let team = raw.trim();
        if !team.is_empty()
            && team != "not set"
            && team.len() <= 32
            && team.bytes().all(|b| b.is_ascii_alphanumeric())
        {
            return Some(team.to_string());
        }
    }
    None
}

/// Extracts the leaf `Authority=` common name (first `Authority=` line) from `codesign -dv` stderr.
pub(super) fn parse_codesign_leaf_authority(codesign_dv_stderr: &str) -> Option<&str> {
    codesign_dv_stderr.lines().find_map(|line| {
        line.trim()
            .strip_prefix("Authority=")
            .map(str::trim)
            .filter(|value| !value.is_empty())
    })
}

/// Derives the driver signature policy from `codesign -dv --verbose=4 <current_exe>` stderr.
/// Reads BOTH the signing certificate kind (`Authority=`) and the Apple Team ID from the running
/// binary's own signature — never guessing Developer ID from `TeamIdentifier` alone — and fails
/// closed on unknown authorities.
pub(super) fn parse_codesign_policy(
    codesign_dv_stderr: &str,
) -> Result<DriverSignaturePolicy, String> {
    let team_id = parse_codesign_team_id(codesign_dv_stderr);
    let leaf_authority = parse_codesign_leaf_authority(codesign_dv_stderr);
    if let Some(team_id) = team_id {
        if let Some(authority) = leaf_authority {
            if authority.starts_with("Developer ID Application:") {
                return Ok(DriverSignaturePolicy::DeveloperId { team_id });
            }
            if authority.starts_with("Apple Development:") {
                return Ok(DriverSignaturePolicy::AppleDevelopment { team_id });
            }
        }
        return Err(
            "Could not verify Ghostex's own signing certificate kind for driver installation."
                .to_string(),
        );
    }
    let lower = codesign_dv_stderr.to_ascii_lowercase();
    if lower.contains("signature=adhoc") || lower.contains("code object is not signed at all") {
        return Ok(DriverSignaturePolicy::AdHocDevBuild);
    }
    Err("Could not verify Ghostex's own signing team for driver installation.".to_string())
}

fn validate_team_id(team_id: &str) -> Result<(), String> {
    if team_id.is_empty()
        || team_id.len() > 32
        || !team_id.bytes().all(|b| b.is_ascii_alphanumeric())
    {
        return Err("Invalid Apple Team Identifier for driver signature policy.".into());
    }
    Ok(())
}

fn macos_cert_chain_clauses(policy: &DriverSignaturePolicy) -> Result<Option<String>, String> {
    let (team_id, ca_oid, leaf_oid) = match policy {
        DriverSignaturePolicy::DeveloperId { team_id } => (team_id, "6.2.6", "6.1.13"),
        DriverSignaturePolicy::AppleDevelopment { team_id } => (team_id, "6.2.1", "6.1.2"),
        DriverSignaturePolicy::AdHocDevBuild => return Ok(None),
    };
    validate_team_id(team_id)?;
    Ok(Some(format!(
        r#"certificate 1[field.1.2.840.113635.100.{ca_oid}] exists and certificate leaf[field.1.2.840.113635.100.{leaf_oid}] exists and certificate leaf[subject.OU] = "{team_id}""#
    )))
}

/// Builds the certificate-chain requirement (without bundle identifier) used to cryptographically
/// verify that the running `gxserver` binary itself actually satisfies its parsed certificate kind.
pub(super) fn build_macos_cert_kind_requirement(
    policy: &DriverSignaturePolicy,
) -> Result<Option<String>, String> {
    Ok(macos_cert_chain_clauses(policy)?
        .map(|clauses| format!("anchor apple generic and {clauses}")))
}

/// Builds the `codesign -R` designated requirement string for `GhostexMicrophone.driver`.
pub(super) fn build_macos_codesign_requirement(
    policy: &DriverSignaturePolicy,
) -> Result<String, String> {
    Ok(match macos_cert_chain_clauses(policy)? {
        Some(clauses) => {
            format!(
                r#"anchor apple generic and identifier "{MACOS_DRIVER_BUNDLE_ID}" and {clauses}"#
            )
        }
        None => format!(r#"identifier "{MACOS_DRIVER_BUNDLE_ID}""#),
    })
}

/// Builds the atomic macOS root shell command that installs `source_bundle` into
/// `/Library/Audio/Plug-Ins/HAL/GhostexMicrophone.driver` and reloads `coreaudiod`.
///
/// Eliminates the pre-prompt TOCTOU window: creates a root-owned `0700` staging parent directory
/// before copying with `ditto` (so unprivileged processes can never open or modify files inside
/// staging even during the copy), normalizes ownership, strips any pre-existing ACLs (`chmod -R -N`
/// so a user-planted write ACE cannot survive), sets permissions (readable by `_coreaudiod`,
/// non-writable by group/other), verifies the staging copy itself against `policy`'s `codesign -R`
/// requirement, and only then swaps it into place (deleting the staging directory on failure).
pub(super) fn build_macos_install_script(
    source_bundle: &Path,
    policy: &DriverSignaturePolicy,
) -> Result<String, String> {
    let src = source_bundle
        .to_str()
        .ok_or_else(|| "Driver path is not valid UTF-8.".to_string())?;
    let quoted_src = shell_single_quote(src)?;
    let requirement = build_macos_codesign_requirement(policy)?;
    let quoted_req = shell_single_quote(&format!("={requirement}"))?;
    let staging_dir = format!("{MACOS_DRIVER_INSTALL_DIR}/.{MACOS_DRIVER_NAME}.staging");
    let staging_bundle = format!("{staging_dir}/{MACOS_DRIVER_NAME}");
    Ok(format!(
        "{STEP_HELPER}; \
         run_step mkdir /bin/mkdir -p '{MACOS_DRIVER_INSTALL_DIR}' && \
         run_step clear-staging /bin/rm -rf '{staging_dir}' && \
         run_step staging-dir /usr/bin/install -d -o root -g wheel -m 0700 '{staging_dir}' && \
         (run_step copy /usr/bin/ditto {quoted_src} '{staging_bundle}' && \
         run_step chown /usr/sbin/chown -R root:wheel '{staging_bundle}' && \
         run_step clear-acl /bin/chmod -R -N '{staging_bundle}' && \
         run_step chmod /bin/chmod -R a+rX,go-w '{staging_bundle}' && \
         (/usr/bin/xattr -dr com.apple.quarantine '{staging_bundle}' >/dev/null 2>&1 || true) && \
         run_step codesign /usr/bin/codesign --verify --deep --strict -R {quoted_req} '{staging_bundle}' && \
         run_step remove-old /bin/rm -rf '{MACOS_DRIVER_INSTALL_PATH}' && \
         run_step move /bin/mv '{staging_bundle}' '{MACOS_DRIVER_INSTALL_PATH}' || \
         {{ __gx_rc=$?; /bin/rm -rf '{staging_dir}'; exit \"$__gx_rc\"; }}) && \
         run_step cleanup-staging /bin/rm -rf '{staging_dir}' && \
         {MACOS_RELOAD_COREAUDIO_SCRIPT}"
    ))
}

/// Builds the macOS root shell command that reloads `coreaudiod` without modifying the driver
/// already installed in `/Library/Audio/Plug-Ins/HAL/GhostexMicrophone.driver`.
pub(super) fn build_macos_reload_script() -> String {
    MACOS_RELOAD_COREAUDIO_SCRIPT.to_string()
}

/// Builds the macOS root shell command that removes `/Library/Audio/Plug-Ins/HAL/GhostexMicrophone.driver`
/// and reloads `coreaudiod`.
pub(super) fn build_macos_uninstall_script() -> String {
    format!(
        "{STEP_HELPER}; \
         run_step remove-driver /bin/rm -rf '{MACOS_DRIVER_INSTALL_PATH}' && \
         {MACOS_RELOAD_COREAUDIO_SCRIPT}"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn macos_install_reload_and_uninstall_scripts_avoid_kickstart_and_killall() {
        let policy = DriverSignaturePolicy::DeveloperId {
            team_id: "RELTEAM456".to_string(),
        };
        let script = build_macos_install_script(
            Path::new("/Applications/Ghostex.app/Contents/Resources/GhostexMicrophone.driver"),
            &policy,
        )
        .expect("valid path");
        assert!(script.contains("/Library/Audio/Plug-Ins/HAL/GhostexMicrophone.driver"));
        assert!(script.contains("/usr/bin/install -d -o root -g wheel -m 0700"));
        assert!(script.contains(
            "/usr/bin/ditto '/Applications/Ghostex.app/Contents/Resources/GhostexMicrophone.driver'"
        ));
        assert!(script.contains("chown -R root:wheel"));
        assert!(script.contains("/bin/chmod -R -N '"));
        assert!(script.contains("chmod -R a+rX,go-w"));
        assert!(script.contains("/usr/bin/codesign --verify --deep --strict -R '=anchor apple generic and identifier \"com.madda.ghostex.microphone.driver\""));
        assert!(script.contains("certificate 1[field.1.2.840.113635.100.6.2.6] exists"));
        assert!(script.contains("certificate leaf[field.1.2.840.113635.100.6.1.13] exists"));
        assert!(script.contains("certificate leaf[subject.OU] = \"RELTEAM456\""));
        // Verify root-owned 0700 dir is created BEFORE ditto, ACLs are stripped AFTER chown and
        // BEFORE chmod/codesign, codesign runs BEFORE mv into HAL, and reload runs AFTER mv.
        let install_dir_idx = script
            .find("/usr/bin/install -d -o root -g wheel -m 0700")
            .unwrap();
        let ditto_idx = script.find("/usr/bin/ditto").unwrap();
        let chown_idx = script.find("chown -R root:wheel").unwrap();
        let clear_acl_idx = script.find("/bin/chmod -R -N").unwrap();
        let chmod_idx = script.find("/bin/chmod -R a+rX,go-w").unwrap();
        let verify_idx = script.find("/usr/bin/codesign --verify").unwrap();
        let mv_idx = script.find("/bin/mv '").unwrap();
        let reload_idx = script
            .find("/usr/bin/pgrep -u _coreaudiod -x coreaudiod")
            .unwrap();
        assert!(
            install_dir_idx < ditto_idx
                && ditto_idx < chown_idx
                && chown_idx < clear_acl_idx
                && clear_acl_idx < chmod_idx
                && chmod_idx < verify_idx
                && verify_idx < mv_idx
                && mv_idx < reload_idx
        );

        let dev_policy = DriverSignaturePolicy::AppleDevelopment {
            team_id: "DEVTEAM123".to_string(),
        };
        let dev_script = build_macos_install_script(
            Path::new("/Users/example/Applications/Ghostex-Dev.app/Contents/Resources/GhostexMicrophone.driver"),
            &dev_policy,
        )
        .expect("valid apple dev path");
        assert!(dev_script.contains("certificate 1[field.1.2.840.113635.100.6.2.1] exists"));
        assert!(dev_script.contains("certificate leaf[field.1.2.840.113635.100.6.1.2] exists"));
        assert!(dev_script.contains("certificate leaf[subject.OU] = \"DEVTEAM123\""));

        let reload = build_macos_reload_script();
        let uninstall = build_macos_uninstall_script();
        assert!(uninstall
            .contains("/bin/rm -rf '/Library/Audio/Plug-Ins/HAL/GhostexMicrophone.driver'"));

        // Neither launchctl kickstart (refused since macOS 14.4) nor killall (uses real uid
        // under AuthorizationExecuteWithPrivileges) may appear in install, reload, or uninstall.
        for candidate in [&script, &dev_script, &reload, &uninstall] {
            assert!(!candidate.contains("kickstart"), "{candidate}");
            assert!(!candidate.contains("killall"), "{candidate}");
            assert!(
                candidate.contains("/usr/bin/pgrep -u _coreaudiod -x coreaudiod"),
                "{candidate}"
            );
            assert!(candidate.contains("/bin/kill -9"), "{candidate}");
            assert!(
                candidate.contains("ghostex-mic-step-failed: reload-coreaudio"),
                "{candidate}"
            );
            #[cfg(target_os = "macos")]
            {
                let syntax = std::process::Command::new("/bin/sh")
                    .args(["-n", "-c", candidate])
                    .output()
                    .expect("sh -n");
                assert!(syntax.status.success(), "{syntax:?}");
            }
        }

        // Control characters and invalid team IDs must be rejected.
        assert!(build_macos_install_script(Path::new("/tmp/bad\nrm -rf /"), &policy).is_err());
        assert!(build_macos_install_script(
            Path::new("/Applications/Ghostex.app/Contents/Resources/GhostexMicrophone.driver"),
            &DriverSignaturePolicy::DeveloperId {
                team_id: "BAD\"TEAM".into()
            }
        )
        .is_err());
        assert!(build_macos_install_script(
            Path::new("/Applications/Ghostex.app/Contents/Resources/GhostexMicrophone.driver"),
            &DriverSignaturePolicy::AppleDevelopment {
                team_id: "BAD\"TEAM".into()
            }
        )
        .is_err());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn reload_script_pattern_signals_target_by_pid_handles_absent_and_logs_kill_failure() {
        use std::process::{Command, Stdio};

        // 1. Live non-root contrast: `pgrep -u _coreaudiod -x coreaudiod` finds `_coreaudiod`'s
        // daemon even when caller's real uid is not 0, whereas `killall` filters by caller's
        // `getuid()` and fails with "No matching processes belonging to you were found".
        let pgrep_out = Command::new("/usr/bin/pgrep")
            .args(["-u", "_coreaudiod", "-x", "coreaudiod"])
            .output()
            .expect("pgrep runs");
        if pgrep_out.status.success() {
            let killall_out = Command::new("/usr/bin/killall")
                .args(["-s", "-0", "coreaudiod"])
                .output()
                .expect("killall runs");
            assert!(
                !killall_out.status.success(),
                "unprivileged killall filters by getuid() and cannot see _coreaudiod"
            );
        }

        // 2. When no process matches, the exact reload template exits 0 cleanly.
        let absent_cmd = MACOS_RELOAD_COREAUDIO_SCRIPT.replace(
            "/usr/bin/pgrep -u _coreaudiod -x coreaudiod",
            "/usr/bin/pgrep -x ghostex_nonexistent_audio_daemon_xyz",
        );
        let absent = Command::new("/bin/sh")
            .args(["-c", &absent_cmd])
            .output()
            .expect("sh absent");
        assert!(absent.status.success(), "{absent:?}");

        // 3. When a target pid exists, the exact reload template signals it with `/bin/kill -9`.
        let mut victim = Command::new("/bin/sleep")
            .arg("30")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn sleep");
        let victim_pid = victim.id();
        let kill_cmd = MACOS_RELOAD_COREAUDIO_SCRIPT.replace(
            "/usr/bin/pgrep -u _coreaudiod -x coreaudiod",
            &format!("echo {victim_pid}"),
        );
        let killed = Command::new("/bin/sh")
            .args(["-c", &kill_cmd])
            .output()
            .expect("sh kill");
        let victim_status = victim.wait().expect("wait victim");
        assert!(killed.status.success(), "{killed:?}");
        assert!(!victim_status.success(), "victim should have been killed");

        // 4. When `/bin/kill -9` fails, the reload script logs the failing step name and exits != 0.
        let fail_cmd = MACOS_RELOAD_COREAUDIO_SCRIPT.replace(
            "/usr/bin/pgrep -u _coreaudiod -x coreaudiod",
            "echo 99999999",
        );
        let failed = Command::new("/bin/sh")
            .args(["-c", &fail_cmd])
            .output()
            .expect("sh fail");
        assert!(!failed.status.success(), "{failed:?}");
        let stderr = String::from_utf8_lossy(&failed.stderr);
        assert!(
            stderr.contains("ghostex-mic-step-failed: reload-coreaudio"),
            "expected step marker in stderr, got: {stderr}"
        );

        // 5. When `pgrep` itself errors (exit >= 2, e.g. unknown user), the reload script must
        // fail with `find-coreaudiod`, never swallow the error and exit 0.
        let pgrep_err_cmd =
            MACOS_RELOAD_COREAUDIO_SCRIPT.replace("_coreaudiod", "ghostex_nonexistent_user_xyz");
        let pgrep_err = Command::new("/bin/sh")
            .args(["-c", &pgrep_err_cmd])
            .output()
            .expect("sh pgrep err");
        assert!(
            !pgrep_err.status.success(),
            "pgrep error (exit >= 2) must fail reload: {pgrep_err:?}"
        );
        let pgrep_stderr = String::from_utf8_lossy(&pgrep_err.stderr);
        assert!(
            pgrep_stderr.contains("ghostex-mic-step-failed: find-coreaudiod"),
            "expected find-coreaudiod step marker in stderr, got: {pgrep_stderr}"
        );
    }

    #[test]
    fn extracts_last_failed_step_marker_and_ignores_non_step_errors() {
        assert_eq!(
            extract_failed_step(
                "exit 1: kill: 99999999: No such process | ghostex-mic-step-failed: reload-coreaudio (exit 1)"
            )
            .as_deref(),
            Some("reload-coreaudio")
        );
        assert_eq!(
            extract_failed_step(
                "pgrep: unknown user\nghostex-mic-step-failed: find-coreaudiod (exit 2) (2)"
            )
            .as_deref(),
            Some("find-coreaudiod")
        );
        assert_eq!(
            extract_failed_step("AuthorizationCopyRights returned -60005"),
            None
        );
    }

    #[test]
    fn parses_codesign_team_policy_and_fails_closed() {
        let release = "Executable=/Applications/Ghostex.app/Contents/MacOS/Ghostex\n\
                       Authority=Developer ID Application: Example Corp (RELTEAM456)\n\
                       Authority=Developer ID Certification Authority\n\
                       Authority=Apple Root CA\n\
                       TeamIdentifier=RELTEAM456\n";
        assert_eq!(
            parse_codesign_policy(release).unwrap(),
            DriverSignaturePolicy::DeveloperId {
                team_id: "RELTEAM456".into()
            }
        );

        let apple_dev = "Executable=/Users/example/Applications/Ghostex-Dev.app/Contents/Resources/Web/gxserver/GhostexServer.app/Contents/MacOS/gxserver\n\
                         Authority=Apple Development: Example Dev (CERTID9876)\n\
                         Authority=Apple Worldwide Developer Relations Certification Authority\n\
                         Authority=Apple Root CA\n\
                         TeamIdentifier=DEVTEAM123\n";
        assert_eq!(
            parse_codesign_policy(apple_dev).unwrap(),
            DriverSignaturePolicy::AppleDevelopment {
                team_id: "DEVTEAM123".into()
            }
        );

        let adhoc = "Executable=/tmp/gxserver\nSignature=adhoc\nTeamIdentifier=not set\n";
        assert_eq!(
            parse_codesign_policy(adhoc).unwrap(),
            DriverSignaturePolicy::AdHocDevBuild
        );

        // Fail closed: TeamIdentifier alone without a recognized leaf Authority must be rejected.
        let team_only = "Executable=/tmp/gxserver\nTeamIdentifier=RELTEAM456\n";
        assert!(parse_codesign_policy(team_only).is_err());

        let unknown_authority = "Executable=/tmp/gxserver\n\
                                 Authority=3rd Party Mac Developer Application: Example (RELTEAM456)\n\
                                 TeamIdentifier=RELTEAM456\n";
        assert!(parse_codesign_policy(unknown_authority).is_err());

        let unknown = "Executable=/tmp/gxserver\nTeamIdentifier=not set\n";
        assert!(parse_codesign_policy(unknown).is_err());
    }

    #[test]
    fn validates_driver_bundle_and_reads_short_version() {
        let dir =
            std::env::temp_dir().join(format!("ghostex-mic-bundle-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let macos_dir = dir.join("Contents/MacOS");
        std::fs::create_dir_all(&macos_dir).unwrap();
        std::fs::write(macos_dir.join("GhostexMicrophone"), b"stub").unwrap();
        std::fs::write(
            dir.join("Contents/Info.plist"),
            r#"<?xml version="1.0"?>
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>com.madda.ghostex.microphone.driver</string>
<key>CFBundleShortVersionString</key><string>1.0.0</string>
</dict></plist>"#,
        )
        .unwrap();

        assert!(validate_driver_bundle_structure(&dir).is_ok());
        assert_eq!(read_plist_short_version(&dir).as_deref(), Some("1.0.0"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
