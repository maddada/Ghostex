//! The user's own message goes first: while a coordinator works on something the user typed,
//! reports from its threads wait, so the message is read alone, answered, and the reports come
//! after it together.
//!
//! CDXC:Coordinators 2026-12-30 DECISION:
//! User, on the page about coordinators that don't answer: "I like A and B", B being "Your message goes first": while the user's message waits for an answer, reports wait too. Reports that joined such a turn took it over: the coordinator's last words were about them, and the answer was missing or folded away as talk about a report. A thread that needs the user or is blocked still gets through at once (`is_urgent_report`), and nothing waits longer than [`MAX_WAIT_MS`], so a long turn never leaves a thread without its coordinator.
//! SEE-ALSO: server/src/server/coordinator_compaction.rs (holds and releases the reports, as it does while a coordinator compacts), stop_guard.rs (a turn with the user's message never ends without an answer).

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::records::SessionKey;
use super::stall::test_scaled;

/// The longest reports wait for the user's message, however long its turn runs.
const MAX_WAIT_MS: i64 = 5 * 60_000;
/// How long a coordinator may take to start on a message before the reports stop waiting for it.
const START_MS: i64 = 30_000;
/// How long it must be out of work before its turn counts as over: hooks dip between tool calls.
const OVER_MS: i64 = 4_000;

#[derive(Clone, Copy, Debug)]
struct Turn {
    /// When the reports started to wait.
    since: i64,
    /// When the user's newest message went out.
    sent_at: i64,
    worked: bool,
    idle_since: Option<i64>,
}

fn turns() -> &'static Mutex<HashMap<SessionKey, Turn>> {
    static TURNS: OnceLock<Mutex<HashMap<SessionKey, Turn>>> = OnceLock::new();
    TURNS.get_or_init(Mutex::default)
}

/// A message the user typed went to a session.
pub(crate) fn note_sent(key: &SessionKey, now: i64) {
    if let Ok(mut turns) = turns().lock() {
        let turn = turns.entry(key.clone()).or_insert(Turn {
            since: now,
            sent_at: now,
            worked: false,
            idle_since: None,
        });
        turn.sent_at = now;
        turn.worked = false;
        turn.idle_since = None;
    }
}

/// Whether the reports for `key` wait for the user's message. `working`: its agent works now.
pub(crate) fn holds(key: &SessionKey, working: impl FnOnce() -> bool, now: i64) -> bool {
    let Ok(mut turns) = turns().lock() else {
        return false;
    };
    let Some(turn) = turns.get_mut(key) else {
        return false;
    };
    let waits = turn.still_waits(working(), now);
    if !waits {
        turns.remove(key);
    }
    waits
}

impl Turn {
    fn still_waits(&mut self, working: bool, now: i64) -> bool {
        if now - self.since >= test_scaled(MAX_WAIT_MS) {
            return false;
        }
        if working {
            self.worked = true;
            self.idle_since = None;
            return true;
        }
        if !self.worked {
            return now - self.sent_at < test_scaled(START_MS);
        }
        now - *self.idle_since.get_or_insert(now) < test_scaled(OVER_MS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_wait_for_the_users_turn_and_never_longer_than_the_limit() {
        let key: SessionKey = ("user-first".into(), "turn".into());
        assert!(!holds(&key, || true, 0), "nobody wrote");
        note_sent(&key, 0);
        assert!(holds(&key, || false, 2_000), "it has not started yet");
        assert!(holds(&key, || true, 4_000));
        assert!(holds(&key, || false, 6_000), "a dip between two calls");
        assert!(holds(&key, || true, 8_000));
        assert!(holds(&key, || false, 60_000));
        assert!(!holds(&key, || false, 64_000), "its turn is over");
        assert!(!holds(&key, || true, 66_000), "a report's own turn");

        // Messages one after another, in a turn that never ends.
        for minute in 0..5 {
            note_sent(&key, 100_000 + minute * 60_000);
            assert!(holds(&key, || true, 100_000 + minute * 60_000));
        }
        assert!(!holds(&key, || true, 100_000 + 5 * 60_000));

        // An agent that never starts on it.
        note_sent(&key, 1_000_000);
        assert!(!holds(&key, || false, 1_030_000));
    }
}
