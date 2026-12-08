//! Keep-alive connections to this computer's gxserver for the typed operations
//! (`typed_operations.rs`), and the response reader that lets a connection be used again.
//!
//! CDXC:ServerDaemon 2026-12-08 WHY: every typed operation opened a new TCP connection with
//! `Connection: close`, so each left a socket in TIME_WAIT (with the agents' own reports, 2,000 at
//! a time on a busy computer), and those sockets made every client's listener-owner check read a
//! 2,800-line /proc/net/tcp. A finished answer now leaves its connection here for the next call.
//! A connection idle past `IDLE_LIMIT`, closed by gxserver (a restart closes them all) or holding
//! unexpected bytes is dropped instead of used. The owner check runs when a connection is opened:
//! a kept connection still reaches the process that was checked then.

use std::{
    io::{ErrorKind, Read},
    net::TcpStream,
    sync::Mutex,
    time::{Duration, Instant},
};

/// Kept connections, newest last.
static IDLE: Mutex<Vec<IdleConnection>> = Mutex::new(Vec::new());
const MAX_IDLE: usize = 8;
/// Well under any idle limit gxserver's HTTP server could apply, so it never closes one just as
/// a request goes out on it.
const IDLE_LIMIT: Duration = Duration::from_secs(5);

struct IdleConnection {
    stream: TcpStream,
    port: u16,
    since: Instant,
}

/// A kept connection to `port` that is still open and quiet, if there is one.
pub(crate) fn gxserver_take_kept_connection(port: u16) -> Option<TcpStream> {
    let mut idle = IDLE.lock().ok()?;
    idle.retain(|kept| kept.since.elapsed() < IDLE_LIMIT);
    while let Some(index) = idle.iter().rposition(|kept| kept.port == port) {
        let kept = idle.swap_remove(index);
        if connection_is_quiet(&kept.stream) {
            return Some(kept.stream);
        }
    }
    None
}

/// Keeps `stream` for the next call to `port`.
pub(crate) fn gxserver_keep_connection(stream: TcpStream, port: u16) {
    let Ok(mut idle) = IDLE.lock() else {
        return;
    };
    if idle.len() >= MAX_IDLE {
        idle.remove(0);
    }
    idle.push(IdleConnection {
        stream,
        port,
        since: Instant::now(),
    });
}

/// Open, with nothing waiting to be read: gxserver has not closed it and has sent nothing unasked.
fn connection_is_quiet(stream: &TcpStream) -> bool {
    if stream.set_nonblocking(true).is_err() {
        return false;
    }
    let mut byte = [0u8; 1];
    let quiet =
        matches!(stream.peek(&mut byte), Err(error) if error.kind() == ErrorKind::WouldBlock);
    stream.set_nonblocking(false).is_ok() && quiet
}

/// One HTTP response as read from a connection.
pub(crate) struct GxserverHttpRead {
    pub(crate) bytes: Vec<u8>,
    pub(crate) error: Option<std::io::Error>,
    /// The whole answer arrived, framed by its length, and gxserver did not ask to close: the
    /// connection can carry the next request.
    pub(crate) reusable: bool,
}

/// Reads one response, stopping at its end (`Content-Length` or the last chunk) instead of
/// waiting for the connection to close. An answer without either is read to the close.
pub(crate) fn gxserver_read_http_response(stream: &mut TcpStream) -> GxserverHttpRead {
    let mut bytes = Vec::new();
    let mut buffer = vec![0u8; 64 * 1024];
    let mut framing: Option<Framing> = None;
    loop {
        if let Some(framing) = &mut framing {
            if let Some(end) = framing.complete(&bytes) {
                return GxserverHttpRead {
                    // Bytes past the answer's end were never asked for: not a connection to reuse.
                    reusable: framing.reusable() && bytes.len() == end,
                    bytes,
                    error: None,
                };
            }
        }
        match stream.read(&mut buffer) {
            Ok(0) => {
                return GxserverHttpRead {
                    bytes,
                    error: None,
                    reusable: false,
                };
            }
            Ok(read) => bytes.extend_from_slice(&buffer[..read]),
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(error) => {
                return GxserverHttpRead {
                    bytes,
                    error: Some(error),
                    reusable: false,
                };
            }
        }
        if framing.is_none() {
            framing = Framing::from_headers(&bytes);
        }
    }
}

enum Framing {
    Length { end: usize, keep: bool },
    Chunked { next: usize, keep: bool },
    UntilClose,
}

impl Framing {
    fn from_headers(bytes: &[u8]) -> Option<Self> {
        let split = bytes.windows(4).position(|window| window == b"\r\n\r\n")?;
        let headers = String::from_utf8_lossy(&bytes[..split]);
        let header = |wanted: &str| {
            headers.lines().skip(1).find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.trim()
                    .eq_ignore_ascii_case(wanted)
                    .then(|| value.trim().to_string())
            })
        };
        let keep = !header("connection").is_some_and(|value| {
            value
                .split(',')
                .any(|part| part.trim().eq_ignore_ascii_case("close"))
        }) && headers
            .lines()
            .next()
            .is_some_and(|status| status.starts_with("HTTP/1.1"));
        let body = split + 4;
        if header("transfer-encoding").is_some_and(|value| {
            value
                .split(',')
                .any(|part| part.trim().eq_ignore_ascii_case("chunked"))
        }) {
            return Some(Self::Chunked { next: body, keep });
        }
        match header("content-length").map(|length| length.parse::<usize>()) {
            Some(Ok(length)) => Some(Self::Length {
                end: body.saturating_add(length),
                keep,
            }),
            _ => Some(Self::UntilClose),
        }
    }

    /// Where the answer ends, once all of it has arrived.
    fn complete(&mut self, bytes: &[u8]) -> Option<usize> {
        match self {
            Self::Length { end, .. } => (bytes.len() >= *end).then_some(*end),
            Self::Chunked { next, .. } => loop {
                let line_end = super::gxserver_find_crlf(bytes, *next)?;
                let size = std::str::from_utf8(&bytes[*next..line_end])
                    .ok()
                    .and_then(|line| line.split(';').next())
                    .and_then(|size| usize::from_str_radix(size.trim(), 16).ok());
                let Some(size) = size else {
                    // Not a chunk header: let the reader wait for the close and the parser judge.
                    *self = Self::UntilClose;
                    return None;
                };
                if size == 0 {
                    // No trailers from gxserver: the last chunk ends with an empty line.
                    return (bytes.len() >= line_end + 4).then_some(line_end + 4);
                }
                let following = line_end + 2 + size + 2;
                if bytes.len() < following {
                    return None;
                }
                *next = following;
            },
            Self::UntilClose => None,
        }
    }

    fn reusable(&self) -> bool {
        match self {
            Self::Length { keep, .. } | Self::Chunked { keep, .. } => *keep,
            Self::UntilClose => false,
        }
    }
}
