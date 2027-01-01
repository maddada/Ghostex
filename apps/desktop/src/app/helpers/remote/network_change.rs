//! Notices that this computer slept or is on another network, the same way on every system.
//!
//! CDXC:RemoteMachines 2026-12-30 WHY:
//! Only macOS told the app about a wake, and nothing told it about another network, so a link that
//! died with either was found out by ssh's own silence, after 45 s and more. The system's routing
//! answers without sending a packet (`route_reading` in server/src/network_status/probe.rs has the
//! why), and a clock that ran on while this watch stood still says that the computer slept.

use std::{
    net::{IpAddr, UdpSocket},
    time::{Duration, Instant, SystemTime},
};

/// How far the clock may run ahead of the watch before that counts as sleep.
const SLEPT_FROM: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NetworkChange {
    Slept,
    /// The way out leaves from another address, or there is one again.
    AnotherNetwork,
}

/// Looked at every second.
#[derive(Default)]
pub(crate) struct NetworkWatch {
    looked_at: Option<(Instant, SystemTime)>,
    /// The last way out there was. No way out isn't kept: nothing can be reached until the next.
    way_out: Option<IpAddr>,
    had_none: bool,
}

impl NetworkWatch {
    pub(crate) fn look(&mut self, every: Duration) -> Option<NetworkChange> {
        self.look_at(every, Instant::now(), SystemTime::now(), way_out())
    }

    fn look_at(
        &mut self,
        every: Duration,
        now: Instant,
        clock: SystemTime,
        way_out: Option<IpAddr>,
    ) -> Option<NetworkChange> {
        // The watch stands still in sleep on macOS and Linux, and runs on on Windows, where the
        // time since the last look says it. A clock that was only set also ends here, which costs
        // one health check per computer.
        let slept = self.looked_at.is_some_and(|(at, clock_at)| {
            let by_clock = clock.duration_since(clock_at).unwrap_or_default();
            by_clock.max(now.saturating_duration_since(at)) > every + SLEPT_FROM
        });
        self.looked_at = Some((now, clock));
        let Some(way_out) = way_out else {
            self.had_none = true;
            return None;
        };
        let moved = self.had_none || self.way_out.is_some_and(|before| before != way_out);
        self.way_out = Some(way_out);
        self.had_none = false;
        if slept {
            Some(NetworkChange::Slept)
        } else {
            moved.then_some(NetworkChange::AnotherNetwork)
        }
    }
}

fn way_out() -> Option<IpAddr> {
    source("0.0.0.0:0", "1.1.1.1:53").or_else(|| source("[::]:0", "[2606:4700:4700::1111]:53"))
}

fn source(bind: &str, remote: &str) -> Option<IpAddr> {
    let socket = UdpSocket::bind(bind).ok()?;
    socket.connect(remote).ok()?;
    socket.local_addr().ok().map(|address| address.ip())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sleep_and_another_network_are_noticed_once() {
        let every = Duration::from_secs(2);
        let (start, clock) = (Instant::now(), SystemTime::now());
        let at = |seconds: u64| start + Duration::from_secs(seconds);
        let says = |seconds: u64| clock + Duration::from_secs(seconds);
        let home = Some(IpAddr::from([192, 168, 1, 4]));
        let cafe = Some(IpAddr::from([10, 0, 0, 7]));
        let mut watch = NetworkWatch::default();
        let mut look = |watch_at, clock_at, way_out| {
            watch.look_at(every, at(watch_at), says(clock_at), way_out)
        };
        assert_eq!(look(0, 0, home), None);
        assert_eq!(look(2, 2, home), None);
        assert_eq!(look(4, 4, cafe), Some(NetworkChange::AnotherNetwork));
        assert_eq!(look(6, 6, None), None);
        // The same network after a break: links may have died in it.
        assert_eq!(look(8, 8, cafe), Some(NetworkChange::AnotherNetwork));
        assert_eq!(look(10, 3610, cafe), Some(NetworkChange::Slept));
        assert_eq!(look(12, 3612, cafe), None);
        // An app that was started before there was a network.
        let mut early = NetworkWatch::default();
        assert_eq!(early.look_at(every, at(0), says(0), None), None);
        assert_eq!(
            early.look_at(every, at(2), says(2), home),
            Some(NetworkChange::AnotherNetwork)
        );
        // Windows: the watch ran on.
        assert_eq!(look(3612, 7212, cafe), Some(NetworkChange::Slept));
    }
}
