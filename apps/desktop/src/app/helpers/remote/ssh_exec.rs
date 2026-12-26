// C1 wave-1 deferred split: apps/desktop/src/app/helpers/remote.rs (~8.2k
// lines) further divided into responsibility-scoped submodules (pure move,
// no logic changes). This file holds the raw remote SSH run helpers, terminal
// attachment/clipboard-image upload, and SSH client option/target-argument
// construction. See docs/2026-08-22/repo-restructure/SPLITS.md C1.

use std::{
    env, fs,
    path::Path,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use crate::app::helpers::board_gxserver::project_board_images::*;
use crate::app::helpers::remote::command_action::*;
use crate::app::helpers::remote::connect::*;
use crate::app::helpers::remote::ide_open::*;
use crate::app::helpers::remote::ssh_connection_share::*;
use crate::app::helpers::remote::ssh_process::*;
use crate::app::helpers::remote::types::*;
use crate::app::helpers::remote::windows::*;
#[cfg(windows)]
use crate::app::helpers::remote::windows_client::*;
use crate::app::model::terminal_clipboard::*;
use crate::app::window::agent_update_password_modal::*;
use crate::prelude::*;

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
pub(crate) fn gpui_run_remote_ssh(
    config: &GpuiRemoteMachineConfig,
    remote_command: &str,
    timeout: Duration,
) -> GpuiRemoteProcessResult {
    gpui_run_remote_ssh_in_execution_target(
        config,
        &GpuiRemoteExecutionTarget::PosixHost,
        remote_command,
        timeout,
    )
}

/// Runs a non-interactive POSIX command through `/bin/sh -lc` rather than `/bin/zsh -lic`,
/// avoiding interactive `.zshrc` startup cost on self-contained probes that do not depend on
/// Ghostex environment overrides (such as `uname`).
#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
pub(crate) fn gpui_run_remote_ssh_posix_sh(
    config: &GpuiRemoteMachineConfig,
    remote_command: &str,
    timeout: Duration,
) -> GpuiRemoteProcessResult {
    let command = gpui_posix_sh_remote_command(remote_command);
    gpui_run_remote_ssh_raw(config, command.as_str(), timeout)
}

/// Runs a Ghostex state-dependent POSIX command through `/bin/sh -lc` for fast startup, preserving
/// `GHOSTEX_HOME` / `XDG_*` exported in `.zshrc`:
/// - Inside the same SSH exec, if `GHOSTEX_HOME` is unset and `~/.zshrc` mentions `GHOSTEX_HOME`,
///   `XDG_DATA_HOME`, or `XDG_STATE_HOME`, it delegates directly to `zsh -lic`.
/// - If `/bin/sh -lc` still returns exit `127` (or `fallback_exit_code`, e.g. `3` for missing
///   managed build-identity) because those env vars live in a file sourced by `.zshrc`, it falls
///   back once to `gpui_run_remote_ssh` (`zsh -lic`).
#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
pub(crate) fn gpui_run_remote_ssh_posix_sh_for_ghostex_env(
    config: &GpuiRemoteMachineConfig,
    remote_command: &str,
    timeout: Duration,
    fallback_exit_code: Option<i32>,
) -> GpuiRemoteProcessResult {
    let command = gpui_posix_sh_ghostex_env_remote_command(remote_command);
    let result = gpui_run_remote_ssh_raw(config, command.as_str(), timeout);
    let should_fallback = (result.exit_code == 127
        || fallback_exit_code.is_some_and(|code| result.exit_code == code))
        && !gpui_remote_process_failure_is_authentication(&result)
        && !gpui_remote_process_failure_is_ssh_transport(&result);
    if should_fallback {
        // Propagate the login-shell retry result directly (including timeout exit 124 or transport
        // errors with empty stdout) rather than falling back to the earlier fast-probe exit 127.
        return gpui_run_remote_ssh(config, remote_command, timeout);
    }
    result
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
pub(crate) fn gpui_run_remote_ssh_in_execution_target(
    config: &GpuiRemoteMachineConfig,
    execution_target: &GpuiRemoteExecutionTarget,
    remote_command: &str,
    timeout: Duration,
) -> GpuiRemoteProcessResult {
    let command = gpui_remote_command_for_execution_target(execution_target, remote_command);
    gpui_run_remote_ssh_raw(config, command.as_str(), timeout)
}

/// CDXC:CodeEditor 2026-09-23 WHY:
/// Native Windows rejects sufficiently large encoded commands before PowerShell starts. Code file/folder scripts have no input payload, so send the script through SSH stdin with a fixed reader instead of depending on compression to fit cmd's limit.
#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
pub(crate) fn gpui_run_remote_ssh_script_in_execution_target(
    config: &GpuiRemoteMachineConfig,
    execution_target: &GpuiRemoteExecutionTarget,
    script: &str,
    timeout: Duration,
) -> GpuiRemoteProcessResult {
    if !matches!(
        execution_target,
        GpuiRemoteExecutionTarget::WindowsPowerShell
    ) {
        return gpui_run_remote_ssh_in_execution_target(config, execution_target, script, timeout);
    }
    let target_arguments = match gpui_remote_ssh_target_arguments(config) {
        Ok(arguments) => arguments,
        Err(message) => return gpui_remote_ssh_refused_process_result(message),
    };
    let askpass = match gpui_remote_ssh_askpass_script(config, GpuiAskpassServe::Handshake) {
        Ok(askpass) => askpass,
        Err(message) => return gpui_remote_ssh_refused_process_result(message),
    };
    let mut arguments = gpui_remote_ssh_client_options(config.has_saved_password);
    arguments.extend(gpui_remote_ssh_shared_connection_arguments(config));
    match gpui_remote_ssh_reuse_connection_arguments(config) {
        Ok(reuse) => arguments.extend(reuse),
        Err(message) => return gpui_remote_ssh_refused_process_result(message),
    }
    arguments.extend(target_arguments);
    arguments.push(gpui_remote_command_for_execution_target(
        execution_target,
        "$gxScript=[Console]::In.ReadToEnd(); & ([ScriptBlock]::Create($gxScript))",
    ));
    gpui_run_remote_process_with_stdin_bytes(
        &gpui_remote_ssh_executable(),
        &arguments,
        gpui_remote_ssh_askpass_environment(askpass.as_ref()),
        script.as_bytes().to_vec(),
        timeout,
    )
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
pub(crate) fn gpui_run_remote_ssh_in_windows_wsl(
    config: &GpuiRemoteMachineConfig,
    distribution: Option<&str>,
    remote_command: &str,
    timeout: Duration,
) -> GpuiRemoteProcessResult {
    let command = gpui_remote_command_for_windows_wsl(distribution, remote_command);
    gpui_run_remote_ssh_raw(config, command.as_str(), timeout)
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
pub(crate) fn gpui_run_remote_ssh_raw(
    config: &GpuiRemoteMachineConfig,
    remote_command: &str,
    timeout: Duration,
) -> GpuiRemoteProcessResult {
    let target_arguments = match gpui_remote_ssh_target_arguments(config) {
        Ok(target_arguments) => target_arguments,
        Err(message) => return gpui_remote_ssh_refused_process_result(message),
    };
    let askpass = match gpui_remote_ssh_askpass_script(config, GpuiAskpassServe::Handshake) {
        Ok(askpass) => askpass,
        Err(message) => {
            return GpuiRemoteProcessResult {
                exit_code: 126,
                stderr: message,
                stdout: String::new(),
            };
        }
    };
    let mut arguments = gpui_remote_ssh_client_options(config.has_saved_password);
    arguments.extend(gpui_remote_ssh_shared_connection_arguments(config));
    match gpui_remote_ssh_reuse_connection_arguments(config) {
        Ok(reuse) => arguments.extend(reuse),
        Err(message) => return gpui_remote_ssh_refused_process_result(message),
    }
    arguments.extend(target_arguments);
    arguments.push(remote_command.to_string());
    gpui_run_remote_process(
        &gpui_remote_ssh_executable(),
        &arguments,
        gpui_remote_ssh_askpass_environment(askpass.as_ref()),
        timeout,
    )
}

/// [`gpui_run_remote_ssh_raw`] with `input` on the remote command's stdin: a secret goes there,
/// never on a command line other accounts there can read.
#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
pub(crate) fn gpui_run_remote_ssh_raw_with_stdin_bytes(
    config: &GpuiRemoteMachineConfig,
    remote_command: &str,
    input: Vec<u8>,
    timeout: Duration,
) -> GpuiRemoteProcessResult {
    let target_arguments = match gpui_remote_ssh_target_arguments(config) {
        Ok(target_arguments) => target_arguments,
        Err(message) => return gpui_remote_ssh_refused_process_result(message),
    };
    let askpass = match gpui_remote_ssh_askpass_script(config, GpuiAskpassServe::Handshake) {
        Ok(askpass) => askpass,
        Err(message) => return gpui_remote_ssh_refused_process_result(message),
    };
    let mut arguments = gpui_remote_ssh_client_options(config.has_saved_password);
    arguments.extend(gpui_remote_ssh_shared_connection_arguments(config));
    match gpui_remote_ssh_reuse_connection_arguments(config) {
        Ok(reuse) => arguments.extend(reuse),
        Err(message) => return gpui_remote_ssh_refused_process_result(message),
    }
    arguments.extend(target_arguments);
    arguments.push(remote_command.to_string());
    gpui_run_remote_process_with_stdin_bytes(
        &gpui_remote_ssh_executable(),
        &arguments,
        gpui_remote_ssh_askpass_environment(askpass.as_ref()),
        input,
        timeout,
    )
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
pub(crate) fn gpui_run_remote_ssh_with_stdin_file_in_execution_target(
    config: &GpuiRemoteMachineConfig,
    execution_target: &GpuiRemoteExecutionTarget,
    remote_command: &str,
    stdin_path: &Path,
    timeout: Duration,
) -> GpuiRemoteProcessResult {
    let target_arguments = match gpui_remote_ssh_target_arguments(config) {
        Ok(target_arguments) => target_arguments,
        Err(message) => return gpui_remote_ssh_refused_process_result(message),
    };
    let askpass = match gpui_remote_ssh_askpass_script(config, GpuiAskpassServe::Handshake) {
        Ok(askpass) => askpass,
        Err(message) => {
            return GpuiRemoteProcessResult {
                exit_code: 126,
                stderr: message,
                stdout: String::new(),
            };
        }
    };
    let mut arguments = gpui_remote_ssh_client_options(config.has_saved_password);
    arguments.extend(gpui_remote_ssh_shared_connection_arguments(config));
    match gpui_remote_ssh_reuse_connection_arguments(config) {
        Ok(reuse) => arguments.extend(reuse),
        Err(message) => return gpui_remote_ssh_refused_process_result(message),
    }
    arguments.extend(target_arguments);
    arguments.push(gpui_remote_command_for_execution_target(
        execution_target,
        remote_command,
    ));
    gpui_run_remote_process_with_stdin_file(
        &gpui_remote_ssh_executable(),
        &arguments,
        gpui_remote_ssh_askpass_environment(askpass.as_ref()),
        stdin_path,
        timeout,
    )
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
pub(crate) fn gpui_upload_terminal_attachment_to_remote(
    config: &GpuiRemoteMachineConfig,
    execution_target: &GpuiRemoteExecutionTarget,
    local_path: &Path,
) -> Result<GpuiTerminalAttachmentReference, String> {
    let metadata = fs::metadata(local_path)
        .map_err(|_| "The selected file or folder is no longer available.".to_string())?;
    let kind = if metadata.is_dir() {
        GpuiTerminalAttachmentKind::Folder
    } else if metadata.is_file() && is_project_board_image_file_path(local_path) {
        GpuiTerminalAttachmentKind::Image
    } else if metadata.is_file() {
        GpuiTerminalAttachmentKind::File
    } else {
        return Err("The selected item is not a file or folder.".to_string());
    };
    let filename = gpui_terminal_attachment_sanitized_filename(local_path)?;
    let unique_id = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let quoted_filename = gpui_shell_single_quote(filename.as_str());
    let remote_command = if matches!(
        execution_target,
        GpuiRemoteExecutionTarget::WindowsPowerShell
    ) {
        gpui_remote_windows_upload_command(
            &format!("{}-{unique_id}-{filename}", std::process::id()),
            kind == GpuiTerminalAttachmentKind::Folder,
        )
    } else {
        /*
        CDXC:RemoteMachines 2026-10-25 WHY:
        Uploads used to go into a fixed /tmp/ghostex-gpui-attachments folder made with `mkdir -p`, whose owner, mode and symlinks were never checked, so another account on the remote host could create it first and read or swap what the user attached (security audit 2026-10-25). Each upload now gets its own folder from `mktemp -d` (created exclusively, mode 0700, owned by the uploader) and reports the path behind the same marker the Windows upload uses.
        */
        let make_private_dir = "umask 077; d=$(mktemp -d \"${TMPDIR:-/tmp}/ghostex-gpui-attachments.XXXXXXXX\") || exit 1; p=\"$d\"/";
        match kind {
            GpuiTerminalAttachmentKind::Folder => format!(
                "{make_private_dir}{quoted_filename}; mkdir -- \"$p\" && tar -xzf - -C \"$p\" --strip-components=1 && printf '__GHOSTEX_UPLOAD__%s\\n' \"$p\""
            ),
            GpuiTerminalAttachmentKind::Image | GpuiTerminalAttachmentKind::File => format!(
                "{make_private_dir}{quoted_filename}; cat > \"$p\" && chmod 600 \"$p\" && printf '__GHOSTEX_UPLOAD__%s\\n' \"$p\""
            ),
        }
    };

    let staged_archive;
    let upload_path = if kind == GpuiTerminalAttachmentKind::Folder {
        let parent = local_path
            .parent()
            .ok_or_else(|| "The selected folder has no containing directory.".to_string())?;
        let directory_name = local_path
            .file_name()
            .ok_or_else(|| "The selected folder has no usable name.".to_string())?;
        staged_archive = env::temp_dir().join(format!(
            "ghostex-gpui-terminal-attachment-{}-{unique_id}.tar.gz",
            std::process::id()
        ));
        let archive_status = gpui_remote_background_command(&gpui_remote_tar_executable())
            .arg("-czf")
            .arg(staged_archive.as_path())
            .arg("-C")
            .arg(parent)
            .arg(directory_name)
            .status()
            .map_err(|_| "Could not prepare the selected folder for upload.".to_string())?;
        if !archive_status.success() {
            let _ = fs::remove_file(staged_archive.as_path());
            return Err("Could not prepare the selected folder for upload.".to_string());
        }
        staged_archive.as_path()
    } else {
        local_path
    };

    let upload_result = gpui_run_remote_ssh_with_stdin_file_in_execution_target(
        config,
        execution_target,
        remote_command.as_str(),
        upload_path,
        Duration::from_secs(300),
    );
    if kind == GpuiTerminalAttachmentKind::Folder {
        let _ = fs::remove_file(upload_path);
    }
    if upload_result.exit_code != 0 {
        return Err("Could not upload the selected item to the remote machine.".to_string());
    }
    let uploaded_path = upload_result
        .stdout
        .lines()
        .find_map(|line| line.strip_prefix("__GHOSTEX_UPLOAD__"));
    let remote_path = if matches!(
        execution_target,
        GpuiRemoteExecutionTarget::WindowsPowerShell
    ) {
        uploaded_path
            .filter(|path| gpui_is_windows_remote_path(path))
            .ok_or_else(|| "Windows did not return the uploaded path.".to_string())?
    } else {
        uploaded_path
            .filter(|path| path.starts_with('/') && path.ends_with(&format!("/{filename}")))
            .ok_or_else(|| "The remote machine did not return the uploaded path.".to_string())?
    }
    .to_string();
    Ok(GpuiTerminalAttachmentReference {
        kind,
        path: remote_path,
    })
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
pub(crate) fn gpui_upload_terminal_attachment_to_remote(
    _config: &GpuiRemoteMachineConfig,
    _execution_target: &GpuiRemoteExecutionTarget,
    _local_path: &Path,
) -> Result<GpuiTerminalAttachmentReference, String> {
    Err("Remote attachments are unavailable in this GPUI build.".to_string())
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
pub(crate) fn gpui_upload_terminal_clipboard_image_to_remote(
    config: &GpuiRemoteMachineConfig,
    execution_target: &GpuiRemoteExecutionTarget,
    payload: TerminalClipboardImagePayload,
) -> Result<Vec<GpuiTerminalAttachmentReference>, String> {
    match payload {
        TerminalClipboardImagePayload::FilePaths(paths) => paths
            .iter()
            .map(|path| {
                let format = match path
                    .extension()
                    .and_then(|value| value.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase()
                    .as_str()
                {
                    "bmp" => Some(gpui::ImageFormat::Bmp),
                    "tif" | "tiff" => Some(gpui::ImageFormat::Tiff),
                    "png" => Some(gpui::ImageFormat::Png),
                    "jpg" | "jpeg" => Some(gpui::ImageFormat::Jpeg),
                    "webp" => Some(gpui::ImageFormat::Webp),
                    "gif" => Some(gpui::ImageFormat::Gif),
                    _ => None,
                };
                if let Some(format) = format {
                    let bytes = fs::read(path)
                        .map_err(|_| "Could not read the pasted image.".to_string())?;
                    let prepared = crate::app::helpers::clipboard_image::prepare_clipboard_image(
                        &bytes, format,
                    )?;
                    gpui_upload_prepared_terminal_image_to_remote(
                        config,
                        execution_target,
                        &prepared.bytes,
                        prepared.extension,
                    )
                } else {
                    gpui_upload_terminal_attachment_to_remote(
                        config,
                        execution_target,
                        path.as_path(),
                    )
                }
            })
            .collect(),
        TerminalClipboardImagePayload::Bytes { bytes, extension } => {
            gpui_upload_prepared_terminal_image_to_remote(
                config,
                execution_target,
                &bytes,
                extension,
            )
            .map(|reference| vec![reference])
        }
    }
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
fn gpui_upload_prepared_terminal_image_to_remote(
    config: &GpuiRemoteMachineConfig,
    execution_target: &GpuiRemoteExecutionTarget,
    bytes: &[u8],
    extension: &str,
) -> Result<GpuiTerminalAttachmentReference, String> {
    let unique_id = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let staged_image = env::temp_dir().join(format!(
        "ghostex-gpui-clipboard-image-{}-{unique_id}.{extension}",
        std::process::id()
    ));
    fs::write(staged_image.as_path(), bytes)
        .map_err(|_| "Could not stage the pasted image for upload.".to_string())?;
    let result =
        gpui_upload_terminal_attachment_to_remote(config, execution_target, staged_image.as_path());
    let _ = fs::remove_file(staged_image.as_path());
    result
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
pub(crate) fn gpui_upload_terminal_clipboard_image_to_remote(
    _config: &GpuiRemoteMachineConfig,
    _execution_target: &GpuiRemoteExecutionTarget,
    _payload: TerminalClipboardImagePayload,
) -> Result<Vec<GpuiTerminalAttachmentReference>, String> {
    Err("Remote image paste is unavailable in this GPUI build.".to_string())
}

pub(crate) fn gpui_terminal_attachment_sanitized_filename(path: &Path) -> Result<String, String> {
    let filename = path
        .file_name()
        .and_then(|value| value.to_str())
        .ok_or_else(|| "The selected item has no usable filename.".to_string())?;
    let sanitized = filename
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '.' | '-' | '_') {
                character
            } else {
                '-'
            }
        })
        .collect::<String>();
    let sanitized = sanitized
        .trim_matches(|character| matches!(character, '.' | '-' | '_'))
        .chars()
        .take(96)
        .collect::<String>();
    if sanitized.is_empty() {
        Ok("attachment".to_string())
    } else {
        Ok(sanitized)
    }
}

/// CDXC:RemoteMachines 2026-11-10 WHY:
/// SSH asks the far side for a sign of life after this long without hearing from it and gives up after the count below, 45 s in all, as before (15 s three times). Asking every 5 s costs a hundred bytes and means a connection that works is never silent for longer, which is what lets an Easy Connect link tell a helper that stopped carrying from one that is only idle (`ghostex_paths::tailcat_forward`, `SUSPECT_AFTER`).
const GPUI_REMOTE_SSH_ALIVE_INTERVAL_OPTION: &str = "ServerAliveInterval=5";
const GPUI_REMOTE_SSH_ALIVE_COUNT_OPTION: &str = "ServerAliveCountMax=9";

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
pub(crate) fn gpui_remote_ssh_client_options(has_saved_password: bool) -> Vec<String> {
    /*
    CDXC:RemoteMachines 2026-06-24-14:34:
    Password-backed GPUI Remote machines use the same SSH askpass boundary as Swift: disable BatchMode, allow exactly one password prompt, and have the helper read the saved credential from Keychain. Key-only machines keep BatchMode so SSH cannot hang waiting for interactive input.
    */
    let mut arguments = vec![
        "-o".to_string(),
        "AddKeysToAgent=yes".to_string(),
        "-o".to_string(),
        "ConnectTimeout=8".to_string(),
        "-o".to_string(),
        GPUI_REMOTE_SSH_ALIVE_INTERVAL_OPTION.to_string(),
        "-o".to_string(),
        GPUI_REMOTE_SSH_ALIVE_COUNT_OPTION.to_string(),
        "-o".to_string(),
        "TCPKeepAlive=yes".to_string(),
        "-o".to_string(),
        "StrictHostKeyChecking=accept-new".to_string(),
    ];
    #[cfg(target_os = "macos")]
    arguments.extend(["-o".to_string(), "UseKeychain=yes".to_string()]);
    if has_saved_password {
        arguments.extend([
            "-o".to_string(),
            "BatchMode=no".to_string(),
            "-o".to_string(),
            "NumberOfPasswordPrompts=1".to_string(),
            "-o".to_string(),
            "PreferredAuthentications=publickey,password,keyboard-interactive".to_string(),
            "-o".to_string(),
            "PasswordAuthentication=yes".to_string(),
        ]);
    } else {
        arguments.extend(["-o".to_string(), "BatchMode=yes".to_string()]);
    }
    arguments
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
pub(crate) fn gpui_remote_ssh_client_options(has_saved_password: bool) -> Vec<String> {
    let mut arguments = vec![
        "-o".to_string(),
        "ConnectTimeout=8".to_string(),
        "-o".to_string(),
        GPUI_REMOTE_SSH_ALIVE_INTERVAL_OPTION.to_string(),
        "-o".to_string(),
        GPUI_REMOTE_SSH_ALIVE_COUNT_OPTION.to_string(),
        "-o".to_string(),
        "TCPKeepAlive=yes".to_string(),
        "-o".to_string(),
        "StrictHostKeyChecking=accept-new".to_string(),
    ];
    if has_saved_password {
        arguments.extend(["-o".to_string(), "BatchMode=no".to_string()]);
    } else {
        arguments.extend(["-o".to_string(), "BatchMode=yes".to_string()]);
    }
    arguments
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
pub(crate) fn gpui_remote_ssh_target_arguments(
    config: &GpuiRemoteMachineConfig,
) -> Result<Vec<String>, String> {
    gpui_remote_ssh_dial_refusal(config)?;
    let mut arguments = Vec::new();
    if let Some(identity_file) = config.ssh_identity_file.as_ref() {
        arguments.extend(["-i".to_string(), identity_file.clone()]);
    }
    if let Some(port) = config.ssh_port {
        arguments.extend(["-p".to_string(), port.to_string()]);
    }
    arguments.extend(gpui_remote_ssh_host_key_alias_arguments(config));
    arguments.push(config.ssh_target_host());
    Ok(arguments)
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
pub(crate) fn gpui_remote_ssh_target_arguments(
    config: &GpuiRemoteMachineConfig,
) -> Result<Vec<String>, String> {
    gpui_remote_ssh_dial_refusal(config)?;
    let mut arguments = Vec::new();
    if let Some(identity_file) = config.ssh_identity_file.as_ref() {
        arguments.extend(["-i".to_string(), identity_file.clone()]);
    }
    if let Some(port) = config.ssh_port {
        arguments.extend(["-p".to_string(), port.to_string()]);
    }
    arguments.extend(gpui_remote_ssh_host_key_alias_arguments(config));
    arguments.push(config.ssh_target_host());
    Ok(arguments)
}

/*
CDXC:RemotePairing 2026-09-03:
`ssh ""` is not a no-op: OpenSSH resolves an empty host to the local sshd
(`[::1]:22`), so a config without a host — an Easy Connect machine whose
forwarder is not running, or a corrupted SSH machine — must be refused here,
before any argument list is built, rather than handed to ssh.
*/
pub(crate) fn gpui_remote_ssh_dial_refusal(config: &GpuiRemoteMachineConfig) -> Result<(), String> {
    if config.ssh_host.trim().is_empty() {
        return Err(if config.uses_easy_connect() {
            "The Easy Connect forwarder for that machine is not running. Reconnect the machine first."
                .to_string()
        } else {
            "The saved remote machine has no SSH host.".to_string()
        });
    }
    // CDXC:RemoteMachines 2026-10-25 WHY:
    // The user and host become ssh's destination argument (`user@host`), and a value starting with `-` is read as an option there (`-oProxyCommand=…` runs a command), while whitespace or control characters split or corrupt it. Both can arrive from an Easy Connect code or a hand-edited machine, so they are refused before any argument list is built (security audit 2026-10-25).
    // A user may hold spaces (Windows pairing takes `%USERNAME%`, which can be "John Smith"; the
    // destination is one argument, never a shell word), so only a leading `-` and control
    // characters are refused there (review 2026-11-05). A host never holds whitespace.
    let user = config.ssh_user.as_deref().unwrap_or("");
    let refused = |value: &str| value.starts_with('-') || value.chars().any(char::is_control);
    if refused(&config.ssh_host)
        || config.ssh_host.chars().any(char::is_whitespace)
        || refused(user)
    {
        return Err(
            "The saved remote machine's SSH user or host is not valid. Edit the machine in Settings > Devices."
                .to_string(),
        );
    }
    Ok(())
}

pub(crate) fn gpui_remote_ssh_refused_process_result(message: String) -> GpuiRemoteProcessResult {
    GpuiRemoteProcessResult {
        exit_code: 126,
        stderr: message,
        stdout: String::new(),
    }
}

/*
CDXC:RemotePairing 2026-09-03:
An Easy Connect machine is dialed as `127.0.0.1:<forwarder port>`, and that
port is not stable across reconnects nor unique across machines. Without an
alias, `StrictHostKeyChecking=accept-new` would record `[127.0.0.1]:<port>`
and refuse the next machine (or the same machine after a port change) as a
changed host key. The alias keys known_hosts by the saved machine instead.
*/
pub(crate) fn gpui_remote_ssh_host_key_alias_arguments(
    config: &GpuiRemoteMachineConfig,
) -> Vec<String> {
    if !config.uses_easy_connect() {
        return Vec::new();
    }
    vec![
        "-o".to_string(),
        format!(
            "HostKeyAlias=ghostex-easy-connect-{}",
            config.remote_machine_id
        ),
    ]
}

pub(crate) fn gpui_login_shell_remote_command(command: &str) -> String {
    let quoted_command = gpui_shell_single_quote(command);
    format!(
        "if [ -x /bin/zsh ]; then exec /bin/zsh -lic {quoted_command}; elif command -v zsh >/dev/null 2>&1; then exec zsh -lic {quoted_command}; else exec /bin/sh -lc {quoted_command}; fi"
    )
}

pub(crate) fn gpui_posix_sh_remote_command(command: &str) -> String {
    let quoted_command = gpui_shell_single_quote(command);
    format!("exec /bin/sh -lc {quoted_command}")
}

/// Wraps `command` in `/bin/sh -lc`, delegating to `zsh -lic` in the same SSH exec only when
/// `GHOSTEX_HOME` is unset and `~/.zshrc` references Ghostex or XDG storage roots.
pub(crate) fn gpui_posix_sh_ghostex_env_remote_command(command: &str) -> String {
    let login_command = gpui_login_shell_remote_command(command);
    let inner = format!(
        "if [ -z \"${{GHOSTEX_HOME:-}}\" ] && [ -r \"$HOME/.zshrc\" ] && grep -Eq 'GHOSTEX_HOME|XDG_DATA_HOME|XDG_STATE_HOME' \"$HOME/.zshrc\" 2>/dev/null; then {login_command}; fi; {command}"
    );
    let quoted_inner = gpui_shell_single_quote(&inner);
    format!("exec /bin/sh -lc {quoted_inner}")
}

/// The options every tunnel's ssh process runs with.
///
/// CDXC:RemoteMachines 2026-09-18 WHY:
/// A managed tunnel must own its SSH process and forwarding socket. Reusing a user-configured multiplexing master can make the child exit successfully before the readiness probe and leaves tunnel shutdown tied to an unrelated master.
///
/// CDXC:RemoteMachines 2026-11-08 WHY:
/// A machine that reuses the user's SSH connection (GitHub #496) cannot open its own login: the host asks for a verification code that only the user can answer. Its tunnels ride that master instead (`ControlMaster=no`, so they never create, persist or exit one) and take their forward back when they end (`GpuiRemoteSharedSshForward`), because ssh keeps a `-L`/`-R`/`-D` forward in the master after the client that asked for it exits. This supersedes the 2026-09-18 rule only for that mode; every other machine's tunnel still owns its socket (`ControlPath=none`).
/// SEE-ALSO: tunnel_and_auth.rs, reverse_tunnel.rs, browser_tunnel.rs, source_code_server.rs.
#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
pub(crate) fn gpui_remote_ssh_tunnel_options(config: &GpuiRemoteMachineConfig) -> Vec<String> {
    let mut arguments = gpui_remote_ssh_client_options(config.has_saved_password);
    arguments.extend(["-o".to_string(), "ControlMaster=no".to_string()]);
    if !config.reuse_ssh_connection {
        arguments.extend(["-o".to_string(), "ControlPath=none".to_string()]);
    }
    // CDXC:RemoteMachines 2026-11-26 WHY: OpenSSH before 8.7 (Ubuntu 20.04, Debian 11, RHEL 8,
    // the ssh built into Windows 10 and into Windows 11 before 24H2) refuses to start on an option
    // it does not know, so this one made every tunnel fail there. Those versions cannot fork after
    // sign-in at all, so it is only needed from 8.7 on. Not `IgnoreUnknown`: on the command line it
    // replaces the user's own `IgnoreUnknown`, and their config then fails.
    if gpui_remote_ssh_knows_fork_after_authentication() {
        arguments.extend(["-o".to_string(), "ForkAfterAuthentication=no".to_string()]);
    }
    arguments
}

/// Whether this computer's ssh is OpenSSH 8.7 or later, which knows `ForkAfterAuthentication`.
/// Asked once with `ssh -V`; an ssh whose version cannot be read is taken as older, since adding
/// an option it does not know stops every tunnel, while leaving it out only matters to a user
/// config that sets it to yes.
#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
fn gpui_remote_ssh_knows_fork_after_authentication() -> bool {
    static KNOWS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *KNOWS.get_or_init(|| {
        let output = gpui_remote_background_command(&gpui_remote_ssh_executable())
            .arg("-V")
            .stdin(std::process::Stdio::null())
            .output();
        output.ok().is_some_and(|output| {
            let text = [output.stderr, output.stdout].concat();
            gpui_openssh_version(&String::from_utf8_lossy(&text))
                .is_some_and(|version| version >= (8, 7))
        })
    })
}

/// `(major, minor)` from `ssh -V` output such as `OpenSSH_10.3p1, LibreSSL 3.3.6` or
/// `OpenSSH_for_Windows_8.1p1, LibreSSL 3.0.2`.
pub(crate) fn gpui_openssh_version(text: &str) -> Option<(u32, u32)> {
    let rest = &text[text.find("OpenSSH_")? + "OpenSSH_".len()..];
    let rest = rest.strip_prefix("for_Windows_").unwrap_or(rest);
    let (major, rest) = rest.split_once('.')?;
    let minor: String = rest.chars().take_while(char::is_ascii_digit).collect();
    Some((major.parse().ok()?, minor.parse().ok()?))
}

#[cfg(test)]
mod openssh_version_tests {
    use super::gpui_openssh_version;

    #[test]
    fn reads_the_version_ssh_prints() {
        assert_eq!(
            gpui_openssh_version("OpenSSH_10.3p1, LibreSSL 3.3.6\n"),
            Some((10, 3))
        );
        assert_eq!(
            gpui_openssh_version("OpenSSH_8.2p1 Ubuntu-4ubuntu0.11, OpenSSL 1.1.1f"),
            Some((8, 2))
        );
        assert_eq!(
            gpui_openssh_version("OpenSSH_for_Windows_8.1p1, LibreSSL 3.0.2\r\n"),
            Some((8, 1))
        );
        assert_eq!(
            gpui_openssh_version("OpenSSH_for_Windows_9.5p1, LibreSSL 3.8.2"),
            Some((9, 5))
        );
        assert_eq!(
            gpui_openssh_version("OpenSSH_8.7p1, OpenSSL 3.0.7"),
            Some((8, 7))
        );
        assert!(gpui_openssh_version("OpenSSH_8.6p1").unwrap() < (8, 7));
        assert_eq!(gpui_openssh_version("Dropbear v2022.83"), None);
        assert_eq!(gpui_openssh_version(""), None);
    }
}
