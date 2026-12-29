//! Tells gxserver that Linux ended this chat's agent because the computer ran out of memory, so
//! the chat says so instead of just going quiet.
//!
//! The kernel does not name the reason to the parent: an agent it ended looks like any process
//! ended with SIGKILL. It does count what it ended for memory (`oom_kill` in `/proc/vmstat`), so
//! the driver's loop keeps the latest count ([`look`]) and an agent that died by SIGKILL while the
//! count went up was ended for memory.
//! SEE-ALSO: server/src/memory_guard/kernel_order.rs (the CDXC:MemoryGuard decision),
//! server/src/server/memory_guard_runtime.rs (`agent_ended_by_kernel`: the card, the notification
//! and what the agent is told).

use std::process::Child;

use super::host::GxserverEndpoint;

/// What the chat's agent does after it was ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Next {
    /// The host started it again on the same conversation.
    StartedAgain,
    /// The host stops too; the next message starts both.
    WaitsForMessage,
}

/// Seen just before the agent is started again or given up: whether the kernel ended it, and
/// whether it was in the middle of a turn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Ending {
    by_kernel: bool,
    #[cfg(target_os = "linux")]
    was_working: bool,
}

/// How long after a kill was counted an agent may still be the one it was for. The kernel counts
/// first and takes the agent's memory back, and only then its output ends.
#[cfg(target_os = "linux")]
const KILL_SETTLES: std::time::Duration = std::time::Duration::from_secs(5);

/// The kernel's count, as the driver's loop saw it (one agent per host process).
#[cfg(target_os = "linux")]
struct Kills {
    /// What an agent that ended is compared with.
    before: u64,
    latest: Option<(u64, std::time::Instant)>,
}

#[cfg(target_os = "linux")]
impl Kills {
    const fn new() -> Self {
        Self {
            before: u64::MAX,
            latest: None,
        }
    }

    fn look(&mut self, count: u64, now: std::time::Instant) {
        match self.latest {
            None => self.before = count,
            Some((latest, since)) if now.duration_since(since) >= KILL_SETTLES => {
                self.before = latest;
            }
            Some(_) => {}
        }
        if self.latest.is_none_or(|(latest, _)| latest != count) {
            self.latest = Some((count, now));
        }
    }

    fn rose(&self, count: u64) -> bool {
        count > self.before
    }
}

#[cfg(target_os = "linux")]
mod seen {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Mutex, MutexGuard};

    static KILLS: Mutex<super::Kills> = Mutex::new(super::Kills::new());
    /// The agent's turn was running when its output ended.
    static WORKING: AtomicBool = AtomicBool::new(false);

    fn kills() -> MutexGuard<'static, super::Kills> {
        KILLS.lock().unwrap_or_else(|error| error.into_inner())
    }

    pub(super) fn look() {
        if let Some(count) = crate::memory_guard::kernel_kills() {
            kills().look(count, std::time::Instant::now());
        }
    }

    pub(super) fn rose() -> bool {
        crate::memory_guard::kernel_kills().is_some_and(|count| kills().rose(count))
    }

    pub(super) fn note_working(working: bool) {
        WORKING.store(working, Ordering::Release);
    }

    pub(super) fn was_working() -> bool {
        WORKING.load(Ordering::Acquire)
    }
}

/// Every pass of a driver's loop while its agent runs.
pub(super) fn look() {
    #[cfg(target_os = "linux")]
    seen::look();
}

/// The agent's output just ended, `working` before the driver marks the turn as over.
pub(super) fn agent_output_ended(working: bool) {
    #[cfg(target_os = "linux")]
    seen::note_working(working);
    #[cfg(not(target_os = "linux"))]
    let _ = working;
}

/// How the agent `child`, whose output ended, went. Waits a moment for its exit status.
pub(super) fn ending(child: &mut Child) -> Ending {
    #[cfg(target_os = "linux")]
    {
        if !seen::rose() {
            return Ending::default();
        }
        for _ in 0..20 {
            match child.try_wait() {
                Ok(Some(status)) => {
                    return Ending::told(killed(status));
                }
                Ok(None) => std::thread::sleep(std::time::Duration::from_millis(25)),
                Err(_) => break,
            }
        }
        Ending::default()
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = child;
        Ending::default()
    }
}

/// SIGKILL, or what a launcher around the agent (Claude Swap, a shell) returns for it.
#[cfg(target_os = "linux")]
fn killed(status: std::process::ExitStatus) -> bool {
    use std::os::unix::process::ExitStatusExt;
    status.signal() == Some(libc::SIGKILL) || status.code() == Some(128 + libc::SIGKILL)
}

impl Ending {
    /// For an agent another program owns and watches (acp/codex_share/), as that one told it.
    pub(super) fn told(by_kernel: bool) -> Self {
        // Now, because the agent started next has a turn of its own.
        Self {
            by_kernel,
            #[cfg(target_os = "linux")]
            was_working: seen::was_working(),
        }
    }

    pub(super) fn was_by_kernel(self) -> bool {
        self.by_kernel
    }

    /// Reports it once it is known what the agent does next; nothing for any other ending. A
    /// gxserver older than this action answers 400, and the chat says what it said before.
    pub(super) fn report(self, endpoint: Option<&GxserverEndpoint>, family: &str, next: Next) {
        #[cfg(target_os = "linux")]
        if let Some(endpoint) = endpoint.filter(|_| self.by_kernel) {
            endpoint.report_out_of_memory(family, self.was_working, next == Next::StartedAgain);
        }
        #[cfg(not(target_os = "linux"))]
        let _ = (self, endpoint, family, next, GxserverEndpoint::post_json);
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn a_kill_seen_just_before_the_agent_ends_is_still_its_own() {
        let start = Instant::now();
        let after = |seconds: u64| start + Duration::from_secs(seconds);
        let mut kills = Kills::new();
        assert!(!kills.rose(7), "nobody looked yet");
        kills.look(7, start);
        assert!(!kills.rose(7));
        assert!(kills.rose(8));
        // The loop looks between the kill and the end of the agent's output.
        kills.look(8, after(60));
        assert!(kills.rose(8));
        // It was another program's: this agent lives on.
        kills.look(8, after(70));
        assert!(!kills.rose(8));
        kills.look(9, after(80));
        kills.look(10, after(81));
        assert!(kills.rose(10));
        kills.look(10, after(90));
        assert!(!kills.rose(10));
    }
}
