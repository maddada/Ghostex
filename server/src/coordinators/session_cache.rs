//! Per-tick memoized session lookup backed by a per-DB-file cross-tick row-hash cache.
//!
//! Within a single `coordinator_runtime::tick`, each `(projectId, sessionId)` is read from SQLite
//! at most once across `refresh_thread_screen_waits`, `supervise`,
//! `probe_antigravity_coordinators`, `repair_empryo_coordinator_roles`, `compactions.tick`,
//! `due_version_notes`, `collect_active_pipeline_wakes`, and `rebuild_coordinator_panels`.
//!
//! Across ticks on the same database file:
//! - When `DbFileStamp` + `sessions_write_generation` + `presentation_revision_write_generation`
//!   are unchanged (idle machine), previously seen keys return their `Arc<Value>` with zero SQLite
//!   queries and zero `session_from_row` parses.
//! - When the DB changed (e.g. one active session wrote hooks while dozens of coordinators and
//!   threads stayed untouched), each queried key hashes its raw SQLite columns and skips
//!   `session_from_row` (`parse_object_map` + `parse_json_column`) whenever the hash matches the
//!   cached entry.

use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, VecDeque};
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex, OnceLock};

use rusqlite::types::ValueRef;
use rusqlite::{Connection, OptionalExtension};
use serde_json::Value;

use super::records::SessionKey;
use crate::domain::DomainRepository;
use crate::presentation::DbFileStamp;

/// Databases kept in the cross-tick session cache (tests open a few in one process).
const MAX_CACHED_DATABASES: usize = 4;

/// Drop persistent entries untouched for this many ticks (~60s at 2s cadence) so memory stays
/// bounded to live coordinators and open threads.
const STALE_ENTRY_TICKS: u64 = 30;

#[derive(Clone)]
struct PersistentEntry {
    /// `None` means the key was verified absent at `last_tick`; `Some((hash, session))` holds the
    /// column hash and parsed session JSON.
    value: Option<(u64, Arc<Value>)>,
    last_tick: u64,
    /// True iff this entry was verified against the stored `PersistentDbCache` baseline stamps.
    /// Cleared whenever stamps change so unqueried entries (e.g. skipped resolved rows) are never
    /// promoted to a new baseline without SQLite hash verification, while still retaining their
    /// cached `(hash, Arc<Value>)` for hash reuse once verified.
    verified_at_baseline: bool,
}

struct PersistentDbCache {
    db_path: String,
    server_id: String,
    db_stamp: DbFileStamp,
    sessions_write_gen: u64,
    presentation_rev_gen: u64,
    tick_seq: u64,
    entries: HashMap<SessionKey, PersistentEntry>,
}

fn persistent_caches() -> &'static Mutex<VecDeque<PersistentDbCache>> {
    static CACHES: OnceLock<Mutex<VecDeque<PersistentDbCache>>> = OnceLock::new();
    CACHES.get_or_init(Default::default)
}

/// Outcome of reading a session through [`TickSessionCache::get_with_hash`].
#[derive(Clone)]
pub(crate) enum SessionLookup {
    /// Row exists in SQLite with the given raw-column `hash` and parsed `session` (`None` only if
    /// `session_from_row` failed to parse a corrupt row).
    Present {
        hash: u64,
        session: Option<Arc<Value>>,
    },
    /// No row exists for this key.
    Absent,
    /// SQLite query failed.
    Error,
}

/// Per-tick memoized session store shared across all sub-steps of `coordinator_runtime::tick`.
pub struct TickSessionCache<'a> {
    db: &'a Connection,
    repository: &'a DomainRepository<'a>,
    db_path: String,
    can_persist: bool,
    db_stamp: DbFileStamp,
    sessions_write_gen: u64,
    presentation_rev_gen: u64,
    db_unchanged: bool,
    dirty_since_baseline: bool,
    tick_seq: u64,
    /// Per-tick memoized lookups so a key is checked in SQLite at most once per tick.
    tick_memo: HashMap<SessionKey, SessionLookup>,
    /// Cross-tick row-hash map checked out for the duration of this tick and returned on drop.
    persistent: HashMap<SessionKey, PersistentEntry>,
}

impl<'a> TickSessionCache<'a> {
    pub fn new(db: &'a Connection, repository: &'a DomainRepository<'a>) -> Self {
        let db_path = db
            .path()
            .filter(|path| !path.is_empty())
            .map(str::to_string)
            .unwrap_or_default();
        let can_persist = !db_path.is_empty() && db.is_autocommit();
        let db_stamp = if can_persist {
            DbFileStamp::read(&db_path)
        } else {
            DbFileStamp::read("")
        };
        let sessions_write_gen = crate::domain::sessions_write_generation();
        let presentation_rev_gen = crate::presentation::presentation_revision_write_generation();

        let (db_unchanged, tick_seq, mut persistent) = if can_persist {
            if let Ok(mut caches) = persistent_caches().lock() {
                if let Some(pos) = caches.iter().position(|entry| {
                    entry.db_path == db_path && entry.server_id == repository.server_id
                }) {
                    let prev = caches.remove(pos).expect("position in bounds");
                    let unchanged = prev.db_stamp == db_stamp
                        && prev.sessions_write_gen == sessions_write_gen
                        && prev.presentation_rev_gen == presentation_rev_gen;
                    (unchanged, prev.tick_seq.wrapping_add(1), prev.entries)
                } else {
                    (false, 1, HashMap::new())
                }
            } else {
                (false, 1, HashMap::new())
            }
        } else {
            (false, 1, HashMap::new())
        };
        if !db_unchanged {
            for entry in persistent.values_mut() {
                entry.verified_at_baseline = false;
            }
        }

        Self {
            db,
            repository,
            db_path,
            can_persist,
            db_stamp,
            sessions_write_gen,
            presentation_rev_gen,
            db_unchanged,
            dirty_since_baseline: false,
            tick_seq,
            tick_memo: HashMap::new(),
            persistent,
        }
    }

    /// Reads `(projectId, sessionId)` from the per-tick memo, cross-tick cache, or SQLite.
    pub fn get(&mut self, key: &SessionKey) -> Option<Arc<Value>> {
        match self.get_with_hash(key) {
            SessionLookup::Present { session, .. } => session,
            SessionLookup::Absent | SessionLookup::Error => None,
        }
    }

    /// Checks whether a stored row exists for `(projectId, sessionId)` without requiring JSON
    /// hydration to succeed (e.g. lead-session panel gate).
    pub(crate) fn exists(&mut self, key: &SessionKey) -> bool {
        match self.tick_memo.get(key) {
            Some(SessionLookup::Present { .. }) => return true,
            Some(SessionLookup::Absent) => return false,
            Some(SessionLookup::Error) | None => {}
        }
        if self.db_unchanged {
            if let Some(entry) = self.persistent.get_mut(key) {
                if entry.verified_at_baseline {
                    entry.last_tick = self.tick_seq;
                    return entry.value.is_some();
                }
            }
        }
        self.db
            .prepare_cached("SELECT 1 FROM sessions WHERE projectId = ?1 AND sessionId = ?2")
            .and_then(|mut statement| statement.exists([&key.0, &key.1]))
            .unwrap_or(false)
    }

    /// Reads `(projectId, sessionId)` along with its stored-row column hash, reusing both the
    /// per-tick memo and cross-tick row-hash cache so unchanged rows are never re-parsed.
    pub(crate) fn get_with_hash(&mut self, key: &SessionKey) -> SessionLookup {
        if let Some(cached) = self.tick_memo.get(key) {
            return cached.clone();
        }
        if self.db_unchanged {
            if let Some(entry) = self.persistent.get_mut(key) {
                if entry.verified_at_baseline {
                    entry.last_tick = self.tick_seq;
                    let lookup = match &entry.value {
                        Some((hash, session)) => SessionLookup::Present {
                            hash: *hash,
                            session: Some(Arc::clone(session)),
                        },
                        None => SessionLookup::Absent,
                    };
                    self.tick_memo.insert(key.clone(), lookup.clone());
                    return lookup;
                }
            }
        }

        let known_hash = self
            .persistent
            .get(key)
            .and_then(|entry| entry.value.as_ref().map(|(hash, _)| *hash));

        let Ok(mut statement) = self
            .db
            .prepare_cached("SELECT * FROM sessions WHERE projectId = ?1 AND sessionId = ?2")
        else {
            if let Some(entry) = self.persistent.get_mut(key) {
                entry.verified_at_baseline = false;
            }
            return SessionLookup::Error;
        };

        let read = statement
            .query_row([&key.0, &key.1], |row| {
                let mut hasher = DefaultHasher::new();
                for index in 0..row.as_ref().column_count() {
                    match row.get_ref(index)? {
                        ValueRef::Null => 0_u8.hash(&mut hasher),
                        ValueRef::Integer(value) => (1_u8, value).hash(&mut hasher),
                        ValueRef::Real(value) => (2_u8, value.to_bits()).hash(&mut hasher),
                        ValueRef::Text(bytes) => (3_u8, bytes).hash(&mut hasher),
                        ValueRef::Blob(bytes) => (4_u8, bytes).hash(&mut hasher),
                    }
                }
                let hash = hasher.finish();
                let stored = if known_hash != Some(hash) {
                    Some(crate::domain::session_row_from_sql(row)?)
                } else {
                    None
                };
                Ok((hash, stored))
            })
            .optional();

        let lookup = match read {
            Err(_) => {
                if let Some(entry) = self.persistent.get_mut(key) {
                    entry.verified_at_baseline = false;
                }
                SessionLookup::Error
            }
            Ok(None) => {
                if self.can_persist {
                    self.persistent.insert(
                        key.clone(),
                        PersistentEntry {
                            value: None,
                            last_tick: self.tick_seq,
                            verified_at_baseline: true,
                        },
                    );
                }
                SessionLookup::Absent
            }
            Ok(Some((hash, None))) => {
                // Hash matched `known_hash`: reuse the already-parsed `Arc<Value>` without
                // calling `session_from_row`.
                if let Some(entry) = self.persistent.get_mut(key) {
                    entry.last_tick = self.tick_seq;
                    entry.verified_at_baseline = true;
                    let session = entry.value.as_ref().map(|(_, session)| Arc::clone(session));
                    SessionLookup::Present { hash, session }
                } else {
                    SessionLookup::Error
                }
            }
            Ok(Some((hash, Some(row)))) => {
                let parsed = crate::domain::session_from_row(&self.repository.server_id, row)
                    .ok()
                    .map(Arc::new);
                if self.can_persist {
                    if let Some(session) = parsed.as_ref() {
                        self.persistent.insert(
                            key.clone(),
                            PersistentEntry {
                                value: Some((hash, Arc::clone(session))),
                                last_tick: self.tick_seq,
                                verified_at_baseline: true,
                            },
                        );
                    } else {
                        self.persistent.remove(key);
                    }
                }
                SessionLookup::Present {
                    hash,
                    session: parsed,
                }
            }
        };

        if !matches!(lookup, SessionLookup::Error) {
            self.tick_memo.insert(key.clone(), lookup.clone());
        }
        lookup
    }

    /// Revalidates this tick's memoized observations against a newer database baseline (for
    /// example, right before rebuilding coordinator panels at the end of a supervisor tick).
    ///
    /// Returns `true` when the cache was already observed against the exact same baseline and no
    /// in-tick invalidation happened. Otherwise clears `tick_memo`, marks every persistent entry
    /// unverified (while retaining its `(hash, Arc<Value>)` for raw-column hash reuse), updates
    /// the baseline stamps when persistent, and returns `false`.
    pub(crate) fn revalidate_for_stamps(
        &mut self,
        db_path: Option<&str>,
        db_stamp: Option<&DbFileStamp>,
        sessions_write_gen: u64,
        presentation_rev_gen: u64,
    ) -> bool {
        if self.can_persist
            && !self.dirty_since_baseline
            && db_path == Some(self.db_path.as_str())
            && db_stamp == Some(&self.db_stamp)
            && self.sessions_write_gen == sessions_write_gen
            && self.presentation_rev_gen == presentation_rev_gen
        {
            return true;
        }
        self.tick_memo.clear();
        self.db_unchanged = false;
        for entry in self.persistent.values_mut() {
            entry.verified_at_baseline = false;
        }
        if self.can_persist && db_path == Some(self.db_path.as_str()) {
            if let Some(stamp) = db_stamp {
                self.db_stamp = stamp.clone();
            }
            self.sessions_write_gen = sessions_write_gen;
            self.presentation_rev_gen = presentation_rev_gen;
            self.dirty_since_baseline = false;
        }
        false
    }

    /// Invalidates one key after an in-tick write so subsequent steps in the same tick re-read it.
    pub fn invalidate(&mut self, key: &SessionKey) {
        self.tick_memo.remove(key);
        self.persistent.remove(key);
        self.db_unchanged = false;
        self.dirty_since_baseline = true;
        for entry in self.persistent.values_mut() {
            entry.verified_at_baseline = false;
        }
    }

    /// Invalidates every memoized key after a multi-session mid-tick mutation (e.g. v1->v2 upgrade).
    pub fn invalidate_all(&mut self) {
        self.tick_memo.clear();
        self.persistent.clear();
        self.db_unchanged = false;
        self.dirty_since_baseline = true;
    }
}

impl Drop for TickSessionCache<'_> {
    fn drop(&mut self) {
        if !self.can_persist {
            return;
        }
        let cutoff = self.tick_seq.saturating_sub(STALE_ENTRY_TICKS);
        let mut entries = std::mem::take(&mut self.persistent);
        entries.retain(|_, entry| entry.last_tick >= cutoff);
        // Always record the pre-tick stamps captured in `new`: if anything wrote to SQLite while
        // this tick ran, the next tick sees the stamp difference and re-verifies row hashes.
        if let Ok(mut caches) = persistent_caches().lock() {
            caches.retain(|c| {
                !(c.db_path == self.db_path && c.server_id == self.repository.server_id)
            });
            while caches.len() >= MAX_CACHED_DATABASES {
                caches.pop_front();
            }
            caches.push_back(PersistentDbCache {
                db_path: std::mem::take(&mut self.db_path),
                server_id: self.repository.server_id.clone(),
                db_stamp: self.db_stamp.clone(),
                sessions_write_gen: self.sessions_write_gen,
                presentation_rev_gen: self.presentation_rev_gen,
                tick_seq: self.tick_seq,
                entries,
            });
        }
    }
}
