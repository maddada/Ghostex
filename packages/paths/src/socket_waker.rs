//! Event-driven wakeup for blocking socket threads on Unix.
//!
//! Replaces short `SO_RCVTIMEO` polling loops on WebSocket client threads (`gx-client`,
//! `gx-chat-client`) with `poll(2)` over the TCP socket and a non-blocking self-pipe. Idle
//! threads perform zero wakeups and zero buffer zero-fills until socket bytes arrive, a host
//! command is queued, or a deadline expires.

use std::io::{self, ErrorKind, Write};
use std::net::TcpStream;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::sync::Arc;
use std::time::{Duration, Instant};

struct WakePipe {
    read_fd: OwnedFd,
    write_fd: OwnedFd,
}

/// A cheap-to-clone handle that wakes a thread blocked in [`SocketWaker::wait_readable`].
#[derive(Clone)]
pub struct SocketWaker {
    pipe: Arc<WakePipe>,
}

impl SocketWaker {
    pub fn new() -> io::Result<Self> {
        let mut fds = [0 as RawFd; 2];
        if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
            return Err(io::Error::last_os_error());
        }
        // Wrap immediately so any subsequent configuration error closes both descriptors.
        let read_fd = unsafe { OwnedFd::from_raw_fd(fds[0]) };
        let write_fd = unsafe { OwnedFd::from_raw_fd(fds[1]) };
        configure_pipe_fd(read_fd.as_raw_fd())?;
        configure_pipe_fd(write_fd.as_raw_fd())?;
        Ok(Self {
            pipe: Arc::new(WakePipe { read_fd, write_fd }),
        })
    }

    /// Wakes a thread waiting in [`Self::wait_readable`], or ensures the next call returns at once.
    pub fn wake(&self) {
        let byte = [1u8; 1];
        loop {
            let written = unsafe {
                libc::write(
                    self.pipe.write_fd.as_raw_fd(),
                    byte.as_ptr().cast(),
                    byte.len(),
                )
            };
            if written >= 0 {
                return;
            }
            if io::Error::last_os_error().kind() == ErrorKind::Interrupted {
                continue;
            }
            // EAGAIN/EWOULDBLOCK means the pipe already holds unread bytes, so the waiter will
            // still wake.
            return;
        }
    }

    /// Clears any queued wakeups from the pipe.
    pub fn drain(&self) {
        let mut buf = [0u8; 64];
        loop {
            let read = unsafe {
                libc::read(
                    self.pipe.read_fd.as_raw_fd(),
                    buf.as_mut_ptr().cast(),
                    buf.len(),
                )
            };
            if read > 0 {
                continue;
            }
            if read == 0 {
                return;
            }
            if io::Error::last_os_error().kind() == ErrorKind::Interrupted {
                continue;
            }
            return;
        }
    }

    /// Blocks until `stream` becomes readable (or closed/errored), [`Self::wake`] is called, or
    /// `timeout` elapses. Drains any pending wakeups before returning.
    pub fn wait_readable(&self, stream: &TcpStream, timeout: Option<Duration>) -> io::Result<()> {
        let deadline = timeout.map(|duration| Instant::now() + duration);
        let mut fds = [
            libc::pollfd {
                fd: stream.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: self.pipe.read_fd.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        loop {
            let timeout_ms = match deadline {
                None => -1,
                Some(deadline) => {
                    duration_to_poll_ms(deadline.saturating_duration_since(Instant::now()))
                }
            };
            fds[0].revents = 0;
            fds[1].revents = 0;
            let ready =
                unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, timeout_ms) };
            if ready > 0 {
                if (fds[1].revents & libc::POLLIN) != 0 {
                    self.drain();
                }
                return Ok(());
            }
            if ready == 0 {
                return Ok(());
            }
            let error = io::Error::last_os_error();
            if error.kind() == ErrorKind::Interrupted {
                continue;
            }
            return Err(error);
        }
    }
}

/// Writes to a blocking or non-blocking `TcpStream`, waiting up to `timeout` for writability when
/// the socket reports `WouldBlock`. Preserves `SO_SNDTIMEO` semantics on non-blocking sockets.
pub fn write_with_timeout(
    stream: &TcpStream,
    buffer: &[u8],
    timeout: Duration,
) -> io::Result<usize> {
    let mut deadline: Option<Instant> = None;
    loop {
        match (&*stream).write(buffer) {
            Ok(written) => return Ok(written),
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(error) if error.kind() == ErrorKind::WouldBlock => {
                let deadline = *deadline.get_or_insert_with(|| Instant::now() + timeout);
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    return Err(io::Error::new(
                        ErrorKind::TimedOut,
                        "socket write timed out",
                    ));
                }
                let mut poll_fd = libc::pollfd {
                    fd: stream.as_raw_fd(),
                    events: libc::POLLOUT,
                    revents: 0,
                };
                let ready = unsafe { libc::poll(&mut poll_fd, 1, duration_to_poll_ms(remaining)) };
                if ready == 0 {
                    return Err(io::Error::new(
                        ErrorKind::TimedOut,
                        "socket write timed out",
                    ));
                }
                if ready < 0 {
                    let poll_error = io::Error::last_os_error();
                    if poll_error.kind() == ErrorKind::Interrupted {
                        continue;
                    }
                    return Err(poll_error);
                }
            }
            Err(error) => return Err(error),
        }
    }
}

fn configure_pipe_fd(fd: RawFd) -> io::Result<()> {
    if unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) } == -1 {
        return Err(io::Error::last_os_error());
    }
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags == -1 {
        return Err(io::Error::last_os_error());
    }
    if unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn duration_to_poll_ms(duration: Duration) -> libc::c_int {
    if duration.is_zero() {
        return 0;
    }
    let millis = duration.as_millis();
    if millis == 0 {
        return 1;
    }
    millis.min(libc::c_int::MAX as u128) as libc::c_int
}
