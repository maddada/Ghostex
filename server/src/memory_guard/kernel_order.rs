//! Which programs Linux ends first once memory is gone, and how an agent that was ended that way
//! is recognized.
//!
//! CDXC:MemoryGuard 2026-12-28 DECISION:
//! User, on the page "How t3code handles connectors and memory" (Q3445, "Should Linux end an agent before your desktop?"): build it, and "The chat would then also say that it ran out of memory." The guard's own steps stay first; this is for memory that runs out faster than its ten seconds.
//!
//! CDXC:MemoryGuard 2026-12-28 WHY:
//! The kernel ends the process with the highest `oom_score`: its share of the memory plus `oom_score_adj`. A desktop started by systemd runs its window manager, bar and browser at 200 to 300 (measured on Omarchy: Hyprland 300) while agents were at 0 to 200, so the desktop went first, and with it everything the user had open. 400 puts every agent before the desktop and after work that asked to go first (builds under tooling/agent-run.sh: 500). Children inherit it, so an agent's build or test run stands there too, and among them the biggest goes first. Only the agent gets it, never the zmx daemon or the chat's host, which are small and carry the chat. A process may always raise its own value; it is never lowered here, so an agent inside such a build keeps 500.
//! SEE-ALSO: server/src/acp/child_lifetime.rs (Native agents), server/src/zmx/scripts.rs (agents in a terminal), server/src/acp/out_of_memory.rs (the report of a killed Native agent).

/// The `oom_score_adj` every agent runs at.
pub(crate) const AGENT_SCORE_ADJUSTMENT: i32 = 400;

/// Raises the calling process to [`AGENT_SCORE_ADJUSTMENT`]. For `pre_exec`: only
/// async-signal-safe calls, and a failure is not one of the start.
#[cfg(target_os = "linux")]
pub(crate) fn raise_this_process() {
    const FILE: &std::ffi::CStr = c"/proc/self/oom_score_adj";
    const WANTED: &[u8] = b"400";
    // SAFETY: open, read, write and close on a buffer and a path that live for the whole call.
    unsafe {
        let mut text = [0u8; 8];
        let file = libc::open(FILE.as_ptr(), libc::O_RDWR | libc::O_CLOEXEC);
        if file < 0 {
            return;
        }
        let read = libc::read(file, text.as_mut_ptr().cast(), text.len());
        if read > 0 && adjustment(&text[..read as usize]).is_some_and(|now| now < 400) {
            libc::lseek(file, 0, libc::SEEK_SET);
            libc::write(file, WANTED.as_ptr().cast(), WANTED.len());
        }
        libc::close(file);
    }
}

/// The number in an `oom_score_adj` file, without allocating.
#[cfg(target_os = "linux")]
fn adjustment(text: &[u8]) -> Option<i32> {
    std::str::from_utf8(text).ok()?.trim().parse().ok()
}

/// The same for a session's shell, run right before its agent's command line. Written for bash,
/// zsh and dash; empty where the kernel has no such order.
#[cfg(not(windows))]
pub(crate) fn raise_shell_line() -> String {
    if !cfg!(target_os = "linux") {
        return String::new();
    }
    format!(
        "{{ read -r gx_oom </proc/self/oom_score_adj && [ \"$gx_oom\" -lt {AGENT_SCORE_ADJUSTMENT} ] && printf {AGENT_SCORE_ADJUSTMENT} >/proc/self/oom_score_adj; }} 2>/dev/null; unset gx_oom\n"
    )
}

/// How many processes the kernel has ended for memory since the computer started.
#[cfg(target_os = "linux")]
pub(crate) fn kernel_kills() -> Option<u64> {
    std::fs::read_to_string("/proc/vmstat")
        .ok()?
        .lines()
        .find_map(|line| line.strip_prefix("oom_kill "))?
        .trim()
        .parse()
        .ok()
}
