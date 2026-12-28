//! The settings every outbound HTTP request of gxserver starts from (ureq 3), and the few reads
//! ureq 2 did differently.

use std::fmt;
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::{Arc, OnceLock, Weak};
use std::time::{Duration, Instant};

use serde::de::DeserializeOwned;
use ureq::config::{Config, ConfigBuilder};
use ureq::http::Response;
use ureq::typestate::AgentScope;
use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs};
use ureq::unversioned::transport::{
    Buffers, ConnectionDetails, Connector, DefaultConnector, Either, LazyBuffers, NextTimeout,
    ShutdownHandle, Transport,
};
use ureq::{Body, Error, Timeout};

/// CDXC:Build 2026-10-26 WHY: gxserver moved from ureq 2 to ureq 3, whose defaults differ: ureq 3 sends requests to the proxy named in `HTTP_PROXY`/`HTTPS_PROXY`/`ALL_PROXY` (ureq 2 here never read them, and a proxy would swallow the loopback calls to gxserver, OpenCode and Executor), follows 10 redirects instead of 5, and has no connect timeout instead of 30 seconds. Every agent starts from this builder so those stay as they were; the one caller that wants the environment's proxy (agent_cli/latest.rs) sets it back.
pub fn config() -> ConfigBuilder<AgentScope> {
    ureq::Agent::config_builder()
        .proxy(None)
        .max_redirects(5)
        .timeout_connect(Some(Duration::from_secs(30)))
}

/// Connector that rejects TCP loopback self-connections (Linux simultaneous open, #1243) while
/// delegating non-loopback, HTTPS, and proxied connections to `DefaultConnector`.
#[derive(Debug, Default)]
pub struct SafeLoopbackConnector {
    fallback: DefaultConnector,
}

pub fn connector() -> SafeLoopbackConnector {
    SafeLoopbackConnector::default()
}

pub(crate) fn build_agent(config: Config) -> ureq::Agent {
    ureq::Agent::with_parts(config, connector(), DefaultResolver::default())
}

/// The shared agent for one-off requests (what `ureq::get` and `ureq::post` were). An error
/// status comes back as `Error::StatusCode`.
pub fn agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| build_agent(config().build()))
}

/// The shared agent for callers that read an error answer's body or headers themselves: every
/// status comes back as a response.
pub fn answering_agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| build_agent(config().http_status_as_error(false).build()))
}

/// ureq 2's `into_json`: the whole body, with no size limit. ureq 3's `read_json` stops at 10 MB,
/// which an OpenCode session or a release catalog can pass.
pub fn read_json<T: DeserializeOwned>(response: Response<Body>) -> serde_json::Result<T> {
    serde_json::from_reader(response.into_body().into_reader())
}

/// A response header as text.
pub fn header<'a>(response: &'a Response<Body>, name: &str) -> Option<&'a str> {
    response.headers().get(name)?.to_str().ok()
}

/// The request never reached the server: the name did not resolve, nothing accepted the
/// connection, the proxy could not be reached, or the TLS handshake failed (ureq 2's
/// `Dns`/`ConnectionFailed` kinds). Never returns `true` after TCP connected and request bytes
/// may have been sent, so non-idempotent callers (`connected_computers/relay.rs`) can safely fall
/// back when this is true.
pub(crate) fn never_connected(error: &Error) -> bool {
    match error {
        Error::HostNotFound
        | Error::ConnectionFailed
        | Error::ConnectProxyFailed(_)
        | Error::Tls(_)
        | Error::Rustls(_)
        | Error::Timeout(Timeout::Resolve | Timeout::Connect) => true,
        Error::Io(io) => {
            matches!(
                io.kind(),
                std::io::ErrorKind::ConnectionRefused
                    | std::io::ErrorKind::AddrNotAvailable
                    | std::io::ErrorKind::NetworkUnreachable
                    | std::io::ErrorKind::HostUnreachable
                    | std::io::ErrorKind::NetworkDown
            ) || io
                .to_string()
                .contains("failed to lookup address information")
        }
        _ => false,
    }
}

impl Connector<()> for SafeLoopbackConnector {
    type Out = Either<LoopbackTcpTransport, Box<dyn Transport>>;

    fn connect(
        &self,
        details: &ConnectionDetails,
        chained: Option<()>,
    ) -> Result<Option<Self::Out>, Error> {
        if chained.is_none()
            && !details.needs_tls()
            && details.config.proxy().is_none()
            && !details.addrs.is_empty()
            && details.addrs.iter().all(|addr| addr.ip().is_loopback())
        {
            let stream = connect_loopback(&details.addrs, details.timeout, details.config)?;
            let buffers = LazyBuffers::new(
                details.config.input_buffer_size(),
                details.config.output_buffer_size(),
            );
            let transport = LoopbackTcpTransport::new(stream, buffers);
            (details.register_shutdown)(transport.shutdown_handle())?;
            return Ok(Some(Either::A(transport)));
        }
        Ok(self.fallback.connect(details, chained)?.map(Either::B))
    }
}

fn connect_loopback(
    addrs: &ResolvedSocketAddrs,
    timeout: NextTimeout,
    config: &Config,
) -> Result<TcpStream, Error> {
    let per_addr = timeout.not_zero().map(|duration| *duration);
    let mut last_error: Option<Error> = None;
    for addr in addrs {
        match connect_single(*addr, per_addr, config) {
            Ok(stream) => return Ok(stream),
            Err(Error::Io(error)) if is_retryable_addr_error(&error) => {
                last_error = Some(Error::Io(error));
            }
            Err(error) => return Err(error),
        }
    }
    Err(last_error.unwrap_or_else(|| {
        Error::Io(io::Error::new(
            io::ErrorKind::ConnectionRefused,
            "Connection refused",
        ))
    }))
}

fn connect_single(
    addr: SocketAddr,
    timeout: Option<Duration>,
    config: &Config,
) -> Result<TcpStream, Error> {
    let result = if let Some(duration) = timeout {
        ghostex_paths::loopback_connect::connect_timeout(&addr, duration)
    } else {
        ghostex_paths::loopback_connect::connect(addr)
    };
    let stream = match result {
        Ok(stream) => stream,
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
            ) =>
        {
            return Err(Error::Timeout(Timeout::Connect));
        }
        Err(error) => return Err(Error::Io(error)),
    };
    if config.no_delay() {
        stream.set_nodelay(true)?;
    }
    Ok(stream)
}

fn is_retryable_addr_error(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::ConnectionRefused
            | io::ErrorKind::HostUnreachable
            | io::ErrorKind::NetworkUnreachable
            | io::ErrorKind::NetworkDown
            | io::ErrorKind::AddrNotAvailable
    )
}

pub struct LoopbackTcpTransport {
    stream: Arc<TcpStream>,
    buffers: LazyBuffers,
    timeout_write: Option<Duration>,
    timeout_read: Option<Duration>,
}

impl LoopbackTcpTransport {
    fn new(stream: TcpStream, buffers: LazyBuffers) -> Self {
        Self {
            stream: Arc::new(stream),
            buffers,
            timeout_write: None,
            timeout_read: None,
        }
    }

    fn shutdown_handle(&self) -> Weak<dyn ShutdownHandle> {
        Arc::downgrade(&self.stream) as Weak<dyn ShutdownHandle>
    }
}

impl fmt::Debug for LoopbackTcpTransport {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("LoopbackTcpTransport")
            .field("addr", &self.stream.peer_addr().ok())
            .finish()
    }
}

fn set_timeout_cached(
    previous: &mut Option<Duration>,
    next: Option<Duration>,
    apply: impl FnOnce(Option<Duration>) -> io::Result<()>,
) -> io::Result<()> {
    if next != *previous {
        match apply(next) {
            Ok(()) => *previous = next,
            Err(error)
                if cfg!(target_os = "macos") && error.kind() == io::ErrorKind::InvalidInput => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

impl Transport for LoopbackTcpTransport {
    fn buffers(&mut self) -> &mut dyn Buffers {
        &mut self.buffers
    }

    fn transmit_output(&mut self, amount: usize, timeout: NextTimeout) -> Result<(), Error> {
        let timeout = timeout.for_write();
        if timeout.after.is_zero() {
            return Err(Error::Timeout(timeout.reason));
        }
        let next = timeout.not_zero().map(|duration| *duration);
        set_timeout_cached(&mut self.timeout_write, next, |duration| {
            self.stream.set_write_timeout(duration)
        })?;
        let output = &self.buffers.output()[..amount];
        match (&*self.stream).write_all(output) {
            Ok(()) => Ok(()),
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                ) =>
            {
                Err(Error::Timeout(timeout.reason))
            }
            Err(error) => Err(Error::Io(error)),
        }
    }

    fn await_input(&mut self, timeout: NextTimeout) -> Result<bool, Error> {
        let timeout = timeout.for_read();
        if timeout.after.is_zero() {
            return Err(Error::Timeout(timeout.reason));
        }
        let initial = timeout.not_zero().map(|duration| *duration);
        set_timeout_cached(&mut self.timeout_read, initial, |duration| {
            self.stream.set_read_timeout(duration)
        })?;
        let input = self.buffers.input_append_buf();
        let started = Instant::now();
        let amount = loop {
            match (&*self.stream).read(input) {
                Ok(read) => break read,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {
                    if let Some(limit) = initial {
                        let Some(remaining) = limit.checked_sub(started.elapsed()) else {
                            return Err(Error::Timeout(timeout.reason));
                        };
                        if remaining.is_zero() {
                            return Err(Error::Timeout(timeout.reason));
                        }
                        set_timeout_cached(&mut self.timeout_read, Some(remaining), |duration| {
                            self.stream.set_read_timeout(duration)
                        })?;
                    }
                }
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                    ) =>
                {
                    return Err(Error::Timeout(timeout.reason));
                }
                Err(error) => return Err(Error::Io(error)),
            }
        };
        self.buffers.input_appended(amount);
        Ok(amount > 0)
    }

    fn is_open(&mut self) -> bool {
        let mut stream = &*self.stream;
        if stream.set_nonblocking(true).is_err() {
            return false;
        }
        let mut buf = [0u8; 1];
        let open = matches!(
            stream.read(&mut buf),
            Err(error) if error.kind() == io::ErrorKind::WouldBlock
        );
        let _ = stream.set_nonblocking(false);
        open
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn never_connected_classifies_connect_vs_post_connect_errors() {
        for error in [
            Error::HostNotFound,
            Error::ConnectionFailed,
            Error::ConnectProxyFailed("proxy refused".to_string()),
            Error::Timeout(Timeout::Resolve),
            Error::Timeout(Timeout::Connect),
            Error::Io(io::Error::from(io::ErrorKind::ConnectionRefused)),
            Error::Io(io::Error::from(io::ErrorKind::NetworkUnreachable)),
            Error::Io(io::Error::from(io::ErrorKind::HostUnreachable)),
            Error::Io(io::Error::from(io::ErrorKind::NetworkDown)),
            Error::Io(io::Error::from(io::ErrorKind::AddrNotAvailable)),
            Error::Io(io::Error::other(
                "failed to lookup address information: Temporary failure in name resolution",
            )),
        ] {
            assert!(never_connected(&error), "expected never_connected: {error}");
        }

        for error in [
            Error::StatusCode(404),
            Error::StatusCode(403),
            Error::StatusCode(500),
            Error::Timeout(Timeout::RecvResponse),
            Error::Timeout(Timeout::RecvBody),
            Error::Timeout(Timeout::Global),
            Error::BodyStalled,
            Error::Io(io::Error::from(io::ErrorKind::UnexpectedEof)),
            Error::Io(io::Error::from(io::ErrorKind::ConnectionReset)),
            Error::Io(io::Error::from(io::ErrorKind::TimedOut)),
        ] {
            assert!(
                !never_connected(&error),
                "expected !never_connected: {error}"
            );
        }
    }

    #[test]
    fn never_connected_against_local_listener() {
        let closed = TcpListener::bind("127.0.0.1:0").expect("bind closed port probe");
        let closed_port = closed.local_addr().expect("closed addr").port();
        drop(closed);

        let err = agent()
            .get(&format!("http://127.0.0.1:{closed_port}/test"))
            .call()
            .expect_err("closed port must fail");
        assert!(
            never_connected(&err),
            "refused port should be never_connected: {err}"
        );

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind listener");
        let port = listener.local_addr().expect("listener addr").port();
        let handle = std::thread::spawn(move || {
            for reply in [
                b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n".as_slice(),
                b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n".as_slice(),
                b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\n\r\n".as_slice(),
                b"".as_slice(),
            ] {
                if let Ok((mut stream, _)) = listener.accept() {
                    let mut buf = [0_u8; 1024];
                    let _ = stream.read(&mut buf);
                    if !reply.is_empty() {
                        let _ = stream.write_all(reply);
                    }
                }
            }
        });

        for label in ["404", "403", "500", "fin-before"] {
            let err = agent()
                .get(&format!("http://127.0.0.1:{port}/{label}"))
                .call()
                .expect_err("expected error");
            assert!(
                !never_connected(&err),
                "{label} must not be never_connected (post-connect safety): {err}"
            );
        }
        let _ = handle.join();
    }
}
