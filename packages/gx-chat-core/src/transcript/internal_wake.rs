//! Which user-role prompts in a coordinator's chat Ghostex wrote itself (thread reports, notes,
//! pipeline checks and the fixed `Ghostex: …` notices gxserver types in), as opposed to words the
//! user typed.

/// Starts of prompts that only Ghostex writes into a coordinator's chat.
const INTERNAL_PREFIXES: &[&str] = &[
    "Ghostex thread report:",
    "Ghostex thread note:",
    "Ghostex active pipeline check:",
    "<ghostex-system>",
    "Ghostex: [Autopilot] ",
    "Ghostex: [Skip permissions] ",
    "Ghostex: your instructions were updated from Coordinator ",
    "Ghostex: this computer was offline from ",
    "Ghostex: no new output from you for ",
    "Ghostex: your background job looks finished",
    "Ghostex: your last turn stopped before your task was done",
    "Ghostex: this computer was running out of memory, so Ghostex stopped ",
    "Ghostex: you were restarted because your own process used ",
    "Ghostex: this session was stopped because the computer was running out of memory",
];

/// Words in the usage-limit resume notices (`Ghostex: your thread "…" resumed after…`,
/// `Ghostex: 3 of your threads resumed after…`), whose start carries a thread's name or a count.
const USAGE_LIMIT_RESUME: &str = "resumed after the usage-limit reset";

/// Whether `text`, a user-role prompt, is one Ghostex wrote into a coordinator's chat.
///
/// CDXC:Coordinators 2026-12-19 WHY: a bare `Ghostex: ` prefix also matched a message the user typed ("Ghostex: please stop the workers"), which Quiet View then folded and the turn end marked seen. Only the exact notices gxserver writes count, so the list must grow with a new coordinator notice.
/// SEE-ALSO: `server/src/coordinators/quiet_turn_end.rs` (`is_internal_coordinator_wake_text`), the notices in `server/src/coordinators/versions.rs`, `stall.rs`, `idle_wait.rs`, `server/src/memory_guard/words.rs` and `server/src/server/coordinator_runtime.rs`.
pub fn is_internal_coordinator_wake_text(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return false;
    }
    INTERNAL_PREFIXES
        .iter()
        .any(|prefix| trimmed.starts_with(prefix))
        || (trimmed.starts_with("Ghostex: ")
            && trimmed
                .lines()
                .next()
                .is_some_and(|line| line.contains(USAGE_LIMIT_RESUME)))
}
