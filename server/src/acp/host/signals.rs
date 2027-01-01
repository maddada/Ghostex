//! Ending on a signal: every wait in the host wakes when it is asked to stop.

use super::*;

#[cfg(unix)]
static SIGNAL_TERMINATE: AtomicBool = AtomicBool::new(false);

/// Write end of the async-signal-safe self-pipe read by `acp-host-signal-watcher`.
#[cfg(unix)]
static SIGNAL_WAKE_WRITE_FD: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);

/// Broadcast channel woken by `acp-host-signal-watcher` on SIGTERM/SIGHUP/SIGINT and by
/// `TerminationSignalGuard::drop` on clean exit.
#[cfg(unix)]
static SIGNAL_WAIT_LOCK: std::sync::LazyLock<(Mutex<u64>, std::sync::Condvar)> =
    std::sync::LazyLock::new(|| (Mutex::new(0), std::sync::Condvar::new()));

#[cfg(unix)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SignalWatcherMode {
    Unstarted,
    SelfPipe,
    PollingFallback,
}

#[cfg(unix)]
static SIGNAL_WATCHER_MODE: Mutex<SignalWatcherMode> = Mutex::new(SignalWatcherMode::Unstarted);

/// True only while the self-pipe watchdog thread is live and reading `SIGNAL_WAKE_WRITE_FD`.
/// When false, `wait_for_termination` falls back to bounded 40ms waits instead of an unbounded
/// condvar wait so termination waiters can never sleep forever.
#[cfg(unix)]
static SIGNAL_SELF_PIPE_READY: AtomicBool = AtomicBool::new(false);

#[cfg(unix)]
pub(in crate::acp) fn notify_termination_waiters() {
    let (lock, cv) = &*SIGNAL_WAIT_LOCK;
    let mut seq = lock.lock().unwrap_or_else(|p| p.into_inner());
    *seq = seq.wrapping_add(1);
    cv.notify_all();
}

/// Whether this host was told to end. Native Windows sends no such signal: there the host is ended
/// at once.
pub(super) fn told_to_end() -> bool {
    #[cfg(unix)]
    return SIGNAL_TERMINATE.load(Ordering::Acquire);
    #[cfg(not(unix))]
    false
}

/// Blocks until either a termination signal arrives (`true`) or `shutting_down` becomes true
/// (`false`). Uses zero-polling condvar waits while the self-pipe watchdog is live, and fails
/// closed to a 40ms timed wait if the self-pipe is unavailable.
#[cfg(unix)]
pub(in crate::acp) fn wait_for_termination(shutting_down: &AtomicBool) -> bool {
    let (lock, cv) = &*SIGNAL_WAIT_LOCK;
    let mut guard = lock.lock().unwrap_or_else(|p| p.into_inner());
    loop {
        if SIGNAL_TERMINATE.load(Ordering::Acquire) {
            return true;
        }
        if shutting_down.load(Ordering::Acquire) {
            return false;
        }
        if SIGNAL_SELF_PIPE_READY.load(Ordering::Acquire) {
            guard = cv.wait(guard).unwrap_or_else(|p| p.into_inner());
        } else {
            let (next_guard, _) = cv
                .wait_timeout(guard, Duration::from_millis(40))
                .unwrap_or_else(|p| p.into_inner());
            guard = next_guard;
        }
    }
}

#[cfg(unix)]
extern "C" fn handle_termination_signal(_signal: libc::c_int) {
    SIGNAL_TERMINATE.store(true, Ordering::SeqCst);
    let fd = SIGNAL_WAKE_WRITE_FD.load(Ordering::Relaxed);
    if fd >= 0 {
        let byte = 1_u8;
        let _ = unsafe { libc::write(fd, (&byte as *const u8).cast(), 1) };
    }
}

/// Which installed guard the unhandled-termination watchdog belongs to; a dropped guard bumps it.
#[cfg(unix)]
static SIGNAL_GUARD_GENERATION: AtomicU64 = AtomicU64::new(0);

/// How long a termination signal may go unanswered before the host exits on its own. A driver's
/// signal thread acts immediately on the signal wake and spends at most about a second stopping
/// the agent.
#[cfg(unix)]
const UNHANDLED_TERMINATION_EXIT_AFTER: Duration = Duration::from_secs(3);

pub(in crate::acp) struct TerminationSignalGuard {
    #[cfg(unix)]
    installed: bool,
}

impl TerminationSignalGuard {
    pub(in crate::acp) fn install() -> Self {
        #[cfg(unix)]
        {
            if !Self::ensure_signal_watcher() {
                eprintln!(
                    "[Native] Could not start termination watchdog; leaving default signal handlers active."
                );
                return Self { installed: false };
            }
            SIGNAL_GUARD_GENERATION.fetch_add(1, Ordering::AcqRel);
            unsafe {
                SIGNAL_TERMINATE.store(false, Ordering::SeqCst);
                let handler = handle_termination_signal as extern "C" fn(libc::c_int);
                libc::signal(libc::SIGTERM, handler as libc::sighandler_t);
                libc::signal(libc::SIGHUP, handler as libc::sighandler_t);
                libc::signal(libc::SIGINT, handler as libc::sighandler_t);
            }
            Self { installed: true }
        }
        #[cfg(not(unix))]
        {
            Self {}
        }
    }

    #[cfg(unix)]
    fn wait_for_unhandled_termination_or_exit() {
        notify_termination_waiters();
        if !SIGNAL_TERMINATE.load(Ordering::Acquire) {
            return;
        }
        let active_gen = SIGNAL_GUARD_GENERATION.load(Ordering::Acquire);
        let deadline = std::time::Instant::now() + UNHANDLED_TERMINATION_EXIT_AFTER;
        let (lock, cv) = &*SIGNAL_WAIT_LOCK;
        let mut guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        loop {
            if !SIGNAL_TERMINATE.load(Ordering::Acquire)
                || SIGNAL_GUARD_GENERATION.load(Ordering::Acquire) != active_gen
            {
                break;
            }
            let now = std::time::Instant::now();
            if now >= deadline {
                drop(guard);
                // CDXC:AgentProviders 2026-12-28 WHY:
                // `eprintln!` panics when it cannot write, and the terminal is already gone when the chat was closed for a restart. The panic ended this thread before the exit, so the host of an agent that hung while starting stayed for good, held the chat's lock, and the host Retry or Full Reload started in its place left as the duplicate.
                let _ = writeln!(
                    std::io::stderr(),
                    "[Native] Stopping: a termination signal arrived while the agent was still starting."
                );
                crate::acp::child_lifetime::stop_attached_child();
                std::process::exit(143);
            }
            let (next_guard, _) = cv
                .wait_timeout(guard, deadline.saturating_duration_since(now))
                .unwrap_or_else(|p| p.into_inner());
            guard = next_guard;
        }
    }

    #[cfg(unix)]
    fn run_polling_watchdog() -> ! {
        loop {
            if SIGNAL_TERMINATE.load(Ordering::Acquire) {
                Self::wait_for_unhandled_termination_or_exit();
            }
            thread::sleep(Duration::from_millis(50));
        }
    }

    #[cfg(unix)]
    fn open_signal_self_pipe() -> Result<(libc::c_int, libc::c_int), std::io::Error> {
        let mut fds = [-1 as libc::c_int; 2];
        if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
        let read_fd = fds[0];
        let write_fd = fds[1];
        let configure_result: Result<(), std::io::Error> = unsafe {
            if libc::fcntl(read_fd, libc::F_SETFD, libc::FD_CLOEXEC) == -1
                || libc::fcntl(write_fd, libc::F_SETFD, libc::FD_CLOEXEC) == -1
            {
                Err(std::io::Error::last_os_error())
            } else {
                let flags = libc::fcntl(write_fd, libc::F_GETFL);
                if flags < 0 || libc::fcntl(write_fd, libc::F_SETFL, flags | libc::O_NONBLOCK) == -1
                {
                    Err(std::io::Error::last_os_error())
                } else {
                    Ok(())
                }
            }
        };
        if let Err(err) = configure_result {
            unsafe {
                libc::close(read_fd);
                libc::close(write_fd);
            }
            return Err(err);
        }
        Ok((read_fd, write_fd))
    }

    /// CDXC:AgentProviders 2026-11-27 WHY (GitHub #786 follow-up):
    /// Every driver installs this handler before it starts the agent, but only starts the thread
    /// that acts on it once the agent has answered its startup handshake. A host whose agent hung
    /// there (a stuck `claude` on a busy server, an agent that never answers `initialize`) took
    /// SIGTERM, SIGHUP and SIGINT as a flag nobody read and kept running; only SIGKILL ended it.
    /// This watchdog exits the host when a termination request is still unanswered after
    /// `UNHANDLED_TERMINATION_EXIT_AFTER`. The agent it may have started is stopped by the
    /// `acp-child-watch` process (and `PR_SET_PDEATHSIG` on Linux) that already covers a host
    /// that dies hard (child_lifetime.rs).
    ///
    /// Uses an async-signal-safe self-pipe instead of polling `thread::sleep` so idle hosts stay
    /// at zero timer wakeups while still acting immediately when a signal arrives. If creating or
    /// configuring the self-pipe fails (or the reader ever exits unexpectedly), logs a one-time
    /// warning and falls back to the legacy 50ms polling watchdog and 40ms timed waits in
    /// `wait_for_termination`; if thread spawning itself fails, returns `false` so `install()`
    /// leaves `SIG_DFL` intact instead of installing handlers that could hang silently.
    #[cfg(unix)]
    fn ensure_signal_watcher() -> bool {
        let mut mode = SIGNAL_WATCHER_MODE
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        match *mode {
            SignalWatcherMode::SelfPipe if SIGNAL_SELF_PIPE_READY.load(Ordering::Acquire) => {
                return true;
            }
            SignalWatcherMode::PollingFallback => return true,
            _ => {}
        }

        let pipe_err = match Self::open_signal_self_pipe() {
            Ok((read_fd, write_fd)) => {
                SIGNAL_WAKE_WRITE_FD.store(write_fd, Ordering::Release);
                let spawned = thread::Builder::new()
                    .name("acp-host-termination-watchdog".to_string())
                    .spawn(move || {
                        let mut buf = [0_u8; 64];
                        let exit_reason = loop {
                            let n =
                                unsafe { libc::read(read_fd, buf.as_mut_ptr().cast(), buf.len()) };
                            if n < 0 {
                                let err = std::io::Error::last_os_error();
                                if err.kind() == std::io::ErrorKind::Interrupted {
                                    continue;
                                }
                                break format!("read error: {err}");
                            }
                            if n == 0 {
                                break "unexpected EOF".to_string();
                            }
                            Self::wait_for_unhandled_termination_or_exit();
                        };
                        // Self-pipe unexpectedly closed: switch waiters to 40ms bounded waits and
                        // continue on this thread as the 50ms polling watchdog so neither waiters
                        // nor the startup-hang watchdog are ever lost.
                        SIGNAL_SELF_PIPE_READY.store(false, Ordering::Release);
                        SIGNAL_WAKE_WRITE_FD.store(-1, Ordering::Release);
                        {
                            let mut state = SIGNAL_WATCHER_MODE
                                .lock()
                                .unwrap_or_else(|p| p.into_inner());
                            *state = SignalWatcherMode::PollingFallback;
                        }
                        notify_termination_waiters();
                        unsafe {
                            libc::close(read_fd);
                        }
                        eprintln!(
                            "[Native] Termination self-pipe reader ended ({exit_reason}); switching to 50ms polling watchdog."
                        );
                        Self::run_polling_watchdog();
                    });
                if spawned.is_ok() {
                    SIGNAL_SELF_PIPE_READY.store(true, Ordering::Release);
                    *mode = SignalWatcherMode::SelfPipe;
                    return true;
                }
                SIGNAL_WAKE_WRITE_FD.store(-1, Ordering::Release);
                unsafe {
                    libc::close(read_fd);
                    libc::close(write_fd);
                }
                return false;
            }
            Err(err) => err,
        };

        // Self-pipe could not be created (e.g. FD exhaustion); log once and fall back to the
        // legacy 50ms polling watchdog and 40ms timed `wait_for_termination` waits.
        SIGNAL_SELF_PIPE_READY.store(false, Ordering::Release);
        let spawned = thread::Builder::new()
            .name("acp-host-termination-watchdog-poll".to_string())
            .spawn(|| Self::run_polling_watchdog());
        if spawned.is_ok() {
            eprintln!(
                "[Native] Termination self-pipe unavailable ({pipe_err}); falling back to 50ms polling watchdog."
            );
            *mode = SignalWatcherMode::PollingFallback;
            return true;
        }
        false
    }
}

impl Drop for TerminationSignalGuard {
    fn drop(&mut self) {
        #[cfg(unix)]
        {
            if self.installed {
                unsafe {
                    SIGNAL_GUARD_GENERATION.fetch_add(1, Ordering::AcqRel);
                    libc::signal(libc::SIGTERM, libc::SIG_DFL);
                    libc::signal(libc::SIGHUP, libc::SIG_DFL);
                    libc::signal(libc::SIGINT, libc::SIG_DFL);
                    SIGNAL_TERMINATE.store(false, Ordering::SeqCst);
                }
            }
            notify_termination_waiters();
        }
    }
}
