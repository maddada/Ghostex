//! How long a dropped remote computer waits for its next automatic try.
//!
//! CDXC:RemoteMachines 2026-11-10 WHY:
//! The coordinator's brief for dependable device connections: "a gone computer is retried every 15 s for the first minutes". The ladder was 2, 5, 15, 30 s and then 60 s after each failed try, and a try at a computer that does not answer takes 6 to 12 s itself (SSH's 8 s connect limit), so from the fifth try on a computer was only looked for every 66 to 72 s. On 10 Nov a PC that was offline for six minutes was connected again 61 s after it came back, on the first try that found it. A restart, an update or a router that drops out lasts a few minutes, so that is exactly when the long gap costs the most. Now a try starts every 15 s while the computer has been gone for less than ten minutes, and every 60 s after that; both are counted from the start of the try before, so a slow try no longer adds to the gap. A try costs one `ssh` that gives up after 8 s and nothing else: Easy Connect's helper stays up between tries (`easy_connect_forward.rs`) and an automatic try shows no toast.
//! A fault on this computer (the keychain did not open, no token yet) keeps the old ladder: nothing suggests the next seconds fix it, and a keychain read every 15 s could mean a system prompt every 15 s.
//!
//! CDXC:RemoteMachines 2026-12-30 WHY:
//! The first try waited 2 s although most links that end are up again at that try, and a computer that came back was found only at the next try, 15 s to 5 min later. Now the first try is made at once, and between the tries the computer is knocked on (helpers/remote/knock.rs), every second at first, which costs a packet and no ssh. One that is known to answer that gets no other quick tries: an ssh that starts while the way is broken waits longer and longer for its first answer, and would still be waiting when the way is back. The full tries go on beside the knocks, as often as before: a name that only the user's ssh config knows, a jump host or a very slow link never answers a knock.
//!
//! No app imports: the lab's ladder harness compiles this file as it is.
//! SEE-ALSO: apps/desktop/src/app/remote_conn/reconnect_ladder.rs (the bookkeeping and the timer).

use std::time::Duration;

/// The waits before the first tries after a drop: a link that only blinked is back at once.
const FIRST_WAITS: [Duration; 3] = [
    Duration::ZERO,
    Duration::from_secs(1),
    Duration::from_secs(3),
];
/// How far apart tries start while the computer has not been gone for long.
const QUICK_TRY_EVERY: Duration = Duration::from_secs(15);
/// How long a computer counts as not gone for long.
pub(crate) const QUICK_TRIES_FOR: Duration = Duration::from_secs(10 * 60);
/// How far apart tries start after the first ten minutes.
const SLOW_TRY_EVERY: Duration = Duration::from_secs(60);
/// After an hour unreachable, back off further so a permanently unreachable machine does not
/// spawn SSH every minute forever (GitHub #1565), while still recovering automatically if it
/// comes back later.
const LONG_GONE_AFTER: Duration = Duration::from_secs(60 * 60);
const LONG_GONE_TRY_EVERY: Duration = Duration::from_secs(5 * 60);
/// How often a computer that is being waited for is knocked on: while it hasn't been gone for long,
/// in its first hour, and after that.
const KNOCK_EVERY: [Duration; 3] = [
    Duration::from_secs(1),
    Duration::from_secs(5),
    Duration::from_secs(30),
];
/// The shortest pause between two tries, however long the one before took.
const SHORTEST_WAIT: Duration = Duration::from_secs(2);
/// The ladder a fault on this computer is retried on; the last step repeats.
const LOCAL_FAULT_WAITS: [Duration; 5] = [
    Duration::from_secs(2),
    Duration::from_secs(5),
    Duration::from_secs(15),
    Duration::from_secs(30),
    Duration::from_secs(60),
];

/// Why the last try failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RetryCause {
    /// The computer, or the way to it, did not answer.
    ComputerGone,
    /// Something this computer needs for the try was missing (the keychain, a token).
    LocalFault,
}

/// The wait before the next automatic try. `tries` counts the automatic tries since the computer
/// was lost, `gone_for` is how long ago that was, and `last_try_took` is how long the try that
/// just failed ran (zero when the link dropped without a try). `answers_knocks` is whether it is
/// also knocked on until then, and answered that before on the same address.
pub(crate) fn wait_before_next_try(
    cause: RetryCause,
    tries: usize,
    gone_for: Duration,
    last_try_took: Duration,
    answers_knocks: bool,
) -> Duration {
    if cause == RetryCause::LocalFault {
        return LOCAL_FAULT_WAITS[tries.min(LOCAL_FAULT_WAITS.len() - 1)];
    }
    // A try has just failed when it wasn't a link that ended, so the next isn't made at once.
    let first = tries.max(usize::from(!last_try_took.is_zero()));
    if let Some(wait) = FIRST_WAITS.get(first).filter(|_| !answers_knocks) {
        return *wait;
    }
    let every = if gone_for < QUICK_TRIES_FOR {
        QUICK_TRY_EVERY
    } else if gone_for < LONG_GONE_AFTER {
        SLOW_TRY_EVERY
    } else {
        LONG_GONE_TRY_EVERY
    };
    every.saturating_sub(last_try_took).max(SHORTEST_WAIT)
}

/// The wait before the next knock on a computer that has been gone for `gone_for`.
pub(crate) fn wait_before_next_knock(gone_for: Duration) -> Duration {
    KNOCK_EVERY[if gone_for < QUICK_TRIES_FOR {
        0
    } else if gone_for < LONG_GONE_AFTER {
        1
    } else {
        2
    }]
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINUTE: Duration = Duration::from_secs(60);

    fn wait(tries: usize, gone_for: Duration, took: u64, answers_knocks: bool) -> u64 {
        let took = Duration::from_secs(took);
        wait_before_next_try(
            RetryCause::ComputerGone,
            tries,
            gone_for,
            took,
            answers_knocks,
        )
        .as_secs()
    }

    #[test]
    fn a_link_that_only_blinked_is_tried_at_once() {
        let waits: Vec<u64> = (0..3)
            .map(|tries| wait(tries, Duration::ZERO, 0, false))
            .collect();
        assert_eq!(waits, [0, 1, 3]);
        // A try that just failed isn't made again at once.
        assert_eq!(wait(0, Duration::ZERO, 1, false), 1);
    }

    #[test]
    fn after_the_first_tries_knocking_makes_no_full_try_later() {
        for answers_knocks in [false, true] {
            assert_eq!(wait(3, MINUTE, 0, answers_knocks), 15);
            assert_eq!(wait(9, 9 * MINUTE, 8, answers_knocks), 7);
            assert_eq!(wait(50, 11 * MINUTE, 8, answers_knocks), 52);
            assert_eq!(wait(99, 61 * MINUTE, 8, answers_knocks), 292);
            assert_eq!(wait(9, MINUTE, 30, answers_knocks), 2);
        }
        // One that is known to answer a knock is knocked on first.
        assert_eq!(wait(0, Duration::ZERO, 0, true), 15);
    }

    #[test]
    fn a_fault_on_this_computer_keeps_its_own_waits() {
        let waits: Vec<Duration> = (0..9)
            .map(|tries| wait_before_next_try(RetryCause::LocalFault, tries, MINUTE, MINUTE, false))
            .collect();
        assert_eq!(waits[..LOCAL_FAULT_WAITS.len()], LOCAL_FAULT_WAITS);
        assert_eq!(waits.last(), LOCAL_FAULT_WAITS.last());
    }

    #[test]
    fn a_computer_is_knocked_on_less_often_the_longer_it_is_gone() {
        let every = [MINUTE, 11 * MINUTE, 61 * MINUTE].map(wait_before_next_knock);
        assert_eq!(every, KNOCK_EVERY);
    }
}
