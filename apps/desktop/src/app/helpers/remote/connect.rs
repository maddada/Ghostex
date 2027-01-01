// C1 wave-1 deferred split: apps/desktop/src/app/helpers/remote.rs (~8.2k
// lines) further divided into responsibility-scoped submodules (pure move,
// no logic changes). This file holds the gxserver connect flow, token/process
// failure classification, execution-target probing, and version/token
// extraction. See docs/2026-08-22/repo-restructure/SPLITS.md C1.

use std::{
    collections::HashMap,
    fs,
    io::Write,
    path::Path,
    sync::{Mutex, OnceLock},
};

use flate2::{Compression, write::GzEncoder};
use futures::channel::mpsc;

use crate::app::helpers::agents_hub::catalog_fs_scan::*;
use crate::app::helpers::board_gxserver::gxserver_health_and_daemon::*;
use crate::app::helpers::board_gxserver::project_board_images::*;
use crate::app::helpers::board_gxserver::typed_operations::*;
use crate::app::helpers::os_cli::process_and_constants::*;
use crate::app::helpers::os_cli::spaceo_status::*;
use crate::app::helpers::remote::config::*;
use crate::app::helpers::remote::easy_connect_forward::*;
use crate::app::helpers::remote::install::*;
use crate::app::helpers::remote::machine_urls::*;
use crate::app::helpers::remote::ssh_connection_share::*;
use crate::app::helpers::remote::ssh_exec::*;
use crate::app::helpers::remote::terminal_sign_in::*;
use crate::app::helpers::remote::tunnel_and_auth::*;
use crate::app::helpers::remote::types::*;
use crate::app::helpers::remote::windows::*;
use crate::app::model::runtime_state::*;
use crate::prelude::*;
use crate::support_logs;

#[derive(Clone, Debug, Eq, PartialEq)]
struct ExecutionTargetFingerprint {
    ssh_host: String,
    ssh_port: Option<u16>,
    easy_connect_address: Option<String>,
    easy_connect_ssh_port: u16,
    wsl_distribution: Option<String>,
}

impl ExecutionTargetFingerprint {
    fn from_config(config: &GpuiRemoteMachineConfig) -> Self {
        if config.uses_easy_connect() {
            Self {
                ssh_host: String::new(),
                ssh_port: None,
                easy_connect_address: config.easy_connect_address.clone(),
                easy_connect_ssh_port: config.easy_connect_ssh_port,
                wsl_distribution: config.wsl_distribution.clone(),
            }
        } else {
            Self {
                ssh_host: config.ssh_host.clone(),
                ssh_port: config.ssh_port,
                easy_connect_address: None,
                easy_connect_ssh_port: 0,
                wsl_distribution: config.wsl_distribution.clone(),
            }
        }
    }
}

#[derive(Clone, Debug)]
struct CachedExecutionTarget {
    fingerprint: ExecutionTargetFingerprint,
    target: GpuiRemoteExecutionTarget,
}

fn execution_target_cache() -> &'static Mutex<HashMap<String, CachedExecutionTarget>> {
    static CACHE: OnceLock<Mutex<HashMap<String, CachedExecutionTarget>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn cached_execution_target(
    machine_id: &str,
    fingerprint: &ExecutionTargetFingerprint,
) -> Option<GpuiRemoteExecutionTarget> {
    let cache = execution_target_cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    cache
        .get(machine_id)
        .filter(|entry| &entry.fingerprint == fingerprint)
        .map(|entry| entry.target.clone())
}

fn remember_execution_target(
    machine_id: &str,
    fingerprint: &ExecutionTargetFingerprint,
    target: &GpuiRemoteExecutionTarget,
) {
    // Never cache an implicit Windows WSL default distribution across connections: if the user
    // changes their remote default WSL distro (e.g. Ubuntu -> Debian), each new connection must
    // resolve the current default while keeping it pinned for that connection's lifetime.
    if matches!(target, GpuiRemoteExecutionTarget::WindowsWsl { .. })
        && fingerprint.wsl_distribution.is_none()
    {
        forget_execution_target(machine_id);
        return;
    }
    let mut cache = execution_target_cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    cache.insert(
        machine_id.to_string(),
        CachedExecutionTarget {
            fingerprint: fingerprint.clone(),
            target: target.clone(),
        },
    );
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
fn gpui_check_remote_wsl_this_computer(
    config: &GpuiRemoteMachineConfig,
    execution_target: &GpuiRemoteExecutionTarget,
    this_computer: &mut bool,
    local_instance_seen: &mut Option<GpuiRemoteGxserverInstance>,
) {
    if *this_computer
        || !config.reinstall_package
        || !matches!(
            execution_target,
            GpuiRemoteExecutionTarget::WindowsWsl { .. }
        )
    {
        return;
    }
    let local_now = local_instance_seen
        .clone()
        .or_else(gpui_local_gxserver_instance);
    if local_now.is_some() {
        let remote = gpui_remote_identity_instance(
            gpui_run_remote_ssh_in_execution_target(
                config,
                execution_target,
                gpui_remote_identity_read_command(),
                GPUI_REMOTE_GXSERVER_CONNECT_TIMEOUT,
            )
            .stdout
            .as_str(),
        );
        let local_after = gpui_local_gxserver_instance();
        *this_computer = gpui_remote_is_this_computer(remote.as_ref(), local_now.as_ref())
            || gpui_remote_is_this_computer(remote.as_ref(), local_after.as_ref());
        *local_instance_seen = local_after.or(local_now);
    } else {
        *local_instance_seen = None;
    }
}

fn forget_execution_target(machine_id: &str) {
    let mut cache = execution_target_cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    cache.remove(machine_id);
}

pub(crate) fn gpui_remote_machine_ssh_port(value: Option<&serde_json::Value>) -> Option<u16> {
    value
        .and_then(serde_json::Value::as_u64)
        .filter(|port| (1..=u16::MAX as u64).contains(port))
        .map(|port| port as u16)
}

pub(crate) fn gpui_expand_remote_identity_file(path: &str) -> String {
    let trimmed = path.trim();
    if trimmed == "~" {
        return gpui_path_string(&home_dir());
    }
    if let Some(relative_path) = trimmed.strip_prefix("~/") {
        return gpui_path_string(&home_dir().join(relative_path));
    }
    trimmed.to_string()
}

pub(crate) fn gpui_connect_remote_gxserver(
    config: GpuiRemoteMachineConfig,
    install_approved: bool,
    progress_tx: Option<mpsc::UnboundedSender<GpuiRemoteGxserverConnectProgress>>,
) -> GpuiRemoteGxserverConnectResult {
    gpui_connect_remote_gxserver_platform(config, install_approved, progress_tx)
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
pub(crate) fn gpui_connect_remote_gxserver_platform(
    _config: GpuiRemoteMachineConfig,
    _install_approved: bool,
    _progress_tx: Option<mpsc::UnboundedSender<GpuiRemoteGxserverConnectProgress>>,
) -> GpuiRemoteGxserverConnectResult {
    GpuiRemoteGxserverConnectResult::without_connection(
        GpuiRemoteGxserverConnectState::Unsupported,
        "Remote gxserver connect from Settings is unavailable in this build.",
    )
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
pub(crate) fn gpui_connect_remote_gxserver_platform(
    config: GpuiRemoteMachineConfig,
    install_approved: bool,
    progress_tx: Option<mpsc::UnboundedSender<GpuiRemoteGxserverConnectProgress>>,
) -> GpuiRemoteGxserverConnectResult {
    // macOS RemoteGxserverInstallDebugLog parity: record the connect/install
    // lifecycle with bounded machine id + state enums only (no hosts, users,
    // ports, paths, tokens, or process output).
    /*
    CDXC:Diagnostics 2026-11-10 WHY:
    The coordinator's brief: "log connect start and finish unconditionally". Both lines were written only with the debug switches on, and only a failure was always kept, so on 10 Nov a connect that never ended (it waited on a keychain prompt) left nothing: whether the app had tried at all had to be read from a sample of its threads. A start without a finish now shows a connect that is stuck, and the finish says how long it took. Two short lines per try.
    */
    support_logs::append_always(
        support_logs::GpuiSupportLog::RemoteGxserverInstall,
        "gpui.remoteGxserver.connectStarted",
        serde_json::json!({
            "installApproved": install_approved,
            "machineId": config.remote_machine_id,
            "reinstall": config.reinstall_package,
        }),
    );
    let started = std::time::Instant::now();
    let remote_machine_id = config.remote_machine_id.clone();
    let password_saved = config.has_saved_password || config.reuse_ssh_connection;
    let mut result =
        gpui_connect_remote_gxserver_platform_inner(config, install_approved, progress_tx);
    // A refused login with no password saved never had one to send: say so, not that it was wrong.
    if !password_saved && matches!(result.state, GpuiRemoteGxserverConnectState::AuthFailed) {
        result.message = GPUI_REMOTE_NO_SAVED_PASSWORD_MESSAGE.to_string();
    }
    support_logs::append_always(
        support_logs::GpuiSupportLog::RemoteGxserverInstall,
        if matches!(result.state, GpuiRemoteGxserverConnectState::Connected) {
            "gpui.remoteGxserver.connectFinished"
        } else {
            "gpui.remoteGxserver.connectFailed"
        },
        serde_json::json!({
            "machineId": remote_machine_id,
            "state": result.state.support_log_state(),
            "tookMs": started.elapsed().as_millis() as u64,
        }),
    );
    result
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
pub(crate) fn gpui_connect_remote_gxserver_platform_inner(
    config: GpuiRemoteMachineConfig,
    install_approved: bool,
    progress_tx: Option<mpsc::UnboundedSender<GpuiRemoteGxserverConnectProgress>>,
) -> GpuiRemoteGxserverConnectResult {
    // Fingerprint before Easy Connect rewrites ssh_host/ssh_port to an ephemeral loopback forward.
    let target_fingerprint = ExecutionTargetFingerprint::from_config(&config);
    // An Easy Connect machine gets its SSH endpoint here: the forwarder is
    // started first and every SSH command below dials its loopback port.
    let config = match gpui_remote_machine_config_with_easy_connect_forward(config) {
        Ok(config) => config,
        Err(message) => {
            return GpuiRemoteGxserverConnectResult::without_connection(
                GpuiRemoteGxserverConnectState::TunnelFailed,
                message.as_str(),
            );
        }
    };
    if config.ssh_host.trim().is_empty() || config.remote_machine_id.trim().is_empty() {
        return GpuiRemoteGxserverConnectResult::without_connection(
            GpuiRemoteGxserverConnectState::Invalid,
            "This computer's connection details are missing. Add them in Settings > Devices, then try again.",
        );
    }
    // A machine that reuses the user's SSH connection must not open one: this connect either
    // rides the master the user signed in to, or reports what to do about it before any command
    // reaches the host (GitHub #496).
    if config.reuse_ssh_connection {
        if let Some(refusal) = gpui_remote_ssh_reuse_connection_refusal(&config) {
            support_logs::append(
                support_logs::GpuiSupportLog::RemoteGxserverInstall,
                "gpui.remoteGxserver.sshShare",
                serde_json::json!({
                    "shared": false,
                    "reusedConnection": false,
                }),
            );
            return GpuiRemoteGxserverConnectResult::without_connection(
                GpuiRemoteGxserverConnectState::SshFailed,
                refusal.as_str(),
            );
        }
    }
    // Its ssh signs in while the steps below run, so that the tunnel is up when they are done.
    let started = gpui_remote_tunnel_target_before_sign_in(&config, &target_fingerprint)
        .and_then(|target| gpui_start_remote_gxserver_tunnel(&config, &target));
    let signed_in = match gpui_remote_sign_in(
        config.clone(),
        target_fingerprint,
        install_approved,
        progress_tx,
    ) {
        Ok(signed_in) => signed_in,
        Err(failure) => return failure,
    };
    let connection = gpui_open_remote_gxserver_tunnel(
        &config,
        &signed_in.execution_target,
        signed_in.token.as_str(),
        signed_in.code_server_component_platform,
        started,
    );
    let result = gpui_remote_connect_result(
        connection,
        signed_in.this_computer,
        signed_in.local_instance_seen,
    );
    if matches!(result.state, GpuiRemoteGxserverConnectState::Connected) {
        signed_in.made_with.becomes_the_spare(signed_in.ssh_share);
    }
    result
}

/// What a computer's sign-in found out: everything a tunnel to its gxserver needs.
#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
pub(crate) struct GpuiRemoteSignedIn {
    execution_target: GpuiRemoteExecutionTarget,
    token: String,
    code_server_component_platform: Option<String>,
    this_computer: bool,
    local_instance_seen: Option<GpuiRemoteGxserverInstance>,
    /// The login its commands ran over, which closes with this.
    ssh_share: GpuiRemoteSshConnectionShare,
    made_with: GpuiRemoteConnectSignIn,
}

/// Signs in to the computer, starts its gxserver when it doesn't run, installs or updates the
/// package Ghostex put there, and reads its token.
#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
fn gpui_remote_sign_in(
    config: GpuiRemoteMachineConfig,
    target_fingerprint: ExecutionTargetFingerprint,
    install_approved: bool,
    progress_tx: Option<mpsc::UnboundedSender<GpuiRemoteGxserverConnectProgress>>,
) -> Result<GpuiRemoteSignedIn, GpuiRemoteGxserverConnectResult> {
    // Every command below rides this one login. After a connect that worked it waits for the next
    // terminal there (terminal_sign_in.rs); otherwise it closes when the connect returns.
    let made_with = GpuiRemoteConnectSignIn::begins(&config);
    let ssh_share = match GpuiRemoteSshConnectionShare::open(&config) {
        Ok(ssh_share) => ssh_share,
        Err(login_result) => {
            support_logs::append(
                support_logs::GpuiSupportLog::RemoteGxserverInstall,
                "gpui.remoteGxserver.sshShare",
                serde_json::json!({
                    "shared": false,
                    "stderrCategory": gpui_remote_process_stderr_category(&login_result),
                }),
            );
            return Err(GpuiRemoteGxserverConnectResult::without_connection(
                gpui_remote_ssh_failure_state(&login_result),
                gpui_remote_sanitized_process_failure(
                    "Remote gxserver SSH setup failed.",
                    &login_result,
                )
                .as_str(),
            ));
        }
    };
    support_logs::append(
        support_logs::GpuiSupportLog::RemoteGxserverInstall,
        "gpui.remoteGxserver.sshShare",
        serde_json::json!({
            "reusedConnection": config.reuse_ssh_connection,
            "shared": ssh_share.is_shared(),
        }),
    );
    let config = ssh_share.share_into(config);
    let mut execution_target = GpuiRemoteExecutionTarget::PosixHost;
    let mut this_computer = false;
    let mut local_instance_seen: Option<GpuiRemoteGxserverInstance> = None;
    let mut preprobed_platform: Option<GpuiRemoteInstallTarget> = None;
    let mut combined_posix_probe = false;
    let mut token_result: GpuiRemoteProcessResult;

    // Fast path for a machine previously identified as native Windows or an explicitly configured
    // WSL distribution: skip POSIX probes (which fail on Windows OpenSSH) and go straight to the
    // cached target, falling back to a full probe if the target stops answering cleanly. Implicit
    // WSL defaults (`wsl_distribution: None`) are never cached across connections so switching the
    // remote default distro takes effect immediately.
    let cached_windows_target =
        cached_execution_target(&config.remote_machine_id, &target_fingerprint).filter(|target| {
            match target {
                GpuiRemoteExecutionTarget::WindowsPowerShell => true,
                GpuiRemoteExecutionTarget::WindowsWsl { .. } => config.wsl_distribution.is_some(),
                GpuiRemoteExecutionTarget::PosixHost => false,
            }
        });
    if let Some(cached_target) = cached_windows_target {
        let cached_command =
            if matches!(cached_target, GpuiRemoteExecutionTarget::WindowsPowerShell)
                && config.wsl_distribution.is_none()
            {
                // Revalidate the remote-selected backend in the same SSH call so switching a Windows
                // host from PowerShell to WSL takes effect even if native gxserver still responds.
                gpui_remote_windows_cached_token_read_command()
            } else {
                gpui_remote_token_read_command_for(&cached_target)
            };
        let cached_result = gpui_run_remote_ssh_in_execution_target(
            &config,
            &cached_target,
            &cached_command,
            GPUI_REMOTE_GXSERVER_CONNECT_TIMEOUT,
        );
        if gpui_remote_process_failure_is_authentication(&cached_result) {
            return Err(GpuiRemoteGxserverConnectResult::without_connection(
                GpuiRemoteGxserverConnectState::AuthFailed,
                gpui_remote_sanitized_process_failure(
                    "Remote gxserver SSH setup failed.",
                    &cached_result,
                )
                .as_str(),
            ));
        }
        if cached_result.exit_code == 0 {
            execution_target = cached_target;
            token_result = cached_result;
            gpui_check_remote_wsl_this_computer(
                &config,
                &execution_target,
                &mut this_computer,
                &mut local_instance_seen,
            );
        } else if gpui_remote_process_failure_is_ssh_transport(&cached_result) {
            execution_target = cached_target;
            token_result = cached_result;
        } else {
            let backend_changed = cached_result
                .stdout
                .contains(GPUI_REMOTE_WINDOWS_BACKEND_CHANGED_MARKER);
            // Cached target failed with a non-auth, non-transport error (for example the machine
            // changed OS or switched between PowerShell and WSL): clear cache and run a fresh probe.
            forget_execution_target(&config.remote_machine_id);
            match gpui_probe_remote_execution_target(&config) {
                Ok(
                    target @ (GpuiRemoteExecutionTarget::WindowsWsl { .. }
                    | GpuiRemoteExecutionTarget::WindowsPowerShell),
                ) => {
                    remember_execution_target(
                        &config.remote_machine_id,
                        &target_fingerprint,
                        &target,
                    );
                    token_result = if target == cached_target && !backend_changed {
                        cached_result
                    } else {
                        gpui_run_remote_ssh_in_execution_target(
                            &config,
                            &target,
                            &gpui_remote_token_read_command_for(&target),
                            GPUI_REMOTE_GXSERVER_CONNECT_TIMEOUT,
                        )
                    };
                    execution_target = target;
                    // Check WSL self-connection identity even when token reading failed (e.g. exit
                    // 126) so Reinstall is still rejected if the daemon belongs to this computer.
                    gpui_check_remote_wsl_this_computer(
                        &config,
                        &execution_target,
                        &mut this_computer,
                        &mut local_instance_seen,
                    );
                }
                Ok(GpuiRemoteExecutionTarget::PosixHost) => {
                    remember_execution_target(
                        &config.remote_machine_id,
                        &target_fingerprint,
                        &GpuiRemoteExecutionTarget::PosixHost,
                    );
                    let local_before = gpui_local_gxserver_instance();
                    let probe_command =
                        gpui_remote_posix_connect_probe_command(local_before.as_ref());
                    let probe = gpui_run_remote_ssh_posix_sh_for_ghostex_env(
                        &config,
                        &probe_command,
                        GPUI_REMOTE_GXSERVER_CONNECT_TIMEOUT,
                        None,
                    );
                    let local_after = gpui_local_gxserver_instance();
                    let remote_identity = gpui_remote_identity_instance(&probe.stdout);
                    this_computer = gpui_remote_is_this_computer(
                        remote_identity.as_ref(),
                        local_before.as_ref(),
                    ) || gpui_remote_is_this_computer(
                        remote_identity.as_ref(),
                        local_after.as_ref(),
                    );
                    local_instance_seen = local_after.or(local_before);
                    if this_computer {
                        token_result = match read_gpui_gxserver_auth_token() {
                            Ok(token) => GpuiRemoteProcessResult {
                                exit_code: 0,
                                stderr: String::new(),
                                stdout: format!(
                                    "__GHOSTEX_REMOTE_TOKEN_START__\n{token}\n__GHOSTEX_REMOTE_TOKEN_END__\n"
                                ),
                            },
                            Err(_) => {
                                return Err(GpuiRemoteGxserverConnectResult::without_connection(
                                    GpuiRemoteGxserverConnectState::TokenUnavailable,
                                    "This machine is this computer, and this computer's gxserver token could not be read.",
                                ));
                            }
                        };
                    } else {
                        if gpui_remote_install_target_probe_is_marked(&probe.stdout) {
                            preprobed_platform = gpui_extract_remote_install_target(&probe.stdout);
                        }
                        combined_posix_probe = probe
                            .stdout
                            .contains("__GHOSTEX_REMOTE_BUILD_IDENTITY_MISSING__")
                            || probe
                                .stdout
                                .contains(GPUI_REMOTE_GXSERVER_BUILD_IDENTITY_START_MARKER);
                        token_result = probe;
                    }
                }
                Err(GpuiRemoteExecutionTargetProbeError::Ssh(probe_result)) => {
                    return Err(GpuiRemoteGxserverConnectResult::without_connection(
                        gpui_remote_ssh_failure_state(&probe_result),
                        gpui_remote_sanitized_process_failure(
                            "Remote gxserver SSH setup failed.",
                            &probe_result,
                        )
                        .as_str(),
                    ));
                }
                Err(GpuiRemoteExecutionTargetProbeError::Unsupported(message)) => {
                    return Err(GpuiRemoteGxserverConnectResult::without_connection(
                        GpuiRemoteGxserverConnectState::UnsupportedRemotePlatform,
                        message.as_str(),
                    ));
                }
            }
        }
    } else {
        /*
        CDXC:RemoteMachines 2026-10-28 WHY: a saved machine that points back at this computer (SSH
        to localhost, its own address or name, as the same user) reaches the gxserver this app
        already runs: same port, same data folder, same token. The combined non-interactive
        `/bin/sh -lc` probe checks `server.json` against this daemon's instance FIRST and exits
        early without running `gxserver start` when they match, then gathers platform, managed
        build identity, and the auth token in one single SSH command instead of four serial
        `/bin/zsh -lic` invocations.
        */
        let local_before = gpui_local_gxserver_instance();
        let probe_command = gpui_remote_posix_connect_probe_command(local_before.as_ref());
        let probe = gpui_run_remote_ssh_posix_sh_for_ghostex_env(
            &config,
            &probe_command,
            GPUI_REMOTE_GXSERVER_CONNECT_TIMEOUT,
            None,
        );
        if gpui_remote_process_failure_is_authentication(&probe) {
            // The login itself was refused: probing the platform would only be another failed login.
            return Err(GpuiRemoteGxserverConnectResult::without_connection(
                GpuiRemoteGxserverConnectState::AuthFailed,
                gpui_remote_sanitized_process_failure("Remote gxserver SSH setup failed.", &probe)
                    .as_str(),
            ));
        }
        let local_after = gpui_local_gxserver_instance();
        let remote_identity = gpui_remote_identity_instance(&probe.stdout);
        let matched_self =
            gpui_remote_is_this_computer(remote_identity.as_ref(), local_before.as_ref())
                || gpui_remote_is_this_computer(remote_identity.as_ref(), local_after.as_ref());
        if matched_self {
            this_computer = true;
            local_instance_seen = local_after.or(local_before);
        } else if local_before != local_after {
            let (settled_self, settled_local) = gpui_remote_reaches_this_computer(&config);
            this_computer = settled_self;
            local_instance_seen = settled_local;
        } else {
            local_instance_seen = local_after;
        }

        if gpui_remote_install_target_probe_is_marked(&probe.stdout) {
            preprobed_platform = gpui_extract_remote_install_target(&probe.stdout);
        }

        token_result = if this_computer {
            match read_gpui_gxserver_auth_token() {
                Ok(token) => GpuiRemoteProcessResult {
                    exit_code: 0,
                    stderr: String::new(),
                    stdout: format!(
                        "__GHOSTEX_REMOTE_TOKEN_START__\n{token}\n__GHOSTEX_REMOTE_TOKEN_END__\n"
                    ),
                },
                Err(_) => {
                    return Err(GpuiRemoteGxserverConnectResult::without_connection(
                        GpuiRemoteGxserverConnectState::TokenUnavailable,
                        "This machine is this computer, and this computer's gxserver token could not be read.",
                    ));
                }
            }
        } else if probe.stdout.contains("__GHOSTEX_REMOTE_SELF_SKIPPED__") {
            gpui_run_remote_ssh_posix_sh_for_ghostex_env(
                &config,
                gpui_remote_token_read_command(),
                GPUI_REMOTE_GXSERVER_CONNECT_TIMEOUT,
                None,
            )
        } else {
            combined_posix_probe = probe
                .stdout
                .contains("__GHOSTEX_REMOTE_BUILD_IDENTITY_MISSING__")
                || probe
                    .stdout
                    .contains(GPUI_REMOTE_GXSERVER_BUILD_IDENTITY_START_MARKER);
            probe
        };

        if gpui_remote_process_failure_is_authentication(&token_result) {
            return Err(GpuiRemoteGxserverConnectResult::without_connection(
                GpuiRemoteGxserverConnectState::AuthFailed,
                gpui_remote_sanitized_process_failure(
                    "Remote gxserver SSH setup failed.",
                    &token_result,
                )
                .as_str(),
            ));
        }
        if token_result.exit_code == 0 || combined_posix_probe {
            remember_execution_target(
                &config.remote_machine_id,
                &target_fingerprint,
                &GpuiRemoteExecutionTarget::PosixHost,
            );
        }
        if token_result.exit_code != 0 && !combined_posix_probe {
            /*
            CDXC:RemoteMachines 2026-07-26:
            When the POSIX command could not run (no marked POSIX output), identify the SSH host
            boundary and, for Windows OpenSSH, use the configured PowerShell or WSL runtime before
            interpreting the gxserver exit contract.
            */
            forget_execution_target(&config.remote_machine_id);
            match gpui_probe_remote_execution_target(&config) {
                Ok(
                    target @ (GpuiRemoteExecutionTarget::WindowsWsl { .. }
                    | GpuiRemoteExecutionTarget::WindowsPowerShell),
                ) => {
                    remember_execution_target(
                        &config.remote_machine_id,
                        &target_fingerprint,
                        &target,
                    );
                    token_result = gpui_run_remote_ssh_in_execution_target(
                        &config,
                        &target,
                        &gpui_remote_token_read_command_for(&target),
                        GPUI_REMOTE_GXSERVER_CONNECT_TIMEOUT,
                    );
                    execution_target = target;
                    preprobed_platform = None;
                    gpui_check_remote_wsl_this_computer(
                        &config,
                        &execution_target,
                        &mut this_computer,
                        &mut local_instance_seen,
                    );
                }
                Ok(GpuiRemoteExecutionTarget::PosixHost) => {
                    remember_execution_target(
                        &config.remote_machine_id,
                        &target_fingerprint,
                        &GpuiRemoteExecutionTarget::PosixHost,
                    );
                }
                Err(GpuiRemoteExecutionTargetProbeError::Ssh(probe_result)) => {
                    return Err(GpuiRemoteGxserverConnectResult::without_connection(
                        gpui_remote_ssh_failure_state(&probe_result),
                        gpui_remote_sanitized_process_failure(
                            "Remote gxserver SSH setup failed.",
                            &probe_result,
                        )
                        .as_str(),
                    ));
                }
                Err(GpuiRemoteExecutionTargetProbeError::Unsupported(message)) => {
                    if gpui_remote_process_failure_is_ssh_transport(&token_result) {
                        return Err(GpuiRemoteGxserverConnectResult::without_connection(
                            gpui_remote_ssh_failure_state(&token_result),
                            gpui_remote_sanitized_process_failure(
                                "Remote gxserver SSH setup failed.",
                                &token_result,
                            )
                            .as_str(),
                        ));
                    }
                    return Err(GpuiRemoteGxserverConnectResult::without_connection(
                        GpuiRemoteGxserverConnectState::UnsupportedRemotePlatform,
                        message.as_str(),
                    ));
                }
            }
        }
    }
    if this_computer && config.reinstall_package {
        return Err(GpuiRemoteGxserverConnectResult::without_connection(
            GpuiRemoteGxserverConnectState::Unsupported,
            "This is the computer you're on. Its gxserver is the one this app runs, so it is not updated from here.",
        ));
    }
    let installed_managed_package_update = if !this_computer
        && (token_result.exit_code == 0
            || (config.reinstall_package && matches!(token_result.exit_code, 126 | 127)))
    {
        let update_check = if combined_posix_probe
            && matches!(execution_target, GpuiRemoteExecutionTarget::PosixHost)
        {
            gpui_remote_managed_gxserver_package_update_from_combined_probe(
                &config,
                preprobed_platform.as_ref(),
                token_result.stdout.as_str(),
            )
        } else {
            gpui_remote_managed_gxserver_package_update(&config, &execution_target)
        };
        match update_check {
            Ok(update) => update,
            // Nothing is installed yet: fall through to the install approval flow instead of reporting an unsupported update.
            Err(_) if token_result.exit_code == 127 => None,
            Err(failure) => return Err(failure),
        }
    } else {
        None
    };
    if (token_result.exit_code == 127 && install_approved)
        || installed_managed_package_update.is_some()
    {
        /*
        CDXC:RemoteMachines 2026-06-24-20:08:
        Approved GPUI Remote installs must be native-owned and packaged-only: after SSH reports gxserver missing, Rust probes the remote OS/CPU, selects a matching app-bundled gxserver package, uploads it over the saved SSH configuration, installs/starts it, and then reuses the existing token/Keychain/tunnel path. Development checkout paths and renderer-provided SSH details are not runtime fallbacks.

        An existing Ghostex-managed package is updated without another install
        approval when its sealed build identity differs from this app's bundled
        package. Leaving a protocol-compatible but stale CLI active can make
        interactive attach use storage contracts that no longer match the
        daemon that produced the token.

        CDXC:RemoteMachines 2026-10-31 WHY:
        A package whose zmx or ghostex no longer runs is reinstalled the same way, also at the
        same build: nothing else would ever replace it, since its build identity still matches
        (GitHub #360: gxserver answered and the machine read connected, and every new session
        failed because `bin/zmx` was a dangling link).
        */
        if let Some(progress_tx) = progress_tx.as_ref() {
            let _ = progress_tx.unbounded_send(GpuiRemoteGxserverConnectProgress {
                state: GpuiRemoteGxserverConnectState::Connecting,
                installs: true,
            });
        }
        match gpui_install_bundled_remote_gxserver_and_read_token(
            &config,
            &execution_target,
            progress_tx.as_ref(),
        ) {
            Ok(install_result) => {
                if install_result.exit_code != 0 {
                    return Err(GpuiRemoteGxserverConnectResult::without_connection(
                        GpuiRemoteGxserverConnectState::InstallFailed,
                        gpui_remote_sanitized_process_failure(
                            "Remote gxserver install failed.",
                            &install_result,
                        )
                        .as_str(),
                    ));
                }
                token_result = install_result;
            }
            // A broken package this app has nothing to replace with says so, not only that the
            // platform has no package: the machine worked as far as anyone could see until now.
            Err(result)
                if installed_managed_package_update
                    == Some(GpuiRemoteManagedPackageUpdate::BrokenRuntime) =>
            {
                return Err(GpuiRemoteGxserverConnectResult::without_connection(
                    GpuiRemoteGxserverConnectState::InstallFailed,
                    format!(
                        "{GPUI_REMOTE_RUNTIME_BROKEN_MESSAGE} This Ghostex could not replace it: {}",
                        result.message
                    )
                    .as_str(),
                ));
            }
            Err(result) => return Err(result),
        }
    }
    if let Some(state) =
        gpui_remote_token_read_failure_state(token_result.exit_code, install_approved)
    {
        let state = match state {
            GpuiRemoteGxserverConnectState::SshFailed => {
                gpui_remote_ssh_failure_state(&token_result)
            }
            state => state,
        };
        return Err(GpuiRemoteGxserverConnectResult::without_connection(
            state,
            gpui_remote_token_read_failure_message(state, &token_result).as_str(),
        ));
    }

    let token = gpui_extract_remote_gxserver_token(token_result.stdout.as_str());
    if !gpui_is_valid_remote_gxserver_token(token.as_deref().unwrap_or_default()) {
        return Err(GpuiRemoteGxserverConnectResult::without_connection(
            GpuiRemoteGxserverConnectState::TokenUnavailable,
            "Remote gxserver token was not readable after SSH start.",
        ));
    }
    let token = token.unwrap_or_default();
    if matches!(
        execution_target,
        GpuiRemoteExecutionTarget::WindowsPowerShell
    ) {
        gpui_remote_note_windows_gxserver_port(
            &config.remote_machine_id,
            token_result.stdout.as_str(),
        );
    }
    // Saved off this thread: a keychain that waits on a system prompt must not hold the connect,
    // which goes on with the token it has here (CDXC:RemoteMachines 2026-11-10 in
    // token_keychain_save.rs).
    gpui_save_remote_gxserver_token_soon(&config.remote_machine_id, token.as_str());

    let code_server_component_platform = preprobed_platform
        .as_ref()
        .and_then(gpui_remote_code_server_component_platform_from_install_target);
    Ok(GpuiRemoteSignedIn {
        execution_target,
        token,
        code_server_component_platform,
        this_computer,
        local_instance_seen,
        ssh_share,
        made_with,
    })
}

/// The sign-in alone, for a computer whose tunnel is up.
#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
pub(crate) fn gpui_sign_in_beside_remote_link(config: GpuiRemoteMachineConfig) {
    let target_fingerprint = ExecutionTargetFingerprint::from_config(&config);
    if let Ok(config) = gpui_remote_machine_config_with_easy_connect_forward(config) {
        let _ = gpui_remote_sign_in(config, target_fingerprint, false, None);
    }
}

/// The target a tunnel can already be started for while the sign-in runs, or `None` when that
/// would only be a wasted login: where the port isn't known yet, or where a refused password would
/// be sent twice (CDXC:RemoteMachines 2026-10-02 in reconnect_ladder.rs).
#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
fn gpui_remote_tunnel_target_before_sign_in(
    config: &GpuiRemoteMachineConfig,
    fingerprint: &ExecutionTargetFingerprint,
) -> Option<GpuiRemoteExecutionTarget> {
    // Commands over the user's own connection cost no login, and its forward is up at once.
    if config.reuse_ssh_connection || config.reinstall_package {
        return None;
    }
    if config.has_saved_password || config.wsl_distribution.is_some() {
        return None;
    }
    match cached_execution_target(&config.remote_machine_id, fingerprint) {
        None => Some(GpuiRemoteExecutionTarget::PosixHost),
        Some(GpuiRemoteExecutionTarget::WindowsWsl { .. }) => None,
        target => target,
    }
}

/// What the connect ends with, once a tunnel answered or none did.
#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
fn gpui_remote_connect_result(
    connection: Result<GpuiRemoteGxserverConnection, String>,
    this_computer: bool,
    local_instance_seen: Option<GpuiRemoteGxserverInstance>,
) -> GpuiRemoteGxserverConnectResult {
    match connection {
        // CDXC:RemoteMachines 2026-10-31 WHY: gxserver answers health without zmx, so a machine read
        // connected and only creating a session failed (GitHub #360). The health answer's tool
        // status is the same resolution session creation uses (`require_bundled_zmx`), so a machine
        // that reports zmx missing could not have started a session on any platform.
        Ok(mut connection) if connection.capabilities.zmx_missing => {
            connection.terminate();
            if let Some(child) = connection.child.as_mut() {
                let _ = child.wait();
            }
            GpuiRemoteGxserverConnectResult::without_connection(
                GpuiRemoteGxserverConnectState::InstallFailed,
                GPUI_REMOTE_RUNTIME_BROKEN_MESSAGE,
            )
        }
        Ok(mut connection) => {
            if let Some(message) =
                gpui_remote_protocol_mismatch_message(connection.capabilities.protocol_version)
            {
                connection.terminate();
                if let Some(child) = connection.child.as_mut() {
                    let _ = child.wait();
                }
                return GpuiRemoteGxserverConnectResult::without_connection(
                    GpuiRemoteGxserverConnectState::Unsupported,
                    message.as_str(),
                );
            }
            /*
            CDXC:RemoteMachines 2026-11-08 WHY:
            Windows repro of GitHub #508: a machine saved as SSH to 127.0.0.1 on a Windows PC was
            not seen as this computer, because the identity read above is a POSIX shell command
            and Windows OpenSSH runs cmd or PowerShell, so it read nothing. The connected-computer
            registration then ran for it and asked "Let the agents on SSH repro test and this
            computer reach each other" for the PC's own server id: a Windows Hello prompt for
            nothing, whose approval had no call to complete. The health answer the tunnel just
            got identifies the running instance on every platform, so it decides too. It is
            compared with this daemon now and with the one the check above saw, so a restart of
            this computer's gxserver between the two does not hide that it is this computer.
            */
            let remote_instance = connection.capabilities.instance.as_ref();
            connection.this_computer = this_computer
                || gpui_remote_is_this_computer(
                    remote_instance,
                    gpui_local_gxserver_instance().as_ref(),
                )
                || gpui_remote_is_this_computer(remote_instance, local_instance_seen.as_ref());
            GpuiRemoteGxserverConnectResult::connected(connection)
        }
        Err(message) => GpuiRemoteGxserverConnectResult::without_connection(
            GpuiRemoteGxserverConnectState::TunnelFailed,
            message.as_str(),
        ),
    }
}

/// CDXC:RemotePairing 2026-11-07 WHY: a Mac that runs the Ghostex app keeps the app's own gxserver when another computer connects, whatever its build (GitHub #476, `start_through_app_job` in server/src/cli.rs), so this connection can meet a gxserver this app did not install. Any gxserver of the same protocol works: features follow the capabilities it advertises and terminal attach runs the command it returns. One of another protocol cannot, and nothing on either side checked it, so the machine would read connected and fail request by request. The connection is refused with the Ghostex to update instead; the machine's own gxserver keeps running. A daemon that does not say its protocol predates the field and keeps connecting as before.
pub(crate) fn gpui_remote_protocol_mismatch_message(
    remote_protocol: Option<u64>,
) -> Option<String> {
    gpui_remote_protocol_mismatch_message_for(
        remote_protocol,
        GPUI_GXSERVER_PROTOCOL_VERSION,
        env!("GHOSTEX_BUILD_MARKETING_VERSION"),
    )
}

fn gpui_remote_protocol_mismatch_message_for(
    remote_protocol: Option<u64>,
    own_protocol: u64,
    own_version: &str,
) -> Option<String> {
    let remote_protocol = remote_protocol?;
    if remote_protocol == own_protocol {
        return None;
    }
    Some(if remote_protocol < own_protocol {
        format!(
            "That machine runs an older Ghostex than this computer, and this Ghostex cannot work with its gxserver. Update Ghostex on that machine to {own_version} to connect."
        )
    } else {
        "That machine runs a newer Ghostex than this computer, and this Ghostex cannot work with its gxserver. Update Ghostex on this computer to connect.".to_string()
    })
}

pub(crate) fn gpui_remote_token_read_failure_state(
    exit_code: i32,
    install_approved: bool,
) -> Option<GpuiRemoteGxserverConnectState> {
    match (exit_code, install_approved) {
        (0, _) => None,
        (127, false) => Some(GpuiRemoteGxserverConnectState::InstallApprovalRequired),
        (127, true) => Some(GpuiRemoteGxserverConnectState::InstallFailed),
        _ => Some(GpuiRemoteGxserverConnectState::SshFailed),
    }
}

pub(crate) fn gpui_remote_token_read_failure_message(
    state: GpuiRemoteGxserverConnectState,
    result: &GpuiRemoteProcessResult,
) -> String {
    match state {
        GpuiRemoteGxserverConnectState::InstallApprovalRequired => {
            "gxserver is not installed on that machine. Ask before installing the remote gxserver package.".to_string()
        }
        GpuiRemoteGxserverConnectState::InstallFailed => {
            "Remote gxserver install failed.".to_string()
        }
        GpuiRemoteGxserverConnectState::SshFailed | GpuiRemoteGxserverConnectState::AuthFailed => {
            gpui_remote_sanitized_process_failure("Remote gxserver SSH setup failed.", result)
        }
        _ => "Remote gxserver connect failed.".to_string(),
    }
}

/// Printed to stderr by the remote install and by the archive check; never shown as it is.
pub(crate) const GPUI_REMOTE_PACKAGE_INCOMPLETE_MARKER: &str =
    "__ghostex_remote_package_incomplete__";
pub(crate) const GPUI_REMOTE_PACKAGE_INCOMPLETE_MESSAGE: &str = "The gxserver package for that machine is incomplete: zmx, ghostex or gxserver is missing or does not run, so the machine was left as it was. Update or reinstall Ghostex on this computer, then reconnect.";
pub(crate) const GPUI_REMOTE_NO_SAVED_PASSWORD_MESSAGE: &str = "The machine refused the login: no SSH password is saved for it, and it accepted no SSH key from this computer. Enter its SSH password in Settings > Devices > this machine. On Windows, that is the account password, not the Windows Hello PIN.";
/// CDXC:RemoteMachines 2026-12-28 WHY: on the user's MacBook, Keychain refused every saved password because the app had been signed again after it started: Reconnect failed twice, and only an app started after the signing can read them. So starting it again comes first.
pub(crate) const GPUI_REMOTE_PASSWORD_UNREADABLE_MESSAGE: &str = "Ghostex couldn't read the saved SSH password. Quit Ghostex and open it again; if that doesn't help, save the password again in Settings › Devices › Saved computers.";
pub(crate) const GPUI_REMOTE_RUNTIME_BROKEN_MESSAGE: &str = "Ghostex on that machine answers, but it can't find its session program (zmx), so new sessions there can't start.";

/// What the saved-password helper prints when ssh runs it after its sign-in window ended
/// (app/helpers/remote/askpass_broker.rs). Matched below, ahead of the "saved SSH password" check,
/// so the user is not told to save a password that is fine.
pub(crate) const GPUI_ASKPASS_WINDOW_ENDED_TEXT: &str =
    "Ghostex had stopped answering this connection's sign-in when SSH asked for the password.";

/// Why a saved-password sign-in cannot start on a Linux computer whose candidate folders are all
/// mounted `noexec` (app/helpers/remote/askpass_broker.rs). Shown as is, below.
pub(crate) const GPUI_ASKPASS_NO_EXEC_FOLDER_TEXT: &str = "Ghostex could not set up the saved-password sign-in: every folder it can put its sign-in helper in ($XDG_RUNTIME_DIR, its own state folder and the temporary folder) is mounted noexec, so ssh could not run it.";

/// What a failed connection says when the network never reached the other computer: no route,
/// refused, timed out or unreachable, in the words OpenSSH prints on macOS and Linux and the ones
/// Windows prints for WSAETIMEDOUT (10060), WSAECONNREFUSED (10061), WSAENETUNREACH (10051) and
/// WSAEHOSTUNREACH (10065).
///
/// CDXC:RemoteMachines 2026-12-17 WHY: a Windows PC whose Tailscale was off showed its Arch computer as offline; this computer can only tell it can't reach the other one, so these failures say that and what to check, never a sign-in or version problem.
const GPUI_REMOTE_UNREACHABLE_STDERR: &[&str] = &[
    "connection refused",
    "connection timed out",
    "operation timed out",
    "no route to host",
    "network is unreachable",
    "host is unreachable",
    "host is down",
    "actively refused it",
    "did not properly respond",
    "unreachable host",
    "unreachable network",
    "os error 10060",
    "os error 10061",
    "os error 10051",
    "os error 10065",
];

/// The words a failure gets when the other computer could not be reached over the network.
pub(crate) const GPUI_REMOTE_UNREACHABLE_MESSAGE: &str = "Can't reach the computer. Check that both computers are on and online, and that Tailscale or your VPN is running on both if you use one.";

/// The network never reached the other computer (`GPUI_REMOTE_UNREACHABLE_STDERR`).
pub(crate) fn gpui_remote_stderr_is_unreachable(stderr: &str) -> bool {
    let stderr = stderr.to_ascii_lowercase();
    GPUI_REMOTE_UNREACHABLE_STDERR
        .iter()
        .any(|needle| stderr.contains(needle))
}

/// The words for a computer in the home network that this Mac got "no route to host" for.
///
/// CDXC:RemoteMachines 2026-12-29 DECISION:
/// PM: name the setting instead of Tailscale and the VPN, without a button. macOS refuses an app
/// that may not use the local network with the same error a computer that is off gives, and
/// nothing tells the two apart, so the text says to check the computer first. SEE-ALSO:
/// NSLocalNetworkUsageDescription in scripts/build-macos-app.sh, the words of macOS's question.
fn gpui_remote_home_network_message() -> String {
    ghostex_i18n::tr("Can't reach the computer. Check that it's on. If it is, turn on Ghostex in System Settings > Privacy & Security > Local Network.").to_string()
}

/// ssh said "no route to host" for an address in the home network, e.g. "ssh: connect to host
/// 192.168.1.20 port 22: No route to host".
fn gpui_remote_no_route_in_home_network(stderr: &str) -> bool {
    stderr.to_ascii_lowercase().lines().any(|line| {
        let Some((_, rest)) = line.split_once("connect to host ") else {
            return false;
        };
        let Some((host, rest)) = rest.split_once(' ') else {
            return false;
        };
        rest.contains("no route to host")
            && match host.parse::<std::net::Ipv4Addr>() {
                Ok(address) => address.is_private(),
                Err(_) => host.trim_end_matches('.').ends_with(".local"),
            }
    })
}

pub(crate) fn gpui_remote_sanitized_process_failure(
    default_message: &str,
    result: &GpuiRemoteProcessResult,
) -> String {
    let stderr = result.stderr.trim().to_ascii_lowercase();
    if stderr.contains(GPUI_REMOTE_PACKAGE_INCOMPLETE_MARKER) {
        return GPUI_REMOTE_PACKAGE_INCOMPLETE_MESSAGE.to_string();
    }
    if let Some(message) =
        ghostex_paths::port_conflict::other_copy_said_by_that_computer(&result.stderr)
    {
        return message;
    }
    // The remote token read stops when `gxserver start` there met another account's listener, or
    // one run as root (ghostex_paths::loopback_owner::REFUSAL_MARKER, lowercased like `stderr`).
    if stderr.contains("so ghostex did not send it the access token") {
        let who = if stderr.contains("running as root") {
            "Ghostex's service on that machine runs as root (it was started with sudo)"
        } else {
            "Another account on that machine is listening where its Ghostex service should be"
        };
        return format!(
            "{who}, so Ghostex did not send it the access token. Stop that program on the machine (an administrator can find it with `sudo lsof -nP -iTCP:58744 -sTCP:LISTEN`), then reconnect."
        );
    }
    if stderr.contains(&GPUI_ASKPASS_NO_EXEC_FOLDER_TEXT.to_ascii_lowercase()) {
        return GPUI_ASKPASS_NO_EXEC_FOLDER_TEXT.to_string();
    }
    if stderr.contains(&GPUI_ASKPASS_WINDOW_ENDED_TEXT.to_ascii_lowercase()) {
        return "SSH took more than a minute to ask for the password, so Ghostex no longer answered it. The saved password is fine; connect again.".to_string();
    }
    if stderr.contains("saved ssh password") || stderr.contains("ssh password helper") {
        return GPUI_REMOTE_PASSWORD_UNREADABLE_MESSAGE.to_string();
    }
    if stderr.is_empty() {
        if result.exit_code == 124 {
            return "The SSH connection to the remote machine timed out.".to_string();
        }
        return default_message.to_string();
    }
    if stderr.contains("permission denied") {
        return "The machine rejected the saved SSH username, password or key. On Windows, use the account password, not the Windows Hello PIN.".to_string();
    }
    if stderr.contains("could not resolve hostname") {
        return "SSH could not resolve the remote host.".to_string();
    }
    if cfg!(target_os = "macos") && gpui_remote_no_route_in_home_network(&stderr) {
        return gpui_remote_home_network_message();
    }
    if gpui_remote_stderr_is_unreachable(&stderr) {
        return GPUI_REMOTE_UNREACHABLE_MESSAGE.to_string();
    }
    if result.exit_code == 124 || stderr.contains("command timed out") {
        return "SSH connection to the remote machine timed out.".to_string();
    }
    default_message.to_string()
}

pub(crate) fn gpui_remote_process_stderr_category(
    result: &GpuiRemoteProcessResult,
) -> &'static str {
    let stderr = result.stderr.trim().to_ascii_lowercase();
    if stderr.contains("saved ssh password") {
        return "savedPasswordUnavailable";
    }
    if stderr.contains("ssh password helper") {
        return "passwordHelperFailed";
    }
    if stderr.contains("permission denied") {
        return "authenticationFailed";
    }
    if result.exit_code == 124
        || stderr.contains("operation timed out")
        || stderr.contains("connection timed out")
        || stderr.contains("did not properly respond")
        || stderr.contains("os error 10060")
        || stderr.contains("command timed out")
    {
        return "timedOut";
    }
    if stderr.contains("could not resolve hostname") {
        return "hostResolutionFailed";
    }
    if stderr.contains("connection refused")
        || stderr.contains("actively refused it")
        || stderr.contains("os error 10061")
    {
        return "connectionRefused";
    }
    if stderr.contains("host key verification failed") {
        return "hostKeyVerificationFailed";
    }
    if gpui_remote_stderr_is_unreachable(&stderr) {
        return "noRouteToHost";
    }
    if stderr.is_empty() {
        return "none";
    }
    if result.exit_code == 255 {
        return "sshExit255";
    }
    "other"
}

/// SSH reached the machine and the login was refused (`user@host: Permission denied (publickey,
/// password,…)`), as opposed to a remote command that hit a permission error after logging in.
pub(crate) fn gpui_remote_process_failure_is_authentication(
    result: &GpuiRemoteProcessResult,
) -> bool {
    result.exit_code == 255
        && result
            .stderr
            .to_ascii_lowercase()
            .contains("permission denied (")
}

/// The state of an SSH transport failure: a refused login is `authFailed`, which the reconnect
/// ladder does not retry; everything else is `sshFailed`.
pub(crate) fn gpui_remote_ssh_failure_state(
    result: &GpuiRemoteProcessResult,
) -> GpuiRemoteGxserverConnectState {
    if gpui_remote_process_failure_is_authentication(result) {
        GpuiRemoteGxserverConnectState::AuthFailed
    } else {
        GpuiRemoteGxserverConnectState::SshFailed
    }
}

pub(crate) fn gpui_remote_process_failure_is_ssh_transport(
    result: &GpuiRemoteProcessResult,
) -> bool {
    if matches!(result.exit_code, 124 | 255) {
        return true;
    }
    let stderr = result.stderr.trim().to_ascii_lowercase();
    gpui_remote_stderr_is_unreachable(&stderr)
        || [
            "saved ssh password",
            "ssh password helper",
            "permission denied",
            "could not resolve hostname",
            "host key verification failed",
        ]
        .iter()
        .any(|needle| stderr.contains(needle))
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
pub(crate) fn gpui_probe_remote_execution_target(
    config: &GpuiRemoteMachineConfig,
) -> Result<GpuiRemoteExecutionTarget, GpuiRemoteExecutionTargetProbeError> {
    /*
    A direct SSH endpoint inside WSL can expose cmd.exe through WSL interop.
    Positively identify the SSH login environment first so that endpoint stays
    a POSIX host. Only a login environment that cannot produce the marked
    uname payload is eligible for native Windows detection.
    */
    let posix_probe = gpui_run_remote_ssh_raw(
        config,
        gpui_remote_install_target_probe_command(),
        GPUI_REMOTE_GXSERVER_INSTALL_PROBE_TIMEOUT,
    );
    support_logs::append(
        support_logs::GpuiSupportLog::RemoteGxserverInstall,
        "gpui.remoteGxserver.executionTargetProbe",
        serde_json::json!({
            "exitCode": posix_probe.exit_code,
            "markedOutput": gpui_remote_install_target_probe_is_marked(&posix_probe.stdout),
            "phase": "posix",
            "stderrCategory": gpui_remote_process_stderr_category(&posix_probe),
            "stderrPresent": !posix_probe.stderr.trim().is_empty(),
        }),
    );
    if posix_probe.exit_code == 0
        && gpui_remote_install_target_probe_is_marked(&posix_probe.stdout)
        && let Some(target) = gpui_extract_remote_install_target(posix_probe.stdout.as_str())
    {
        if matches!(target.normalized_os().as_str(), "darwin" | "linux") {
            return Ok(GpuiRemoteExecutionTarget::PosixHost);
        }
        return Err(GpuiRemoteExecutionTargetProbeError::Unsupported(format!(
            "Remote platform {} is unsupported. Ghostex remote setup supports macOS, Linux, and Windows with PowerShell or WSL2.",
            target.display_label()
        )));
    }
    if gpui_remote_process_failure_is_ssh_transport(&posix_probe) {
        return Err(GpuiRemoteExecutionTargetProbeError::Ssh(posix_probe));
    }

    let windows_probe = gpui_run_remote_ssh_raw(
        config,
        &gpui_remote_powershell_command(&gpui_remote_windows_environment_probe()),
        GPUI_REMOTE_GXSERVER_INSTALL_PROBE_TIMEOUT,
    );
    support_logs::append(
        support_logs::GpuiSupportLog::RemoteGxserverInstall,
        "gpui.remoteGxserver.executionTargetProbe",
        serde_json::json!({
            "exitCode": windows_probe.exit_code,
            "markedOutput": windows_probe
                .stdout
                .lines()
                .any(|line| line.trim() == "__GHOSTEX_REMOTE_WINDOWS__"),
            "phase": "windows",
            "stderrCategory": gpui_remote_process_stderr_category(&windows_probe),
            "stderrPresent": !windows_probe.stderr.trim().is_empty(),
        }),
    );
    if windows_probe.exit_code != 0
        || !windows_probe
            .stdout
            .lines()
            .any(|line| line.trim() == "__GHOSTEX_REMOTE_WINDOWS__")
    {
        if gpui_remote_process_failure_is_ssh_transport(&windows_probe) {
            return Err(GpuiRemoteExecutionTargetProbeError::Ssh(windows_probe));
        }
        return Err(GpuiRemoteExecutionTargetProbeError::Unsupported(
            "Ghostex could not identify the remote SSH login environment. Remote setup supports macOS, Linux, and Windows OpenSSH with PowerShell or WSL2."
                .to_string(),
        ));
    }

    let settings = windows_probe
        .stdout
        .lines()
        .find_map(|line| line.trim().strip_prefix("__GHOSTEX_REMOTE_ENV__"))
        .and_then(|json| serde_json::from_str::<serde_json::Value>(json).ok())
        .unwrap_or_default();
    if config.wsl_distribution.is_none()
        && settings.get("backend").and_then(serde_json::Value::as_str) != Some("wsl")
    {
        return Ok(GpuiRemoteExecutionTarget::WindowsPowerShell);
    }
    let configured_distribution = config
        .wsl_distribution
        .as_deref()
        .or_else(|| {
            settings
                .get("distribution")
                .and_then(serde_json::Value::as_str)
        })
        .map(str::trim)
        .filter(|value| !value.is_empty());

    /*
    A blank saved distribution means "the default for a new connection", but
    no command in an active connection may consult that mutable default again.
    Enter it once, read WSL_DISTRO_NAME from that exact instance, validate the
    canonical name, and retain it in the execution target.
    */
    let wsl_probe_command = gpui_remote_wsl_target_probe_command();
    let wsl_probe = gpui_run_remote_ssh_in_windows_wsl(
        config,
        configured_distribution,
        wsl_probe_command.as_str(),
        GPUI_REMOTE_GXSERVER_INSTALL_PROBE_TIMEOUT,
    );
    support_logs::append(
        support_logs::GpuiSupportLog::RemoteGxserverInstall,
        "gpui.remoteGxserver.executionTargetProbe",
        serde_json::json!({
            "exitCode": wsl_probe.exit_code,
            "markedOutput": gpui_remote_install_target_probe_is_marked(&wsl_probe.stdout),
            "phase": "wsl",
            "stderrCategory": gpui_remote_process_stderr_category(&wsl_probe),
            "stderrPresent": !wsl_probe.stderr.trim().is_empty(),
        }),
    );
    if wsl_probe.exit_code != 0
        || !gpui_remote_install_target_probe_is_marked(&wsl_probe.stdout)
        || gpui_extract_remote_install_target(wsl_probe.stdout.as_str())
            .is_none_or(|target| target.normalized_os() != "linux")
    {
        if gpui_remote_process_failure_is_ssh_transport(&wsl_probe) {
            return Err(GpuiRemoteExecutionTargetProbeError::Ssh(wsl_probe));
        }
        return Err(GpuiRemoteExecutionTargetProbeError::Unsupported(
            gpui_remote_wsl_unavailable_message(config),
        ));
    }

    let distribution = gpui_extract_remote_wsl_distribution(wsl_probe.stdout.as_str())
        .filter(|distribution| gpui_remote_wsl_distribution_is_valid(distribution))
        .filter(|distribution| {
            config
                .wsl_distribution
                .as_deref()
                .is_none_or(|requested| requested.eq_ignore_ascii_case(distribution))
        })
        .ok_or_else(|| {
            GpuiRemoteExecutionTargetProbeError::Unsupported(gpui_remote_wsl_unavailable_message(
                config,
            ))
        })?;
    Ok(GpuiRemoteExecutionTarget::WindowsWsl { distribution })
}

pub(crate) fn gpui_remote_wsl_unavailable_message(config: &GpuiRemoteMachineConfig) -> String {
    match config.wsl_distribution.as_deref() {
        Some(distribution) => format!(
            "Windows remote setup could not start the selected WSL distribution '{distribution}'. Initialize that WSL2 distribution or choose its exact name in Settings › Devices, then reconnect."
        ),
        None => "Windows remote setup requires an initialized default WSL2 Linux distribution. Initialize WSL2 or select a distribution in Settings › Devices, then reconnect.".to_string(),
    }
}

pub(crate) fn gpui_remote_command_for_execution_target(
    target: &GpuiRemoteExecutionTarget,
    command: &str,
) -> String {
    match target {
        GpuiRemoteExecutionTarget::PosixHost => gpui_login_shell_remote_command(command),
        GpuiRemoteExecutionTarget::WindowsPowerShell => gpui_remote_powershell_command(command),
        GpuiRemoteExecutionTarget::WindowsWsl { distribution } => {
            gpui_remote_command_for_windows_wsl(Some(distribution.as_str()), command)
        }
    }
}

pub(crate) fn gpui_remote_command_for_windows_wsl(
    distribution: Option<&str>,
    command: &str,
) -> String {
    /*
    Compress and encode the POSIX login-shell program so PowerShell and cmd
    only parse a short, fixed WSL argv shape. Native Windows OpenSSH rejects
    long non-interactive exec requests before WSL starts them. Decode into a
    private, no-clobber script instead of piping the program into sh: the
    latter would consume SSH stdin and make package streaming or interactive
    attach impossible. Omission of --distribution is allowed only for the
    one-time default-distro probe; retained targets always pass the validated
    canonical name.
    */
    let login_command = gpui_login_shell_remote_command(command);
    let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
    encoder
        .write_all(login_command.as_bytes())
        .expect("gzip encoding into memory must succeed");
    let compressed_command = encoder
        .finish()
        .expect("gzip encoding into memory must finish");
    let encoded_command = project_board_base64_encode(compressed_command.as_slice());
    let script_path = format!(
        "/tmp/ghostex-remote-{}-{}.sh",
        std::process::id(),
        gpui_remote_install_unique_id()
    );
    /*
    Windows OpenSSH preserves quote characters in the remote command passed
    to wsl.exe, so `--distribution "Name"` asks WSL for a distro whose name
    literally contains quotes. Validated ordinary distro names are already
    safe to place directly in this fixed command shape.
    */
    let distribution_argument = distribution
        .map(|value| format!(" --distribution {value}"))
        .unwrap_or_default();
    format!(
        "wsl.exe{distribution_argument} --exec /bin/sh -lc \"umask 077; set -C; echo {encoded_command} | base64 -d | gzip -dc > {script_path} || exit 126; trap '/bin/rm -f {script_path}' EXIT HUP INT TERM; /bin/sh {script_path}\""
    )
}

pub(crate) fn gpui_remote_wsl_target_probe_command() -> String {
    format!(
        "printf '__GHOSTEX_REMOTE_WSL_DISTRO_START__\\n%s\\n__GHOSTEX_REMOTE_WSL_DISTRO_END__\\n' \"${{WSL_DISTRO_NAME:-}}\"; {}",
        gpui_remote_install_target_probe_command()
    )
}

pub(crate) fn gpui_extract_remote_wsl_distribution(stdout: &str) -> Option<String> {
    let start_marker = "__GHOSTEX_REMOTE_WSL_DISTRO_START__";
    let end_marker = "__GHOSTEX_REMOTE_WSL_DISTRO_END__";
    let start = stdout.find(start_marker)? + start_marker.len();
    let end = stdout[start..].find(end_marker)?;
    let distribution = stdout[start..start + end].trim();
    (!distribution.is_empty()).then(|| distribution.to_string())
}

pub(crate) fn gpui_remote_install_target_probe_is_marked(stdout: &str) -> bool {
    stdout.contains("__GHOSTEX_REMOTE_PLATFORM_START__")
        && stdout.contains("__GHOSTEX_REMOTE_PLATFORM_END__")
}

pub(crate) fn gpui_extract_remote_gxserver_token(stdout: &str) -> Option<String> {
    if let Some(start) = stdout.find(GPUI_REMOTE_GXSERVER_TOKEN_START_MARKER) {
        let token_start = start + GPUI_REMOTE_GXSERVER_TOKEN_START_MARKER.len();
        if let Some(relative_end) =
            stdout[token_start..].find(GPUI_REMOTE_GXSERVER_TOKEN_END_MARKER)
        {
            let token = stdout[token_start..token_start + relative_end].trim();
            return (!token.is_empty()).then(|| token.to_string());
        }
    }
    gpui_first_remote_gxserver_token_like_run(stdout).or_else(|| {
        let trimmed = stdout.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_string())
    })
}

pub(crate) fn gpui_first_remote_gxserver_token_like_run(value: &str) -> Option<String> {
    let mut run_start: Option<usize> = None;
    for (index, ch) in value.char_indices() {
        if gpui_is_remote_gxserver_token_char(ch) {
            if run_start.is_none() {
                run_start = Some(index);
            }
            continue;
        }
        if let Some(start) = run_start.take()
            && index - start >= 32
        {
            return Some(value[start..index].to_string());
        }
    }
    let start = run_start?;
    (value.len() - start >= 32).then(|| value[start..].to_string())
}

pub(crate) fn gpui_is_valid_remote_gxserver_token(token: &str) -> bool {
    token.chars().count() >= 32 && token.chars().all(gpui_is_remote_gxserver_token_char)
}

pub(crate) fn gpui_is_remote_gxserver_token_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_' || ch == '-'
}

/// Reads the running instance without starting gxserver: a self-connection must not replace it.
pub(crate) fn gpui_remote_identity_read_command() -> &'static str {
    concat!(
        "case \"${GHOSTEX_HOME:-}\" in /*) GHOSTEX_REMOTE_STATE_DIR=\"$GHOSTEX_HOME/state\";; ",
        "*) case \"${XDG_STATE_HOME:-}\" in /*) GHOSTEX_REMOTE_STATE_DIR=\"${XDG_STATE_HOME%/}/ghostex\";; *) GHOSTEX_REMOTE_STATE_DIR=\"$HOME/.local/state/ghostex\";; esac;; esac; ",
        "GHOSTEX_REMOTE_IDENTITY_FILE=\"$GHOSTEX_REMOTE_STATE_DIR/gxserver/runtime/server.json\"; ",
        "if [ ! -r \"$GHOSTEX_REMOTE_IDENTITY_FILE\" ]; then GHOSTEX_REMOTE_IDENTITY_FILE=\"$HOME/.ghostex/gxserver/runtime/server.json\"; fi; ",
        "if [ -r \"$GHOSTEX_REMOTE_IDENTITY_FILE\" ]; then ",
        "printf '__GHOSTEX_REMOTE_IDENTITY_START__\\n'; cat \"$GHOSTEX_REMOTE_IDENTITY_FILE\"; printf '\\n__GHOSTEX_REMOTE_IDENTITY_END__\\n'; ",
        "fi"
    )
}

/// The running instance in [`gpui_remote_identity_read_command`]'s output, or `None` when the
/// remote printed no runtime file (no gxserver running there) or one without `pid` and `startedAt`.
pub(crate) fn gpui_remote_identity_instance(stdout: &str) -> Option<GpuiRemoteGxserverInstance> {
    let (_, rest) = stdout.split_once("__GHOSTEX_REMOTE_IDENTITY_START__")?;
    let (body, _) = rest.split_once("__GHOSTEX_REMOTE_IDENTITY_END__")?;
    gpui_remote_gxserver_instance(&serde_json::from_str(body.trim()).ok()?)
}

/// The running instance named by a gxserver runtime file or authenticated health answer: both
/// carry `serverId`, `pid` and `startedAt`. `None` when any is missing or empty, as in an older
/// gxserver's answer or the unauthenticated `/api/health`.
pub(crate) fn gpui_remote_gxserver_instance(
    value: &serde_json::Value,
) -> Option<GpuiRemoteGxserverInstance> {
    let instance: GpuiRemoteGxserverInstance = serde_json::from_value(value.clone()).ok()?;
    (instance.pid > 0 && !instance.server_id.is_empty() && !instance.started_at.is_empty())
        .then_some(instance)
}

/// Whether the machine `config` reaches over SSH is this computer, read without starting anything
/// there, and the last instance of this computer's own gxserver the check saw.
///
/// CDXC:RemoteMachines 2026-11-14 WHY:
/// The match is on the running instance, so a restart of this computer's gxserver while the SSH
/// read runs, or a replacement daemon publishing its runtime file while the old one still answers
/// (server/src/runtime.rs, `remove_runtime_metadata`), would make this computer look like a
/// remote, and the token read would then run `gxserver start` here. This daemon is read before
/// and after the SSH read and either may match; when it changed in between and neither did, the
/// read is repeated once the daemon has settled. Two computers that only share a server id never
/// match: their processes differ.
pub(crate) fn gpui_remote_reaches_this_computer(
    config: &GpuiRemoteMachineConfig,
) -> (bool, Option<GpuiRemoteGxserverInstance>) {
    let mut local_after = None;
    for attempt in 0..2 {
        if attempt > 0 {
            std::thread::sleep(Duration::from_millis(500));
        }
        let local_before = gpui_local_gxserver_instance();
        let remote = gpui_remote_identity_instance(
            gpui_run_remote_ssh_posix_sh_for_ghostex_env(
                config,
                gpui_remote_identity_read_command(),
                GPUI_REMOTE_GXSERVER_CONNECT_TIMEOUT,
                None,
            )
            .stdout
            .as_str(),
        );
        local_after = gpui_local_gxserver_instance();
        if gpui_remote_is_this_computer(remote.as_ref(), local_before.as_ref())
            || gpui_remote_is_this_computer(remote.as_ref(), local_after.as_ref())
        {
            return (true, local_after.or(local_before));
        }
        if local_before == local_after {
            break;
        }
    }
    (false, local_after)
}

/// This app's own gxserver's running instance, from its authenticated health answer.
pub(crate) fn gpui_local_gxserver_instance() -> Option<GpuiRemoteGxserverInstance> {
    gpui_remote_gxserver_instance(&gpui_gxserver_server_health(Duration::from_millis(1500)).ok()?)
}

/// This app's own gxserver's server id, from its health answer.
pub(crate) fn gpui_local_gxserver_server_id() -> Option<String> {
    gpui_gxserver_server_health(Duration::from_millis(1500))
        .ok()?
        .get("serverId")?
        .as_str()
        .map(str::to_string)
}

/// CDXC:RemoteMachines 2026-11-13 WHY:
/// Server ids have only 360 values. Two computers with the same id were mistaken for one, so the
/// desktop sent its own token to the other computer and reported its 401 as a failed SSH tunnel.
/// Match the running instance, both before starting anything and after the authenticated probe.
pub(crate) fn gpui_remote_is_this_computer(
    remote: Option<&GpuiRemoteGxserverInstance>,
    local: Option<&GpuiRemoteGxserverInstance>,
) -> bool {
    matches!((remote, local), (Some(remote), Some(local)) if remote == local)
}

/// CDXC:RemoteMachines 2026-11-10 WHY: the gxserver Ghostex installed over SSH
/// (`<data>/gxserver/package`, linked from `~/.local/bin`) was always started when it existed, so
/// a machine that later got a newer Ghostex from a package (`/opt/ghostex` from the deb, rpm, AUR
/// or tarball, the AppImage's copy in `<data>/appimage`, or the Mac app) kept starting the old
/// copy on every connect, which also replaced the newer server its own app had started (GitHub
/// #533: an Arch machine on 11.2.1 ran 10.45.0, from before the security upgrade). The connect's
/// own refresh could not catch it: it compares with the package this app carries, and a Mac
/// carries no Linux package (it downloads one only to install). So every installed gxserver
/// says its version (`build-identity.json` reads 0.1.0 for every build; `--version` prints the
/// release) and the newest starts; on a tie, or when the first found prints no version, today's
/// order is kept, and a program that prints none is never picked. Starting it replaces
/// an older running gxserver through `gxserver start`'s build check, which stops only the control
/// plane, so the machine's sessions keep running. Expects `GXSERVER_BIN` (the first found, as
/// before) and `GHOSTEX_REMOTE_DATA_DIR`; leaves the chosen program's version in
/// `GHOSTEX_REMOTE_GXSERVER_VERSION`.
/// SEE-ALSO: `start_gxserver_background` in server/src/cli.rs, the AppImage's install folder in
/// tooling/packaging/appimage/AppRun, the package layout in tooling/release-gpui/linux-stage.sh.
macro_rules! gpui_remote_newest_gxserver_selection {
    () => {
        concat!(
            "ghostex_remote_gxserver_version() { \"$1\" --version 2>/dev/null | head -n 1 | sed 's/^gxserver[[:space:]]*//'; }; ",
            "ghostex_remote_version_newer() { awk -v a=\"$1\" -v b=\"$2\" 'BEGIN { na = split(a, x, /[^0-9]+/); nb = split(b, y, /[^0-9]+/); n = (na > nb) ? na : nb; for (i = 1; i <= n; i++) { if (x[i] + 0 > y[i] + 0) exit 0; if (x[i] + 0 < y[i] + 0) exit 1 } exit 1 }'; }; ",
            "GHOSTEX_REMOTE_GXSERVER_VERSION=\"\"; ",
            "if [ -x \"$GXSERVER_BIN\" ]; then GHOSTEX_REMOTE_GXSERVER_VERSION=\"$(ghostex_remote_gxserver_version \"$GXSERVER_BIN\")\"; fi; ",
            "for GHOSTEX_REMOTE_CANDIDATE in \"/Applications/Ghostex.app/Contents/Resources/Web/gxserver/bin/gxserver\" \"/opt/ghostex/gxserver/bin/gxserver\" \"$GHOSTEX_REMOTE_DATA_DIR/appimage/gxserver/bin/gxserver\"; do ",
            "if [ \"$GHOSTEX_REMOTE_CANDIDATE\" != \"$GXSERVER_BIN\" ] && [ -x \"$GHOSTEX_REMOTE_CANDIDATE\" ]; then ",
            "GHOSTEX_REMOTE_CANDIDATE_VERSION=\"$(ghostex_remote_gxserver_version \"$GHOSTEX_REMOTE_CANDIDATE\")\"; ",
            "if [ -n \"$GHOSTEX_REMOTE_CANDIDATE_VERSION\" ] && { [ ! -x \"$GXSERVER_BIN\" ] || { [ -n \"$GHOSTEX_REMOTE_GXSERVER_VERSION\" ] && ghostex_remote_version_newer \"$GHOSTEX_REMOTE_CANDIDATE_VERSION\" \"$GHOSTEX_REMOTE_GXSERVER_VERSION\"; }; }; then ",
            "GXSERVER_BIN=\"$GHOSTEX_REMOTE_CANDIDATE\"; GHOSTEX_REMOTE_GXSERVER_VERSION=\"$GHOSTEX_REMOTE_CANDIDATE_VERSION\"; fi; ",
            "fi; ",
            "done; "
        )
    };
}

/// Finds the gxserver and ghostex programs there (`GXSERVER_BIN`, `GHOSTEX_BIN`), its state
/// folder and token file, the way [`gpui_remote_token_read_command`] always has.
macro_rules! gpui_remote_gxserver_bin_selection {
    () => {
        concat!(
            "case \"${GHOSTEX_HOME:-}\" in /*) GHOSTEX_REMOTE_STATE_DIR=\"$GHOSTEX_HOME/state\"; GHOSTEX_REMOTE_DATA_DIR=\"$GHOSTEX_HOME\";; ",
            "*) case \"${XDG_STATE_HOME:-}\" in /*) GHOSTEX_REMOTE_STATE_DIR=\"${XDG_STATE_HOME%/}/ghostex\";; *) GHOSTEX_REMOTE_STATE_DIR=\"$HOME/.local/state/ghostex\";; esac; ",
            "case \"${XDG_DATA_HOME:-}\" in /*) GHOSTEX_REMOTE_DATA_DIR=\"${XDG_DATA_HOME%/}/ghostex\";; *) GHOSTEX_REMOTE_DATA_DIR=\"$HOME/.local/share/ghostex\";; esac;; esac; ",
            "GHOSTEX_REMOTE_TOKEN_FILE=\"$GHOSTEX_REMOTE_STATE_DIR/gxserver/auth/token\"; ",
            "GHOSTEX_REMOTE_LEGACY_ROOT=\"$HOME/.ghostex/gxserver\"; ",
            "GXSERVER_BIN=\"$GHOSTEX_REMOTE_DATA_DIR/gxserver/package/bin/gxserver\"; ",
            "if [ ! -x \"$GXSERVER_BIN\" ] && [ -x \"$GHOSTEX_REMOTE_LEGACY_ROOT/package/bin/gxserver\" ]; then GXSERVER_BIN=\"$GHOSTEX_REMOTE_LEGACY_ROOT/package/bin/gxserver\"; fi; ",
            "if [ ! -x \"$GXSERVER_BIN\" ] && [ -x \"$HOME/.local/bin/gxserver\" ]; then GXSERVER_BIN=\"$HOME/.local/bin/gxserver\"; fi; ",
            "if [ ! -x \"$GXSERVER_BIN\" ] && [ -x \"/Applications/Ghostex.app/Contents/Resources/Web/gxserver/bin/gxserver\" ]; then GXSERVER_BIN=\"/Applications/Ghostex.app/Contents/Resources/Web/gxserver/bin/gxserver\"; fi; ",
            gpui_remote_newest_gxserver_selection!(),
            "GHOSTEX_BIN=\"$GHOSTEX_REMOTE_DATA_DIR/gxserver/package/bin/ghostex\"; ",
            "if [ ! -x \"$GHOSTEX_BIN\" ] && [ -x \"$GHOSTEX_REMOTE_LEGACY_ROOT/package/bin/ghostex\" ]; then GHOSTEX_BIN=\"$GHOSTEX_REMOTE_LEGACY_ROOT/package/bin/ghostex\"; fi; ",
            "if [ ! -x \"$GHOSTEX_BIN\" ] && [ -x \"$HOME/.local/bin/ghostex\" ]; then GHOSTEX_BIN=\"$HOME/.local/bin/ghostex\"; fi; ",
        )
    };
}

/// Runs `computer-code --prove-handover=<request_id>` there through this SSH login, reading the
/// one-time secret from stdin (CDXC:Security 2026-11-17 DECISION at `terminal_may_approve` in
/// server/src/security/policy.rs). `exec`, so gxserver traces the command straight to the SSH
/// server. `None` for an id that isn't plain letters, digits, `_` and `-`.
pub(crate) fn gpui_remote_prove_handover_command(request_id: &str) -> Option<String> {
    let safe = !request_id.is_empty()
        && request_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    safe.then(|| {
        format!(
            "{}if [ -x \"$GXSERVER_BIN\" ]; then exec \"$GXSERVER_BIN\" computer-code --prove-handover={request_id}; elif [ -x \"$GHOSTEX_BIN\" ]; then exec \"$GHOSTEX_BIN\" computer-code --prove-handover={request_id}; else exit 127; fi",
            gpui_remote_gxserver_bin_selection!()
        )
    })
}

/// Runs `computer-code --enroll-manager` there through this SSH login, reading `{ key, scope }`
/// from stdin (CDXC:Security 2026-12-17 DECISION, W593 Q1836). `exec` ensures gxserver traces the
/// command straight to the root SSH server (`ssh_login_trace::check`).
pub(crate) fn gpui_remote_enroll_manager_command() -> &'static str {
    concat!(
        gpui_remote_gxserver_bin_selection!(),
        "if [ -x \"$GXSERVER_BIN\" ]; then exec \"$GXSERVER_BIN\" computer-code --enroll-manager; elif [ -x \"$GHOSTEX_BIN\" ]; then exec \"$GHOSTEX_BIN\" computer-code --enroll-manager; else exit 127; fi"
    )
}

pub(crate) fn gpui_remote_token_read_command() -> &'static str {
    /*
    Remote packages released before the platform-storage migration remain
    runnable from their installed legacy root. Bind the token path to the
    binary that actually owns the remote daemon; current packages use the
    native State/Data contract, while an explicitly legacy-installed binary
    keeps its matching token contract until that remote package is upgraded.
    */
    concat!(
        gpui_remote_gxserver_bin_selection!(),
        "GHOSTEX_REMOTE_START_FAILED=0; ",
        "GHOSTEX_REMOTE_START_LOG=\"$(mktemp 2>/dev/null || printf /dev/null)\"; ",
        "if [ -x \"$GXSERVER_BIN\" ]; then ",
        "GHOSTEX_REMOTE_COMMAND_BIN=\"$GXSERVER_BIN\"; ",
        "\"$GXSERVER_BIN\" start --json >\"$GHOSTEX_REMOTE_START_LOG\" 2>&1 || \"$GXSERVER_BIN\" start >>\"$GHOSTEX_REMOTE_START_LOG\" 2>&1 || GHOSTEX_REMOTE_START_FAILED=1; ",
        "elif [ -x \"$GHOSTEX_BIN\" ]; then ",
        "GHOSTEX_REMOTE_COMMAND_BIN=\"$GHOSTEX_BIN\"; ",
        "\"$GHOSTEX_BIN\" server start --json >\"$GHOSTEX_REMOTE_START_LOG\" 2>&1 || \"$GHOSTEX_BIN\" server start >>\"$GHOSTEX_REMOTE_START_LOG\" 2>&1 || GHOSTEX_REMOTE_START_FAILED=1; ",
        "else exit 127; fi; ",
        // Another account (or root) holding gxserver's port there makes `start` refuse with words
        // every refusal has (ghostex_paths::loopback_owner::REFUSAL_MARKER); the token must not
        // go through the tunnel to that listener.
        "if grep -q 'so Ghostex did not send it the access token' \"$GHOSTEX_REMOTE_START_LOG\" 2>/dev/null; then cat \"$GHOSTEX_REMOTE_START_LOG\" >&2; rm -f \"$GHOSTEX_REMOTE_START_LOG\"; exit 125; fi; ",
        // Another copy of Ghostex there has the port, and `start` named it
        // (ghostex_paths::port_conflict::other_copy_said_by_that_computer).
        "if grep -q 'Another copy of Ghostex is using port' \"$GHOSTEX_REMOTE_START_LOG\" 2>/dev/null; then cat \"$GHOSTEX_REMOTE_START_LOG\" >&2; rm -f \"$GHOSTEX_REMOTE_START_LOG\"; exit 125; fi; ",
        "[ \"$GHOSTEX_REMOTE_START_LOG\" = /dev/null ] || rm -f \"$GHOSTEX_REMOTE_START_LOG\"; ",
        "GHOSTEX_REMOTE_COMMAND_LINK=\"$(readlink \"$GHOSTEX_REMOTE_COMMAND_BIN\" 2>/dev/null || true)\"; ",
        "case \"$GHOSTEX_REMOTE_COMMAND_BIN|$GHOSTEX_REMOTE_COMMAND_LINK\" in *\"$GHOSTEX_REMOTE_LEGACY_ROOT/\"*) GHOSTEX_REMOTE_TOKEN_FILE=\"$GHOSTEX_REMOTE_LEGACY_ROOT/auth/token\";; esac; ",
        "if [ ! -r \"$GHOSTEX_REMOTE_TOKEN_FILE\" ]; then if [ \"$GHOSTEX_REMOTE_START_FAILED\" = \"1\" ]; then exit 127; fi; exit 126; fi; ",
        "printf '__GHOSTEX_REMOTE_TOKEN_START__\\n'; ",
        "cat \"$GHOSTEX_REMOTE_TOKEN_FILE\"; ",
        "printf '\\n__GHOSTEX_REMOTE_TOKEN_END__\\n'"
    )
}

pub(crate) fn gpui_remote_windows_wsl_gxserver_owner_command() -> &'static str {
    /*
    Windows WSL2 stops a distribution after its last Windows-owned execution
    ends, even when gxserver detached successfully inside Linux. Keep the SSH
    tunnel's remote command attached to the exact gxserver pid that produced
    the saved token. The command neither restarts nor substitutes for gxserver:
    it exits when that daemon exits, so the tunnel and WSL lifetime share one
    honest owner.
    */
    concat!(
        "case \"${GHOSTEX_HOME:-}\" in /*) GHOSTEX_REMOTE_STATE_DIR=\"$GHOSTEX_HOME/state\";; ",
        "*) case \"${XDG_STATE_HOME:-}\" in /*) GHOSTEX_REMOTE_STATE_DIR=\"${XDG_STATE_HOME%/}/ghostex\";; *) GHOSTEX_REMOTE_STATE_DIR=\"$HOME/.local/state/ghostex\";; esac;; esac; ",
        "GHOSTEX_REMOTE_TOKEN_FILE=\"$GHOSTEX_REMOTE_STATE_DIR/gxserver/auth/token\"; ",
        "if [ ! -r \"$GHOSTEX_REMOTE_TOKEN_FILE\" ] && [ -r \"$HOME/.ghostex/gxserver/auth/token\" ]; then GHOSTEX_REMOTE_TOKEN_FILE=\"$HOME/.ghostex/gxserver/auth/token\"; fi; ",
        "GHOSTEX_REMOTE_RUNTIME_FILE=\"${GHOSTEX_REMOTE_TOKEN_FILE%/auth/token}/runtime/server.json\"; ",
        "if [ ! -r \"$GHOSTEX_REMOTE_RUNTIME_FILE\" ]; then exit 1; fi; ",
        "GHOSTEX_REMOTE_GXSERVER_PID=\"$(sed -n 's/.*\"pid\"[[:space:]]*:[[:space:]]*\\([0-9][0-9]*\\).*/\\1/p' \"$GHOSTEX_REMOTE_RUNTIME_FILE\" | head -n 1)\"; ",
        "case \"$GHOSTEX_REMOTE_GXSERVER_PID\" in ''|*[!0-9]*) exit 1;; esac; ",
        "kill -0 \"$GHOSTEX_REMOTE_GXSERVER_PID\" 2>/dev/null || exit 1; ",
        "while kill -0 \"$GHOSTEX_REMOTE_GXSERVER_PID\" 2>/dev/null; do sleep 5; done"
    )
}

/// Prints the release the package in `GHOSTEX_REMOTE_PACKAGE_DIR` is from
/// ([`gpui_remote_package_is_newer`]); its build-identity.json reads 0.1.0 for every release.
macro_rules! gpui_remote_package_version_line {
    () => {
        "printf '__GHOSTEX_REMOTE_PACKAGE_VERSION__%s\\n' \"$(\"$GHOSTEX_REMOTE_PACKAGE_DIR/bin/gxserver\" --version 2>/dev/null | head -n 1)\"; "
    };
}

/// Collapses the POSIX identity, platform, managed build-identity, and token-read probes into one
/// non-interactive `/bin/sh -lc` command so a normal remote connect runs 1 SSH exec instead of 4-5.
///
/// When `local_instance` is known, the script compares the remote `server.json` against it BEFORE
/// running `gxserver start`, exiting early with `__GHOSTEX_REMOTE_SELF_SKIPPED__` on a self-connect
/// so this computer's own gxserver is never restarted.
pub(crate) fn gpui_remote_posix_connect_probe_command(
    local_instance: Option<&GpuiRemoteGxserverInstance>,
) -> String {
    let self_skip = local_instance
        .filter(|inst| {
            inst.pid > 0
                && !inst.server_id.is_empty()
                && !inst.started_at.is_empty()
                && inst
                    .server_id
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
                && inst
                    .started_at
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | ':' | '.' | '+' | 'T' | 'Z'))
        })
        .map(|inst| {
            format!(
                "if [ -r \"$GHOSTEX_REMOTE_IDENTITY_FILE\" ] && grep -Fq '\"{}\"' \"$GHOSTEX_REMOTE_IDENTITY_FILE\" 2>/dev/null && grep -Fq '\"{}\"' \"$GHOSTEX_REMOTE_IDENTITY_FILE\" 2>/dev/null && grep -Eq '\"pid\"[[:space:]]*:[[:space:]]*{}([^0-9]|$)' \"$GHOSTEX_REMOTE_IDENTITY_FILE\" 2>/dev/null; then printf '__GHOSTEX_REMOTE_SELF_SKIPPED__\\n'; exit 0; fi; ",
                inst.server_id, inst.started_at, inst.pid
            )
        })
        .unwrap_or_default();

    let build_identity_inline = concat!(
        "case \"${GHOSTEX_HOME:-}\" in /*) GHOSTEX_REMOTE_DATA_DIR=\"$GHOSTEX_HOME\";; ",
        "*) case \"${XDG_DATA_HOME:-}\" in /*) GHOSTEX_REMOTE_DATA_DIR=\"${XDG_DATA_HOME%/}/ghostex\";; *) GHOSTEX_REMOTE_DATA_DIR=\"$HOME/.local/share/ghostex\";; esac;; esac; ",
        "GHOSTEX_REMOTE_BUILD_ID_FILE=\"$GHOSTEX_REMOTE_DATA_DIR/gxserver/package/build-identity.json\"; ",
        "if [ ! -r \"$GHOSTEX_REMOTE_BUILD_ID_FILE\" ] && [ -r \"$HOME/.ghostex/gxserver/package/build-identity.json\" ]; then GHOSTEX_REMOTE_BUILD_ID_FILE=\"$HOME/.ghostex/gxserver/package/build-identity.json\"; fi; ",
        "if [ ! -r \"$GHOSTEX_REMOTE_BUILD_ID_FILE\" ]; then ",
        "printf '__GHOSTEX_REMOTE_BUILD_IDENTITY_MISSING__\\n'; ",
        "if [ -x \"/Applications/Ghostex.app/Contents/Resources/Web/gxserver/bin/gxserver\" ] || [ -x \"/opt/ghostex/gxserver/bin/gxserver\" ] || [ -x \"$GHOSTEX_REMOTE_DATA_DIR/appimage/gxserver/bin/gxserver\" ]; then printf '__GHOSTEX_REMOTE_APP_OWNED__\\n'; fi; ",
        "else ",
        "printf '__GHOSTEX_REMOTE_BUILD_IDENTITY_START__\\n'; ",
        "cat \"$GHOSTEX_REMOTE_BUILD_ID_FILE\"; ",
        "printf '\\n__GHOSTEX_REMOTE_BUILD_IDENTITY_END__\\n'; ",
        "GHOSTEX_REMOTE_PACKAGE_DIR=\"$(dirname \"$GHOSTEX_REMOTE_BUILD_ID_FILE\")\"; ",
        gpui_remote_package_version_line!(),
        "for ghostex_tool in zmx ghostex; do ",
        "if [ ! -x \"$GHOSTEX_REMOTE_PACKAGE_DIR/bin/$ghostex_tool\" ]; then printf '__GHOSTEX_REMOTE_RUNTIME_BROKEN__\\n'; fi; ",
        "done; ",
        "fi; "
    );

    format!(
        "{}; {self_skip}{}; {build_identity_inline}{}",
        gpui_remote_identity_read_command(),
        gpui_remote_install_target_probe_command(),
        gpui_remote_token_read_command(),
    )
}

pub(crate) fn gpui_remote_managed_gxserver_build_identity_command() -> &'static str {
    concat!(
        "case \"${GHOSTEX_HOME:-}\" in /*) GHOSTEX_REMOTE_DATA_DIR=\"$GHOSTEX_HOME\";; ",
        "*) case \"${XDG_DATA_HOME:-}\" in /*) GHOSTEX_REMOTE_DATA_DIR=\"${XDG_DATA_HOME%/}/ghostex\";; *) GHOSTEX_REMOTE_DATA_DIR=\"$HOME/.local/share/ghostex\";; esac;; esac; ",
        "GHOSTEX_REMOTE_IDENTITY_FILE=\"$GHOSTEX_REMOTE_DATA_DIR/gxserver/package/build-identity.json\"; ",
        "if [ ! -r \"$GHOSTEX_REMOTE_IDENTITY_FILE\" ] && [ -r \"$HOME/.ghostex/gxserver/package/build-identity.json\" ]; then GHOSTEX_REMOTE_IDENTITY_FILE=\"$HOME/.ghostex/gxserver/package/build-identity.json\"; fi; ",
        "if [ ! -r \"$GHOSTEX_REMOTE_IDENTITY_FILE\" ]; then if [ -x \"/Applications/Ghostex.app/Contents/Resources/Web/gxserver/bin/gxserver\" ] || [ -x \"/opt/ghostex/gxserver/bin/gxserver\" ] || [ -x \"$GHOSTEX_REMOTE_DATA_DIR/appimage/gxserver/bin/gxserver\" ]; then printf '__GHOSTEX_REMOTE_APP_OWNED__\\n'; fi; exit 3; fi; ",
        "printf '__GHOSTEX_REMOTE_BUILD_IDENTITY_START__\\n'; ",
        "cat \"$GHOSTEX_REMOTE_IDENTITY_FILE\"; ",
        "printf '\\n__GHOSTEX_REMOTE_BUILD_IDENTITY_END__\\n'; ",
        // `-x` follows links, so a dangling link reads as broken. Printed outside the markers.
        "GHOSTEX_REMOTE_PACKAGE_DIR=\"$(dirname \"$GHOSTEX_REMOTE_IDENTITY_FILE\")\"; ",
        gpui_remote_package_version_line!(),
        "for ghostex_tool in zmx ghostex; do ",
        "if [ ! -x \"$GHOSTEX_REMOTE_PACKAGE_DIR/bin/$ghostex_tool\" ]; then printf '__GHOSTEX_REMOTE_RUNTIME_BROKEN__\\n'; fi; ",
        "done"
    )
}

/// Why an installed Ghostex-managed package has to be installed again on connect.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum GpuiRemoteManagedPackageUpdate {
    /// Another build than the one this app carries, and not of a newer release.
    BuildIdentity,
    /// Its zmx or ghostex is missing, dangling or not executable, whatever its build.
    BrokenRuntime,
    /// The user pressed Reinstall for the machine (`GpuiRemoteMachineConfig::reinstall_package`).
    Requested,
}

/// The decision over [`gpui_remote_managed_gxserver_build_identity_command`]'s output and the
/// identity of the package this app carries, if it carries one.
pub(crate) fn gpui_remote_managed_package_update_from_probe(
    stdout: &str,
    expected_identity: Option<&str>,
) -> Option<GpuiRemoteManagedPackageUpdate> {
    if stdout.contains("__GHOSTEX_REMOTE_RUNTIME_BROKEN__") {
        return Some(GpuiRemoteManagedPackageUpdate::BrokenRuntime);
    }
    if gpui_remote_package_is_newer(stdout, env!("GHOSTEX_BUILD_MARKETING_VERSION")) {
        return None;
    }
    let expected = expected_identity?;
    gpui_extract_remote_managed_gxserver_build_identity(stdout)
        .is_some_and(|identity| identity != expected)
        .then_some(GpuiRemoteManagedPackageUpdate::BuildIdentity)
}

/// Whether the package installed there is from a newer release than `this_app`.
///
/// CDXC:RemoteMachines 2026-12-24 WHY: any other build used to be replaced on connect, so a computer
/// still on an older Ghostex put its older gxserver over a newer one, and two computers on different
/// versions took turns replacing it on every connect. An older app talks to a newer gxserver, so it
/// leaves that one alone; the user's own Reinstall still replaces it.
fn gpui_remote_package_is_newer(stdout: &str, this_app: &str) -> bool {
    stdout
        .lines()
        .find_map(|line| line.strip_prefix("__GHOSTEX_REMOTE_PACKAGE_VERSION__"))
        .and_then(gpui_sanitized_remote_gxserver_version)
        .is_some_and(|installed| {
            gpui_compare_release_versions(&installed, this_app) == std::cmp::Ordering::Greater
        })
}

pub(crate) fn gpui_extract_remote_managed_gxserver_build_identity(stdout: &str) -> Option<String> {
    let start = stdout.find(GPUI_REMOTE_GXSERVER_BUILD_IDENTITY_START_MARKER)?
        + GPUI_REMOTE_GXSERVER_BUILD_IDENTITY_START_MARKER.len();
    let payload = &stdout[start..];
    let end = payload.find(GPUI_REMOTE_GXSERVER_BUILD_IDENTITY_END_MARKER)?;
    gpui_gxserver_build_identity_from_json(payload[..end].trim())
}

pub(crate) fn gpui_bundled_remote_gxserver_build_identity(package_dir: &Path) -> Option<String> {
    gpui_gxserver_build_identity_from_json(
        &fs::read_to_string(package_dir.join("build-identity.json")).ok()?,
    )
}

/// The `buildIdentity` of a gxserver package's build-identity.json.
pub(crate) fn gpui_gxserver_build_identity_from_json(text: &str) -> Option<String> {
    serde_json::from_str::<serde_json::Value>(text)
        .ok()?
        .get("buildIdentity")?
        .as_str()
        .map(str::trim)
        .filter(|identity| !identity.is_empty())
        .map(str::to_string)
}

pub(crate) fn gpui_remote_installed_gxserver_version_command() -> &'static str {
    /*
    CDXC:RemoteMachines 2026-08-19:
    Settings only needs to know whether the saved machine already carries a
    gxserver package and which version that package is, so this probe reads the
    installed package identity (or asks an already installed binary for its
    version) and never starts, installs, or upgrades anything.

    Resolve the same binaries the token command owns, including the copy inside
    an installed macOS Ghostex.app, or a macOS remote that runs gxserver from
    its own app bundle reads as "not installed". The package identity is taken
    from the resolved binary's own package root (following a ~/.local/bin
    symlink) so the reported version always describes the gxserver that would
    actually serve this machine.
    */
    concat!(
        "case \"${GHOSTEX_HOME:-}\" in /*) GHOSTEX_REMOTE_DATA_DIR=\"$GHOSTEX_HOME\";; ",
        "*) case \"${XDG_DATA_HOME:-}\" in /*) GHOSTEX_REMOTE_DATA_DIR=\"${XDG_DATA_HOME%/}/ghostex\";; *) GHOSTEX_REMOTE_DATA_DIR=\"$HOME/.local/share/ghostex\";; esac;; esac; ",
        "GHOSTEX_REMOTE_LEGACY_ROOT=\"$HOME/.ghostex/gxserver\"; ",
        "GHOSTEX_REMOTE_APP_ROOT=\"/Applications/Ghostex.app/Contents/Resources/Web/gxserver\"; ",
        "GXSERVER_BIN=\"$GHOSTEX_REMOTE_DATA_DIR/gxserver/package/bin/gxserver\"; ",
        "if [ ! -x \"$GXSERVER_BIN\" ] && [ -x \"$GHOSTEX_REMOTE_LEGACY_ROOT/package/bin/gxserver\" ]; then GXSERVER_BIN=\"$GHOSTEX_REMOTE_LEGACY_ROOT/package/bin/gxserver\"; fi; ",
        "if [ ! -x \"$GXSERVER_BIN\" ] && [ -x \"$HOME/.local/bin/gxserver\" ]; then GXSERVER_BIN=\"$HOME/.local/bin/gxserver\"; fi; ",
        "if [ ! -x \"$GXSERVER_BIN\" ] && [ -x \"$GHOSTEX_REMOTE_APP_ROOT/bin/gxserver\" ]; then GXSERVER_BIN=\"$GHOSTEX_REMOTE_APP_ROOT/bin/gxserver\"; fi; ",
        gpui_remote_newest_gxserver_selection!(),
        "GHOSTEX_BIN=\"$GHOSTEX_REMOTE_DATA_DIR/gxserver/package/bin/ghostex\"; ",
        "if [ ! -x \"$GHOSTEX_BIN\" ] && [ -x \"$GHOSTEX_REMOTE_LEGACY_ROOT/package/bin/ghostex\" ]; then GHOSTEX_BIN=\"$GHOSTEX_REMOTE_LEGACY_ROOT/package/bin/ghostex\"; fi; ",
        "if [ ! -x \"$GHOSTEX_BIN\" ] && [ -x \"$HOME/.local/bin/ghostex\" ]; then GHOSTEX_BIN=\"$HOME/.local/bin/ghostex\"; fi; ",
        "if [ ! -x \"$GXSERVER_BIN\" ] && [ ! -x \"$GHOSTEX_BIN\" ]; then exit 3; fi; ",
        "GHOSTEX_REMOTE_RESOLVED_BIN=\"$GXSERVER_BIN\"; ",
        "if [ ! -x \"$GHOSTEX_REMOTE_RESOLVED_BIN\" ]; then GHOSTEX_REMOTE_RESOLVED_BIN=\"$GHOSTEX_BIN\"; fi; ",
        "GHOSTEX_REMOTE_BIN_LINK=\"$(readlink \"$GHOSTEX_REMOTE_RESOLVED_BIN\" 2>/dev/null || true)\"; ",
        "case \"$GHOSTEX_REMOTE_BIN_LINK\" in /*) GHOSTEX_REMOTE_RESOLVED_BIN=\"$GHOSTEX_REMOTE_BIN_LINK\";; ?*) GHOSTEX_REMOTE_RESOLVED_BIN=\"$(dirname \"$GHOSTEX_REMOTE_RESOLVED_BIN\")/$GHOSTEX_REMOTE_BIN_LINK\";; esac; ",
        "GHOSTEX_REMOTE_IDENTITY_FILE=\"$(dirname \"$(dirname \"$GHOSTEX_REMOTE_RESOLVED_BIN\")\")/build-identity.json\"; ",
        "if [ ! -r \"$GHOSTEX_REMOTE_IDENTITY_FILE\" ] && [ -r \"$GHOSTEX_REMOTE_DATA_DIR/gxserver/package/build-identity.json\" ]; then GHOSTEX_REMOTE_IDENTITY_FILE=\"$GHOSTEX_REMOTE_DATA_DIR/gxserver/package/build-identity.json\"; fi; ",
        "if [ ! -r \"$GHOSTEX_REMOTE_IDENTITY_FILE\" ] && [ -r \"$GHOSTEX_REMOTE_LEGACY_ROOT/package/build-identity.json\" ]; then GHOSTEX_REMOTE_IDENTITY_FILE=\"$GHOSTEX_REMOTE_LEGACY_ROOT/package/build-identity.json\"; fi; ",
        // A package Ghostex installed there (the one Reinstall replaces), printed outside the markers.
        "if [ -r \"$GHOSTEX_REMOTE_DATA_DIR/gxserver/package/build-identity.json\" ] || [ -r \"$GHOSTEX_REMOTE_LEGACY_ROOT/package/build-identity.json\" ]; then printf '__GHOSTEX_REMOTE_GXSERVER_MANAGED__\\n'; fi; ",
        "printf '__GHOSTEX_REMOTE_GXSERVER_VERSION_START__\\n'; ",
        // The release the program prints first: every package's build-identity.json says 0.1.0.
        "if [ -n \"$GHOSTEX_REMOTE_GXSERVER_VERSION\" ]; then printf '%s\\n' \"$GHOSTEX_REMOTE_GXSERVER_VERSION\"; elif [ -r \"$GHOSTEX_REMOTE_IDENTITY_FILE\" ]; then cat \"$GHOSTEX_REMOTE_IDENTITY_FILE\"; elif [ -x \"$GXSERVER_BIN\" ]; then \"$GXSERVER_BIN\" --version 2>/dev/null || true; fi; ",
        "printf '\\n__GHOSTEX_REMOTE_GXSERVER_VERSION_END__\\n'"
    )
}

pub(crate) fn gpui_extract_remote_installed_gxserver_version(stdout: &str) -> Option<String> {
    let start = stdout.find(GPUI_REMOTE_GXSERVER_INSTALLED_VERSION_START_MARKER)?
        + GPUI_REMOTE_GXSERVER_INSTALLED_VERSION_START_MARKER.len();
    let payload = &stdout[start..];
    let end = payload.find(GPUI_REMOTE_GXSERVER_INSTALLED_VERSION_END_MARKER)?;
    let payload = payload[..end].trim();
    if payload.is_empty() {
        return None;
    }
    if let Ok(identity) = serde_json::from_str::<serde_json::Value>(payload) {
        /*
        Ghostex-managed packages ship build-identity.json, where the version is
        either its own field or the middle segment of `gxserver:<version>:<fingerprint>`.
        */
        if let Some(version) = identity
            .get("packageVersion")
            .and_then(serde_json::Value::as_str)
            .and_then(gpui_sanitized_remote_gxserver_version)
        {
            return Some(version);
        }
        return identity
            .get("buildIdentity")
            .and_then(serde_json::Value::as_str)
            .and_then(|identity| identity.split(':').nth(1))
            .and_then(gpui_sanitized_remote_gxserver_version);
    }
    gpui_sanitized_remote_gxserver_version(payload.lines().next().unwrap_or_default())
}

pub(crate) fn gpui_sanitized_remote_gxserver_version(raw: &str) -> Option<String> {
    let version = raw
        .trim()
        .strip_prefix("gxserver")
        .unwrap_or(raw)
        .trim()
        .to_string();
    if version.is_empty() || version.len() > GPUI_REMOTE_GXSERVER_INSTALLED_VERSION_MAX_LENGTH {
        return None;
    }
    version
        .chars()
        .all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '.' | '-' | '_' | '+')
        })
        .then_some(version)
}

#[cfg(test)]
mod home_network_tests {
    use super::*;

    fn words(stderr: &str) -> String {
        gpui_remote_sanitized_process_failure(
            "Remote gxserver connect failed.",
            &GpuiRemoteProcessResult {
                exit_code: 255,
                stderr: stderr.to_string(),
                stdout: String::new(),
            },
        )
    }

    #[test]
    fn a_mac_names_the_local_network_setting_for_a_home_address_only() {
        let at_home = [
            "ssh: connect to host 192.168.1.20 port 22: No route to host\r\n",
            "ssh: connect to host 10.0.0.7 port 2222: No route to host",
            "Warning: something else\nssh: connect to host kitchen.local port 22: No route to host",
        ];
        for stderr in at_home {
            assert!(gpui_remote_no_route_in_home_network(stderr), "{stderr}");
            let expected = if cfg!(target_os = "macos") {
                gpui_remote_home_network_message()
            } else {
                GPUI_REMOTE_UNREACHABLE_MESSAGE.to_string()
            };
            assert_eq!(words(stderr), expected);
        }
        let elsewhere = [
            // Tailscale, a public address and a plain name keep the text about both computers.
            "ssh: connect to host 100.101.102.103 port 22: No route to host",
            "ssh: connect to host 203.0.113.9 port 22: No route to host",
            "ssh: connect to host kitchen port 22: No route to host",
            "ssh: connect to host 192.168.1.20 port 22: Connection refused",
            "ssh: connect to host 192.168.1.20 port 22: Operation timed out",
        ];
        for stderr in elsewhere {
            assert!(!gpui_remote_no_route_in_home_network(stderr), "{stderr}");
            assert_eq!(words(stderr), GPUI_REMOTE_UNREACHABLE_MESSAGE);
        }
    }
}

#[cfg(test)]
mod this_computer_tests {
    use super::{gpui_remote_identity_instance, gpui_remote_is_this_computer};

    #[test]
    fn a_remote_with_this_computers_running_instance_is_this_computer() {
        let stdout = "motd line\n__GHOSTEX_REMOTE_IDENTITY_START__\n{\"startedAt\":\"2026-10-27T21:46:46.991Z\",\"pid\":123,\"serverId\":\"S6s\"}\n__GHOSTEX_REMOTE_IDENTITY_END__\n";
        let remote = gpui_remote_identity_instance(stdout);
        let local = remote.clone().unwrap();
        assert_eq!(local.server_id, "S6s");
        assert!(gpui_remote_is_this_computer(remote.as_ref(), Some(&local)));
        let mut other = local.clone();
        other.pid += 1;
        assert!(!gpui_remote_is_this_computer(remote.as_ref(), Some(&other)));
        // No identity on the remote, or no answer from this computer's own gxserver, is never a match.
        assert_eq!(gpui_remote_identity_instance(""), None);
        assert!(!gpui_remote_is_this_computer(None, Some(&local)));
        assert!(!gpui_remote_is_this_computer(Some(&local), None));
    }
}

#[cfg(test)]
mod protocol_mismatch_tests {
    use super::gpui_remote_protocol_mismatch_message_for;

    /// GitHub #476: a machine's own gxserver at another build connects; only another protocol is
    /// refused, naming the Ghostex to update.
    #[test]
    fn only_another_protocol_is_refused_with_the_ghostex_to_update() {
        assert_eq!(
            gpui_remote_protocol_mismatch_message_for(Some(1), 1, "10.50.0"),
            None
        );
        assert_eq!(
            gpui_remote_protocol_mismatch_message_for(None, 1, "10.50.0"),
            None
        );
        let older = gpui_remote_protocol_mismatch_message_for(Some(1), 2, "10.50.0").unwrap();
        assert!(older.contains("Update Ghostex on that machine to 10.50.0 to connect."));
        let newer = gpui_remote_protocol_mismatch_message_for(Some(3), 2, "10.50.0").unwrap();
        assert!(newer.contains("Update Ghostex on this computer to connect."));
    }
}
