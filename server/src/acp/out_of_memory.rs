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
}

#[cfg(target_os = "linux")]
mod seen {
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

    /// The kernel's count when the driver's loop last looked (one agent per host process).
    static COUNT: AtomicU64 = AtomicU64::new(u64::MAX);
    /// The agent's turn was running when its output ended.
    static WORKING: AtomicBool = AtomicBool::new(false);

    pub(super) fn look() {
        if let Some(count) = crate::memory_guard::kernel_kills() {
            COUNT.store(count, Ordering::Release);
        }
    }

    pub(super) fn rose() -> bool {
        crate::memory_guard::kernel_kills()
            .is_some_and(|count| count > COUNT.load(Ordering::Acquire))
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
                    return Ending {
                        by_kernel: killed(status),
                    }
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
        Self { by_kernel }
    }

    pub(super) fn was_by_kernel(self) -> bool {
        self.by_kernel
    }

    /// Reports it once it is known what the agent does next; nothing for any other ending. A
    /// gxserver older than this action answers 400, and the chat says what it said before.
    pub(super) fn report(self, endpoint: Option<&GxserverEndpoint>, family: &str, next: Next) {
        #[cfg(target_os = "linux")]
        if let Some(endpoint) = endpoint.filter(|_| self.by_kernel) {
            endpoint.report_out_of_memory(family, seen::was_working(), next == Next::StartedAgain);
        }
        #[cfg(not(target_os = "linux"))]
        let _ = (self, endpoint, family, next, GxserverEndpoint::post_json);
    }
}
