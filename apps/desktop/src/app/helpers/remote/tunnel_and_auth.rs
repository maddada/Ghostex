// C1 wave-1 deferred split: apps/desktop/src/app/helpers/remote.rs (~8.2k
// lines) further divided into responsibility-scoped submodules (pure move,
// no logic changes). This file holds the remote gxserver tunnel spawn,
// authenticated-health wait, and SSH password/token keychain persistence.
// See docs/2026-08-22/repo-restructure/SPLITS.md C1.

use std::{
    collections::HashSet,
    net::TcpListener,
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
    thread,
    time::{Instant, SystemTime, UNIX_EPOCH},
};

use ghostex_paths::lasting_program::{LastingChild, Stream};

use crate::app::helpers::remote::terminal_sign_in::*;
use crate::app::helpers::*;
use crate::*;

/// Loopback ports currently reserved by in-flight or active remote gxserver tunnels in this
/// process. Held via [`GpuiRemoteTunnelPortGuard`] so two workspace windows connecting to the same
/// remote machine never pick the same `local_port`.
static GPUI_REMOTE_IN_USE_TUNNEL_PORTS: Mutex<Option<HashSet<u16>>> = Mutex::new(None);

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
static GPUI_REMOTE_NEXT_CONNECTION_HOLDER_ID: AtomicU64 = AtomicU64::new(1);

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
fn gpui_next_remote_connection_holder_id() -> u64 {
    GPUI_REMOTE_NEXT_CONNECTION_HOLDER_ID.fetch_add(1, Ordering::Relaxed)
}

/// RAII reservation of a loopback port owned by one remote gxserver tunnel in this process.
///
/// Released on drop (after the tunnel process has exited or its shared forward has been cancelled)
/// so neither concurrent connect races nor kept-port reuse can assign two windows the same
/// loopback port.
pub(crate) struct GpuiRemoteTunnelPortGuard {
    port: u16,
}

impl Drop for GpuiRemoteTunnelPortGuard {
    fn drop(&mut self) {
        let mut ports = GPUI_REMOTE_IN_USE_TUNNEL_PORTS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(set) = ports.as_mut() {
            set.remove(&self.port);
        }
    }
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
pub(crate) fn gpui_try_reserve_remote_tunnel_port(port: u16) -> Option<GpuiRemoteTunnelPortGuard> {
    {
        let mut ports = GPUI_REMOTE_IN_USE_TUNNEL_PORTS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let set = ports.get_or_insert_with(HashSet::new);
        if !set.insert(port) {
            return None;
        }
    }
    let guard = GpuiRemoteTunnelPortGuard { port };
    // Confirm nothing outside this process (another Ghostex instance, a lingering ssh process,
    // etc.) already holds 127.0.0.1:<port>, then drop the probe listener right away so ssh can
    // bind it.
    let listener = TcpListener::bind(("127.0.0.1", port)).ok()?;
    drop(listener);
    Some(guard)
}

/// A gxserver tunnel whose ssh may still be signing in. It ends when this is dropped.
#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
pub(crate) struct GpuiRemoteStartedTunnel {
    /// Taken only by [`Self::into_connection`].
    tunnel: Option<GpuiRemoteSpawnedTunnel>,
    port_guard: Option<GpuiRemoteTunnelPortGuard>,
    execution_target: GpuiRemoteExecutionTarget,
    local_port: u16,
    remote_port: u16,
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
impl GpuiRemoteStartedTunnel {
    /// A forward in the user's own SSH master has no ssh of its own, and counts as running.
    pub(crate) fn is_running(&mut self) -> bool {
        self.tunnel.as_mut().is_some_and(|tunnel| {
            tunnel
                .child
                .as_mut()
                .is_none_or(|child| matches!(child.try_wait(), Ok(None)))
        })
    }

    pub(crate) fn into_connection(
        mut self,
        machine_id: &str,
        token: &str,
        code_server_component_platform: Option<String>,
        capabilities: GpuiRemoteGxserverCapabilities,
    ) -> GpuiRemoteGxserverConnection {
        gpui_remote_gxserver_keep_port(machine_id, self.local_port);
        // Without an ssh of its own the tunnel goes through a connection of the user's, and so do
        // the terminals.
        let own_ssh = self
            .tunnel
            .as_ref()
            .is_some_and(|tunnel| tunnel.child.is_some());
        let spare = own_ssh
            .then(|| gpui_remote_spare_sign_in(machine_id, self.local_port, &self.execution_target))
            .flatten();
        let (child, forward) = self
            .tunnel
            .take()
            .map_or((None, None), |tunnel| (tunnel.child, tunnel.forward));
        GpuiRemoteGxserverConnection {
            _base_url: format!("http://127.0.0.1:{}", self.local_port),
            capabilities,
            code_server_component_platform,
            execution_target: self.execution_target.clone(),
            holder_id: gpui_next_remote_connection_holder_id(),
            local_port: self.local_port,
            presentation_stream_cancel: None,
            presentation_stream_generation: None,
            token: token.to_string(),
            machine_id: machine_id.to_string(),
            child,
            forward,
            liveness: GpuiRemoteTunnelLiveness::default(),
            this_computer: false,
            reverse_tunnel: None,
            silent: false,
            kept_ports: None,
            spare,
            port_guard: self.port_guard.take(),
        }
    }
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
impl Drop for GpuiRemoteStartedTunnel {
    fn drop(&mut self) {
        if let Some(child) = self
            .tunnel
            .as_mut()
            .and_then(|tunnel| tunnel.child.as_mut())
        {
            gpui_forget_remote_tunnel(child.id());
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// The ports a tunnel to the computer may listen on here, the ones it had before first.
#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
fn gpui_remote_gxserver_tunnel_ports(remote_machine_id: &str) -> Vec<u16> {
    let mut candidates = gpui_remote_gxserver_kept_ports(remote_machine_id);
    let others = gpui_remote_gxserver_candidate_ports();
    candidates.extend(
        others
            .into_iter()
            .filter(|port| !candidates.contains(port))
            .collect::<Vec<_>>(),
    );
    candidates
}

/// `None` when `local_port` is taken or ssh doesn't start.
#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
fn gpui_start_remote_gxserver_tunnel_on(
    config: &GpuiRemoteMachineConfig,
    execution_target: &GpuiRemoteExecutionTarget,
    local_port: u16,
) -> Option<GpuiRemoteStartedTunnel> {
    let port_guard = gpui_try_reserve_remote_tunnel_port(local_port)?;
    let tunnel = gpui_spawn_remote_gxserver_tunnel(config, execution_target, local_port).ok()?;
    Some(GpuiRemoteStartedTunnel {
        tunnel: Some(tunnel),
        port_guard: Some(port_guard),
        execution_target: execution_target.clone(),
        local_port,
        remote_port: gpui_remote_gxserver_port(&config.remote_machine_id, execution_target),
    })
}

/// Starts a tunnel to the computer's gxserver without waiting for its ssh to sign in.
#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
pub(crate) fn gpui_start_remote_gxserver_tunnel(
    config: &GpuiRemoteMachineConfig,
    execution_target: &GpuiRemoteExecutionTarget,
) -> Option<GpuiRemoteStartedTunnel> {
    gpui_remote_gxserver_tunnel_ports(&config.remote_machine_id)
        .into_iter()
        .find_map(|port| gpui_start_remote_gxserver_tunnel_on(config, execution_target, port))
}

/// Opens the tunnel, or goes on with `started` when that one leads to the same gxserver.
#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
pub(crate) fn gpui_open_remote_gxserver_tunnel(
    config: &GpuiRemoteMachineConfig,
    execution_target: &GpuiRemoteExecutionTarget,
    token: &str,
    code_server_component_platform: Option<String>,
    started: Option<GpuiRemoteStartedTunnel>,
) -> Result<GpuiRemoteGxserverConnection, String> {
    let remote_port = gpui_remote_gxserver_port(&config.remote_machine_id, execution_target);
    let started = started.filter(|started| {
        started.execution_target == *execution_target && started.remote_port == remote_port
    });
    let mut other_copy = None;
    let tunnels = started.into_iter().chain(
        gpui_remote_gxserver_tunnel_ports(&config.remote_machine_id)
            .into_iter()
            .filter_map(|port| {
                gpui_start_remote_gxserver_tunnel_on(config, execution_target, port)
            }),
    );
    for mut started in tunnels {
        let local_port = started.local_port;
        let health = gpui_wait_for_remote_authenticated_health(
            local_port,
            token,
            started
                .tunnel
                .as_mut()
                .and_then(|tunnel| tunnel.child.as_mut()),
        );
        // Asked while the tunnel still runs.
        if matches!(health, Err(GpuiRemoteHealthWaitFailure::TokenRefused)) {
            other_copy = ghostex_paths::port_conflict::open_health(
                local_port,
                GPUI_REMOTE_OTHER_COPY_TIMEOUT,
            );
        }
        // A tunnel that is still running bound its port (ExitOnForwardFailure), so another port
        // would only be another SSH login over the same link (GitHub #361). A forward registered
        // in the user's master is listening on the port it was given, so the same holds there.
        if !started.is_running() {
            continue;
        }
        if let Ok(capabilities) = health {
            return Ok(started.into_connection(
                &config.remote_machine_id,
                token,
                code_server_component_platform,
                capabilities,
            ));
        }
        break;
    }
    // The token was just read from that computer's own Ghostex, so a gxserver there that refuses it
    // is another copy's (CDXC:ServerDaemon 2026-12-17 in packages/paths/src/port_conflict.rs).
    if let Some(health) = other_copy {
        return Err(ghostex_paths::port_conflict::other_copy_on_that_computer(
            gpui_remote_gxserver_port(&config.remote_machine_id, execution_target),
            &health,
        ));
    }
    Err(match execution_target {
        GpuiRemoteExecutionTarget::PosixHost | GpuiRemoteExecutionTarget::WindowsPowerShell => {
            "Could not open an authenticated SSH tunnel to remote gxserver.".to_string()
        }
        GpuiRemoteExecutionTarget::WindowsWsl { .. } => {
            "gxserver started inside WSL2, but the SSH tunnel could not reach it through the Windows host's localhost forwarding. Enable WSL localhost forwarding, then reconnect.".to_string()
        }
    })
}

pub(crate) fn gpui_remote_code_server_component_platform_from_install_target(
    target: &GpuiRemoteInstallTarget,
) -> Option<String> {
    if target.normalized_os() == "windows" && target.normalized_arch() == "x64" {
        return Some("windows-x64".to_string());
    }
    if target.normalized_os() == "darwin" {
        return match target.normalized_arch().as_str() {
            "arm64" => Some("darwin-arm64".to_string()),
            "x64" => Some("darwin-x64".to_string()),
            _ => None,
        };
    }
    if target.normalized_os() != "linux" {
        return None;
    }
    match target.normalized_arch().as_str() {
        "x64" => Some("linux-x64".to_string()),
        "arm64" => Some("linux-arm64".to_string()),
        _ => None,
    }
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
/// CDXC:CodeEditor 2026-10-16 WHY:
/// A Mac remote returned no platform, so the Code view never started for it from any client (reported from a Windows PC). A Mac remote runs the editor its own Ghostex has (`source_code_server_remote_macos_editor_link_command`); a client cannot supply one, since only macOS manifests carry the darwin component and an NTFS extraction would lose its modes and links.
pub(crate) fn gpui_remote_code_server_component_platform(
    config: &GpuiRemoteMachineConfig,
    execution_target: &GpuiRemoteExecutionTarget,
) -> Option<String> {
    let probe = if matches!(execution_target, GpuiRemoteExecutionTarget::PosixHost) {
        gpui_run_remote_ssh_posix_sh(
            config,
            gpui_remote_platform_probe_command_for(execution_target),
            GPUI_REMOTE_GXSERVER_INSTALL_PROBE_TIMEOUT,
        )
    } else {
        gpui_run_remote_ssh_in_execution_target(
            config,
            execution_target,
            gpui_remote_platform_probe_command_for(execution_target),
            GPUI_REMOTE_GXSERVER_INSTALL_PROBE_TIMEOUT,
        )
    };
    let target = (probe.exit_code == 0)
        .then(|| gpui_extract_remote_install_target(probe.stdout.as_str()))
        .flatten()?;
    gpui_remote_code_server_component_platform_from_install_target(&target)
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
pub(crate) fn gpui_spawn_remote_gxserver_tunnel(
    config: &GpuiRemoteMachineConfig,
    execution_target: &GpuiRemoteExecutionTarget,
    local_port: u16,
) -> Result<GpuiRemoteSpawnedTunnel, String> {
    let mut arguments = Vec::new();
    let remote_port = gpui_remote_gxserver_port(&config.remote_machine_id, execution_target);
    // Bound to 127.0.0.1 explicitly, like the code-server tunnel: without a bind address ssh can
    // succeed on ::1 alone while another account already holds 127.0.0.1:<port>, which is where
    // the health probe then sends the token. The registry matches this exact `-L` value.
    let forward = format!("127.0.0.1:{local_port}:127.0.0.1:{remote_port}");
    // The machine that reuses the user's SSH connection gets no ssh process of its own: the
    // forward is registered in that master, which keeps it until this app takes it back
    // (GitHub #496).
    if config.reuse_ssh_connection {
        let _ = gpui_remote_ssh_forward_in_existing_connection(config, "-L", forward.as_str())?;
        return Ok(GpuiRemoteSpawnedTunnel {
            child: None,
            forward: GpuiRemoteSharedSshForward::new(config, "-L", forward.as_str()),
            _askpass: None,
        });
    }
    let target_arguments = gpui_remote_ssh_target_arguments(config)?;
    let askpass = gpui_remote_ssh_askpass_script(config, GpuiAskpassServe::Handshake)?;
    if !matches!(
        execution_target,
        GpuiRemoteExecutionTarget::WindowsWsl { .. }
    ) {
        arguments.push("-N".to_string());
    }
    arguments.extend(gpui_remote_ssh_tunnel_options(config));
    arguments.extend([
        "-o".to_string(),
        "ExitOnForwardFailure=yes".to_string(),
        "-L".to_string(),
        forward.clone(),
    ]);
    arguments.extend(target_arguments);
    if let GpuiRemoteExecutionTarget::WindowsWsl { distribution } = execution_target {
        arguments.push(gpui_remote_command_for_windows_wsl(
            Some(distribution.as_str()),
            gpui_remote_windows_wsl_gxserver_owner_command(),
        ));
    }
    let mut command = gpui_remote_background_command(&gpui_remote_ssh_executable());
    command.args(arguments);
    if let Some(environment) = gpui_remote_ssh_askpass_environment(askpass.as_ref()) {
        command.envs(environment);
    }
    let mut child = gpui_spawn_remote_tunnel(&mut command, Stream::Nowhere)
        .map_err(|_| "Could not start the SSH tunnel.".to_string())?;
    gpui_record_remote_tunnel(child.id(), forward.as_str());
    // Do not sleep 350 ms unconditionally here: `gpui_wait_for_remote_authenticated_health`
    // already checks `child.try_wait()` on every poll and ramps up with fast progressive backoff
    // (20 -> 50 -> 100 -> 200 ms), catching both immediate tunnel exits and fast LAN binds.
    if !matches!(child.try_wait(), Ok(None)) {
        gpui_forget_remote_tunnel(child.id());
        let _ = child.kill();
        let _ = child.wait();
        return Err("SSH tunnel exited before remote gxserver became reachable.".to_string());
    }
    Ok(GpuiRemoteSpawnedTunnel {
        child: Some(child),
        forward: None,
        _askpass: askpass,
    })
}

/// The local ports each machine's gxserver tunnels listened on, the last one first, while this app
/// runs.
///
/// CDXC:RemoteMachines 2026-11-14 WHY:
/// A page from another computer is opened at this machine's tunnel address (`gpui_remote_machine_url`) and posts its drafts and answers back to the address it was loaded from. Each time the link dropped and came back (an Easy Connect helper that ended, a tunnel that exited) the rebuilt tunnel listened on a new random port, so every page window opened before it, shown or hidden, kept posting to a port nothing listened on and said "Not sent yet: Ghostex can't be reached. Trying again…" for good (seen on Omarchy with a page from the user's Mac). A rebuilt tunnel now asks for its previous port first, as the phone's forward keeps its port across reconnects (GhostexPortForward.kt), so the addresses already handed out work again once the link is back; a port something else took meanwhile falls back to a new one.
static GPUI_REMOTE_GXSERVER_KEPT_PORTS: std::sync::Mutex<
    Option<std::collections::HashMap<String, Vec<u16>>>,
> = std::sync::Mutex::new(None);
/// How many of a computer's tunnel ports are remembered. Every window has tunnels of its own, and
/// each one that replaces a silent one needs another port, so a page that stays open for days can
/// be many ports behind.
const GPUI_REMOTE_GXSERVER_KEPT_PORTS_MAX: usize = 64;

fn gpui_remote_gxserver_kept_ports(remote_machine_id: &str) -> Vec<u16> {
    GPUI_REMOTE_GXSERVER_KEPT_PORTS
        .lock()
        .ok()
        .and_then(|ports| ports.as_ref()?.get(remote_machine_id).cloned())
        .unwrap_or_default()
}

/// The other ports tunnels to the computer had, whose addresses may still be in use here
/// (kept_port.rs).
pub(crate) fn gpui_remote_gxserver_earlier_ports(
    remote_machine_id: &str,
    local_port: u16,
) -> Vec<u16> {
    let mut ports = gpui_remote_gxserver_kept_ports(remote_machine_id);
    ports.retain(|port| *port != local_port);
    ports
}

fn gpui_remote_gxserver_keep_port(remote_machine_id: &str, port: u16) {
    if let Ok(mut ports) = GPUI_REMOTE_GXSERVER_KEPT_PORTS.lock() {
        let kept = ports
            .get_or_insert_with(Default::default)
            .entry(remote_machine_id.to_string())
            .or_default();
        kept.retain(|earlier| *earlier != port);
        kept.insert(0, port);
        kept.truncate(GPUI_REMOTE_GXSERVER_KEPT_PORTS_MAX);
    }
}

pub(crate) fn gpui_remote_gxserver_candidate_ports() -> Vec<u16> {
    let range =
        u64::from(GPUI_REMOTE_GXSERVER_TUNNEL_PORT_MAX - GPUI_REMOTE_GXSERVER_TUNNEL_PORT_MIN + 1);
    let seed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos() as u64
        ^ u64::from(std::process::id());
    let mut ports = Vec::with_capacity(GPUI_REMOTE_GXSERVER_TUNNEL_ATTEMPTS);
    let mut seen = HashSet::new();
    for attempt in 0..(GPUI_REMOTE_GXSERVER_TUNNEL_ATTEMPTS * 2) {
        let offset = seed
            .wrapping_add((attempt as u64).wrapping_mul(7_919))
            .wrapping_rem(range);
        let port = GPUI_REMOTE_GXSERVER_TUNNEL_PORT_MIN + offset as u16;
        if seen.insert(port) {
            ports.push(port);
        }
        if ports.len() == GPUI_REMOTE_GXSERVER_TUNNEL_ATTEMPTS {
            break;
        }
    }
    ports
}

/// How long a gxserver there may refuse a token read from that computer a moment ago before the
/// connect gives up: it can be restarting, but a refusal never turns into a yes by itself.
const GPUI_REMOTE_TOKEN_REFUSED_PATIENCE: Duration = Duration::from_secs(5);
/// How long the open health answer may take to cross the tunnel.
const GPUI_REMOTE_OTHER_COPY_TIMEOUT: Duration = Duration::from_secs(5);

/// Why no healthy answer came through a new tunnel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GpuiRemoteHealthWaitFailure {
    NotReached,
    /// A gxserver answers there and keeps refusing the token.
    TokenRefused,
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
/// Waits for the new tunnel to carry a healthy answer. The port refuses until SSH has logged in
/// and bound it, which takes several round trips on a slow link, so the wait lasts
/// [`GPUI_REMOTE_GXSERVER_HEALTH_DEADLINE`] and each probe may take
/// [`GPUI_REMOTE_GXSERVER_HEALTH_TIMEOUT`]; an SSH process that exits ends it at once, so a refused
/// login or an unreachable host is still reported as soon as SSH gives up (GitHub #361).
///
/// `tunnel` is `None` when the forward lives in the user's own SSH master (GitHub #496): the
/// listener is up before the first probe, so refusal after refusal there means that machine does
/// not serve gxserver on that port, and the wait gives up after
/// [`GPUI_REMOTE_GXSERVER_REGISTERED_FORWARD_REFUSAL_DEADLINE`] instead of the full deadline.
pub(crate) fn gpui_wait_for_remote_authenticated_health(
    local_port: u16,
    token: &str,
    mut tunnel: Option<&mut LastingChild>,
) -> Result<GpuiRemoteGxserverCapabilities, GpuiRemoteHealthWaitFailure> {
    let has_ssh_process = tunnel.is_some();
    let deadline = Instant::now() + GPUI_REMOTE_GXSERVER_HEALTH_DEADLINE;
    let mut refused_since: Option<Instant> = None;
    let mut token_refused_since: Option<Instant> = None;
    let mut attempt: usize = 0;
    const FAST_BACKOFF_MS: [u64; 5] = [20, 50, 100, 100, 100];
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(GpuiRemoteHealthWaitFailure::NotReached);
        }
        if let Some(child) = tunnel.as_deref_mut()
            && !matches!(child.try_wait(), Ok(None))
        {
            return Err(GpuiRemoteHealthWaitFailure::NotReached);
        }
        let probe = gpui_remote_health_probe(
            local_port,
            token,
            remaining.min(GPUI_REMOTE_GXSERVER_HEALTH_TIMEOUT),
        );
        if matches!(probe, GpuiRemoteHealthProbe::TokenRefused) {
            let since = *token_refused_since.get_or_insert_with(Instant::now);
            if since.elapsed() >= GPUI_REMOTE_TOKEN_REFUSED_PATIENCE {
                return Err(GpuiRemoteHealthWaitFailure::TokenRefused);
            }
        } else {
            token_refused_since = None;
        }
        match probe {
            GpuiRemoteHealthProbe::Healthy(capabilities) => return Ok(capabilities),
            GpuiRemoteHealthProbe::Refused if !has_ssh_process => {
                let since = *refused_since.get_or_insert_with(Instant::now);
                if since.elapsed() >= GPUI_REMOTE_GXSERVER_REGISTERED_FORWARD_REFUSAL_DEADLINE {
                    return Err(GpuiRemoteHealthWaitFailure::NotReached);
                }
            }
            _ => refused_since = None,
        }
        let delay = FAST_BACKOFF_MS
            .get(attempt)
            .map(|&ms| Duration::from_millis(ms))
            .unwrap_or(GPUI_REMOTE_GXSERVER_TUNNEL_RETRY_DELAY);
        attempt = attempt.saturating_add(1);
        thread::sleep(delay.min(deadline.saturating_duration_since(Instant::now())));
    }
}

/// Reads the fixed capability names GPUI selects remote operations with out of a
/// healthy `/api/health/server` body. A daemon that predates a capability simply
/// omits it, so an unparsable or capability-less answer means "not supported"
/// rather than a failed connection.
pub(crate) fn gpui_remote_gxserver_capabilities_from_health_response(
    response: &str,
) -> GpuiRemoteGxserverCapabilities {
    let Some((headers, body)) = response.split_once("\r\n\r\n") else {
        return GpuiRemoteGxserverCapabilities::default();
    };
    let Ok(body) = gxserver_http_response_body(headers, body) else {
        return GpuiRemoteGxserverCapabilities::default();
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(body.as_str()) else {
        return GpuiRemoteGxserverCapabilities::default();
    };
    let advertises = |capability: &str| {
        value
            .get("capabilities")
            .and_then(serde_json::Value::as_array)
            .is_some_and(|capabilities| {
                capabilities
                    .iter()
                    .filter_map(serde_json::Value::as_str)
                    .any(|advertised| advertised == capability)
            })
    };
    GpuiRemoteGxserverCapabilities {
        code_server_prompt_editor: advertises(GPUI_GXSERVER_CODE_SERVER_PROMPT_EDITOR_CAPABILITY),
        browser_tcp_websocket_v1: advertises("browserTcpWebSocketV1"),
        remote_screen: advertises("remoteScreen"),
        remote_screen_switch: advertises("remoteScreenSwitch"),
        protocol_version: value
            .get("protocolVersion")
            .and_then(serde_json::Value::as_u64),
        instance: gpui_remote_gxserver_instance(&value),
        zmx_missing: value
            .get("tools")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
            .any(|tool| {
                tool.get("tool").and_then(serde_json::Value::as_str) == Some("zmx")
                    && tool
                        .get("availability")
                        .and_then(serde_json::Value::as_str)
                        .is_some_and(|availability| availability != "available")
            }),
    }
}

#[cfg(test)]
mod zmx_health_tests {
    use super::gpui_remote_gxserver_capabilities_from_health_response;

    fn capabilities(body: &str) -> crate::app::model::GpuiRemoteGxserverCapabilities {
        gpui_remote_gxserver_capabilities_from_health_response(&format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        ))
    }

    #[test]
    fn a_health_answer_says_when_zmx_cannot_be_resolved() {
        let tool = |availability: &str| {
            format!(
                r#"{{"tools":[{{"tool":"bd","availability":"missing"}},{{"tool":"zmx","availability":"{availability}"}}]}}"#
            )
        };
        assert!(capabilities(&tool("missing")).zmx_missing);
        // A missing `bd` is the project board's business, not the machine's.
        assert!(!capabilities(&tool("available")).zmx_missing);
        // An older daemon's answer says nothing either way.
        assert!(!capabilities(r#"{"capabilities":[]}"#).zmx_missing);
    }

    #[test]
    fn a_health_answer_carries_its_protocol_version() {
        assert_eq!(
            capabilities(r#"{"protocolVersion":1}"#).protocol_version,
            Some(1)
        );
        assert_eq!(capabilities("{}").protocol_version, None);
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum GpuiRemoteSshPasswordKeychainResult {
    Unsupported,
    Failed,
    Success,
}

pub(crate) fn gpui_remote_machine_password_failure_title(has_password: bool) -> &'static str {
    if has_password {
        "SSH password not saved"
    } else {
        "SSH password not removed"
    }
}

pub(crate) fn gpui_normalize_remote_machine_id(input: &str) -> Option<String> {
    let id = input.trim();
    if id.is_empty() || id.chars().count() > GPUI_REMOTE_MACHINE_ID_MAX_CHARS {
        return None;
    }
    let prefix_len = "remote-".len();
    if id.len() <= prefix_len
        || !id
            .get(..prefix_len)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("remote-"))
    {
        return None;
    }
    let Some(suffix) = id.get(prefix_len..) else {
        return None;
    };
    if suffix
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-')
    {
        return Some(id.to_string());
    }
    None
}

pub(crate) fn gpui_remote_machine_id_from_value(value: &serde_json::Value) -> Option<String> {
    value
        .as_object()
        .and_then(|machine| machine.get("id"))
        .and_then(serde_json::Value::as_str)
        .and_then(gpui_normalize_remote_machine_id)
}

pub(crate) fn gpui_settings_object_has_remote_machine_id(
    object: &serde_json::Map<String, serde_json::Value>,
    remote_machine_id: &str,
) -> bool {
    object
        .get("remoteMachines")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|machines| {
            machines.iter().any(|machine| {
                gpui_remote_machine_id_from_value(machine).as_deref() == Some(remote_machine_id)
            })
        })
}

pub(crate) fn gpui_set_remote_machine_password_marker(
    object: &mut serde_json::Map<String, serde_json::Value>,
    remote_machine_id: &str,
    has_password: bool,
) -> bool {
    let Some(machines) = object
        .get_mut("remoteMachines")
        .and_then(serde_json::Value::as_array_mut)
    else {
        return false;
    };
    for machine in machines {
        let Some(machine_object) = machine.as_object_mut() else {
            continue;
        };
        if machine_object
            .get("id")
            .and_then(serde_json::Value::as_str)
            .and_then(gpui_normalize_remote_machine_id)
            .as_deref()
            != Some(remote_machine_id)
        {
            continue;
        }
        if has_password {
            machine_object.insert(
                "sshPasswordSaved".to_string(),
                serde_json::Value::Bool(true),
            );
        } else {
            machine_object.remove("sshPasswordSaved");
        }
        return true;
    }
    false
}

pub(crate) fn gpui_removed_remote_machine_ids(
    previous_settings: &serde_json::Map<String, serde_json::Value>,
    next_settings: &serde_json::Map<String, serde_json::Value>,
) -> Vec<String> {
    let next_ids: HashSet<String> = next_settings
        .get("remoteMachines")
        .and_then(serde_json::Value::as_array)
        .map(|machines| {
            machines
                .iter()
                .filter_map(gpui_remote_machine_id_from_value)
                .collect()
        })
        .unwrap_or_default();
    let Some(previous_machines) = previous_settings
        .get("remoteMachines")
        .and_then(serde_json::Value::as_array)
    else {
        return Vec::new();
    };
    let mut seen = HashSet::new();
    let mut removed = Vec::new();
    for machine in previous_machines {
        let Some(remote_machine_id) = gpui_remote_machine_id_from_value(machine) else {
            continue;
        };
        if !next_ids.contains(&remote_machine_id) && seen.insert(remote_machine_id.clone()) {
            removed.push(remote_machine_id);
        }
    }
    removed
}

pub(crate) fn gpui_removed_remote_machine_password_ids(
    previous_settings: &serde_json::Map<String, serde_json::Value>,
    next_settings: &serde_json::Map<String, serde_json::Value>,
) -> Vec<String> {
    let next_ids: HashSet<String> = next_settings
        .get("remoteMachines")
        .and_then(serde_json::Value::as_array)
        .map(|machines| {
            machines
                .iter()
                .filter_map(gpui_remote_machine_id_from_value)
                .collect()
        })
        .unwrap_or_default();
    let Some(previous_machines) = previous_settings
        .get("remoteMachines")
        .and_then(serde_json::Value::as_array)
    else {
        return Vec::new();
    };
    let mut seen = HashSet::new();
    let mut removed = Vec::new();
    for machine in previous_machines {
        let Some(machine_object) = machine.as_object() else {
            continue;
        };
        if machine_object
            .get("sshPasswordSaved")
            .and_then(serde_json::Value::as_bool)
            != Some(true)
        {
            continue;
        }
        let Some(remote_machine_id) = gpui_remote_machine_id_from_value(machine) else {
            continue;
        };
        if !next_ids.contains(&remote_machine_id) && seen.insert(remote_machine_id.clone()) {
            removed.push(remote_machine_id);
        }
    }
    removed
}

#[cfg(target_os = "macos")]
pub(crate) fn gpui_save_remote_machine_password_to_keychain(
    remote_machine_id: &str,
    password: &str,
) -> GpuiRemoteSshPasswordKeychainResult {
    let Ok(remote_machine_id) = std::ffi::CString::new(remote_machine_id) else {
        return GpuiRemoteSshPasswordKeychainResult::Failed;
    };
    let password_bytes = password.as_bytes();
    match unsafe {
        GhostexGpuiSaveRemoteSshPassword(
            remote_machine_id.as_ptr(),
            password_bytes.as_ptr(),
            password_bytes.len(),
        )
    } {
        1 => GpuiRemoteSshPasswordKeychainResult::Success,
        -1 => GpuiRemoteSshPasswordKeychainResult::Unsupported,
        _ => GpuiRemoteSshPasswordKeychainResult::Failed,
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
pub(crate) fn gpui_save_remote_machine_password_to_keychain(
    _remote_machine_id: &str,
    _password: &str,
) -> GpuiRemoteSshPasswordKeychainResult {
    GpuiRemoteSshPasswordKeychainResult::Unsupported
}

/// Saves `token` as `remote_machine_id`'s daemon token in secure system storage, off the calling
/// thread (`token_keychain_save.rs`). What happens to the save is in the remote log: a wait that
/// outlasts ten seconds (`tokenSaveWaiting`), a save that failed and when it is tried again
/// (`tokenSaveFailed`), and the end of a save that waited or was retried (`tokenSaved`).
pub(crate) fn gpui_save_remote_gxserver_token_soon(remote_machine_id: &str, token: &str) {
    use super::token_keychain_save::{TokenSaveNote, TokenSaveOutcome, TokenSaver};
    static SAVER: std::sync::OnceLock<std::sync::Arc<TokenSaver>> = std::sync::OnceLock::new();
    SAVER
        .get_or_init(|| {
            TokenSaver::new(
                Box::new(|remote_machine_id, token| {
                    match gpui_save_remote_gxserver_token_to_keychain(remote_machine_id, token) {
                        GpuiRemoteTokenKeychainResult::Success => TokenSaveOutcome::Saved,
                        GpuiRemoteTokenKeychainResult::Unsupported
                        | GpuiRemoteTokenKeychainResult::Failed => TokenSaveOutcome::Failed,
                    }
                }),
                Box::new(|note| {
                    let (event, details) = match note {
                        TokenSaveNote::Waiting { machine_id, waited } => (
                            "gpui.remoteGxserver.tokenSaveWaiting",
                            serde_json::json!({
                                "level": "warning",
                                "machineId": machine_id,
                                "waitedMs": waited.as_millis() as u64,
                            }),
                        ),
                        TokenSaveNote::Saved {
                            machine_id,
                            took,
                            tries,
                        } => {
                            // A save that went through at once is not worth a line.
                            if tries == 1 && took < std::time::Duration::from_secs(10) {
                                return;
                            }
                            (
                                "gpui.remoteGxserver.tokenSaved",
                                serde_json::json!({
                                    "machineId": machine_id,
                                    "tookMs": took.as_millis() as u64,
                                    "tries": tries,
                                }),
                            )
                        }
                        TokenSaveNote::Failed {
                            machine_id,
                            tries,
                            retry_in,
                        } => (
                            "gpui.remoteGxserver.tokenSaveFailed",
                            serde_json::json!({
                                "machineId": machine_id,
                                "tries": tries,
                                "retryInMs": retry_in.map(|wait| wait.as_millis() as u64),
                            }),
                        ),
                    };
                    support_logs::append_always(
                        support_logs::GpuiSupportLog::RemoteGxserverInstall,
                        event,
                        details,
                    );
                }),
            )
        })
        .save_soon(remote_machine_id, token);
}

#[cfg(target_os = "macos")]
pub(crate) fn gpui_save_remote_gxserver_token_to_keychain(
    remote_machine_id: &str,
    token: &str,
) -> GpuiRemoteTokenKeychainResult {
    let Ok(remote_machine_id) = std::ffi::CString::new(remote_machine_id) else {
        return GpuiRemoteTokenKeychainResult::Failed;
    };
    let token_bytes = token.as_bytes();
    match unsafe {
        GhostexGpuiSaveRemoteGxserverToken(
            remote_machine_id.as_ptr(),
            token_bytes.as_ptr(),
            token_bytes.len(),
        )
    } {
        1 => GpuiRemoteTokenKeychainResult::Success,
        -1 => GpuiRemoteTokenKeychainResult::Unsupported,
        _ => GpuiRemoteTokenKeychainResult::Failed,
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
pub(crate) fn gpui_save_remote_gxserver_token_to_keychain(
    _remote_machine_id: &str,
    _token: &str,
) -> GpuiRemoteTokenKeychainResult {
    GpuiRemoteTokenKeychainResult::Unsupported
}
