//! Every gxserver lib test runs with Ghostex's folders, `HOME`/`USERPROFILE`, and all
//! XDG/AppData/agent folder overrides isolated in a fresh temporary directory.
//!
//! CDXC:Tests 2026-11-09 WHY: about sixty places resolve Ghostex's folders on their own
//! (`get_gxserver_paths(None)`, `GhostexPaths::resolve()`), so a test that reached one read or
//! wrote this Mac's real state: the user's saved Autopilot (answering approvals) wrote every
//! approval row already read and failed the OMP wait and push tests, and test runs left files in
//! the real `gxserver/open-questions` folder. Before any test starts, this now delegates to
//! `ghostex_paths::test_isolation::activate`, which strips all user-folder environment variables
//! (`XDG_*`, `APPDATA`, `LOCALAPPDATA`, `XSWAP_HOME`, `CODEX_HOME`, `CLAUDE_CONFIG_DIR`, etc.),
//! points `HOME` and `USERPROFILE` at a fresh temporary home, points `GHOSTEX_HOME` at a sibling
//! directory inside the same temporary root, registers exit cleanup, and arms the loud path guard.

use std::path::Path;

/// This test process's temporary Ghostex home (`GHOSTEX_HOME`), removed when the process exits.
pub(crate) fn path() -> &'static Path {
    let _ = ghostex_paths::test_isolation::activate("gxserver-lib", true);
    ghostex_paths::test_isolation::ghostex_home_dir().expect("gxserver test GHOSTEX_HOME")
}

extern "C" fn isolate_ghostex_home() {
    let _ = path();
    install_pretend_tailcat();
}

/// What the pretend Easy Connect helper answers to `tailcat version`.
#[cfg(unix)]
pub(crate) const PRETEND_TAILCAT_VERSION: &str = "v0.6.0-pretend";

/// Puts a pretend `tailcat` where Ghostex's own install goes in the temporary home.
///
/// CDXC:Tests 2026-12-24 WHY: with none there, the lookup went on to PATH, `~/go/bin` and Homebrew
/// and ran the real Easy Connect helper of the computer running the tests: reading the status ran
/// `tailcat version` (one run never got past that test), and two pairing tests ran `genkey` and
/// a real `tailcat serve` of this computer's SSH and Ghostex ports. Both lookups try this place
/// before those; only an inherited `GHOSTEX_TAILCAT_BIN` or a test's own recorded helper comes
/// earlier, so the variable is dropped. Not on Windows, where a helper must be a real `.exe`.
/// SEE-ALSO: `tailcat/binary.rs` (`select_host_tailcat_binary`, `resolve_client_tailcat_binary`).
#[cfg(unix)]
fn install_pretend_tailcat() {
    use std::os::unix::fs::PermissionsExt;
    std::env::remove_var("GHOSTEX_TAILCAT_BIN");
    let binary = crate::tailcat::managed_tailcat_binary();
    let script = format!(
        r#"#!/bin/sh
for arg in "$@"; do
  case "$arg" in
    version) echo "{PRETEND_TAILCAT_VERSION}"; exit 0 ;;
    --key=*) key="${{arg#--key=}}" ;;
    genkey) makes_key=1 ;;
    serve) exec sleep 60 ;;
  esac
done
[ -n "$makes_key" ] && [ -n "$key" ] && echo '{{}}' > "$key"
"#
    );
    let installed = std::fs::create_dir_all(binary.parent().unwrap_or(path()))
        .and_then(|()| std::fs::write(&binary, script))
        .and_then(|()| std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o755)));
    if let Err(error) = installed {
        // A panic can't unwind out of a constructor; without the helper the real one would run.
        eprintln!("could not install the tests' pretend tailcat: {error}");
        std::process::abort();
    }
}

#[cfg(not(unix))]
fn install_pretend_tailcat() {}

/// Run by the loader before main, as a C++ static constructor would be.
#[used]
#[cfg_attr(
    target_vendor = "apple",
    unsafe(link_section = "__DATA,__mod_init_func")
)]
#[cfg_attr(
    any(target_os = "linux", target_os = "android", target_os = "freebsd"),
    unsafe(link_section = ".init_array")
)]
#[cfg_attr(windows, unsafe(link_section = ".CRT$XCU"))]
static ISOLATE_GHOSTEX_HOME: extern "C" fn() = isolate_ghostex_home;

/// Range strictly below the default OS ephemeral port ranges:
/// Linux (32768..60999), macOS (49152..65535), and Windows (49152..65535).
const REFUSING_PORT_MIN: u16 = 20_000;
const REFUSING_PORT_SPAN: u16 = 10_000;

fn reserved_unephemeral_ports() -> &'static std::sync::Mutex<std::collections::HashSet<u16>> {
    static RESERVED: std::sync::OnceLock<std::sync::Mutex<std::collections::HashSet<u16>>> =
        std::sync::OnceLock::new();
    RESERVED.get_or_init(|| std::sync::Mutex::new(std::collections::HashSet::new()))
}

fn next_unephemeral_offset() -> u16 {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::OnceLock;

    static CURSOR: OnceLock<AtomicUsize> = OnceLock::new();
    let span = usize::from(REFUSING_PORT_SPAN);
    let cursor = CURSOR.get_or_init(|| {
        let mut hasher = RandomState::new().build_hasher();
        hasher.write_u32(std::process::id());
        AtomicUsize::new((hasher.finish() % (span as u64)) as usize)
    });
    (cursor.fetch_add(1, Ordering::Relaxed) % span) as u16
}

enum RefusingPortGuard {
    #[cfg(target_os = "linux")]
    HeldSocket {
        _socket: socket2::Socket,
    },
    UnephemeralPort(u16),
}

impl Drop for RefusingPortGuard {
    fn drop(&mut self) {
        match self {
            #[cfg(target_os = "linux")]
            Self::HeldSocket { .. } => {}
            Self::UnephemeralPort(port) => {
                let mut reserved = reserved_unephemeral_ports()
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                reserved.remove(port);
            }
        }
    }
}

/// A loopback TCP port that immediately refuses connections without racing parallel `bind(":0")` tests.
///
/// CDXC:Tests 2026-12-29 WHY:
/// Binding `TcpListener::bind("127.0.0.1:0")` and dropping it frees the port back into the OS ephemeral range, where a parallel test can claim it before the caller connects (which failed `components::failure::tests::reason_for_request_and_body_read_against_local_server` on CI). On Linux we keep a bound, non-listening socket open so the kernel refuses connects with TCP RST while blocking any reuse until drop. On macOS, XNU silently drops SYNs to a `TCPS_CLOSED` bound socket (`tcp_input.c` `goto drop`) instead of sending RST, turning connects into timeouts, so non-Linux platforms instead reserve a probed unused port below the OS ephemeral range (`20000..30000`, below macOS and Windows `49152..65535`) in a process-wide set.
pub(crate) struct RefusingPort {
    _guard: RefusingPortGuard,
    addr: std::net::SocketAddrV4,
}

impl RefusingPort {
    pub(crate) fn bind() -> Self {
        #[cfg(target_os = "linux")]
        {
            Self::bind_held_socket()
        }
        #[cfg(not(target_os = "linux"))]
        {
            Self::bind_unephemeral()
        }
    }

    #[cfg(target_os = "linux")]
    fn bind_held_socket() -> Self {
        use socket2::{Domain, Protocol, SockAddr, Socket, Type};
        use std::net::{Ipv4Addr, SocketAddrV4};

        let socket = Socket::new(Domain::IPV4, Type::STREAM, Some(Protocol::TCP))
            .expect("create refusing loopback socket");
        let bind_addr = SockAddr::from(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0));
        socket
            .bind(&bind_addr)
            .expect("bind refusing loopback port");
        let addr = socket
            .local_addr()
            .expect("refusing loopback local_addr")
            .as_socket_ipv4()
            .expect("ipv4 refusing loopback addr");
        Self {
            _guard: RefusingPortGuard::HeldSocket { _socket: socket },
            addr,
        }
    }

    fn bind_unephemeral() -> Self {
        use std::net::{Ipv4Addr, SocketAddrV4, TcpListener};

        for _ in 0..REFUSING_PORT_SPAN {
            let port = REFUSING_PORT_MIN + next_unephemeral_offset();
            {
                let mut reserved = reserved_unephemeral_ports()
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                if !reserved.insert(port) {
                    continue;
                }
            }
            let addr = SocketAddrV4::new(Ipv4Addr::LOCALHOST, port);
            let usable = if let Ok(probe) = TcpListener::bind(addr) {
                drop(probe);
                #[cfg(not(windows))]
                {
                    matches!(
                        std::net::TcpStream::connect_timeout(
                            &std::net::SocketAddr::V4(addr),
                            std::time::Duration::from_millis(50),
                        ),
                        Err(err) if err.kind() == std::io::ErrorKind::ConnectionRefused
                    )
                }
                #[cfg(windows)]
                {
                    true
                }
            } else {
                false
            };
            if usable {
                return Self {
                    _guard: RefusingPortGuard::UnephemeralPort(port),
                    addr,
                };
            }
            let mut reserved = reserved_unephemeral_ports()
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            reserved.remove(&port);
        }
        panic!(
            "could not find an unused loopback port in {REFUSING_PORT_MIN}..{}",
            REFUSING_PORT_MIN + REFUSING_PORT_SPAN
        );
    }

    pub(crate) fn port(&self) -> u16 {
        self.addr.port()
    }

    pub(crate) fn addr(&self) -> std::net::SocketAddrV4 {
        self.addr
    }
}

/// Process-wide refusing port for test fixtures (like `AppState`) that only store a `u16`.
pub(crate) fn shared_refusing_port() -> u16 {
    static PORT: std::sync::OnceLock<RefusingPort> = std::sync::OnceLock::new();
    PORT.get_or_init(RefusingPort::bind).port()
}

mod tests {
    use super::{RefusingPort, REFUSING_PORT_MIN, REFUSING_PORT_SPAN};
    use std::io::ErrorKind;
    use std::net::{SocketAddr, TcpStream};
    use std::time::Duration;

    #[test]
    fn refusing_port_blocks_reuse_and_refuses_connections() {
        let closed = RefusingPort::bind();
        #[cfg(target_os = "linux")]
        {
            let bind_err = std::net::TcpListener::bind(closed.addr())
                .expect_err("another listener must not take a held refusing port");
            assert_eq!(bind_err.kind(), ErrorKind::AddrInUse);
        }
        #[cfg(not(target_os = "linux"))]
        {
            let range = REFUSING_PORT_MIN..(REFUSING_PORT_MIN + REFUSING_PORT_SPAN);
            assert!(range.contains(&closed.port()));
        }

        let connect_err =
            TcpStream::connect_timeout(&SocketAddr::V4(closed.addr()), Duration::from_secs(3))
                .expect_err("connect to a refusing port must fail");
        assert_eq!(connect_err.kind(), ErrorKind::ConnectionRefused);
    }

    #[test]
    fn unephemeral_refusing_port_avoids_duplicates_and_refuses_connections() {
        let range = REFUSING_PORT_MIN..(REFUSING_PORT_MIN + REFUSING_PORT_SPAN);
        let first = RefusingPort::bind_unephemeral();
        let second = RefusingPort::bind_unephemeral();
        assert!(range.contains(&first.port()));
        assert!(range.contains(&second.port()));
        assert_ne!(first.port(), second.port());

        for closed in [&first, &second] {
            let connect_err =
                TcpStream::connect_timeout(&SocketAddr::V4(closed.addr()), Duration::from_secs(3))
                    .expect_err("connect to an unephemeral refusing port must fail");
            assert_eq!(connect_err.kind(), ErrorKind::ConnectionRefused);
        }
    }
}
