//! A phone pairing with a Windows computer whose SSH server is off: approving the phone sets SSH up
//! and adds the phone's key behind one Windows administrator prompt.
//!
//! CDXC:RemotePairing 2026-12-06 DECISION:
//! User (Q9 "One prompt on phone approval", after Windows phone pairing measured 17% against 26% on
//! macOS and 31% on Linux): on Windows the phone's code shows right away, without the separate Turn
//! on SSH click, and the phone's approval card says that Approve installs and starts OpenSSH Server,
//! allows it in the firewall and adds the phone's key in one administrator prompt; that one prompt
//! then does all of it. Supersedes, for phones on native Windows only, the GitHub #663 rule
//! (CDXC:RemotePairing 2026-11-18 DECISION in apps/desktop/src/app/window/connect_device_modal.rs)
//! that this computer's code waits for Turn on SSH: the Approve is the user agreeing, and nothing
//! is installed before it. Computers, macOS, Linux and a gxserver in WSL (a Linux build, which turns
//! on WSL's own server) keep Turn on SSH. The promise is decided when the card is made and kept in
//! the approval's own params (`setsUpSsh`), so the card's words and what Approve does can't differ:
//! a card made while SSH was on adds the key only, as before. Phones need nothing new: they pair
//! and ask exactly as 11.2.1 does, and the setup runs while their asks hear "pending".
//! WHY one elevated run: an administrator account's keys live in
//! `administrators_authorized_keys`, which only an elevated process may write
//! (windows_authorized_keys.rs), so turning SSH on and adding the key separately meant two prompts.
//! SEE-ALSO: server/src/remote_access/ssh_enable.rs (`windows_enable::SETUP_STEPS`),
//! server/src/remote_access/pair_device.rs (`begin_pairing`, `finish_pairing`),
//! server/src/remote_access/ssh_status.rs (`phoneApprovalSetsUp`),
//! apps/desktop/src/app/window/connect_device_modal.rs (`own_code_needs_ssh`, `ask_body`).
#![cfg_attr(not(windows), allow(dead_code))]

use std::path::Path;

use anyhow::{bail, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::Value;

use super::authorized_keys::AdministratorApprovalDeclined;
use super::ssh_enable::windows_enable;
use super::ssh_status::{ssh_port_accepts_connections, DEFAULT_SSH_PORT};
use super::windows_elevation::{run_elevated_powershell, EXIT_UAC_CANCELLED};

/// The approval param that records the card promised the SSH setup.
pub(crate) const SETS_UP_SSH_PARAM: &str = "setsUpSsh";

/// What the phone's approval card adds when Approve also sets SSH up.
pub(crate) const APPROVAL_DETAIL: &str = "SSH is off on this computer, so Approve also installs and starts Windows' OpenSSH Server, allows it in the firewall and adds the phone's key, after one Windows administrator prompt on this computer. The first install can take a few minutes.";

/// Whether this computer's own code may show while SSH is off, because a phone's approval sets SSH
/// up (`ssh.phoneApprovalSetsUp` of `/api/remoteAccessStatus`): native Windows only.
pub(crate) fn phone_approval_sets_up_ssh_here() -> bool {
    cfg!(windows)
}

/// Whether a phone's approval card made now should promise the SSH setup: native Windows, and
/// nothing answers on the SSH port. Never under `cargo test`, whose pairings must not open an
/// administrator prompt on a Windows test machine.
pub(crate) fn phone_approval_should_set_up_ssh() -> bool {
    phone_approval_sets_up_ssh_here()
        && !cfg!(test)
        && !ssh_port_accepts_connections(DEFAULT_SSH_PORT)
}

/// Whether the approval with these params promised the SSH setup.
pub(crate) fn approval_sets_up_ssh(params: &Value) -> bool {
    params.get(SETS_UP_SSH_PARAM).and_then(Value::as_bool) == Some(true)
}

// Exit codes of the key step, apart from SETUP_STEPS' own (2 to 7).
const EXIT_KEY_WRITE_FAILED: i32 = 12;
const EXIT_KEY_ACL_FAILED: i32 = 13;

// Appends the key line (base64, so a device name never meets command-line quoting) and applies
// Microsoft's ACL for the file, as windows_authorized_keys.rs' `append` does.
const KEY_STEPS: &str = r#"$utf8 = New-Object System.Text.UTF8Encoding($false)
try {
    $value = $utf8.GetString([Convert]::FromBase64String($ValueBase64)).Trim()
    if ($value.Length -eq 0 -or $value.Contains("`n") -or $value.Contains("`r")) { Note 'the key line is not a single line'; exit 12 }
    $existing = ''
    if (Test-Path -LiteralPath $KeysPath) { $existing = [IO.File]::ReadAllText($KeysPath, $utf8) }
    $newline = "`n"
    if ($existing.Contains("`r`n")) { $newline = "`r`n" }
    $prefix = ''
    if ($existing.Length -gt 0 -and -not $existing.EndsWith("`n")) { $prefix = $newline }
    $directory = Split-Path -Parent $KeysPath
    if (-not (Test-Path -LiteralPath $directory)) { New-Item -ItemType Directory -Path $directory -Force | Out-Null }
    [IO.File]::AppendAllText($KeysPath, $prefix + $value + $newline, $utf8)
} catch {
    Note $_.Exception.Message
    exit 12
}
$acl = & icacls.exe $KeysPath /inheritance:r /grant '*S-1-5-32-544:F' /grant '*S-1-5-18:F' 2>&1
if ($LASTEXITCODE -ne 0) {
    Note (($acl | Out-String).Trim())
    exit 13
}
exit 0
"#;

/// Writes an approved phone's key line, first setting SSH up in the same administrator prompt
/// when nothing answers on the SSH port. The pairing's `append_key` for a card that promised it.
#[cfg(windows)]
pub(crate) fn append_key_setting_up_ssh(
    key: &super::authorized_keys::ParsedSshPublicKey,
    device_id: &str,
    device_name: &str,
) -> Result<()> {
    use super::authorized_keys::{
        append_authorized_key, authorized_key_line, authorized_keys_path,
    };
    use super::windows_authorized_keys::{keys_file_for_this_account, KeysFile};
    // Turned on since the card was made (Settings › Devices, or by hand): the key alone, as before.
    if ssh_port_accepts_connections(DEFAULT_SSH_PORT) {
        return append_authorized_key(key, device_id, device_name);
    }
    match keys_file_for_this_account()? {
        KeysFile::Elevated(path) => {
            set_up_ssh_with_key(&path, &authorized_key_line(key, device_id, device_name))?;
            wait_for_ssh();
        }
        // A standard account's keys are in its own profile, which the elevated process (possibly
        // another account's, after the administrator's name and password) must not write: the
        // prompt sets SSH up, and the line is added here as before.
        KeysFile::User => {
            let result = super::ssh_enable::enable_ssh_access(DEFAULT_SSH_PORT, false);
            match result.outcome {
                super::ssh_enable::SshEnableOutcome::Enabled => {}
                super::ssh_enable::SshEnableOutcome::Cancelled => {
                    return Err(AdministratorApprovalDeclined {
                        keys_file: authorized_keys_path(),
                    }
                    .into())
                }
                super::ssh_enable::SshEnableOutcome::Failed => bail!(result
                    .message
                    .unwrap_or_else(|| "Turning on SSH access failed.".to_string())),
            }
            append_authorized_key(key, device_id, device_name)?;
        }
    }
    Ok(())
}

/// One elevated run: SETUP_STEPS, then the key line added to `keys_file` with its ACL.
fn set_up_ssh_with_key(keys_file: &Path, line: &str) -> Result<()> {
    let script = format!(
        "param([string]$LogPath, [string]$KeysPath, [string]$ValueBase64)\n{}{KEY_STEPS}",
        windows_enable::SETUP_STEPS
    );
    let keys_path = keys_file.to_string_lossy();
    let encoded = STANDARD.encode(line.trim().as_bytes());
    let run = run_elevated_powershell("ghostex-ssh-pair", &script, &[&keys_path, &encoded])
        .map_err(anyhow::Error::msg)?;
    let with_log = |lead: String, log: &str| {
        let log = log.trim();
        if log.is_empty() {
            format!("{lead}.")
        } else {
            format!("{lead}: {log}.")
        }
    };
    match run.code {
        Some(0) => Ok(()),
        Some(EXIT_UAC_CANCELLED) => Err(AdministratorApprovalDeclined {
            keys_file: keys_file.to_path_buf(),
        }
        .into()),
        Some(EXIT_KEY_WRITE_FAILED) => bail!(with_log(
            format!(
                "SSH is on, but adding the phone's key to {} failed",
                keys_file.display()
            ),
            &run.log
        )),
        Some(EXIT_KEY_ACL_FAILED) => bail!(with_log(
            format!(
                "SSH is on and the phone's key was written, but SSH will ignore {} until only SYSTEM and Administrators can change it, and setting that failed",
                keys_file.display()
            ),
            &run.log
        )),
        // SETUP_STEPS' own failures, in Turn on SSH's words.
        _ => bail!(windows_enable::outcome(Ok(run))
            .message
            .unwrap_or_else(|| "Turning on SSH access failed.".to_string())),
    }
}

/// The service can take a moment to listen after the elevated run returns; the pairing finishes
/// either way (the service is set to start automatically).
fn wait_for_ssh() {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(4);
    while std::time::Instant::now() < deadline {
        if ssh_port_accepts_connections(DEFAULT_SSH_PORT) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
}
