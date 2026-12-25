//! The delivery loop every Native host's activity reporter runs.
//!
//! CDXC:SessionStatus 2026-12-24 WHY:
//! User: "dude i can't fro the life of me approve this". Autopilot allowed a thread's approval while gxserver was slow after a restart: the report that stored the card got no answer in time, and the "working again" change arrived while that report waited to be tried again. Each reporter had its own copy of the loop, which took that change out of the channel and then waited for another one, so gxserver never heard the approval was over; and after three tries a report was dropped for good. The card stayed in the Inbox for the rest of the turn and refused every Allow. A change that arrives during the wait is now what the next try sends, and a report is tried until gxserver takes it.
//! SEE-ALSO: server/src/acp/waiting_request.rs (gxserver's own check of a stored card against the host), server/src/acp/host/endpoint.rs (`report_activity_with_error`).

use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::Duration;

/// The waits between tries; the last one repeats until gxserver takes the report.
pub(super) const RETRY_DELAYS: [Duration; 4] = [
    Duration::from_millis(500),
    Duration::from_millis(1_000),
    Duration::from_millis(2_000),
    Duration::from_millis(5_000),
];

/// Reports every change `changes` brings until its sender is gone. `report` reads the host's state
/// as it is when called and says whether gxserver took it; `merge` joins a change that waits to be
/// reported with a newer one.
pub(super) fn deliver_reports<Change>(
    changes: &Receiver<Change>,
    delays: &[Duration],
    merge: impl Fn(Change, Change) -> Change,
    mut report: impl FnMut(&Change) -> bool,
) {
    while let Ok(mut change) = changes.recv() {
        let mut delays = delays.iter().copied();
        let mut delay = Duration::ZERO;
        loop {
            // A burst is one report of the newest state.
            while let Ok(newer) = changes.try_recv() {
                change = merge(change, newer);
            }
            if report(&change) {
                break;
            }
            delay = delays.next().unwrap_or(delay);
            match changes.recv_timeout(delay) {
                Ok(newer) => change = merge(change, newer),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }
}

/// The merge of changes that carry nothing: the report reads the state itself.
pub(super) fn newest(_: (), _: ()) {}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;

    const QUICK: [Duration; 2] = [Duration::from_millis(20), Duration::from_millis(40)];

    #[test]
    fn a_change_during_the_wait_after_a_failed_report_is_reported() {
        let (sender, changes) = mpsc::channel::<()>();
        let (reported, reports) = mpsc::channel();
        let state = std::sync::Arc::new(std::sync::Mutex::new("attention"));
        let read = state.clone();
        std::thread::spawn(move || {
            let mut tries = 0;
            deliver_reports(&changes, &[Duration::from_secs(30)], newest, |()| {
                tries += 1;
                let now = *read.lock().unwrap();
                reported.send(now).unwrap();
                tries > 1
            });
        });
        sender.send(()).unwrap();
        assert_eq!(reports.recv().unwrap(), "attention");
        // The approval is answered while the failed report waits to be tried again.
        *state.lock().unwrap() = "working";
        sender.send(()).unwrap();
        assert_eq!(
            reports.recv_timeout(Duration::from_secs(5)),
            Ok("working"),
            "the change was swallowed"
        );
    }

    #[test]
    fn a_report_is_tried_until_it_is_taken() {
        let (sender, changes) = mpsc::channel::<()>();
        sender.send(()).unwrap();
        drop(sender);
        // Nothing more arrives, so the loop ends by itself once the report is taken.
        let mut tries = 0;
        deliver_reports(&changes, &QUICK, newest, |()| {
            tries += 1;
            true
        });
        assert_eq!(tries, 1);

        let (sender, changes) = mpsc::channel::<()>();
        let (taken, done) = mpsc::channel();
        std::thread::spawn(move || {
            let mut tries = 0;
            deliver_reports(&changes, &QUICK, newest, |()| {
                tries += 1;
                if tries == 7 {
                    taken.send(tries).unwrap();
                }
                tries >= 7
            });
        });
        sender.send(()).unwrap();
        assert_eq!(done.recv_timeout(Duration::from_secs(10)), Ok(7));
    }

    #[test]
    fn a_failure_reason_survives_a_newer_change_without_one() {
        let (sender, changes) = mpsc::channel::<Option<String>>();
        let (reported, reports) = mpsc::channel();
        std::thread::spawn(move || {
            let mut tries = 0;
            deliver_reports(
                &changes,
                &[Duration::from_secs(30)],
                |waiting, newer| newer.or(waiting),
                |reason| {
                    tries += 1;
                    reported.send(reason.clone()).unwrap();
                    tries > 1
                },
            );
        });
        sender.send(Some("rate_limit".to_string())).unwrap();
        assert_eq!(reports.recv().unwrap().as_deref(), Some("rate_limit"));
        sender.send(None).unwrap();
        assert_eq!(
            reports.recv_timeout(Duration::from_secs(5)).unwrap(),
            Some("rate_limit".to_string())
        );
    }
}
