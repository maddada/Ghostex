//! A `ureq` connector that rejects TCP loopback self-connections (Linux simultaneous open)
//! while delegating non-loopback, HTTPS, and proxied requests to `DefaultConnector`.

use std::fmt;
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use ureq::config::Config;
use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs};
use ureq::unversioned::transport::{
    Buffers, ConnectionDetails, Connector, DefaultConnector, Either, LazyBuffers, NextTimeout,
    ShutdownHandle, Transport,
};
use ureq::{Agent, Error, Timeout};

/// Builds a `ureq::Agent` whose plain HTTP loopback connections drop self-connected sockets
/// (`local_addr == peer_addr`) with `SO_LINGER(1, 0)` before returning `ConnectionRefused`.
pub fn loopback_safe_agent(config: Config) -> Agent {
    Agent::with_parts(
        config,
        SafeLoopbackConnector::default(),
        DefaultResolver::default(),
    )
}

#[derive(Debug, Default)]
struct SafeLoopbackConnector {
    fallback: DefaultConnector,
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

struct LoopbackTcpTransport {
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
        let open = matches!(stream.read(&mut buf), Err(error) if error.kind() == io::ErrorKind::WouldBlock);
        let _ = stream.set_nonblocking(false);
        open
    }
}
