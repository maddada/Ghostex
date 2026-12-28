//! Whether the process listening on a loopback port belongs to this account, checked before a
//! client sends it the gxserver token.
//!
//! CDXC:ServerDaemon 2026-11-05 DECISION:
//! User (security audit, Q17 "check the port's owner first"): every gxserver client sent its
//! permanent token to whatever answered on 127.0.0.1:<port>, and any account can listen on a port
//! above 1024 while gxserver is not running (after a reboot, during a restart, on a shared Linux
//! host before the user's gxserver starts), so another account could collect the token by taking
//! the port first. Before a token goes to a loopback address, the client now checks that a process
//! of this account owns the listening socket, and refuses with a clear error when another account
//! does. Linux reads the socket's owner from /proc/net/tcp; macOS looks through this account's own
//! processes for the listener (gxserver's pid from its runtime file first), since another account's
//! sockets cannot be read without root and the kernel never lets two accounts share a listening
//! port; Windows maps the port to its process and compares the process's user with ours. On Linux
//! and Windows, root and SYSTEM count as ours: they can read the token file anyway, and rootful
//! Docker's `docker-proxy` holds a local Cloud Box's port. On macOS, `netstat -anv` does list
//! root's listeners from an ordinary shell, but the same call and the socket-table sysctls came
//! back empty from a test binary (a process macOS gives no network visibility), so whether a
//! client could read them would depend on how it was started. The check therefore stays fail
//! closed there: a listener outside this account's processes is refused, root's included; Docker
//! Desktop's ports belong to the user on macOS.
//! When nothing listens, the request goes ahead and fails on its own. No protocol change, so every
//! gxserver version still works.
//! On Windows a listener this account can't open (another account's, or one running with an
//! administrator's full token) is refused in its own words (2026-11-08), since Windows can't say
//! which it is; the exceptions are WSL's own localhost relay for this logon (`is_wsl_localhost_relay`,
//! 2026-12-09) and the SSH way back of a connected computer (`check_ssh_way_back_url`).
//! The check runs on every call (review 2026-11-05): an earlier 5-second trust let a reconnect
//! during a gxserver restart skip it, the very moment another account can take the port. Only the
//! pid found last time is remembered, and it is checked first (about 0.1 ms on macOS).
//! SEE-ALSO: the clients that call `check_url` / `check_host_port` (server/src/http_client.rs,
//! server/src/ghostex_cli/rpc.rs, packages/gx-client, packages/gx-chat-client, the desktop's
//! typed operations and tunnels).

use std::collections::HashMap;
use std::fmt;
use std::sync::{Mutex, OnceLock};

/// A loopback port whose listener belongs to another account on this computer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForeignListener {
    pub port: u16,
    pub listener: Listener,
}

/// What is known about a `ForeignListener`, for the refusal's wording.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Listener {
    /// A process of another account.
    OtherAccount,
    /// Ghostex's service itself runs as root there (started with sudo): macOS can't tell root's
    /// listener apart from another account's, so the refusal says which it most likely is.
    RootService,
    /// Windows: a process Windows won't show this account (another account's, or one run as
    /// administrator), so its account can't be compared.
    Hidden,
    /// Windows: an SSH login to this computer holds the port (a remote forward of the OpenSSH
    /// Server), and Windows won't show which account that login is.
    SshLogin,
}

/// How a `ForeignListener` refusal starts, so a client that only has the text can tell it apart.
const FOREIGN_LISTENER_PREFIX: &str = "Another account on this computer is listening on";
/// How the refusal starts when Ghostex's service runs as root.
const ROOT_LISTENER_PREFIX: &str = "Ghostex's service is running as root";
/// How the refusal starts when Windows hides the listener's account.
const HIDDEN_LISTENER_PREFIX: &str = "A program Ghostex can't identify is listening on";
/// How the refusal starts when an SSH login holds the port.
const SSH_LISTENER_PREFIX: &str = "An SSH login to this computer is listening on";
/// Words every refusal has, old and new, for a client that only reads the text (the remote
/// computer's token read in the desktop app greps for them).
pub const REFUSAL_MARKER: &str = "so Ghostex did not send it the access token";

/// The code a client gives this refusal where errors carry one, so a chat shows its words instead of
/// its generic "Couldn't reach Ghostex" (gx-chat-core `is_unreachable` treats a codeless refusal as
/// the service not answering).
pub const FOREIGN_LISTENER_CODE: &str = "foreignListener";

/// Whether an error message is a `ForeignListener` refusal.
pub fn is_foreign_listener_message(message: &str) -> bool {
    [
        FOREIGN_LISTENER_PREFIX,
        ROOT_LISTENER_PREFIX,
        HIDDEN_LISTENER_PREFIX,
        SSH_LISTENER_PREFIX,
    ]
    .iter()
    .any(|prefix| message.starts_with(prefix))
}

/// How to name the program on `port`, in this platform's own terms.
fn find_listener_hint(port: u16) -> String {
    if cfg!(windows) {
        format!("`Get-NetTCPConnection -LocalPort {port} -State Listen` shows its process id")
    } else {
        format!("an administrator can find it with `sudo lsof -nP -iTCP:{port} -sTCP:LISTEN`")
    }
}

impl fmt::Display for ForeignListener {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let port = self.port;
        match self.listener {
            Listener::RootService => write!(
                formatter,
                "{ROOT_LISTENER_PREFIX} (it was started with sudo) and listens on 127.0.0.1:{port}, {REFUSAL_MARKER}. Stop it (`sudo lsof -nP -iTCP:{port} -sTCP:LISTEN` names it), then start Ghostex again without sudo."
            ),
            Listener::OtherAccount => write!(
                formatter,
                "{FOREIGN_LISTENER_PREFIX} 127.0.0.1:{port}, where Ghostex's service should be, {REFUSAL_MARKER}. Stop that program ({hint}), then start Ghostex again.",
                hint = find_listener_hint(port)
            ),
            Listener::Hidden => write!(
                formatter,
                "{HIDDEN_LISTENER_PREFIX} 127.0.0.1:{port}, where Ghostex's service should be, {REFUSAL_MARKER}. It belongs to another account or runs as administrator, which Windows doesn't let Ghostex tell apart. Stop that program ({hint}), then start Ghostex again.",
                hint = find_listener_hint(port)
            ),
            Listener::SshLogin => write!(
                formatter,
                "{SSH_LISTENER_PREFIX} 127.0.0.1:{port}, where Ghostex's service should be, {REFUSAL_MARKER}. Windows doesn't show which account that login is. Close that SSH connection, then start Ghostex again."
            ),
        }
    }
}

impl std::error::Error for ForeignListener {}

/// Who listens on a loopback port.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Owner {
    /// A process of this account (its pid, when the platform names it).
    Ours(Option<u32>),
    /// Another account (or the system).
    Other,
    /// Windows: a process whose account Windows won't show this one.
    #[cfg_attr(not(windows), allow(dead_code))]
    Hidden,
    /// Windows: the OpenSSH Server holds the port for an SSH login whose account Windows won't
    /// show (an administrator's SSH login runs elevated, out of a normal process's sight).
    #[cfg_attr(not(windows), allow(dead_code))]
    SshLogin,
    /// Nothing listens.
    Nobody,
    /// The computer doesn't say who listens: on Linux a sandbox that forbids both the kernel's
    /// socket diagnostics and /proc, on Windows a listener table that can't be read.
    #[cfg_attr(not(any(target_os = "linux", windows)), allow(dead_code))]
    Unknown,
}

/// The pid last found listening on each port, checked first next time. Never a verdict.
fn known_pids() -> &'static Mutex<HashMap<u16, u32>> {
    static PIDS: OnceLock<Mutex<HashMap<u16, u32>>> = OnceLock::new();
    PIDS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// `check_host_port` for an `http://`, `https://`, `ws://` or `wss://` URL; any other URL, or one
/// without a port, passes.
pub fn check_url(url: &str) -> Result<(), ForeignListener> {
    let Some((host, port)) = url_host_port(url) else {
        return Ok(());
    };
    check_host_port(&host, port)
}

/// Refuses when `host` is a loopback address and another account listens on `port`.
pub fn check_host_port(host: &str, port: u16) -> Result<(), ForeignListener> {
    check(host, port, false).map(|_| ())
}

/// For a client connected to `host`:`port`, right before it sends the token: `false` when nobody
/// listens there any more, so the connection is not known to be this account's.
///
/// CDXC:Security 2026-12-28 WHY:
/// `check_host_port` lets "nobody listens" pass, because the request then fails on its own. It doesn't when the client is already connected: while gxserver is down, another account can take the port, accept the connection and close its listener, and the token would go down that open connection. A client that waits for gxserver to come back asks before it connects and again here.
pub fn listener_is_ours(host: &str, port: u16) -> Result<bool, ForeignListener> {
    check(host, port, false)
}

/// `check_url` for the way back of a computer that connected to this one over SSH (its `ssh -R`
/// forward, which it registered here with this computer's token): on Windows the OpenSSH Server
/// holds that port for the other computer's SSH login, and when that login is an administrator's
/// Windows won't show its account, so a listener of the OpenSSH Server passes here.
///
/// CDXC:RemoteMachines 2026-11-08 WHY:
/// A Mac connected to a Windows PC could not reach any session there: the PC's OpenSSH Server held
/// the Mac's way back on 127.0.0.1:8875 in the per-login `sshd` process, which runs with the full
/// administrator token of the account the Mac logs in as. A non-elevated gxserver of that same
/// account cannot open the process (OpenProcess, WMI and WTS all say access denied), so the owner
/// check called it another account and refused every send, read and start. Only this way back
/// accepts it, and only when Windows' own process list shows the listener and its parents up to
/// the `sshd` service are OpenSSH processes started in order (a reused pid can't pass); every other
/// check, gxserver's own port included, still refuses it. What is left: an account that can log in
/// over SSH here could take the port after the forward dies and before the registration lapses;
/// the token it collects opens only the other computer's way-back listener, which sits on that
/// computer's loopback.
/// SEE-ALSO: server/src/connected_computers/registry.rs (`ConnectedComputer::check_listener`),
/// apps/desktop/src/app/helpers/remote/reverse_tunnel.rs (opens the forward).
pub fn check_ssh_way_back_url(url: &str) -> Result<(), ForeignListener> {
    let Some((host, port)) = url_host_port(url) else {
        return Ok(());
    };
    check(&host, port, true).map(|_| ())
}

/// Whether anyone listens, when it is no other account.
fn check(host: &str, port: u16, accept_ssh_login: bool) -> Result<bool, ForeignListener> {
    if !is_loopback_host(host) {
        return Ok(true);
    }
    let known = known_pids()
        .lock()
        .ok()
        .and_then(|pids| pids.get(&port).copied());
    let owner = listener_owner(port, known, accept_ssh_login);
    if let Ok(mut pids) = known_pids().lock() {
        match owner {
            Owner::Ours(Some(pid)) => pids.insert(port, pid),
            _ => pids.remove(&port),
        };
    }
    let listener = match owner {
        Owner::Ours(_) | Owner::Unknown => return Ok(true),
        Owner::Nobody => return Ok(false),
        Owner::SshLogin if accept_ssh_login => return Ok(true),
        Owner::SshLogin => Listener::SshLogin,
        Owner::Hidden => Listener::Hidden,
        Owner::Other if runs_as_root(port) => Listener::RootService,
        Owner::Other => Listener::OtherAccount,
    };
    Err(ForeignListener { port, listener })
}

/// Ghostex's service runs as root (a `sudo gxserver start`). Only macOS refuses root's
/// listeners; Linux and Windows trust root and SYSTEM, so there is nothing to tell apart.
#[cfg(target_os = "macos")]
fn runs_as_root(port: u16) -> bool {
    macos::root_gxserver(port)
}

#[cfg(not(target_os = "macos"))]
fn runs_as_root(_port: u16) -> bool {
    false
}

/// `host[:port]` of a URL, the port defaulting to nothing (no check without one).
fn url_host_port(url: &str) -> Option<(String, u16)> {
    let rest = ["http://", "https://", "ws://", "wss://"]
        .iter()
        .find_map(|scheme| {
            url.get(..scheme.len())
                .filter(|prefix| prefix.eq_ignore_ascii_case(scheme))
                .map(|_| &url[scheme.len()..])
        })?;
    let authority = rest.split(['/', '?', '#']).next()?;
    let authority = authority.rsplit('@').next()?;
    let (host, port) = if let Some(bracketed) = authority.strip_prefix('[') {
        let (host, after) = bracketed.split_once(']')?;
        (host, after.strip_prefix(':')?)
    } else {
        authority.rsplit_once(':')?
    };
    Some((host.to_string(), port.parse().ok()?))
}

pub fn is_loopback_host(host: &str) -> bool {
    let host = host.trim_start_matches('[').trim_end_matches(']');
    host.eq_ignore_ascii_case("localhost")
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|address| address.is_loopback())
}

/// Something accepts connections on 127.0.0.1:`port`. Nothing is sent.
#[cfg(target_os = "macos")]
fn something_listens(port: u16) -> bool {
    crate::loopback_connect::connect_timeout(
        &std::net::SocketAddr::from(([127, 0, 0, 1], port)),
        std::time::Duration::from_millis(300),
    )
    .is_ok()
}

/// A listener of this uid may receive the token: this account's own, or root's (which can read
/// the token file anyway).
#[cfg(any(target_os = "linux", test))]
fn trusted_uid(listener_uid: u32, own_uid: u32) -> bool {
    listener_uid == own_uid || listener_uid == 0
}

/// Who listens on `port` according to one /proc/net/tcp or /proc/net/tcp6 table.
#[cfg(any(target_os = "linux", test))]
fn owner_in_proc_net_tcp(table: &str, port: u16, own_uid: u32) -> Owner {
    owner_among_listeners(
        table.lines().skip(1).filter_map(|line| {
            // sl local_address rem_address st tx:rx tr:when retrnsmt uid ...
            let mut fields = line.split_whitespace();
            let local = fields.nth(1)?;
            let state = fields.nth(1)?;
            let owner_uid = fields.nth(3)?;
            if state != "0A" {
                return None;
            }
            let local_port = local
                .rsplit_once(':')
                .and_then(|(_, hex)| u16::from_str_radix(hex, 16).ok())?;
            // A uid that does not read is nobody we trust.
            Some((local_port, owner_uid.parse::<u32>().unwrap_or(u32::MAX)))
        }),
        port,
        own_uid,
    )
}

/// Who listens on `port`, given every listening socket as `(port, uid)`.
#[cfg(any(target_os = "linux", test))]
fn owner_among_listeners(
    listeners: impl IntoIterator<Item = (u16, u32)>,
    port: u16,
    own_uid: u32,
) -> Owner {
    let mut owner = Owner::Nobody;
    for (local_port, listener_uid) in listeners {
        if local_port != port {
            continue;
        }
        if !trusted_uid(listener_uid, own_uid) {
            return Owner::Other;
        }
        owner = Owner::Ours(None);
    }
    owner
}

/// CDXC:ServerDaemon 2026-12-08 WHY: reading /proc/net/tcp listed every socket on the computer,
/// TIME_WAIT ones included: 2,800 lines (424 KB) and 13.6 ms per check on a busy computer, on every
/// request of every client, about half a second of kernel time a second. The kernel's socket
/// diagnostics answer for listening sockets only (about 50), with the same owner uid. The verdict
/// is still taken fresh on every call (no time-based trust, see the module comment); the tables are
/// read only when netlink is unavailable (a sandbox that forbids it).
#[cfg(target_os = "linux")]
fn listener_owner(port: u16, _known_pid: Option<u32>, _accept_ssh_login: bool) -> Owner {
    // SAFETY: geteuid has no preconditions.
    let uid = unsafe { libc::geteuid() };
    if let Some(listeners) = netlink::tcp_listeners() {
        return owner_among_listeners(listeners, port, uid);
    }
    let mut owner = Owner::Unknown;
    for table in ["/proc/net/tcp", "/proc/net/tcp6"] {
        match std::fs::read_to_string(table).map(|text| owner_in_proc_net_tcp(&text, port, uid)) {
            Ok(Owner::Other) => return Owner::Other,
            Ok(Owner::Ours(pid)) => owner = Owner::Ours(pid),
            Ok(_) if owner == Owner::Unknown => owner = Owner::Nobody,
            _ => {}
        }
    }
    owner
}

#[cfg(target_os = "linux")]
mod netlink {
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

    /// `SOCK_DIAG_BY_FAMILY` (linux/sock_diag.h).
    const SOCK_DIAG_BY_FAMILY: u16 = 20;
    /// `TCP_LISTEN` in the kernel's TCP state numbering.
    const TCP_LISTEN: u32 = 10;
    const NLMSG_HEADER: usize = 16;
    /// `sizeof(struct inet_diag_req_v2)`.
    const REQUEST_BODY: usize = 56;
    /// Offsets in `struct inet_diag_msg`: `id.idiag_sport` (big-endian) and `idiag_uid`.
    const MSG_SPORT: usize = 4;
    const MSG_UID: usize = 64;
    const MSG_MIN: usize = 72;

    /// Every listening TCP socket (IPv4 and IPv6) as `(port, uid)`, or `None` when the kernel's
    /// socket diagnostics could not be read whole.
    pub(super) fn tcp_listeners() -> Option<Vec<(u16, u32)>> {
        // SAFETY: plain socket call; the descriptor is owned right away.
        let raw = unsafe {
            libc::socket(
                libc::AF_NETLINK,
                libc::SOCK_DGRAM | libc::SOCK_CLOEXEC,
                libc::NETLINK_SOCK_DIAG,
            )
        };
        if raw < 0 {
            return None;
        }
        // SAFETY: `raw` is a fresh descriptor nobody else owns.
        let socket = unsafe { OwnedFd::from_raw_fd(raw) };
        let timeout = libc::timeval {
            tv_sec: 1,
            tv_usec: 0,
        };
        // SAFETY: `timeout` is a valid timeval of the size given.
        unsafe {
            libc::setsockopt(
                socket.as_raw_fd(),
                libc::SOL_SOCKET,
                libc::SO_RCVTIMEO,
                &timeout as *const _ as *const libc::c_void,
                std::mem::size_of::<libc::timeval>() as libc::socklen_t,
            );
        }
        let mut listeners = Vec::new();
        for (sequence, family) in [(1u32, libc::AF_INET), (2, libc::AF_INET6)] {
            dump(&socket, sequence, family as u8, &mut listeners)?;
        }
        Some(listeners)
    }

    fn dump(
        socket: &OwnedFd,
        sequence: u32,
        family: u8,
        listeners: &mut Vec<(u16, u32)>,
    ) -> Option<()> {
        let mut request = [0u8; NLMSG_HEADER + REQUEST_BODY];
        let flags = (libc::NLM_F_REQUEST | libc::NLM_F_DUMP) as u16;
        request[0..4].copy_from_slice(&((NLMSG_HEADER + REQUEST_BODY) as u32).to_ne_bytes());
        request[4..6].copy_from_slice(&SOCK_DIAG_BY_FAMILY.to_ne_bytes());
        request[6..8].copy_from_slice(&flags.to_ne_bytes());
        request[8..12].copy_from_slice(&sequence.to_ne_bytes());
        request[NLMSG_HEADER] = family;
        request[NLMSG_HEADER + 1] = libc::IPPROTO_TCP as u8;
        request[NLMSG_HEADER + 4..NLMSG_HEADER + 8]
            .copy_from_slice(&(1u32 << TCP_LISTEN).to_ne_bytes());
        // SAFETY: an all-zero sockaddr_nl addresses the kernel.
        let mut kernel: libc::sockaddr_nl = unsafe { std::mem::zeroed() };
        kernel.nl_family = libc::AF_NETLINK as libc::sa_family_t;
        // SAFETY: the buffer and address are valid for the sizes given.
        let sent = unsafe {
            libc::sendto(
                socket.as_raw_fd(),
                request.as_ptr() as *const libc::c_void,
                request.len(),
                0,
                &kernel as *const _ as *const libc::sockaddr,
                std::mem::size_of::<libc::sockaddr_nl>() as libc::socklen_t,
            )
        };
        if sent != request.len() as isize {
            return None;
        }
        let mut buffer = vec![0u8; 32 * 1024];
        loop {
            // SAFETY: `buffer` holds `buffer.len()` writable bytes.
            let received = unsafe {
                libc::recv(
                    socket.as_raw_fd(),
                    buffer.as_mut_ptr() as *mut libc::c_void,
                    buffer.len(),
                    0,
                )
            };
            if received <= 0 {
                return None;
            }
            let mut message = &buffer[..received as usize];
            while message.len() >= NLMSG_HEADER {
                let length = u32::from_ne_bytes(message[0..4].try_into().ok()?) as usize;
                let kind = u16::from_ne_bytes(message[4..6].try_into().ok()?);
                let reply_sequence = u32::from_ne_bytes(message[8..12].try_into().ok()?);
                if length < NLMSG_HEADER || length > message.len() {
                    return None;
                }
                if reply_sequence == sequence {
                    match i32::from(kind) {
                        libc::NLMSG_DONE => return Some(()),
                        libc::NLMSG_ERROR => return None,
                        _ if kind == SOCK_DIAG_BY_FAMILY => {
                            let body = &message[NLMSG_HEADER..length];
                            if body.len() < MSG_MIN {
                                return None;
                            }
                            let port = u16::from_be_bytes([body[MSG_SPORT], body[MSG_SPORT + 1]]);
                            let uid =
                                u32::from_ne_bytes(body[MSG_UID..MSG_UID + 4].try_into().ok()?);
                            listeners.push((port, uid));
                        }
                        _ => {}
                    }
                }
                let aligned = (length + 3) & !3;
                message = message.get(aligned..).unwrap_or(&[]);
            }
        }
    }
}

#[cfg(target_os = "macos")]
fn listener_owner(port: u16, known_pid: Option<u32>, _accept_ssh_login: bool) -> Owner {
    let mut hints: Vec<u32> = known_pid.into_iter().collect();
    hints.extend(recorded_gxserver_pid(port));
    for pid in &hints {
        if macos::pid_listens_on(*pid as libc::c_int, port) {
            return Owner::Ours(Some(*pid));
        }
    }
    for pid in macos::own_pids() {
        if hints.contains(&(pid as u32)) {
            continue;
        }
        if macos::pid_listens_on(pid, port) {
            return Owner::Ours(Some(pid as u32));
        }
    }
    // Not one of this account's processes: if anything answers, it belongs to another account
    // (or root, which macOS does not let us tell apart).
    if something_listens(port) {
        Owner::Other
    } else {
        Owner::Nobody
    }
}

#[cfg(windows)]
fn listener_owner(port: u16, _known_pid: Option<u32>, accept_ssh_login: bool) -> Owner {
    // No IPv4 listener there, or the table could not be read: the request goes ahead and fails
    // on its own ("didn't answer"), never as another account's.
    let socket = match windows::listening_socket(port) {
        Ok(Some(socket)) => socket,
        Ok(None) => return Owner::Nobody,
        Err(_) => return Owner::Unknown,
    };
    match windows::process_user(socket.pid) {
        windows::ProcessUser::Trusted => Owner::Ours(Some(socket.pid)),
        windows::ProcessUser::Other => Owner::Other,
        windows::ProcessUser::Hidden => {
            windows::classify_hidden_listener(port, socket, accept_ssh_login)
        }
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn listener_owner(_port: u16, _known_pid: Option<u32>, _accept_ssh_login: bool) -> Owner {
    Owner::Ours(None)
}

/// The pid in gxserver's runtime file, when that gxserver serves `port`. The file sits in this
/// account's private state folder, so only this account can have written it.
pub(crate) fn recorded_gxserver_pid(port: u16) -> Option<u32> {
    let file = crate::GhostexPaths::resolve()
        .gxserver_state_dir()
        .join("runtime")
        .join("server.json");
    let metadata: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(file).ok()?).ok()?;
    (metadata.get("port")?.as_u64()? == u64::from(port))
        .then(|| metadata.get("pid")?.as_u64())
        .flatten()
        .and_then(|pid| u32::try_from(pid).ok())
}

/// The process of this account that listens on 127.0.0.1:`port`.
pub(crate) fn own_listener_pid(port: u16) -> Option<u32> {
    #[cfg(target_os = "linux")]
    return proc_sockets::listener_pid(port);
    #[cfg(target_os = "macos")]
    return macos::own_pids()
        .into_iter()
        .find(|pid| macos::pid_listens_on(*pid, port))
        .and_then(|pid| u32::try_from(pid).ok());
    #[cfg(windows)]
    return windows::listening_socket(port)
        .ok()
        .flatten()
        .map(|socket| socket.pid);
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        let _ = port;
        None
    }
}

/// Whether `pid`, a process of this account, listens on 127.0.0.1:`port`.
pub(crate) fn pid_listens(pid: u32, port: u16) -> bool {
    #[cfg(target_os = "linux")]
    return proc_sockets::pid_listens(pid, port);
    #[cfg(target_os = "macos")]
    return libc::c_int::try_from(pid).is_ok_and(|pid| macos::pid_listens_on(pid, port));
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    return own_listener_pid(port) == Some(pid);
}

/// Which process has a listening socket. `netlink` above says only the account.
#[cfg(target_os = "linux")]
mod proc_sockets {
    use std::fs;

    /// The inodes listening on `port` at 127.0.0.1 or any address, in a /proc/net/tcp or tcp6 table.
    pub(super) fn listening_inodes(table: &str, port: u16) -> Vec<u64> {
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
                let (address, local_port) = fields.get(1)?.split_once(':')?;
                (*fields.get(3)? == "0A"
                    && ADDRESSES.contains(&address)
                    && u16::from_str_radix(local_port, 16).ok()? == port)
                    .then(|| fields.get(9)?.parse().ok())
                    .flatten()
            })
            .collect()
    }

    /// The `/proc/<pid>/fd` targets of the sockets listening on `port`.
    fn listening_sockets(port: u16) -> Vec<String> {
        ["/proc/net/tcp", "/proc/net/tcp6"]
            .iter()
            .filter_map(|table| fs::read_to_string(table).ok())
            .flat_map(|table| listening_inodes(&table, port))
            .map(|inode| format!("socket:[{inode}]"))
            .collect()
    }

    fn holds(pid: u32, sockets: &[String]) -> bool {
        fs::read_dir(format!("/proc/{pid}/fd")).is_ok_and(|descriptors| {
            descriptors.flatten().any(|descriptor| {
                fs::read_link(descriptor.path()).is_ok_and(|target| {
                    target
                        .to_str()
                        .is_some_and(|target| sockets.iter().any(|socket| socket == target))
                })
            })
        })
    }

    pub(super) fn pid_listens(pid: u32, port: u16) -> bool {
        holds(pid, &listening_sockets(port))
    }

    pub(super) fn listener_pid(port: u16) -> Option<u32> {
        let sockets = listening_sockets(port);
        if sockets.is_empty() {
            return None;
        }
        fs::read_dir("/proc")
            .ok()?
            .flatten()
            .filter_map(|entry| entry.file_name().to_str()?.parse().ok())
            .find(|pid| holds(*pid, &sockets))
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use libc::{c_int, c_void};

    /// `PROC_UID_ONLY` (sys/proc_info.h).
    const PROC_UID_ONLY: u32 = 4;
    /// `PROC_PIDFDSOCKETINFO`.
    const PROC_PIDFDSOCKETINFO: c_int = 3;
    /// `SOCKINFO_TCP` and `TSI_S_LISTEN`.
    const SOCKINFO_TCP: i32 = 2;
    const TSI_S_LISTEN: i32 = 1;
    /// `sizeof(struct socket_fdinfo)` and the offsets of `psi.soi_kind`,
    /// `psi.soi_proto.pri_tcp.tcpsi_ini.insi_lport` and `psi.soi_proto.pri_tcp.tcpsi_state`
    /// (measured with offsetof against the macOS SDK's sys/proc_info.h).
    const SOCKET_FDINFO_SIZE: usize = 792;
    const SOI_KIND: usize = 256;
    const INSI_LPORT: usize = 268;
    const TCPSI_STATE: usize = 344;

    /// Every process of this account.
    pub(super) fn own_pids() -> Vec<c_int> {
        // SAFETY: getuid has no preconditions.
        pids_of(unsafe { libc::getuid() })
    }

    /// Whether a gxserver runs as root: the pid in this account's runtime file for `port` (a
    /// `sudo gxserver start` that kept HOME writes it), or any root process named gxserver.
    /// Root's processes can be listed and their short info read without privileges (macOS 27),
    /// though not their sockets, so this names the likely listener without proving it.
    pub(super) fn root_gxserver(port: u16) -> bool {
        let runtime_pid =
            super::recorded_gxserver_pid(port).and_then(|pid| c_int::try_from(pid).ok());
        if runtime_pid
            .and_then(short_info)
            .is_some_and(|info| info.pbsi_uid == 0)
        {
            return true;
        }
        pids_of(0).into_iter().filter_map(short_info).any(|info| {
            let name: Vec<u8> = info
                .pbsi_comm
                .iter()
                .take_while(|byte| **byte != 0)
                .map(|byte| *byte as u8)
                .collect();
            name == b"gxserver"
        })
    }

    fn short_info(pid: c_int) -> Option<libc::proc_bsdshortinfo> {
        let size = std::mem::size_of::<libc::proc_bsdshortinfo>() as c_int;
        // SAFETY: an all-zero proc_bsdshortinfo is valid (plain integers and bytes).
        let mut info: libc::proc_bsdshortinfo = unsafe { std::mem::zeroed() };
        // SAFETY: `info` holds `size` bytes.
        let written = unsafe {
            libc::proc_pidinfo(
                pid,
                libc::PROC_PIDT_SHORTBSDINFO,
                0,
                &mut info as *mut _ as *mut c_void,
                size,
            )
        };
        (written == size).then_some(info)
    }

    /// Every process of `uid`.
    fn pids_of(uid: libc::uid_t) -> Vec<c_int> {
        // SAFETY: a null buffer asks for the size needed.
        let bytes = unsafe { libc::proc_listpids(PROC_UID_ONLY, uid, std::ptr::null_mut(), 0) };
        if bytes <= 0 {
            return Vec::new();
        }
        let mut pids = vec![0 as c_int; bytes as usize / std::mem::size_of::<c_int>() + 64];
        // SAFETY: the buffer holds `pids.len()` c_ints.
        let filled = unsafe {
            libc::proc_listpids(
                PROC_UID_ONLY,
                uid,
                pids.as_mut_ptr() as *mut c_void,
                (pids.len() * std::mem::size_of::<c_int>()) as c_int,
            )
        };
        pids.truncate(filled.max(0) as usize / std::mem::size_of::<c_int>());
        pids.retain(|pid| *pid > 0);
        pids
    }

    /// `pid` holds a TCP socket listening on `port`.
    pub(super) fn pid_listens_on(pid: c_int, port: u16) -> bool {
        let entry = std::mem::size_of::<libc::proc_fdinfo>();
        // SAFETY: a null buffer asks for the size needed.
        let bytes =
            unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDLISTFDS, 0, std::ptr::null_mut(), 0) };
        if bytes <= 0 {
            return false;
        }
        let mut fds: Vec<libc::proc_fdinfo> = Vec::with_capacity(bytes as usize / entry + 16);
        // SAFETY: the buffer has room for `capacity` entries; the call says how many it wrote.
        let filled = unsafe {
            libc::proc_pidinfo(
                pid,
                libc::PROC_PIDLISTFDS,
                0,
                fds.as_mut_ptr() as *mut c_void,
                (fds.capacity() * entry) as c_int,
            )
        };
        if filled <= 0 {
            return false;
        }
        // SAFETY: proc_pidinfo initialized `filled` bytes of whole entries.
        unsafe { fds.set_len(filled as usize / entry) };
        let mut info = [0u64; SOCKET_FDINFO_SIZE / 8];
        fds.iter()
            .filter(|fd| fd.proc_fdtype == libc::PROX_FDTYPE_SOCKET as u32)
            .any(|fd| {
                // SAFETY: `info` is SOCKET_FDINFO_SIZE bytes, 8-byte aligned.
                let written = unsafe {
                    libc::proc_pidfdinfo(
                        pid,
                        fd.proc_fd,
                        PROC_PIDFDSOCKETINFO,
                        info.as_mut_ptr() as *mut c_void,
                        SOCKET_FDINFO_SIZE as c_int,
                    )
                };
                if written < SOCKET_FDINFO_SIZE as c_int {
                    return false;
                }
                // SAFETY: `info` is SOCKET_FDINFO_SIZE bytes, so every offset read is in bounds.
                let bytes = unsafe {
                    std::slice::from_raw_parts(info.as_ptr() as *const u8, SOCKET_FDINFO_SIZE)
                };
                let int_at = |offset: usize| {
                    i32::from_ne_bytes(bytes[offset..offset + 4].try_into().unwrap_or([0; 4]))
                };
                int_at(SOI_KIND) == SOCKINFO_TCP
                    && int_at(TCPSI_STATE) == TSI_S_LISTEN
                    // The port is kept in network byte order in the int's low 16 bits.
                    && u16::from_be(int_at(INSI_LPORT) as u16) == port
            })
    }
}

#[cfg(windows)]
mod windows {
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::{Mutex, OnceLock};

    use windows_sys::Wdk::System::SystemInformation::{
        NtQuerySystemInformation, SystemProcessInformation, SYSTEM_INFORMATION_CLASS,
    };
    use windows_sys::Win32::Foundation::{
        CloseHandle, ERROR_INSUFFICIENT_BUFFER, HANDLE, NO_ERROR, UNICODE_STRING,
    };
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        GetExtendedTcpTable, MIB_TCPROW_OWNER_MODULE, MIB_TCPTABLE_OWNER_MODULE,
        TCP_TABLE_OWNER_MODULE_LISTENER,
    };
    use windows_sys::Win32::Networking::WinSock::AF_INET;
    use windows_sys::Win32::Security::{
        EqualSid, GetTokenInformation, IsWellKnownSid, TokenUser, WinLocalSystemSid, TOKEN_QUERY,
        TOKEN_USER,
    };
    use windows_sys::Win32::System::Services::{
        CloseServiceHandle, OpenSCManagerW, OpenServiceW, QueryServiceStatusEx, SC_MANAGER_CONNECT,
        SC_STATUS_PROCESS_INFO, SERVICE_QUERY_STATUS, SERVICE_RUNNING, SERVICE_STATUS_PROCESS,
    };
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows_sys::Win32::System::WindowsProgramming::SYSTEM_PROCESS_INFORMATION;

    use super::Owner;

    /// `SystemProcessIdInformation` (`0x58` / 88): asks the kernel for one PID's image path without
    /// opening the process handle or enumerating every process and thread in the system.
    const SYSTEM_PROCESS_ID_INFORMATION_CLASS: SYSTEM_INFORMATION_CLASS = 88;
    const STATUS_INFO_LENGTH_MISMATCH: i32 = 0xC000_0004_u32 as i32;

    #[repr(C)]
    struct SystemProcessIdInformation {
        process_id: *mut core::ffi::c_void,
        image_name: UNICODE_STRING,
    }

    /// A listening IPv4 TCP socket's owning pid and 100-ns kernel creation timestamp.
    #[derive(Clone, Copy, Debug)]
    pub(super) struct ListeningSocket {
        pub(super) pid: u32,
        pub(super) created: i64,
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum HiddenKind {
        WslRelay,
        SshLogin,
    }

    /// A previously verified hidden listener (WSL localhost relay or OpenSSH Server login).
    /// Reused only when a fresh TCP listener table query confirms the exact same socket object
    /// `(port, pid, socket_created)` is still listening, the parent Windows service still runs
    /// under `service_pid`, and `pid` is still a live process of the expected image.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    struct VerifiedHidden {
        pid: u32,
        socket_created: i64,
        service_pid: u32,
        kind: HiddenKind,
    }

    fn verified_hidden_cache() -> &'static Mutex<HashMap<u16, VerifiedHidden>> {
        static CACHE: OnceLock<Mutex<HashMap<u16, VerifiedHidden>>> = OnceLock::new();
        CACHE.get_or_init(|| Mutex::new(HashMap::new()))
    }

    fn own_token_user() -> Option<&'static [u64]> {
        static OWN: OnceLock<Option<Vec<u64>>> = OnceLock::new();
        OWN.get_or_init(|| {
            // SAFETY: GetCurrentProcess returns a pseudo-handle that does not need closing.
            unsafe { token_user(GetCurrentProcess()) }
        })
        .as_deref()
    }

    /// The pid and socket creation timestamp listening on 127.0.0.1 or 0.0.0.0 at `port`, from the
    /// IPv4 listener table; an error when the table can't be read. Uses an adaptive initial buffer
    /// so the common case makes one kernel call instead of two.
    pub(super) fn listening_socket(port: u16) -> std::io::Result<Option<ListeningSocket>> {
        static LAST_TABLE_BYTES: AtomicU32 = AtomicU32::new(16 * 1024);
        let mut size = LAST_TABLE_BYTES.load(Ordering::Relaxed).max(4 * 1024);
        for _ in 0..4 {
            let mut buffer = vec![0u64; size as usize / 8 + 2];
            let mut capacity = (buffer.len() * 8) as u32;
            // SAFETY: `buffer` holds at least `capacity` writable bytes, 8-byte aligned.
            let result = unsafe {
                GetExtendedTcpTable(
                    buffer.as_mut_ptr() as *mut _,
                    &mut capacity,
                    0,
                    u32::from(AF_INET),
                    TCP_TABLE_OWNER_MODULE_LISTENER,
                    0,
                )
            };
            if result == ERROR_INSUFFICIENT_BUFFER {
                size = capacity.max(size) + 4 * 1024;
                continue;
            }
            if result != NO_ERROR {
                return Err(std::io::Error::from_raw_os_error(result as i32));
            }
            let next_hint = capacity.saturating_add(4 * 1024).max(16 * 1024);
            LAST_TABLE_BYTES.store(next_hint, Ordering::Relaxed);
            let table_offset = std::mem::offset_of!(MIB_TCPTABLE_OWNER_MODULE, table);
            let row_size = std::mem::size_of::<MIB_TCPROW_OWNER_MODULE>();
            if (capacity as usize) < table_offset {
                return Err(std::io::ErrorKind::InvalidData.into());
            }
            // SAFETY: the table starts with its entry count, followed at `table_offset` by that
            // many `MIB_TCPROW_OWNER_MODULE` rows within `capacity` bytes.
            let socket = unsafe {
                let base = buffer.as_ptr() as *const u8;
                let count = *(base as *const u32) as usize;
                let max_rows = (capacity as usize - table_offset) / row_size;
                let count = count.min(max_rows);
                let rows = base.add(table_offset) as *const MIB_TCPROW_OWNER_MODULE;
                (0..count)
                    .map(|index| &*rows.add(index))
                    .find(|row| u16::from_be(row.dwLocalPort as u16) == port)
                    .map(|row| ListeningSocket {
                        pid: row.dwOwningPid,
                        created: row.liCreateTimestamp,
                    })
            };
            return Ok(socket);
        }
        Err(std::io::Error::from_raw_os_error(
            ERROR_INSUFFICIENT_BUFFER as i32,
        ))
    }

    /// Whose process `pid` is, as far as Windows shows this account.
    pub(super) enum ProcessUser {
        /// This account, or SYSTEM (which can read the token file anyway).
        Trusted,
        /// Another account.
        Other,
        /// Windows won't open the process or its token for this account: another account's, or
        /// one running with an administrator's full token (an administrator's SSH login, for one).
        Hidden,
    }

    pub(super) fn process_user(pid: u32) -> ProcessUser {
        // SAFETY: the handle opened here is closed before returning.
        unsafe {
            let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if process.is_null() {
                return ProcessUser::Hidden;
            }
            let theirs = token_user(process);
            CloseHandle(process);
            let ours = own_token_user();
            match (theirs, ours) {
                (Some(theirs), Some(ours)) => {
                    let theirs_user = theirs.as_ptr() as *const TOKEN_USER;
                    let ours_user = ours.as_ptr() as *const TOKEN_USER;
                    if EqualSid((*theirs_user).User.Sid, (*ours_user).User.Sid) != 0
                        || IsWellKnownSid((*theirs_user).User.Sid, WinLocalSystemSid) != 0
                    {
                        ProcessUser::Trusted
                    } else {
                        ProcessUser::Other
                    }
                }
                _ => ProcessUser::Hidden,
            }
        }
    }

    /// Classify a `ProcessUser::Hidden` listener without taking redundant full-system process
    /// snapshots.
    ///
    /// CDXC:ServerDaemon 2026-12-14 WHY:
    /// Previously every hidden listener (including every way-back RPC over an OpenSSH reverse
    /// forward on Windows) called both `is_wsl_localhost_relay` and `is_openssh_login`, each
    /// taking its own full `NtQuerySystemInformation(SystemProcessInformation)` dump (~15 ms each,
    /// ~30 ms total per RPC). Now:
    /// 1. Verified hidden listeners are keyed by `(port, pid, socket_created)` from the fresh
    ///    `GetExtendedTcpTable(TCP_TABLE_OWNER_MODULE_LISTENER)` call; a hit still re-checks the
    ///    owning service PID and the listener PID's live image via `SystemProcessIdInformation`
    ///    (~3 us) so socket close+rebind, PID reuse, or service restart always forces a full check.
    /// 2. On a miss, `SystemProcessIdInformation` filters out unrelated images in ~3 us, and when
    ///    full ancestry verification is required at most ONE `SystemProcessInformation` snapshot is
    ///    taken.
    pub(super) fn classify_hidden_listener(
        port: u16,
        socket: ListeningSocket,
        accept_ssh_login: bool,
    ) -> Owner {
        let live_image = process_image_basename(socket.pid);

        if socket.created != 0 {
            let cached = verified_hidden_cache()
                .lock()
                .ok()
                .and_then(|cache| cache.get(&port).copied());
            if let Some(entry) = cached {
                if entry.pid == socket.pid && entry.socket_created == socket.created {
                    let still_valid = match entry.kind {
                        HiddenKind::WslRelay => {
                            live_image
                                .as_deref()
                                .is_some_and(|name| name.eq_ignore_ascii_case("wslrelay.exe"))
                                && service_pid("WSLService") == Some(entry.service_pid)
                        }
                        HiddenKind::SshLogin => {
                            live_image.as_deref().is_some_and(is_openssh_image)
                                && service_pid("sshd") == Some(entry.service_pid)
                        }
                    };
                    if still_valid {
                        return match entry.kind {
                            HiddenKind::WslRelay => Owner::Ours(Some(socket.pid)),
                            HiddenKind::SshLogin => Owner::SshLogin,
                        };
                    }
                }
            }
        }

        // Narrow down which service check can possibly succeed using the fast single-PID image
        // query; if the query fails (e.g. unsupported OS), fall back to checking both with one
        // shared process snapshot.
        let (maybe_wsl, maybe_ssh) = match live_image.as_deref() {
            Some(name) => (
                name.eq_ignore_ascii_case("wslrelay.exe"),
                is_openssh_image(name),
            ),
            None => (true, true),
        };
        if !maybe_wsl && !maybe_ssh {
            return Owner::Hidden;
        }

        let wsl_service = maybe_wsl.then(|| service_pid("WSLService")).flatten();
        let ssh_service = maybe_ssh.then(|| service_pid("sshd")).flatten();
        if wsl_service.is_none() && ssh_service.is_none() {
            return Owner::Hidden;
        }

        let processes = process_list();
        let check_wsl = |procs: &HashMap<u32, ProcessEntry>| {
            wsl_service
                .filter(|&svc| is_wsl_localhost_relay_in(procs, socket.pid, svc))
                .map(|svc| (HiddenKind::WslRelay, svc))
        };
        let check_ssh = |procs: &HashMap<u32, ProcessEntry>| {
            ssh_service
                .filter(|&svc| is_openssh_login_in(procs, socket.pid, svc))
                .map(|svc| (HiddenKind::SshLogin, svc))
        };
        let verified = if accept_ssh_login {
            check_ssh(&processes).or_else(|| check_wsl(&processes))
        } else {
            check_wsl(&processes).or_else(|| check_ssh(&processes))
        };

        if let Some((kind, service)) = verified {
            if socket.created != 0 {
                if let Ok(mut cache) = verified_hidden_cache().lock() {
                    if cache.len() >= 256 {
                        cache.clear();
                    }
                    cache.insert(
                        port,
                        VerifiedHidden {
                            pid: socket.pid,
                            socket_created: socket.created,
                            service_pid: service,
                            kind,
                        },
                    );
                }
            }
            match kind {
                HiddenKind::WslRelay => Owner::Ours(Some(socket.pid)),
                HiddenKind::SshLogin => Owner::SshLogin,
            }
        } else {
            if let Ok(mut cache) = verified_hidden_cache().lock() {
                cache.remove(&port);
            }
            Owner::Hidden
        }
    }

    /// Image basename (e.g. `sshd.exe`, `wslrelay.exe`) for a single PID without opening a process
    /// handle, via `NtQuerySystemInformation(SystemProcessIdInformation)`.
    fn process_image_basename(pid: u32) -> Option<String> {
        let mut capacity_units: usize = 512;
        for _ in 0..3 {
            let mut buffer = vec![0u16; capacity_units];
            let byte_cap = u16::try_from(buffer.len().saturating_mul(2)).ok()?;
            let mut info = SystemProcessIdInformation {
                process_id: pid as usize as *mut core::ffi::c_void,
                image_name: UNICODE_STRING {
                    Length: 0,
                    MaximumLength: byte_cap,
                    Buffer: buffer.as_mut_ptr(),
                },
            };
            // SAFETY: `info.image_name.Buffer` points to `buffer` with `MaximumLength` bytes.
            let status = unsafe {
                NtQuerySystemInformation(
                    SYSTEM_PROCESS_ID_INFORMATION_CLASS,
                    &mut info as *mut _ as *mut _,
                    std::mem::size_of::<SystemProcessIdInformation>() as u32,
                    std::ptr::null_mut(),
                )
            };
            if status == STATUS_INFO_LENGTH_MISMATCH {
                let needed_units =
                    (usize::from(info.image_name.MaximumLength) / 2).saturating_add(16);
                capacity_units = needed_units.max(capacity_units * 2).min(32_000);
                continue;
            }
            if status < 0 || info.image_name.Length == 0 {
                return None;
            }
            let len_units = (usize::from(info.image_name.Length) / 2).min(buffer.len());
            let full = String::from_utf16_lossy(&buffer[..len_units]);
            let basename = full.rsplit(['\\', '/']).next().unwrap_or("");
            return (!basename.is_empty()).then(|| basename.to_string());
        }
        None
    }

    /// One process in Windows' process list.
    struct ProcessEntry {
        parent: u32,
        /// Creation time (100 ns since 1601), to tell a parent from a later process that reused
        /// its pid.
        created: i64,
        image: String,
        /// The Windows logon session (Terminal Services session) it runs in.
        session: u32,
    }

    /// `pid` is WSL's localhost relay for this logon's WSL 2 VM: `wslrelay.exe`, started by the
    /// running `WSLService` (`wslservice.exe`, before it) and in this process's own logon session.
    /// Windows' process list names all three without opening the process.
    ///
    /// CDXC:ServerDaemon 2026-12-09 WHY:
    /// GitHub #1475: with gxserver in WSL 2 (NAT networking, localhost forwarding on), Windows
    /// shows 127.0.0.1:<port> as `wslrelay.exe --mode 1`, which WSL's service creates with
    /// CreateProcessAsUser for the signed-in user, and which a normal process of that same user
    /// can't open (OpenProcess says access denied). So the Windows app called its own WSL gxserver
    /// "a program Ghostex can't identify" and never sent it the token: no session worked, and the
    /// refusal told the user to stop the listener, which ends WSL's gxserver and every agent in it.
    /// No account but an administrator can start a process under WSL's service, and the relay of another
    /// account's WSL runs in that account's logon session, so a relay that passes all three checks
    /// forwards into this user's own WSL VM (whose Linux side the user owns, root included, as
    /// Linux trusts root here). Every other hidden listener is still refused. What is left: someone
    /// at this desktop who runs WSL as another account with `runas` puts that account's relay in
    /// this session. Mirrored networking has no relay process (the port shows as the system's), and
    /// is not covered.
    fn is_wsl_localhost_relay_in(
        processes: &HashMap<u32, ProcessEntry>,
        pid: u32,
        service: u32,
    ) -> bool {
        let (Some(relay), Some(own)) = (processes.get(&pid), processes.get(&std::process::id()))
        else {
            return false;
        };
        let Some(parent) = processes.get(&relay.parent) else {
            return false;
        };
        relay.image.eq_ignore_ascii_case("wslrelay.exe")
            && relay.parent == service
            && parent.image.eq_ignore_ascii_case("wslservice.exe")
            && parent.created <= relay.created
            && relay.session == own.session
    }

    /// The OpenSSH Server's own processes: the service, and the per-login processes it starts
    /// (`sshd-session` and `sshd-auth` since OpenSSH 9.8).
    fn is_openssh_image(image: &str) -> bool {
        ["sshd.exe", "sshd-session.exe", "sshd-auth.exe"]
            .iter()
            .any(|name| image.eq_ignore_ascii_case(name))
    }

    /// `pid` is a process of this computer's OpenSSH Server: it and every parent up to the `sshd`
    /// service (as the Service Control Manager names it) are OpenSSH processes, each started after
    /// its parent. Windows' process list names every process's parent and start time without
    /// opening it, and no account but an administrator can start a process under the service.
    fn is_openssh_login_in(processes: &HashMap<u32, ProcessEntry>, pid: u32, service: u32) -> bool {
        let mut current = pid;
        // The service, the login's monitor, the login's own process; two more for new layouts.
        for _ in 0..5 {
            let Some(entry) = processes.get(&current) else {
                return false;
            };
            if !is_openssh_image(&entry.image) {
                return false;
            }
            if current == service {
                return current != pid;
            }
            let Some(parent) = processes.get(&entry.parent) else {
                return false;
            };
            if parent.created > entry.created {
                return false;
            }
            current = entry.parent;
        }
        false
    }

    /// The pid of the running service `name` (`sshd`, `WSLService`).
    fn service_pid(name: &str) -> Option<u32> {
        let name: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
        // SAFETY: the handles opened here are closed before returning; `status` is the size passed.
        unsafe {
            let manager = OpenSCManagerW(std::ptr::null(), std::ptr::null(), SC_MANAGER_CONNECT);
            if manager.is_null() {
                return None;
            }
            let service = OpenServiceW(manager, name.as_ptr(), SERVICE_QUERY_STATUS);
            let mut status: SERVICE_STATUS_PROCESS = std::mem::zeroed();
            let mut needed = 0u32;
            let ok = !service.is_null()
                && QueryServiceStatusEx(
                    service,
                    SC_STATUS_PROCESS_INFO,
                    &mut status as *mut _ as *mut u8,
                    std::mem::size_of::<SERVICE_STATUS_PROCESS>() as u32,
                    &mut needed,
                ) != 0;
            if !service.is_null() {
                CloseServiceHandle(service);
            }
            CloseServiceHandle(manager);
            (ok && status.dwCurrentState == SERVICE_RUNNING && status.dwProcessId != 0)
                .then_some(status.dwProcessId)
        }
    }

    /// Every process's parent, creation time and image name, from `NtQuerySystemInformation`.
    fn process_list() -> HashMap<u32, ProcessEntry> {
        static LAST_SNAPSHOT_BYTES: AtomicU32 = AtomicU32::new(1024 * 1024);
        let mut size: u32 = LAST_SNAPSHOT_BYTES.load(Ordering::Relaxed).max(512 * 1024);
        for _ in 0..5 {
            let mut buffer = vec![0u64; size as usize / 8 + 1];
            let mut needed = 0u32;
            // SAFETY: the buffer holds at least `size` bytes.
            let status = unsafe {
                NtQuerySystemInformation(
                    SystemProcessInformation,
                    buffer.as_mut_ptr() as *mut _,
                    size,
                    &mut needed,
                )
            };
            if status == STATUS_INFO_LENGTH_MISMATCH {
                size = needed.max(size) + 64 * 1024;
                continue;
            }
            if status < 0 {
                return HashMap::new();
            }
            let next_hint = needed.saturating_add(128 * 1024).max(512 * 1024);
            LAST_SNAPSHOT_BYTES.store(next_hint, Ordering::Relaxed);
            let mut processes = HashMap::new();
            let base = buffer.as_ptr() as *const u8;
            let mut offset = 0usize;
            loop {
                // SAFETY: the kernel wrote a chain of entries inside the buffer, each starting at
                // the previous entry plus its NextEntryOffset (0 ends it); the image name's buffer
                // points inside the same allocation.
                let entry = unsafe { &*(base.add(offset) as *const SYSTEM_PROCESS_INFORMATION) };
                // CreateTime and InheritedFromUniqueProcessId sit in the fields windows-sys
                // leaves reserved (winternl.h): CreateTime at Reserved1[24..32], the parent in
                // Reserved2.
                let created =
                    i64::from_ne_bytes(entry.Reserved1[24..32].try_into().unwrap_or([0; 8]));
                let image = if entry.ImageName.Buffer.is_null() {
                    String::new()
                } else {
                    // SAFETY: Length is the name's size in bytes at Buffer.
                    String::from_utf16_lossy(unsafe {
                        std::slice::from_raw_parts(
                            entry.ImageName.Buffer,
                            usize::from(entry.ImageName.Length) / 2,
                        )
                    })
                };
                processes.insert(
                    entry.UniqueProcessId as usize as u32,
                    ProcessEntry {
                        parent: entry.Reserved2 as usize as u32,
                        created,
                        image,
                        session: entry.SessionId,
                    },
                );
                if entry.NextEntryOffset == 0 {
                    break;
                }
                offset += entry.NextEntryOffset as usize;
                if offset >= size as usize {
                    break;
                }
            }
            return processes;
        }
        HashMap::new()
    }

    /// The TOKEN_USER of a process, in a buffer that keeps its SID alive.
    unsafe fn token_user(process: HANDLE) -> Option<Vec<u64>> {
        let mut token: HANDLE = std::ptr::null_mut();
        if OpenProcessToken(process, TOKEN_QUERY, &mut token) == 0 {
            return None;
        }
        let mut size: u32 = 0;
        GetTokenInformation(token, TokenUser, std::ptr::null_mut(), 0, &mut size);
        let mut buffer = vec![0u64; size as usize / 8 + 1];
        let ok = GetTokenInformation(
            token,
            TokenUser,
            buffer.as_mut_ptr() as *mut _,
            size,
            &mut size,
        ) != 0;
        CloseHandle(token);
        ok.then_some(buffer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn the_proc_tcp_table_gives_the_listening_socket() {
        let table = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n   0: 0100007F:E588 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 98765 1 0000000000000000 100 0 0 10 0\n   1: 0100007F:E588 0100007F:9C40 01 00000000:00000000 00:00000000 00000000  1000        0 11111 1 0000000000000000 20 4 30 10 -1\n   2: 0100007F:1F90 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 22222 1 0000000000000000 100 0 0 10 0\n";
        assert_eq!(proc_sockets::listening_inodes(table, 58760), vec![98765]);
        assert_eq!(proc_sockets::listening_inodes(table, 8080), vec![22222]);
        assert!(proc_sockets::listening_inodes(table, 58744).is_empty());
    }

    #[test]
    fn url_host_port_reads_loopback_and_other_addresses() {
        assert_eq!(
            url_host_port("http://127.0.0.1:58744/api/health"),
            Some(("127.0.0.1".into(), 58744))
        );
        assert_eq!(
            url_host_port("WS://localhost:3785/x?y=1"),
            Some(("localhost".into(), 3785))
        );
        assert_eq!(
            url_host_port("ws://[::1]:58744/api/events"),
            Some(("::1".into(), 58744))
        );
        assert_eq!(
            url_host_port("http://user:secret@127.0.0.1:9/"),
            Some(("127.0.0.1".into(), 9))
        );
        // No port, another scheme, or a port that is not a number: no check applies.
        assert_eq!(url_host_port("https://example.com/x"), None);
        assert_eq!(url_host_port("file:///etc/hosts"), None);
        assert_eq!(url_host_port("http://127.0.0.1:http/"), None);
        assert!(is_loopback_host("localhost") && is_loopback_host("[::1]"));
        assert!(is_loopback_host("127.0.0.2"));
        assert!(!is_loopback_host("100.105.82.19") && !is_loopback_host("evil.example"));
        // A host that is not loopback is never checked.
        assert_eq!(check_url("ws://evil.example:22/api/cefDevtools/x"), Ok(()));
    }

    const PROC_NET_TCP: &str = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode
   0: 0100007F:E578 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 41771 1 0000000000000000 100 0 0 10 0
   1: 0100007F:0016 00000000:0000 0A 00000000:00000000 00:00000000 00000000     0        0 12345 1 0000000000000000 100 0 0 10 0
   2: 00000000:1F90 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1001        0 22222 1 0000000000000000 100 0 0 10 0
   3: 0100007F:E578 0100007F:A000 01 00000000:00000000 00:00000000 00000000  1001        0 33333 1 0000000000000000 100 0 0 10 0
";

    #[test]
    fn linux_table_names_the_listener_owner() {
        // 58744 (0xE578) listens as uid 1000; the connected row from uid 1001 is not a listener.
        assert_eq!(
            owner_in_proc_net_tcp(PROC_NET_TCP, 58744, 1000),
            Owner::Ours(None)
        );
        assert_eq!(
            owner_in_proc_net_tcp(PROC_NET_TCP, 58744, 1001),
            Owner::Other
        );
        // Root's listener (22) is trusted; another account's (8080 on any address) is not.
        assert_eq!(
            owner_in_proc_net_tcp(PROC_NET_TCP, 22, 1000),
            Owner::Ours(None)
        );
        assert_eq!(
            owner_in_proc_net_tcp(PROC_NET_TCP, 8080, 1000),
            Owner::Other
        );
        assert_eq!(
            owner_in_proc_net_tcp(PROC_NET_TCP, 3785, 1000),
            Owner::Nobody
        );
        let tcp6 = "  sl  local_address                         remote_address                        st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode
   0: 00000000000000000000000001000000:E578 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00000000  1001        0 1 1 0 100 0 0 10 0
";
        assert_eq!(owner_in_proc_net_tcp(tcp6, 58744, 1000), Owner::Other);
    }

    #[test]
    fn root_and_this_account_are_trusted() {
        assert!(trusted_uid(501, 501) && trusted_uid(0, 501));
        assert!(!trusted_uid(502, 501));
    }
}
