//! How long a dropped remote computer waits for its next automatic try.
//!
//! CDXC:RemoteMachines 2026-11-10 WHY:
//! The coordinator's brief for dependable device connections: "a gone computer is retried every 15 s for the first minutes". The ladder was 2, 5, 15, 30 s and then 60 s after each failed try, and a try at a computer that does not answer takes 6 to 12 s itself (SSH's 8 s connect limit), so from the fifth try on a computer was only looked for every 66 to 72 s. On 10 Nov a PC that was offline for six minutes was connected again 61 s after it came back, on the first try that found it. A restart, an update or a router that drops out lasts a few minutes, so that is exactly when the long gap costs the most. Now a try starts every 15 s while the computer has been gone for less than ten minutes, and every 60 s after that; both are counted from the start of the try before, so a slow try no longer adds to the gap. A try costs one `ssh` that gives up after 8 s and nothing else: Easy Connect's helper stays up between tries (`easy_connect_forward.rs`) and an automatic try shows no toast.
//! A fault on this computer (the keychain did not open, no token yet) keeps the old ladder: nothing suggests the next seconds fix it, and a keychain read every 15 s could mean a system prompt every 15 s.
//!
//! CDXC:RemoteMachines 2026-12-30 WHY:
//! The first try waited 2 s although most links that end are up again at that try, and a computer that came back was found only at the next try, 15 s to 5 min later. Now the first try is made at once, and between the tries the computer is knocked on (helpers/remote/knock.rs), every second at first, which costs a packet and no ssh. One that is known to answer that gets no other quick tries: an ssh that starts while the way is broken waits longer and longer for its first answer, and would still be waiting when the way is back. So a computer that can be knocked on needs the full tries only as a second way, once a minute and later every five: before, two computers that were off for a week made over 10,000 of them.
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
/// How far apart tries start while the computer has not been gone for long and can't be knocked on.
const QUICK_TRY_EVERY: Duration = Duration::from_secs(15);
/// How long a computer counts as not gone for long.
const QUICK_TRIES_FOR: Duration = Duration::from_secs(10 * 60);
/// How far apart tries start after the first ten minutes.
const SLOW_TRY_EVERY: Duration = Duration::from_secs(60);
/// After an hour unreachable, back off further so a permanently unreachable machine does not
/// spawn SSH every minute forever (GitHub #1565), while still recovering automatically if it
/// comes back later.
const LONG_GONE_AFTER: Duration = Duration::from_secs(60 * 60);
const LONG_GONE_TRY_EVERY: Duration = Duration::from_secs(5 * 60);
/// Whether a computer is knocked on between two tries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Knocks {
    /// It can't be, or it answers that and then not the sign-in.
    No,
    /// It is, but may be one that only ssh itself knows the way to.
    MayAnswer,
    /// It answered before, on the same address.
    Answers,
}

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
/// just failed ran (zero when the link dropped without a try). `knocks` is whether it is also
/// knocked on until then.
pub(crate) fn wait_before_next_try(
    cause: RetryCause,
    tries: usize,
    gone_for: Duration,
    last_try_took: Duration,
    knocks: Knocks,
) -> Duration {
    if cause == RetryCause::LocalFault {
        return LOCAL_FAULT_WAITS[tries.min(LOCAL_FAULT_WAITS.len() - 1)];
    }
    // A try has just failed when it wasn't a link that ended, so the next isn't made at once.
    let first = tries.max(usize::from(!last_try_took.is_zero()));
    if let Some(wait) = FIRST_WAITS.get(first).filter(|_| knocks != Knocks::Answers) {
        return *wait;
    }
    let every = if gone_for < QUICK_TRIES_FOR && knocks == Knocks::No {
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
