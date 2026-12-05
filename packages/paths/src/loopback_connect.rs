//! Rejects TCP loopback self-connections (Linux simultaneous open).
//!
//! CDXC:ServerDaemon 2026-12-06 WHY:
//! GitHub #1243: gxserver's default port (58744) falls inside Linux's ephemeral port range
//! (32768-60999). While gxserver is down, a client retrying 127.0.0.1:58744 can be assigned
//! source port 58744 by the kernel and complete a TCP simultaneous open to itself
//! (`local_addr == peer_addr`). That socket then holds 127.0.0.1:58744 without listening, so
//! gxserver fails to bind with EADDRINUSE; even a plain `close()` leaves a closing socket that
//! keeps blocking bind. Every client checks `local_addr == peer_addr` right after connect and
//! aborts a self-connected socket with `SO_LINGER(1, 0)` (immediate RST, no TIME_WAIT/CLOSING
//! residue) before returning `ConnectionRefused`.

use std::io;
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::time::Duration;

/// Whether `stream` connected to its own local endpoint (`local_addr == peer_addr`).
pub fn is_self_connected(stream: &TcpStream) -> bool {
    match (stream.local_addr(), stream.peer_addr()) {
        (Ok(local), Ok(peer)) => local == peer,
        _ => false,
    }
}

/// The `io::Error` returned when a loopback connect self-connects: `ConnectionRefused` so retry
/// loops and transport classifiers treat it identically to an unbound port.
pub fn self_connect_error() -> io::Error {
    io::Error::new(
        io::ErrorKind::ConnectionRefused,
        "TCP socket connected to itself on loopback; nothing is listening on that port",
    )
}

/// Tears down a self-connected socket with `SO_LINGER(1, 0)` (TCP RST) so the kernel releases the
/// port immediately instead of holding it in CLOSING / TIME_WAIT.
pub fn abort_and_close(stream: TcpStream) {
    #[cfg(unix)]
    {
        use std::os::unix::io::AsRawFd;
        let linger = libc::linger {
            l_onoff: 1,
            l_linger: 0,
        };
        // SAFETY: `stream` owns the descriptor and `linger` matches `SO_LINGER`'s C layout.
        unsafe {
            libc::setsockopt(
                stream.as_raw_fd(),
                libc::SOL_SOCKET,
                libc::SO_LINGER,
                (&linger as *const libc::linger).cast(),
                std::mem::size_of::<libc::linger>() as libc::socklen_t,
            );
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawSocket;
        use windows_sys::Win32::Networking::WinSock::{
            setsockopt, LINGER, SOCKET, SOL_SOCKET, SO_LINGER,
        };
        let linger = LINGER {
            l_onoff: 1,
            l_linger: 0,
        };
        // SAFETY: `stream` owns the socket and `linger` matches `SO_LINGER`'s WinSock layout.
        unsafe {
            setsockopt(
                stream.as_raw_socket() as SOCKET,
                SOL_SOCKET,
                SO_LINGER,
                (&linger as *const LINGER).cast(),
                std::mem::size_of::<LINGER>() as i32,
            );
        }
    }
    drop(stream);
}

/// Closes `stream` with an immediate reset and returns `ConnectionRefused` if it self-connected.
pub fn reject_self_connect(stream: TcpStream) -> io::Result<TcpStream> {
    if is_self_connected(&stream) {
        abort_and_close(stream);
        return Err(self_connect_error());
    }
    Ok(stream)
}

/// `TcpStream::connect` that immediately drops any TCP self-connection.
pub fn connect<A: ToSocketAddrs>(addr: A) -> io::Result<TcpStream> {
    let mut last_error = None;
    for address in addr.to_socket_addrs()? {
        match TcpStream::connect(address).and_then(reject_self_connect) {
            Ok(stream) => return Ok(stream),
            Err(error) => last_error = Some(error),
        }
    }
    Err(last_error.unwrap_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "could not resolve to any addresses",
        )
    }))
}

/// `TcpStream::connect_timeout` that immediately drops any TCP self-connection.
pub fn connect_timeout(addr: &SocketAddr, timeout: Duration) -> io::Result<TcpStream> {
    TcpStream::connect_timeout(addr, timeout).and_then(reject_self_connect)
}
