//! What one caller may do in a while: buckets in memory, by address. A bucket holds `burst` and gets
//! `per_hour` back in an hour.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv6Addr};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

/// Addresses remembered at once; a new one takes the place of the one quiet the longest.
const MAX_KEYS: usize = 50_000;

#[derive(Clone, Copy)]
pub struct Rate {
    pub burst: f64,
    pub per_hour: f64,
}

pub struct Limiter {
    rate: Rate,
    buckets: Mutex<HashMap<IpAddr, (f64, Instant)>>,
}

impl Limiter {
    pub fn new(rate: Rate) -> Self {
        Limiter {
            rate,
            buckets: Mutex::default(),
        }
    }

    /// Takes `cost`, or nothing and says how many seconds until it is there.
    pub fn take(&self, who: IpAddr, cost: f64, now: Instant) -> Result<(), u64> {
        let mut buckets = self.buckets.lock().unwrap_or_else(PoisonError::into_inner);
        if !buckets.contains_key(&who) && buckets.len() >= MAX_KEYS {
            let quiet = buckets
                .iter()
                .min_by_key(|(_, (_, at))| *at)
                .map(|(who, _)| *who);
            if let Some(quiet) = quiet {
                buckets.remove(&quiet);
            }
        }
        let (left, at) = buckets.entry(who).or_insert((self.rate.burst, now));
        let hours = now.saturating_duration_since(*at).as_secs_f64() / 3600.0;
        *left = (*left + hours * self.rate.per_hour).min(self.rate.burst);
        *at = now.max(*at);
        if *left >= cost {
            *left -= cost;
            return Ok(());
        }
        Err(((cost - *left) / self.rate.per_hour * 3600.0)
            .ceil()
            .max(1.0) as u64)
    }

    /// Forgets the full ones.
    pub fn prune(&self, now: Instant) {
        let rate = self.rate;
        let mut buckets = self.buckets.lock().unwrap_or_else(PoisonError::into_inner);
        buckets.retain(|_, (left, at)| {
            let hours = now.saturating_duration_since(*at).as_secs_f64() / 3600.0;
            *left + hours * rate.per_hour < rate.burst
        });
    }
}

/// A limit for one caller and a wider one for the network around it.
pub struct Both {
    pub caller: Limiter,
    pub network: Limiter,
}

impl Both {
    /// `wider`: how many callers' worth one network gets.
    pub fn new(rate: Rate, wider: f64) -> Self {
        Both {
            caller: Limiter::new(rate),
            network: Limiter::new(Rate {
                burst: rate.burst * wider,
                per_hour: rate.per_hour * wider,
            }),
        }
    }

    pub fn take(&self, who: IpAddr, cost: f64, now: Instant) -> Result<(), u64> {
        self.caller.take(who, cost, now)?;
        self.network.take(network(who), cost, now)
    }

    pub fn prune(&self, now: Instant) {
        self.caller.prune(now);
        self.network.prune(now);
    }
}

/// Answers in memory at once, each up to 1 MiB: `all` together, `each` for one network. A place is free again
/// when its [`Place`] is dropped.
#[derive(Clone)]
pub struct Places {
    all: usize,
    each: usize,
    taken: Arc<Mutex<HashMap<IpAddr, usize>>>,
}

pub struct Place {
    who: IpAddr,
    places: Places,
}

impl Places {
    pub fn new(all: usize, each: usize) -> Self {
        Places {
            all,
            each,
            taken: Arc::default(),
        }
    }

    pub fn take(&self, who: IpAddr) -> Option<Place> {
        let who = network(who);
        let mut taken = self.taken.lock().unwrap_or_else(PoisonError::into_inner);
        let mine = taken.get(&who).copied().unwrap_or_default();
        if mine >= self.each || taken.values().sum::<usize>() >= self.all {
            return None;
        }
        taken.insert(who, mine + 1);
        Some(Place {
            who,
            places: self.clone(),
        })
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let mut taken = (self.places.taken.lock()).unwrap_or_else(PoisonError::into_inner);
        if let Some(mine) = taken.get_mut(&self.who) {
            *mine -= 1;
            if *mine == 0 {
                taken.remove(&self.who);
            }
        }
    }
}

/// Whoever has one IPv6 address has the whole /64, so that counts as one caller.
pub fn caller(address: IpAddr) -> IpAddr {
    first_segments(address, 4)
}

/// The /48 around a caller: one customer often has all of it, which is 65,536 callers.
pub fn network(address: IpAddr) -> IpAddr {
    first_segments(address, 3)
}

fn first_segments(address: IpAddr, count: usize) -> IpAddr {
    match address {
        IpAddr::V4(_) => address,
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or_else(
            || {
                let mut segments = v6.segments();
                segments[count..].fill(0);
                IpAddr::V6(Ipv6Addr::from(segments))
            },
            IpAddr::V4,
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn a_bucket_empties_and_fills_again() {
        let limiter = Limiter::new(Rate {
            burst: 2.0,
            per_hour: 60.0,
        });
        let (now, who) = (Instant::now(), "192.0.2.1".parse().unwrap());
        assert!(limiter.take(who, 2.0, now).is_ok());
        assert_eq!(limiter.take(who, 1.0, now), Err(60));
        assert!(limiter.take("192.0.2.2".parse().unwrap(), 1.0, now).is_ok());
        assert!(limiter
            .take(who, 1.0, now + Duration::from_secs(61))
            .is_ok());
        limiter.prune(now + Duration::from_secs(3600));
        assert!(limiter.buckets.lock().unwrap().is_empty());
    }

    #[test]
    fn one_caller_can_not_take_every_place() {
        let places = Places::new(3, 2);
        let who = |n: u8| IpAddr::from([192, 0, 2, n]);
        let first = places.take(who(1));
        let second = places.take(who(1));
        assert!(first.is_some() && second.is_some() && places.take(who(1)).is_none());
        let other = places.take(who(2));
        assert!(other.is_some() && places.take(who(3)).is_none());
        drop(first);
        assert!(places.take(who(3)).is_some());
        drop((second, other));
        assert!(places.taken.lock().unwrap().is_empty());
    }

    #[test]
    fn a_whole_ipv6_network_is_one_caller() {
        let of = |text: &str| caller(text.parse().unwrap());
        assert_eq!(of("2001:db8:1:2:3::4"), of("2001:db8:1:2:ffff::9"));
        assert_ne!(of("2001:db8:1:2::1"), of("2001:db8:1:3::1"));
        assert_eq!(of("::ffff:192.0.2.1"), of("192.0.2.1"));
        let around = |text: &str| network(text.parse().unwrap());
        assert_eq!(around("2001:db8:1:2::1"), around("2001:db8:1:3::1"));
        assert_ne!(around("2001:db8:1:2::1"), around("2001:db8:2:2::1"));
        assert_eq!(around("192.0.2.1"), of("192.0.2.1"));
    }
}
