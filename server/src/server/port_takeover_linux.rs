//! Linux: a starting gxserver found its port taken. Which process holds it, whether that process
//! is a hung Ghostex one to end, and what to tell the user when it is not.

use std::{
    fs,
    net::SocketAddr,
    path::PathBuf,
    time::{Duration, Instant},
};

use serde_json::json;
use tokio::net::TcpListener;

use crate::{
    constants::GXSERVER_PRODUCT,
    logging::{GxserverLogInput, GxserverLogger, LogLevel},
    paths::GxserverPaths,
    runtime::{is_build_identity_reusable, read_runtime_metadata},
};

use super::*;

/// How long the port may stay taken after its holder was ended.
const RELEASE_PATIENCE: Duration = Duration::from_secs(5);
/// How long a start waits while only a closing connection holds the port: Linux keeps one for 60 s
/// (TIME_WAIT), and ending a holder connected to itself leaves one behind.
const CLOSING_PATIENCE: Duration = Duration::from_secs(90);
/// How long a holder asked to stop (SIGTERM) gets before it is killed.
const TERMINATE_PATIENCE: Duration = Duration::from_secs(3);

/// What a process does with the port.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PortUse {
    Listening,
    /// A connection from the port to the port itself.
    SelfConnected,
    /// Anything else, such as a connection of its own that was given the port as its local end.
    Connection,
}

/// One socket that keeps `127.0.0.1:<port>` from being bound.
#[derive(Clone, Copy, Debug)]
struct PortSocket {
    port_use: PortUse,
    uid: u32,
    /// 0 for a connection that is closing, which no process owns any more.
    inode: u64,
}

#[derive(Clone, Debug)]
struct PortHolder {
    pid: u32,
    program: Option<PathBuf>,
    name: String,
    port_use: PortUse,
    inode: u64,
}

impl PortHolder {
    /// Whether this is one of Ghostex's own processes of this account: gxserver, which is also the
    /// `ghostex` and `gx` programs (links to it), told by its executable and never by its name.
    fn is_ghostex(&self) -> bool {
        // SAFETY: geteuid has no preconditions.
        let euid = unsafe { libc::geteuid() };
        let same_user = fs::metadata(format!("/proc/{}", self.pid))
            .is_ok_and(|metadata| std::os::unix::fs::MetadataExt::uid(&metadata) == euid);
        let ghostex_program = self
            .program
            .as_deref()
            .and_then(|program| program.file_name())
            .and_then(|file| file.to_str())
            .is_some_and(|file| {
                // A replaced executable reads as `<path> (deleted)`.
                matches!(
                    file.trim_end_matches(" (deleted)"),
                    "gxserver" | "ghostex" | "gx"
                )
            });
        same_user && ghostex_program && self.pid != std::process::id()
    }

    /// Whether it runs on the same `GHOSTEX_HOME` as this one (or neither has one). Another copy
    /// of Ghostex keeps its own.
    fn same_home(&self) -> bool {
        use std::os::unix::ffi::OsStrExt;
        let Ok(environment) = fs::read(format!("/proc/{}/environ", self.pid)) else {
            return false;
        };
        let held = environment
            .split(|byte| *byte == 0)
            .find_map(|entry| entry.strip_prefix(b"GHOSTEX_HOME="))
            .unwrap_or_default();
        held == std::env::var_os("GHOSTEX_HOME")
            .unwrap_or_default()
            .as_bytes()
    }

    /// Ended only when it serves the port or is stuck talking to itself on it. A Ghostex process
    /// whose connection to somewhere else happens to use the port may be a healthy server of
    /// another profile, so it is only named, and so is another copy of Ghostex, hung or not
    /// (ghostex_paths::port_conflict).
    fn may_be_ended(&self) -> bool {
        self.is_ghostex() && self.port_use != PortUse::Connection && self.same_home()
    }

    fn details(&self) -> serde_json::Value {
        json!({
            "pid": self.pid,
            "program": self.program.as_ref().map(|program| program.display().to_string()),
            "use": format!("{:?}", self.port_use),
            "ghostex": self.is_ghostex(),
        })
    }
}

/// The sockets in a `/proc/net/tcp` or `tcp6` table that hold `127.0.0.1:<port>`, either directly
/// or through an any-address socket.
fn port_sockets(table: &str, port: u16) -> Vec<PortSocket> {
    const ADDRESSES: [&str; 4] = [
        "0100007F",
        "00000000",
        "0000000000000000FFFF00000100007F",
        "00000000000000000000000000000000",
    ];
    table
        .lines()
        .skip(1)
        .filter_map(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            let (local, remote, state) = (fields.get(1)?, fields.get(2)?, fields.get(3)?);
            let (address, local_port) = local.split_once(':')?;
            if u16::from_str_radix(local_port, 16).ok()? != port || !ADDRESSES.contains(&address) {
                return None;
            }
            Some(PortSocket {
                port_use: match *state {
                    "0A" => PortUse::Listening,
                    _ if local == remote => PortUse::SelfConnected,
                    _ => PortUse::Connection,
                },
                uid: fields.get(7)?.parse().ok()?,
                inode: fields.get(9)?.parse().ok()?,
            })
        })
        .collect()
}

/// The sockets holding the port, the listener first, then a self-connection.
fn sockets_holding(port: u16) -> Vec<PortSocket> {
    let mut sockets: Vec<PortSocket> = ["/proc/net/tcp", "/proc/net/tcp6"]
        .iter()
        .filter_map(|table| fs::read_to_string(table).ok())
        .flat_map(|table| port_sockets(&table, port))
        .collect();
    sockets.sort_by_key(|socket| match socket.port_use {
        PortUse::Listening => 0,
        PortUse::SelfConnected => 1,
        PortUse::Connection => 2,
    });
    sockets
}

fn process_holds_socket(pid: u32, inode: u64) -> bool {
    let socket = format!("socket:[{inode}]");
    fs::read_dir(format!("/proc/{pid}/fd")).is_ok_and(|descriptors| {
        descriptors
            .flatten()
            .any(|entry| fs::read_link(entry.path()).is_ok_and(|link| link.as_os_str() == &*socket))
    })
}

/// Whether only connections that are closing, which no process owns, still hold the port.
fn only_closing_connections_hold(port: u16) -> bool {
    let sockets = sockets_holding(port);
    !sockets.is_empty() && sockets.iter().all(|socket| socket.inode == 0)
}

/// The process holding the port. Only this account's processes can be read, so `None` also covers a
/// holder of another account.
fn find_holder(port: u16) -> Option<PortHolder> {
    let pids: Vec<u32> = fs::read_dir("/proc")
        .ok()?
        .flatten()
        .filter_map(|entry| entry.file_name().to_str()?.parse().ok())
        .filter(|pid| *pid != std::process::id())
        .collect();
    sockets_holding(port)
        .into_iter()
        .filter(|socket| socket.inode != 0)
        .find_map(|socket| {
            let pid = *pids
                .iter()
                .find(|pid| process_holds_socket(**pid, socket.inode))?;
            let program = fs::read_link(format!("/proc/{pid}/exe")).ok();
            let name = program
                .as_deref()
                .and_then(|program| program.file_name())
                .map(|file| file.to_string_lossy().into_owned())
                .or_else(|| {
                    fs::read_to_string(format!("/proc/{pid}/comm"))
                        .ok()
                        .map(|comm| comm.trim().to_string())
                })
                .unwrap_or_else(|| "a program".to_string());
            Some(PortHolder {
                pid,
                program,
                name,
                port_use: socket.port_use,
                inode: socket.inode,
            })
        })
}

/// Ends exactly `holder.pid`, asking first (SIGTERM) and killing it when it does not let go, as a
/// stopped or stuck process cannot. `true` once it no longer holds the socket.
fn end_holder(holder: &PortHolder) -> bool {
    let Ok(pid) = libc::pid_t::try_from(holder.pid) else {
        return false;
    };
    if pid <= 1 {
        return false;
    }
    for (signal, patience) in [
        (libc::SIGTERM, TERMINATE_PATIENCE),
        (libc::SIGKILL, RELEASE_PATIENCE),
    ] {
        // Checked again before each signal, so a pid the kernel has reused is never signalled.
        if !process_holds_socket(holder.pid, holder.inode) {
            return true;
        }
        if !holder.is_ghostex() {
            return false;
        }
        // SAFETY: signals one process, identified above.
        unsafe { libc::kill(pid, signal) };
        let deadline = Instant::now() + patience;
        while Instant::now() < deadline {
            if !process_holds_socket(holder.pid, holder.inode) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    !process_holds_socket(holder.pid, holder.inode)
}

/// Ends a gxserver that answered health with `pid` but did not stop when asked. Only the process
/// that really listens on the port is ended, so a pid reported from inside a container or reused
/// since is never signalled.
pub(super) fn end_listening_gxserver(pid: u32, port: u16) -> bool {
    find_holder(port).is_some_and(|holder| {
        holder.pid == pid
            && holder.port_use == PortUse::Listening
            && holder.may_be_ended()
            && end_holder(&holder)
    })
}

/// What answers health on the port.
enum PortAnswer {
    Gxserver {
        build_identity: String,
    },
    Starting,
    /// Something answers, but not as a gxserver this one can use, such as another profile's server
    /// refusing this one's token. It is alive, so it is never ended.
    Other,
    Silent,
}

fn probe_port(paths: &GxserverPaths) -> PortAnswer {
    let token = crate::auth::read_gxserver_auth_token(paths).ok().flatten();
    let answer = crate::http_client::fetch_local_health_answer(
        token.as_ref().map(|auth| auth.token.as_str()),
        800,
    );
    let Ok(Some((status, body))) = answer else {
        return PortAnswer::Silent;
    };
    if body.get("product").and_then(serde_json::Value::as_str) == Some(GXSERVER_PRODUCT) {
        if status == 503 && ghostex_gx_protocol::server_starting_retry_after_value(&body).is_some()
        {
            return PortAnswer::Starting;
        }
        if let Some(build_identity) = body
            .get("buildIdentity")
            .and_then(serde_json::Value::as_str)
            .filter(|_| (200..300).contains(&status))
        {
            return PortAnswer::Gxserver {
                build_identity: build_identity.to_string(),
            };
        }
    }
    PortAnswer::Other
}

fn port_held_message(port: u16, holder: Option<&PortHolder>) -> String {
    use ghostex_paths::port_conflict::{port_conflict, PortConflict};
    if let Some(copy @ PortConflict::OtherCopy { .. }) = port_conflict(port) {
        return copy.to_string();
    }
    if let Some(holder) = holder {
        let who = format!(
            "{} (process {}{})",
            holder.name,
            holder.pid,
            holder
                .program
                .as_ref()
                .map(|program| format!(", {}", program.display()))
                .unwrap_or_default()
        );
        return match holder.port_use {
            PortUse::Listening if holder.is_ghostex() => format!(
                "Port {port} is already in use by {who}, a Ghostex process that is not the server this one can use. Stop that process, then start Ghostex again."
            ),
            PortUse::Listening => format!(
                "Port {port} is already in use by {who}, which is not Ghostex's server. Quit that program, then start Ghostex again."
            ),
            PortUse::SelfConnected => format!(
                "Port {port} is already in use by {who}, which self-connected on this port while gxserver was not running (both ends of its socket are on port {port}). Quit or restart that program, then start Ghostex again."
            ),
            PortUse::Connection => format!(
                "Port {port} is already in use by {who}, which holds it for a connection of its own without listening there. Quit that program, then start Ghostex again."
            ),
        };
    }
    let sockets = sockets_holding(port);
    // SAFETY: geteuid has no preconditions.
    let euid = unsafe { libc::geteuid() };
    if let Some(other) = sockets
        .iter()
        .find(|socket| socket.inode != 0 && socket.uid != euid)
    {
        if other.port_use == PortUse::SelfConnected {
            return format!(
                "Port {port} is already in use by a self-connected socket of another account (user id {}). `sudo ss -tanp 'sport = :{port}'` names it. Stop that program, then start Ghostex again.",
                other.uid
            );
        }
        return format!(
            "Port {port} is already in use by a program of another account (user id {}). `sudo ss -tanp 'sport = :{port}'` names it. Stop it, then start Ghostex again.",
            other.uid
        );
    }
    if only_closing_connections_hold(port) {
        if sockets
            .iter()
            .any(|socket| socket.port_use == PortUse::SelfConnected)
        {
            return format!(
                "Port {port} is already in use by a closing self-connected socket from while gxserver was not running. Start Ghostex again in a minute."
            );
        }
        return format!(
            "Port {port} is already in use by a connection that is still closing. Start Ghostex again in a minute."
        );
    }
    format!(
        "Port {port} is already in use, and Ghostex could not tell by which program. `sudo ss -tanp 'sport = :{port}'` names it. Stop it, then start Ghostex again."
    )
}

fn log_takeover(
    logger: &GxserverLogger,
    event: &str,
    started: Instant,
    error: Option<String>,
    details: serde_json::Value,
) {
    let _ = logger.log(GxserverLogInput {
        level: LogLevel::Warn,
        event: event.to_string(),
        server_id: None,
        request_id: None,
        client: None,
        duration_ms: Some(started.elapsed().as_millis()),
        error,
        details: Some(details),
    });
}

/// CDXC:ServerDaemon 2026-12-05 WHY:
/// GitHub #1243: after login a Linux computer's gxserver port stayed taken until a reboot, every
/// gxserver the app started gave up at once, and nothing said who held it. 58744 is inside Linux's
/// range for outgoing connections (32768 to 60999), so besides a hung server the holder can be any
/// program whose own connection was given that port, including a client that connected to itself
/// while no gxserver listened (reproduced: about 15,000 refused connects in a row end in one). Such
/// a socket does not listen, so health reads as "connection refused" while bind says "in use".
/// So the holder is looked up by the socket, listening or not. It is ended, by its pid, only when it
/// is a Ghostex process of this account (its executable, never its name) that listens there or is
/// connected to itself, and nothing has answered health while it held the port for the whole
/// PORT_TAKEOVER_PATIENCE. A
/// holder that answers anything is alive and is never ended for being slow or for refusing the
/// token; a gxserver that says it is starting is judged by the same rules as on Windows
/// (CDXC:ServerDaemon 2026-10-22 DECISION in startup_gate.rs). Any other holder is named with its
/// pid and program in the error and in gxserver.jsonl. `Ok(None)` means a gxserver of this build
/// already has the port.
/// SEE-ALSO: `plain_reason` in apps/desktop/src/app/helpers/board_gxserver/gxserver_start_failure.rs, which shows the user this error's naming.
pub(super) async fn bind_taking_over_holder(
    address: SocketAddr,
    paths: &GxserverPaths,
    build_identity: &str,
    logger: &GxserverLogger,
) -> anyhow::Result<Option<TcpListener>> {
    let port = address.port();
    let started = Instant::now();
    // The holder nothing answers for, and since when.
    let mut silent: Option<(u32, Instant)> = None;
    let mut ended: Option<(u32, Instant)> = None;
    loop {
        let error = match TcpListener::bind(address).await {
            Ok(listener) => return Ok(Some(listener)),
            Err(error) => error,
        };
        if error.kind() != std::io::ErrorKind::AddrInUse {
            return Err(error.into());
        }
        // Whether a holder that may be ended is still within its patience.
        let mut judging = false;
        // The holder to end now, with the event that records why.
        let mut take_over = None;
        let answer = probe_port(paths);
        if !matches!(answer, PortAnswer::Silent) {
            silent = None;
        }
        match answer {
            PortAnswer::Gxserver {
                build_identity: held,
            } => {
                if is_build_identity_reusable(Some(&held), Some(build_identity)) {
                    return Ok(None);
                }
                take_over = find_holder(port)
                    .filter(|holder| holder.port_use == PortUse::Listening)
                    .map(|holder| (holder, "staleGxserverPortTakeover"));
            }
            PortAnswer::Starting => {
                let holder =
                    find_holder(port).filter(|holder| holder.port_use == PortUse::Listening);
                let record = read_runtime_metadata(paths)
                    .ok()
                    .flatten()
                    .filter(|record| {
                        holder
                            .as_ref()
                            .is_some_and(|holder| holder.pid == record.pid)
                    });
                if record.is_some_and(|record| record.build_identity != build_identity) {
                    take_over = holder.map(|holder| (holder, "staleGxserverPortTakeover"));
                } else if same_build_holder_hung_starting_for(paths).is_some() {
                    take_over = holder.map(|holder| (holder, "hungGxserverStartupReplaced"));
                } else {
                    return Ok(None);
                }
            }
            PortAnswer::Other => {}
            PortAnswer::Silent => {
                let holder = find_holder(port).filter(PortHolder::may_be_ended);
                silent = holder.as_ref().map(|holder| {
                    silent
                        .filter(|(pid, _)| *pid == holder.pid)
                        .unwrap_or((holder.pid, Instant::now()))
                });
                if let Some((holder, (_, since))) = holder.zip(silent) {
                    if since.elapsed() >= PORT_TAKEOVER_PATIENCE {
                        take_over = Some((holder, "unresponsivePortHolderEnded"));
                    } else {
                        judging = true;
                    }
                }
            }
        }
        if let Some((holder, event)) = take_over.filter(|(holder, _)| holder.may_be_ended()) {
            if ended.map(|(pid, _)| pid) != Some(holder.pid) {
                // Read while the process is still there.
                let details = holder.details();
                let gone = end_holder(&holder);
                log_takeover(
                    logger,
                    event,
                    started,
                    (!gone).then(|| "The port holder did not exit when ended.".to_string()),
                    details,
                );
                ended = Some((holder.pid, Instant::now()));
            }
        }
        let waiting_for_release = ended.is_some_and(|(_, at)| at.elapsed() < RELEASE_PATIENCE);
        let closing =
            || started.elapsed() < CLOSING_PATIENCE && only_closing_connections_hold(port);
        if started.elapsed() >= PORT_TAKEOVER_PATIENCE
            && !judging
            && !waiting_for_release
            && !closing()
        {
            let holder = find_holder(port);
            let message = port_held_message(port, holder.as_ref());
            log_takeover(
                logger,
                "localPortHeld",
                started,
                Some(message.clone()),
                holder.map(|holder| holder.details()).unwrap_or_else(|| {
                    json!({
                        "port": port,
                        "selfConnected": sockets_holding(port)
                            .iter()
                            .any(|socket| socket.port_use == PortUse::SelfConnected),
                    })
                }),
            );
            return Err(anyhow::anyhow!(message));
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}
