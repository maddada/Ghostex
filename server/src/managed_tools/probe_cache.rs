//! Caches answers read from external CLI programs (version, flags, release) against each
//! executable's on-disk stamp (`modified`, `len`).
//!
//! CDXC:ManagedTools 2026-12-28 WHY:
//! On a heavily loaded machine (observed 2026-12-28 after a restart, W1281), a CLI probe such as
//! `executor --version` can time out or fail once. Remembering that failure against the file's
//! stamp kept it pinned until the next restart (agents had no connectors for ~8 minutes). A good
//! answer is remembered while the file on disk is unchanged (or for an optional TTL); a failed or
//! timed-out answer is never remembered for good — it backs off with a short, growing pause so
//! callers never busy-loop or wait again during the pause, and tries again once the pause passes
//! or the file changes on disk.

use std::borrow::Borrow;
use std::collections::HashMap;
use std::hash::Hash;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime};

/// First retry pause after a failed or timed-out CLI probe.
pub(crate) const INITIAL_RETRY_PAUSE: Duration = Duration::from_secs(2);
/// Longest retry pause after repeated consecutive failures.
pub(crate) const MAX_RETRY_PAUSE: Duration = Duration::from_secs(60);

/// Growing pause after `attempts` consecutive failures (`1 => initial`, doubling up to `max`).
pub(crate) fn backoff_pause(attempts: u32, initial: Duration, max: Duration) -> Duration {
    let shift = attempts.saturating_sub(1).min(16);
    let factor = 1u32 << shift;
    initial.saturating_mul(factor).min(max)
}

/// On-disk identity of an executable so an upgrade or reinstall invalidates cached answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FileStamp {
    pub modified: Option<SystemTime>,
    pub len: u64,
}

impl FileStamp {
    pub(crate) fn of(path: &Path) -> Option<Self> {
        let meta = std::fs::metadata(path).ok()?;
        Some(Self {
            modified: meta.modified().ok(),
            len: meta.len(),
        })
    }
}

/// Outcome of one probe of an external program.
pub(crate) enum ProbeOutcome<T> {
    /// A good answer: remembered while the file stamp matches (and within any configured TTL).
    Good(T),
    /// A failed or timed-out probe: never remembered for good; retries after a short, growing
    /// pause. `Option<T>` is returned to callers during that pause (usually `None`).
    Failed(Option<T>),
}

/// Result of a cached probe lookup, plus when a failed probe may next retry (`None` when good).
#[derive(Clone, Debug)]
pub(crate) struct ProbeRead<T> {
    pub value: Option<T>,
    pub retry_at: Option<Instant>,
}

enum Entry<T> {
    Good {
        stamp: Option<FileStamp>,
        read_at: Instant,
        value: T,
    },
    Failed {
        stamp: Option<FileStamp>,
        attempts: u32,
        retry_at: Instant,
        fallback: Option<T>,
    },
}

struct FlightSlot<T> {
    result: Mutex<Option<Option<ProbeRead<T>>>>,
    ready: Condvar,
}

impl<T: Clone> FlightSlot<T> {
    fn new() -> Self {
        Self {
            result: Mutex::new(None),
            ready: Condvar::new(),
        }
    }

    fn wait(&self) -> Option<ProbeRead<T>> {
        let mut guard = self.result.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            if let Some(done) = guard.as_ref() {
                return done.clone();
            }
            guard = self
                .ready
                .wait(guard)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }
}

struct State<K, T> {
    entries: HashMap<K, Entry<T>>,
    in_flight: HashMap<K, Arc<FlightSlot<T>>>,
}

/// Thread-safe cache for CLI probes with single-flight coalescing and exponential backoff on
/// failures. Never holds its mutex while running the subprocess.
pub(crate) struct ProgramProbeCache<K, T> {
    state: Mutex<State<K, T>>,
    require_stamp: bool,
    good_ttl: Option<Duration>,
    initial_pause: Duration,
    max_pause: Duration,
}

impl<T: Clone> ProgramProbeCache<PathBuf, T> {
    /// File-stamped cache: good answers stay valid until the executable's `modified` time or
    /// `len` changes on disk; failures back off from `INITIAL_RETRY_PAUSE` up to `MAX_RETRY_PAUSE`.
    pub(crate) fn new() -> Self {
        Self::with_options(true, None, INITIAL_RETRY_PAUSE, MAX_RETRY_PAUSE)
    }

    /// Reads the cached answer for `executable` (using its on-disk stamp), or runs `probe` outside
    /// the cache lock.
    pub(crate) fn get_or_probe_file(
        &self,
        executable: &Path,
        probe: impl FnOnce() -> ProbeOutcome<T>,
    ) -> ProbeRead<T> {
        let stamp = FileStamp::of(executable);
        self.get_or_probe_inner(
            executable.to_path_buf(),
            stamp,
            Instant::now,
            Instant::now,
            probe,
        )
    }
}

impl<K, T> ProgramProbeCache<K, T>
where
    K: Eq + Hash + Clone,
    T: Clone,
{
    /// Keyed cache whose good answers stay valid for `good_ttl` and whose failures back off with
    /// the shared short, growing pause instead of waiting out `good_ttl`.
    pub(crate) fn with_good_ttl(good_ttl: Duration) -> Self {
        Self::with_options(false, Some(good_ttl), INITIAL_RETRY_PAUSE, MAX_RETRY_PAUSE)
    }

    fn with_options(
        require_stamp: bool,
        good_ttl: Option<Duration>,
        initial_pause: Duration,
        max_pause: Duration,
    ) -> Self {
        Self {
            state: Mutex::new(State {
                entries: HashMap::new(),
                in_flight: HashMap::new(),
            }),
            require_stamp,
            good_ttl,
            initial_pause,
            max_pause,
        }
    }

    /// Reads the cached answer for `key` (without a file stamp), or runs `probe` outside the lock.
    pub(crate) fn get_or_probe_key(
        &self,
        key: K,
        probe: impl FnOnce() -> ProbeOutcome<T>,
    ) -> ProbeRead<T> {
        self.get_or_probe_inner(key, None, Instant::now, Instant::now, probe)
    }

    /// Returns the last good answer stored for `key` without running any probe.
    pub(crate) fn peek_good<Q>(&self, key: &Q) -> Option<T>
    where
        K: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        match state.entries.get(key) {
            Some(Entry::Good { value, .. }) => Some(value.clone()),
            _ => None,
        }
    }

    /// Drops failed/backed-off entries so an explicit user refresh retries immediately, while
    /// keeping cached good answers intact.
    pub(crate) fn clear_failures(&self) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state
            .entries
            .retain(|_, entry| matches!(entry, Entry::Good { .. }));
    }

    /// Drops one cached entry.
    #[cfg(test)]
    pub(crate) fn forget<Q>(&self, key: &Q)
    where
        K: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.entries.remove(key);
    }

    /// Seeds a good entry directly (tests only).
    #[cfg(test)]
    pub(crate) fn seed_good(&self, key: K, value: T) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.entries.insert(
            key,
            Entry::Good {
                stamp: None,
                read_at: Instant::now(),
                value,
            },
        );
    }

    fn good_is_fresh(
        &self,
        cached_stamp: Option<FileStamp>,
        stamp: Option<FileStamp>,
        read_at: Instant,
        now: Instant,
    ) -> bool {
        let stamp_ok = if self.require_stamp {
            stamp.is_some() && cached_stamp == stamp
        } else {
            cached_stamp == stamp
        };
        if !stamp_ok {
            return false;
        }
        self.good_ttl
            .is_none_or(|ttl| now.saturating_duration_since(read_at) < ttl)
    }

    fn get_or_probe_inner(
        &self,
        key: K,
        stamp: Option<FileStamp>,
        now_before: impl FnOnce() -> Instant,
        now_after: impl FnOnce() -> Instant,
        probe: impl FnOnce() -> ProbeOutcome<T>,
    ) -> ProbeRead<T> {
        let before = now_before();
        let (prev_attempts, slot) = {
            let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            let mut prev_attempts = 0u32;
            match state.entries.get(&key) {
                Some(Entry::Good {
                    stamp: cached_stamp,
                    read_at,
                    value,
                }) if self.good_is_fresh(*cached_stamp, stamp, *read_at, before) => {
                    return ProbeRead {
                        value: Some(value.clone()),
                        retry_at: None,
                    };
                }
                Some(Entry::Failed {
                    stamp: cached_stamp,
                    attempts,
                    retry_at,
                    fallback,
                }) if *cached_stamp == stamp => {
                    if before < *retry_at {
                        return ProbeRead {
                            value: fallback.clone(),
                            retry_at: Some(*retry_at),
                        };
                    }
                    prev_attempts = *attempts;
                }
                _ => {}
            }
            if let Some(existing) = state.in_flight.get(&key).cloned() {
                drop(state);
                return existing.wait().unwrap_or(ProbeRead {
                    value: None,
                    retry_at: None,
                });
            }
            let slot = Arc::new(FlightSlot::new());
            state.in_flight.insert(key.clone(), slot.clone());
            (prev_attempts, slot)
        };

        struct FlightGuard<'a, K: Eq + Hash + Clone, T: Clone> {
            cache: &'a ProgramProbeCache<K, T>,
            key: K,
            slot: Arc<FlightSlot<T>>,
            result: Option<ProbeRead<T>>,
        }

        impl<K: Eq + Hash + Clone, T: Clone> Drop for FlightGuard<'_, K, T> {
            fn drop(&mut self) {
                if let Ok(mut state) = self.cache.state.lock() {
                    if state
                        .in_flight
                        .get(&self.key)
                        .is_some_and(|flight| Arc::ptr_eq(flight, &self.slot))
                    {
                        state.in_flight.remove(&self.key);
                    }
                }
                let mut result = self
                    .slot
                    .result
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                *result = Some(self.result.take());
                self.slot.ready.notify_all();
            }
        }

        let mut guard = FlightGuard {
            cache: self,
            key: key.clone(),
            slot,
            result: None,
        };

        let outcome = probe();
        let finished_at = now_after();

        let read = {
            let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            match outcome {
                ProbeOutcome::Good(value) => {
                    if !self.require_stamp || stamp.is_some() {
                        state.entries.insert(
                            key,
                            Entry::Good {
                                stamp,
                                read_at: finished_at,
                                value: value.clone(),
                            },
                        );
                    }
                    ProbeRead {
                        value: Some(value),
                        retry_at: None,
                    }
                }
                ProbeOutcome::Failed(fallback) => {
                    // Never overwrite a fresh good entry seeded concurrently.
                    if let Some(Entry::Good {
                        stamp: cached_stamp,
                        read_at,
                        value,
                    }) = state.entries.get(&key)
                    {
                        if self.good_is_fresh(*cached_stamp, stamp, *read_at, finished_at) {
                            let read = ProbeRead {
                                value: Some(value.clone()),
                                retry_at: None,
                            };
                            guard.result = Some(read.clone());
                            return read;
                        }
                    }
                    let attempts = prev_attempts.saturating_add(1);
                    let pause = backoff_pause(attempts, self.initial_pause, self.max_pause);
                    let retry_at = finished_at + pause;
                    state.entries.insert(
                        key,
                        Entry::Failed {
                            stamp,
                            attempts,
                            retry_at,
                            fallback: fallback.clone(),
                        },
                    );
                    ProbeRead {
                        value: fallback,
                        retry_at: Some(retry_at),
                    }
                }
            }
        };

        guard.result = Some(read.clone());
        read
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn good_answer_is_remembered_until_file_changes() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("tool");
        std::fs::write(&path, "v1").expect("write");

        let cache: ProgramProbeCache<PathBuf, String> = ProgramProbeCache::new();
        let calls = AtomicUsize::new(0);

        let first = cache.get_or_probe_file(&path, || {
            calls.fetch_add(1, Ordering::SeqCst);
            ProbeOutcome::Good("2.0.0".to_string())
        });
        assert_eq!(first.value.as_deref(), Some("2.0.0"));
        assert_eq!(first.retry_at, None);

        let second = cache.get_or_probe_file(&path, || {
            calls.fetch_add(1, Ordering::SeqCst);
            ProbeOutcome::Good("should-not-run".to_string())
        });
        assert_eq!(second.value.as_deref(), Some("2.0.0"));
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        // Replacing the binary with a different length invalidates the cached answer.
        std::fs::write(&path, "v2-longer").expect("rewrite");
        let third = cache.get_or_probe_file(&path, || {
            calls.fetch_add(1, Ordering::SeqCst);
            ProbeOutcome::Good("2.1.0".to_string())
        });
        assert_eq!(third.value.as_deref(), Some("2.1.0"));
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn failed_probe_backs_off_with_growing_pause_then_recovers() {
        let cache: ProgramProbeCache<PathBuf, String> = ProgramProbeCache::with_options(
            true,
            None,
            Duration::from_secs(2),
            Duration::from_secs(10),
        );
        let key = PathBuf::from("/fake/executor");
        let stamp = Some(FileStamp {
            modified: Some(SystemTime::UNIX_EPOCH),
            len: 42,
        });
        let t0 = Instant::now();
        let calls = AtomicUsize::new(0);

        // Failure 1 -> retry after 2s.
        let r1 = cache.get_or_probe_inner(
            key.clone(),
            stamp,
            || t0,
            || t0,
            || {
                calls.fetch_add(1, Ordering::SeqCst);
                ProbeOutcome::Failed(None)
            },
        );
        assert_eq!(r1.value, None);
        assert_eq!(r1.retry_at, Some(t0 + Duration::from_secs(2)));
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        // Inside the 2s pause: returns immediately without calling the probe.
        let r1_during = cache.get_or_probe_inner(
            key.clone(),
            stamp,
            || t0 + Duration::from_secs(1),
            || t0 + Duration::from_secs(1),
            || {
                calls.fetch_add(1, Ordering::SeqCst);
                ProbeOutcome::Good("too-early".to_string())
            },
        );
        assert_eq!(r1_during.value, None);
        assert_eq!(r1_during.retry_at, Some(t0 + Duration::from_secs(2)));
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        // At 2s: retries; failure 2 -> retry after 4s (t0 + 6s).
        let t2 = t0 + Duration::from_secs(2);
        let r2 = cache.get_or_probe_inner(
            key.clone(),
            stamp,
            || t2,
            || t2,
            || {
                calls.fetch_add(1, Ordering::SeqCst);
                ProbeOutcome::Failed(None)
            },
        );
        assert_eq!(r2.value, None);
        assert_eq!(r2.retry_at, Some(t2 + Duration::from_secs(4)));
        assert_eq!(calls.load(Ordering::SeqCst), 2);

        // At 6s: retries; failure 3 -> retry after 8s (capped at 10s).
        let t6 = t2 + Duration::from_secs(4);
        let r3 = cache.get_or_probe_inner(
            key.clone(),
            stamp,
            || t6,
            || t6,
            || {
                calls.fetch_add(1, Ordering::SeqCst);
                ProbeOutcome::Failed(None)
            },
        );
        assert_eq!(r3.retry_at, Some(t6 + Duration::from_secs(8)));

        // At 14s: retries; failure 4 -> capped at 10s.
        let t14 = t6 + Duration::from_secs(8);
        let r4 = cache.get_or_probe_inner(
            key.clone(),
            stamp,
            || t14,
            || t14,
            || {
                calls.fetch_add(1, Ordering::SeqCst);
                ProbeOutcome::Failed(None)
            },
        );
        assert_eq!(r4.retry_at, Some(t14 + Duration::from_secs(10)));

        // At 24s: succeeds -> remembered as Good with zero further calls.
        let t24 = t14 + Duration::from_secs(10);
        let r5 = cache.get_or_probe_inner(
            key.clone(),
            stamp,
            || t24,
            || t24,
            || {
                calls.fetch_add(1, Ordering::SeqCst);
                ProbeOutcome::Good("2.0.0-beta.99".to_string())
            },
        );
        assert_eq!(r5.value.as_deref(), Some("2.0.0-beta.99"));
        assert_eq!(r5.retry_at, None);
        assert_eq!(calls.load(Ordering::SeqCst), 5);

        let r6 = cache.get_or_probe_inner(
            key,
            stamp,
            || t24 + Duration::from_secs(600),
            || t24 + Duration::from_secs(600),
            || {
                calls.fetch_add(1, Ordering::SeqCst);
                ProbeOutcome::Failed(None)
            },
        );
        assert_eq!(r6.value.as_deref(), Some("2.0.0-beta.99"));
        assert_eq!(r6.retry_at, None);
        assert_eq!(calls.load(Ordering::SeqCst), 5);
    }

    #[test]
    fn file_change_and_clear_failures_bypass_backoff_immediately() {
        let cache: ProgramProbeCache<PathBuf, String> = ProgramProbeCache::with_options(
            true,
            None,
            Duration::from_secs(30),
            Duration::from_secs(60),
        );
        let key = PathBuf::from("/fake/claude");
        let stamp_a = Some(FileStamp {
            modified: Some(SystemTime::UNIX_EPOCH),
            len: 10,
        });
        let stamp_b = Some(FileStamp {
            modified: Some(SystemTime::UNIX_EPOCH),
            len: 11,
        });
        let t0 = Instant::now();

        let _ = cache.get_or_probe_inner(
            key.clone(),
            stamp_a,
            || t0,
            || t0,
            || ProbeOutcome::Failed(None),
        );

        // File changed on disk: retries immediately despite 30s backoff.
        let changed = cache.get_or_probe_inner(
            key.clone(),
            stamp_b,
            || t0,
            || t0,
            || ProbeOutcome::Good("2.1.360".to_string()),
        );
        assert_eq!(changed.value.as_deref(), Some("2.1.360"));
        assert_eq!(changed.retry_at, None);

        // clear_failures drops backed-off entries without disturbing good ones.
        let key2 = PathBuf::from("/fake/opencode");
        let _ = cache.get_or_probe_inner(
            key2.clone(),
            stamp_a,
            || t0,
            || t0,
            || ProbeOutcome::Failed(None),
        );
        cache.clear_failures();
        let retried = cache.get_or_probe_inner(
            key2,
            stamp_a,
            || t0,
            || t0,
            || ProbeOutcome::Good("2.0.29".to_string()),
        );
        assert_eq!(retried.value.as_deref(), Some("2.0.29"));
        assert_eq!(cache.peek_good(&key).as_deref(), Some("2.1.360"));
    }

    #[test]
    fn concurrent_callers_share_one_in_flight_probe() {
        let cache = Arc::new(ProgramProbeCache::<PathBuf, String>::new());
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("bin");
        std::fs::write(&path, "ok").expect("write");
        let calls = Arc::new(AtomicUsize::new(0));
        let barrier = Arc::new(std::sync::Barrier::new(2));

        let c1 = cache.clone();
        let p1 = path.clone();
        let n1 = calls.clone();
        let b1 = barrier.clone();
        let t1 = std::thread::spawn(move || {
            c1.get_or_probe_file(&p1, || {
                n1.fetch_add(1, Ordering::SeqCst);
                b1.wait();
                std::thread::sleep(Duration::from_millis(40));
                ProbeOutcome::Good("2.0.0".to_string())
            })
        });

        barrier.wait();
        let r2 = cache.get_or_probe_file(&path, || {
            calls.fetch_add(1, Ordering::SeqCst);
            ProbeOutcome::Good("duplicate".to_string())
        });
        let r1 = t1.join().expect("join");

        assert_eq!(r1.value.as_deref(), Some("2.0.0"));
        assert_eq!(r2.value.as_deref(), Some("2.0.0"));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn good_ttl_cache_keeps_good_and_backs_off_failures_shortly() {
        let cache: ProgramProbeCache<&'static str, String> = ProgramProbeCache::with_options(
            false,
            Some(Duration::from_secs(1800)),
            Duration::from_secs(2),
            Duration::from_secs(60),
        );
        let t0 = Instant::now();
        let failed =
            cache.get_or_probe_inner("claude", None, || t0, || t0, || ProbeOutcome::Failed(None));
        assert_eq!(failed.value, None);
        assert_eq!(failed.retry_at, Some(t0 + Duration::from_secs(2)));
        assert_eq!(cache.peek_good("claude"), None);

        // Retries at 2s (not 30 minutes!) and caches the good answer for 30 minutes.
        let t2 = t0 + Duration::from_secs(2);
        let ok = cache.get_or_probe_inner(
            "claude",
            None,
            || t2,
            || t2,
            || ProbeOutcome::Good("2.1.360".to_string()),
        );
        assert_eq!(ok.value.as_deref(), Some("2.1.360"));
        assert_eq!(cache.peek_good("claude").as_deref(), Some("2.1.360"));
    }
}
