//! A bounded map that drops its least recently used entry when full.
//!
//! CDXC:ServerDaemon 2026-12-08 WHY:
//! Transcript caches used to empty themselves completely when they reached their cap. With more
//! sessions than the cap (64 against 176 running and sleeping sessions in the notice scan, measured
//! 2026-12-08), every pass emptied the cache and read every transcript's tail again (up to 6 MB
//! each), so the cache saved nothing exactly when there was the most to save. Dropping only the
//! entry used longest ago keeps the transcripts still in use. SEE-ALSO: `read_parent` in
//! session_chat_claude_fleet.rs, which got the same fix first.

use std::{borrow::Borrow, collections::HashMap, hash::Hash};

pub(crate) struct LruMap<K, V> {
    entries: HashMap<K, (V, u64)>,
    clock: u64,
    capacity: usize,
}

impl<K: Hash + Eq + Clone, V> LruMap<K, V> {
    pub(crate) fn new(capacity: usize) -> Self {
        Self {
            entries: HashMap::new(),
            clock: 0,
            capacity: capacity.max(1),
        }
    }

    fn tick(&mut self) -> u64 {
        self.clock += 1;
        self.clock
    }

    /// The entry for `key`, which now counts as just used.
    pub(crate) fn get<Q>(&mut self, key: &Q) -> Option<&V>
    where
        K: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        self.get_mut(key).map(|value| &*value)
    }

    pub(crate) fn get_mut<Q>(&mut self, key: &Q) -> Option<&mut V>
    where
        K: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        let now = self.tick();
        self.entries.get_mut(key).map(|(value, used)| {
            *used = now;
            value
        })
    }

    /// Keeps `value` under `key`; a new key in a full map first drops the entry used longest ago.
    pub(crate) fn insert(&mut self, key: K, value: V) -> Option<V> {
        let now = self.tick();
        if !self.entries.contains_key(&key) && self.entries.len() >= self.capacity {
            let oldest = self
                .entries
                .iter()
                .min_by_key(|(_, (_, used))| *used)
                .map(|(key, _)| key.clone());
            if let Some(oldest) = oldest {
                self.entries.remove(&oldest);
            }
        }
        self.entries.insert(key, (value, now)).map(|(old, _)| old)
    }

    pub(crate) fn remove<Q>(&mut self, key: &Q) -> Option<V>
    where
        K: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        self.entries.remove(key).map(|(value, _)| value)
    }

    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }
}
