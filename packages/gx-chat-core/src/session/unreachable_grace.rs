//! How long the chat waits before it shows that Ghostex's service, or the session's computer, did
//! not answer.
//!
//! CDXC:SessionChat 2026-12-09 DECISION:
//! User, on a red "Couldn't reach m7-arch" card that flashed above the chat box for a few seconds
//! each time Ghostex on that computer restarted: "please stop showing this like this!". Picked on
//! the "Couldn't reach notices" page (Q994 C, "Red, but only if it lasts"): a refusal that only
//! says the service never answered (`unreachable`) stays out of sight until calls have gone
//! unanswered for 20 s in a row with at least 3 failed tries; any answered call ends the run and
//! takes the card away again. Every other refusal shows at once, as before.
//! SEE-ALSO: packages/gx-chat-core/src/session/reads.rs (`is_unreachable`), session/computer.rs
//! (the words), session/document.rs and announcements.rs (the two places that read the gate).

use crate::state::{ChatContext, ChatState};

/// How long calls must go unanswered before the card shows.
pub const GRACE_MS: f64 = 20_000.0;
/// How many unanswered calls the run needs before the card shows.
pub const GRACE_FAILURES: u32 = 3;
/// Fires when the grace may have run out, so the document is assembled again and shows the card.
const TIMER_GRACE: &str = "a:unreachable-grace";

/// One run of calls nobody answered: when it began and how many failed.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct UnreachableRun {
    pub since_ms: f64,
    pub failures: u32,
}

/// Records how a call settled: `answered` ends the run, an unanswered call starts or extends it.
pub fn note(state: &mut ChatState, context: &ChatContext, answered: bool) {
    if answered {
        if state.core.unreachable_run.take().is_some() {
            state.core.timers.cancel(TIMER_GRACE);
            state.core.request_publish();
        }
        return;
    }
    let run = state.core.unreachable_run.get_or_insert(UnreachableRun {
        since_ms: context.now_ms,
        failures: 0,
    });
    run.failures += 1;
    let left = (run.since_ms + GRACE_MS - context.now_ms).max(0.0);
    state
        .core
        .timers
        .arm_once(TIMER_GRACE, context.now_ms, left);
}

/// Whether the refusal on `operation_error` may be shown at `now_ms`.
pub fn shows_operation_error(state: &ChatState, now_ms: f64) -> bool {
    if state.core.operation_error_code.as_deref() != Some("unreachable") {
        return true;
    }
    state
        .core
        .unreachable_run
        .is_some_and(|run| now_ms - run.since_ms >= GRACE_MS && run.failures >= GRACE_FAILURES)
}

/// The refusal the chat shows now, if any.
pub fn visible_operation_error(state: &ChatState, now_ms: f64) -> Option<String> {
    state
        .core
        .operation_error
        .clone()
        .filter(|_| shows_operation_error(state, now_ms))
}
