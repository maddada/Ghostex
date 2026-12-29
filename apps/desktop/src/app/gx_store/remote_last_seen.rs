//! The last-seen presentation of a remote machine: the rows the sidebar draws, faded, for a
//! machine that has not connected in this run, and the copy this app keeps so the next run has
//! them.
//!
//! CDXC:RemoteMachines 2026-09-21 DECISION:
//! Asked "today, when a remote machine is offline, the old sidebar still shows its sessions from
//! the last time it connected, greyed out; the Rust sidebar cannot do that yet, so an offline
//! machine shows nothing until it connects. Do you want that last-seen view kept?", the user
//! answered "yes pls". This file is the store's half of keeping it: the read that seeds a machine
//! at launch, and the write that keeps the copy fresh.
//!
//! **A different table from every other Rust storage door, and that is the whole reason this file
//! exists.** The three sidebar keys and the three client-owned documents are `local` catalog rows
//! and live in the `preferences` table as `(key, value)` with `value` the raw string. This key is
//! catalogued on the **indexeddb** backend (`remotePresentations` in
//! `packages/client-storage/catalog.ts` takes `cache`, which takes `disk`, which sets
//! `backend: 'indexeddb'`), so it lives in the **`records`** table as a whole row object with the
//! payload under `raw`. `records_storage.rs` is that door; pointing `read_preference_value` at this
//! key would find nothing, for ever, and look like a machine that had simply never connected.
//!
//! The key is one per machine, `ghostex-gpui-remote-last-seen-presentations:machine:<encoded id>`,
//! and the value is a `GxserverPresentationSnapshot`: the same shape the live stream and
//! `/api/readPresentationSnapshot` deliver, which is why gx-core needs no codec of its own for it
//! and why a build from before this port still reads what this one wrote.
//!
//! This is the only writer since 2026-09-25 (the old runtime, which also read the key for its own
//! rows, was deleted the same day), and a machine removed from Settings loses its copy in `remote_last_seen_prune.rs`.
//!
//! SEE-ALSO: packages/gx-core/src/presentation_store/snapshot_out.rs
//! (the store written back out as one snapshot), packages/gx-core/src/presentation_store/apply.rs
//! (`seed_last_seen`, and the revision rules that make these rows "held, not live").

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use ghostex_gx_core::protocol::PresentationSnapshot;
use ghostex_gx_core::{MachineId, encode_uri_component, snapshot_storage_json};
use sha2::{Digest as _, Sha256};

use super::records_storage::{RecordRead, RecordStore, RecordWrite, read_record_raw, write_record};
use super::remote_clients::RemoteClientCounters;
use crate::GhostexGpuiApp;

/// How often the summary line repeats, the same interval `gxStore.sidebarShadow.summary` uses.
const SUMMARY_INTERVAL: Duration = Duration::from_secs(60);

/// The age at which the catalog stops answering with a `remotePresentations` row: the `cache`
/// base's `maxAgeMs`, 30 days (`packages/client-storage/catalog.ts`). A machine nobody has
/// connected to in a month draws nothing rather than a month-old list, which is what the
/// TypeScript reader of this key already does.
const CACHE_MAX_AGE_MS: i64 = 30 * 24 * 60 * 60 * 1_000;

/// The catalog row (`remotePresentations`, `packages/client-storage/catalog.ts`): the `cache` base
/// on the indexeddb backend, with its own entry, store and entry-count bounds and that base's age
/// limit.
pub(super) const STORE: RecordStore = RecordStore {
    id: "remotePresentations",
    version: 1,
    max_entry_bytes: 8 * 1024 * 1024,
    max_bytes: 24 * 1024 * 1024,
    max_entries: 32,
    max_age_ms: Some(CACHE_MAX_AGE_MS),
};

/// The catalog row's `key` prefix, with the per-machine infix `RemoteLastSeenStore` appends.
/// `GPUI_REMOTE_LAST_SEEN_PRESENTATIONS_STORAGE_KEY` in the deleted
/// `apps/desktop/sidebar/gxserver-runtime/constants.ts`, then `:machine:`.
pub(super) const MACHINE_KEY_PREFIX: &str = "ghostex-gpui-remote-last-seen-presentations:machine:";

/// Fast initial persistence for a remote machine that has not yet been written in this run (or
/// whose steady-state cooldown has already elapsed), so cold startup after first connect still has
/// cached remote chats right away while coalescing an immediate burst of deltas.
const INITIAL_WRITE_DELAY: Duration = Duration::from_millis(2_000);

/// Steady-state minimum interval between background writes of the same remote machine, matching
/// `local_last_seen.rs` (60 s).
///
/// CDXC:RemoteMachines 2026-12-29 DECISION:
/// Product requirement (W1440): what another computer last showed may be up to 60 seconds old
/// after a crash, and must still be saved on closing. Keeping a 2-second interval on every delta
/// rewrote a ~1.9 MB presentation row + WAL checkpoint every few seconds (~2.15 GB / hour while
/// idle). First persistence for a machine stays fast (2 s), steady-state rewrites are throttled to
/// at most once per 60 s per machine without debounce starvation, identical payloads skip SQLite,
/// and disconnect and quit flushes bypass the cooldown.
const STEADY_WRITE_INTERVAL: Duration = Duration::from_secs(60);

/// A write that lost the lock race is owed again, a bounded number of times, and the quit path
/// flushes whatever is still owed.
const WRITE_RETRY: Duration = Duration::from_millis(400);
const MAX_WRITE_RETRIES: u32 = 3;

/// Exact byte length plus SHA-256 digest of the last serialized `raw` payload known to match the
/// stored SQLite row for a remote machine. Compared before touching SQLite so an unchanged payload
/// skips the write lock, row read, and WAL write completely.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PayloadFingerprint {
    len: usize,
    sha256: [u8; 32],
}

fn payload_fingerprint(raw: &str) -> PayloadFingerprint {
    let digest = Sha256::digest(raw.as_bytes());
    let mut sha256 = [0u8; 32];
    sha256.copy_from_slice(&digest);
    PayloadFingerprint {
        len: raw.len(),
        sha256,
    }
}

/// Serializes `snapshot`, skips SQLite when its fingerprint matches `last_written`, and writes
/// through `write_fn` otherwise. Separated from the global SQLite door so tests can drive the
/// exact write path against a private SQLite database.
fn persist_snapshot_with(
    machine_id: &str,
    snapshot: &PresentationSnapshot,
    last_written: Option<PayloadFingerprint>,
    now_ms: i64,
    write_fn: impl FnOnce(&str, &str, i64) -> Result<RecordWrite, &'static str>,
) -> (usize, PayloadFingerprint, Result<RecordWrite, &'static str>) {
    let raw = snapshot_storage_json(snapshot);
    let bytes = raw.len();
    let fingerprint = payload_fingerprint(&raw);
    if last_written == Some(fingerprint) {
        return (bytes, fingerprint, Ok(RecordWrite::Unchanged));
    }
    let key = machine_key(machine_id);
    let result = write_fn(&key, &raw, now_ms);
    (bytes, fingerprint, result)
}

/// The stored key of one machine's last-seen snapshot.
fn machine_key(machine_id: &str) -> String {
    format!("{MACHINE_KEY_PREFIX}{}", encode_uri_component(machine_id))
}

/// When this app last stored the machine's rows, which it does while connected to it and only when
/// they change: an "at the earliest" for the 11.0.1 security notice about a computer this app has
/// not heard from since it notes that (`remote_last_contact.rs`). Never a time to show as "last seen".
pub(crate) fn remote_last_connected_ms(machine_id: &str) -> Option<i64> {
    super::records_storage::read_record_updated_at(STORE, &machine_key(machine_id))
}

/// The raw payload of one machine's last-seen snapshot, if one is stored and still fresh enough
/// for the catalog to answer with it.
pub(super) fn read_last_seen_raw(
    machine_id: &str,
    now_ms: i64,
) -> Result<RecordRead, &'static str> {
    read_record_raw(STORE, &machine_key(machine_id), now_ms)
}

/// What this run did with the stored copies. Memory only; the record lines are built from it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct RemoteLastSeenCounters {
    /// Machines whose rows moved since the last write, so a write was booked.
    pub(crate) dirtied: u64,
    /// Every call into the door, retries and the quit flush included.
    pub(crate) attempts: u64,
    /// Payloads that reached the database.
    pub(crate) writes: u64,
    /// Payloads the stored row already held byte for byte, so nothing was written.
    pub(crate) unchanged: u64,
    /// Payloads a storage bound refused. Not retried: the payload does not shrink by trying again.
    pub(crate) refusals: u64,
    pub(crate) failures: u64,
    /// The largest payload this run built, in bytes. The catalog admits 8 MiB per entry.
    pub(crate) largest_bytes: u64,
    /// The longest time spent building one payload on the UI thread, in microseconds. The write
    /// itself runs on the background executor; this is the part that cannot.
    pub(crate) build_max_us: u64,
}

/// Outcome of recording one finished background write attempt.
struct WriteCompletion {
    refused_bound: Option<&'static str>,
    failed_code: Option<&'static str>,
    retry: bool,
    dispatch_newer: bool,
}

/// The write side's state: which machines owe a copy, when each dirty machine is next eligible to
/// be built, and what is still unwritten.
#[derive(Default)]
pub(crate) struct RemoteLastSeenWriter {
    /// The revision of the snapshot each machine's copy was last built from. A machine whose
    /// revision has not moved has nothing new to store, and a reload that resets the daemon's
    /// counter moves it downwards, which is a change too: the test is inequality.
    written_revision: BTreeMap<String, i64>,
    /// Machines whose copy is owed a build, mapped to the earliest `Instant` when their next
    /// background write may run. Ids only: the payload is built when due, because building it
    /// clones every row of the machine.
    dirty: BTreeMap<String, Instant>,
    /// When each machine's copy was last built/dispatched in this run. Absent means the machine
    /// has not been persisted yet in this run and gets fast initial persistence
    /// (`INITIAL_WRITE_DELAY`); present enforces `STEADY_WRITE_INTERVAL`.
    last_write_at: BTreeMap<String, Instant>,
    /// Length + SHA-256 of the last serialized payload known to match the stored SQLite row for
    /// each machine. Used to skip SQLite completely when a snapshot serializes to identical bytes.
    last_written_hash: BTreeMap<String, PayloadFingerprint>,
    /// Snapshots that have been taken and have not reached the database yet; serialized to JSON on
    /// the background executor (matching `local_last_seen.rs`) so large remote workspaces never
    /// stall the UI thread.
    owed: BTreeMap<String, Arc<PresentationSnapshot>>,
    /// The snapshot currently being serialized/written on the background executor for a machine,
    /// so another machine becoming due never launches a duplicate concurrent write for the same
    /// machine.
    in_flight: BTreeMap<String, Arc<PresentationSnapshot>>,
    retries: u32,
    /// Bumped by every booking, so a fired timer of a booking that was replaced does nothing.
    booking: u64,
    /// Deadline of the currently scheduled timer, if any.
    booked_due: Option<Instant>,
    /// The periodic summary's throttle. Here rather than beside the other summaries' in
    /// `diagnostics.rs`, which is over the size ceiling and waiting for a quiet window.
    summary_at: Option<Instant>,
    summary_written: Option<(RemoteClientCounters, RemoteLastSeenCounters)>,
    pub(crate) counters: RemoteLastSeenCounters,
}

impl RemoteLastSeenWriter {
    /// Seeds the known on-disk payload fingerprint from a valid cached row read at launch, unless
    /// this run already recorded a fingerprint for `machine_id`.
    fn note_seeded_raw(&mut self, machine_id: &str, raw: &str) {
        self.last_written_hash
            .entry(machine_id.to_string())
            .or_insert_with(|| payload_fingerprint(raw));
    }

    /// Marks `machine_id` dirty if its live revision moved and it is not already queued. Never
    /// resets an existing machine's `due_at`, preventing debounce starvation under continuous
    /// updates.
    fn mark_dirty(&mut self, machine_id: &str, revision: i64, now: Instant) -> bool {
        if self.written_revision.get(machine_id) == Some(&revision) {
            return false;
        }
        if self.dirty.contains_key(machine_id) {
            return false;
        }
        let due_at = match self.last_write_at.get(machine_id) {
            None => now + INITIAL_WRITE_DELAY,
            Some(&last) => (last + STEADY_WRITE_INTERVAL).max(now + INITIAL_WRITE_DELAY),
        };
        self.dirty.insert(machine_id.to_string(), due_at);
        self.counters.dirtied += 1;
        true
    }

    /// Earliest deadline across all dirty machines.
    fn earliest_due(&self) -> Option<Instant> {
        self.dirty.values().copied().min()
    }

    /// Books (or rebooks earlier) the single shared timer if needed. Returns `(booking, delay)`
    /// when a new timer must be spawned.
    fn schedule_timer(&mut self, now: Instant) -> Option<(u64, Duration)> {
        let target = self.earliest_due()?;
        if self.booked_due.is_some_and(|booked| booked <= target) {
            return None;
        }
        self.booking += 1;
        self.booked_due = Some(target);
        Some((self.booking, target.saturating_duration_since(now)))
    }

    /// Drains machines whose cooldown has elapsed by `now`.
    fn take_due_dirty(&mut self, now: Instant) -> Vec<String> {
        let due: Vec<String> = self
            .dirty
            .iter()
            .filter(|(_, due_at)| **due_at <= now)
            .map(|(machine_id, _)| machine_id.clone())
            .collect();
        for machine_id in &due {
            self.dirty.remove(machine_id);
        }
        due
    }

    /// Drains every dirty machine regardless of cooldown (used on app quit).
    fn take_all_dirty(&mut self) -> Vec<String> {
        let dirty: Vec<String> = self.dirty.keys().cloned().collect();
        self.dirty.clear();
        dirty
    }

    /// Removes one machine from `dirty` regardless of cooldown (used on clean disconnect).
    fn take_machine_dirty(&mut self, machine_id: &str) -> bool {
        self.dirty.remove(machine_id).is_some()
    }

    /// Records a newly built snapshot and starts/restarts its steady-state cooldown window.
    fn record_built(
        &mut self,
        machine_id: String,
        revision: i64,
        snapshot: Arc<PresentationSnapshot>,
        elapsed_us: u64,
        now: Instant,
    ) {
        self.counters.build_max_us = self.counters.build_max_us.max(elapsed_us);
        // Recorded BEFORE the door answers: what these fields mean is "the copy for this revision
        // has been captured and handed to the door", so a lock-race failure leaves the snapshot
        // owed (retried) rather than rebuilding the same rows, and updates arriving while the
        // background write runs stay throttled behind `STEADY_WRITE_INTERVAL`.
        self.written_revision.insert(machine_id.clone(), revision);
        self.last_write_at.insert(machine_id.clone(), now);
        self.owed.insert(machine_id, snapshot);
    }

    /// Claims all owed snapshots that do not already have a background write in flight.
    fn next_writes_to_dispatch(
        &mut self,
    ) -> Vec<(
        String,
        Arc<PresentationSnapshot>,
        Option<PayloadFingerprint>,
    )> {
        let mut dispatch = Vec::new();
        for (machine_id, snapshot) in &self.owed {
            if self.in_flight.contains_key(machine_id) {
                continue;
            }
            self.in_flight.insert(machine_id.clone(), snapshot.clone());
            self.counters.attempts += 1;
            let last_written = self.last_written_hash.get(machine_id).copied();
            dispatch.push((machine_id.clone(), snapshot.clone(), last_written));
        }
        if self.owed.is_empty() {
            self.retries = 0;
        }
        dispatch
    }

    /// Applies the outcome of one completed background write attempt.
    fn note_write_outcome(
        &mut self,
        machine_id: &str,
        attempted: &Arc<PresentationSnapshot>,
        bytes: usize,
        fingerprint: PayloadFingerprint,
        result: Result<RecordWrite, &'static str>,
    ) -> WriteCompletion {
        self.counters.largest_bytes = self.counters.largest_bytes.max(bytes as u64);
        if self
            .in_flight
            .get(machine_id)
            .is_some_and(|flying| Arc::ptr_eq(flying, attempted))
        {
            self.in_flight.remove(machine_id);
        }
        // A snapshot a newer build replaced (or a prune removed) is not this attempt's to clear.
        let current = self
            .owed
            .get(machine_id)
            .is_some_and(|owed| Arc::ptr_eq(owed, attempted));
        match result {
            Ok(outcome) => {
                let mut dispatch_newer = false;
                if current {
                    self.owed.remove(machine_id);
                    self.retries = 0;
                    if matches!(outcome, RecordWrite::Stored | RecordWrite::Unchanged) {
                        self.last_written_hash
                            .insert(machine_id.to_string(), fingerprint);
                    }
                } else {
                    if matches!(outcome, RecordWrite::Stored) {
                        self.last_written_hash.remove(machine_id);
                    }
                    dispatch_newer = self.owed.contains_key(machine_id);
                }
                match outcome {
                    RecordWrite::Stored => {
                        self.counters.writes += 1;
                        WriteCompletion {
                            refused_bound: None,
                            failed_code: None,
                            retry: false,
                            dispatch_newer,
                        }
                    }
                    RecordWrite::Unchanged => {
                        self.counters.unchanged += 1;
                        WriteCompletion {
                            refused_bound: None,
                            failed_code: None,
                            retry: false,
                            dispatch_newer,
                        }
                    }
                    RecordWrite::Refused(bound) => {
                        self.counters.refusals += 1;
                        WriteCompletion {
                            refused_bound: Some(bound),
                            failed_code: None,
                            retry: false,
                            dispatch_newer,
                        }
                    }
                }
            }
            Err(code) => {
                self.counters.failures += 1;
                let retry = current && self.retries < MAX_WRITE_RETRIES;
                if current {
                    self.retries += 1;
                }
                let dispatch_newer = !current && self.owed.contains_key(machine_id);
                WriteCompletion {
                    refused_bound: None,
                    failed_code: Some(code),
                    retry,
                    dispatch_newer,
                }
            }
        }
    }

    /// Drops all in-memory tracking for a machine removed from Settings so pending writes cannot
    /// resurrect its row and a later re-add starts fresh.
    fn forget_machine(&mut self, machine_id: &str) {
        self.written_revision.remove(machine_id);
        self.dirty.remove(machine_id);
        self.last_write_at.remove(machine_id);
        self.last_written_hash.remove(machine_id);
        self.owed.remove(machine_id);
        self.in_flight.remove(machine_id);
    }

    /// Retains in-memory tracking only for machines matching `keep`.
    fn retain_machines(&mut self, keep: impl Fn(&str) -> bool) {
        self.written_revision.retain(|id, _| keep(id));
        self.dirty.retain(|id, _| keep(id));
        self.last_write_at.retain(|id, _| keep(id));
        self.last_written_hash.retain(|id, _| keep(id));
        self.owed.retain(|id, _| keep(id));
        self.in_flight.retain(|id, _| keep(id));
    }
}

impl GhostexGpuiApp {
    /// Both halves' counters, on the periodic path the sidebar shadow's summary rides, so a run
    /// with no remote machine at all still says so with every counter at zero.
    pub(super) fn gx_store_last_seen_summary(&mut self) {
        let read = self.gx_store.remote.counters;
        let write = self.gx_store.last_seen.counters;
        let writer = &mut self.gx_store.last_seen;
        if writer
            .summary_written
            .is_some_and(|written| written == (read, write))
            || writer
                .summary_at
                .is_some_and(|at| at.elapsed() < SUMMARY_INTERVAL)
        {
            return;
        }
        writer.summary_at = Some(Instant::now());
        writer.summary_written = Some((read, write));
        self.gx_store
            .diagnostics
            .remote_last_seen_summary(read, write);
    }

    /// Records the fingerprint of a cached last-seen row read from SQLite at launch so an
    /// identical live snapshot skips SQLite completely.
    pub(super) fn gx_store_note_seeded_last_seen(&mut self, machine_id: &str, raw: &str) {
        self.gx_store.last_seen.note_seeded_raw(machine_id, raw);
    }

    /// Drops in-memory tracking for a remote machine removed from Settings.
    pub(super) fn gx_store_forget_last_seen_machine(&mut self, machine_id: &str) {
        self.gx_store.last_seen.forget_machine(machine_id);
    }

    /// Retains in-memory tracking only for machines still known to Settings or cloud boxes.
    pub(super) fn gx_store_retain_last_seen_machines(&mut self, keep: impl Fn(&str) -> bool) {
        self.gx_store.last_seen.retain_machines(keep);
    }

    /// A remote machine's rows moved, so its stored copy owes an update.
    ///
    /// CDXC:RemoteMachines 2026-09-21 WHY:
    /// **A Rust write was invisible to a client-storage service that was already running.** The
    /// service kept its own in-memory `rows` map and only re-read the database on a resync
    /// (`window.focus` and `pageshow`, `packages/client-storage/service.ts`). That was harmless
    /// because the one TypeScript reader of this key was `RemoteLastSeenStore.read()`, at the
    /// deleted sidebar page's construction, and the one lossy case (a mutation the page queued
    /// before a Rust write and drained after it) was bounded to a slightly older snapshot of the
    /// SAME machine from the SAME stream, which the "both sides write until the TypeScript writer is
    /// deleted" decision accepted. So this app is the later writer on the quit path rather than a
    /// guard on top of a guard, and with that page gone it is the key's only writer.
    pub(crate) fn gx_store_note_last_seen_change(
        &mut self,
        machine_id: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        let machine = MachineId::Remote(machine_id.to_string());
        // A machine whose rows ARE the stored copy has nothing to write back, and writing it would
        // restamp `updatedAt` on a cache row that has not changed since the previous run. A link's
        // rows have no notes (`from_read`), so they never replace a stored copy that has them.
        let Some(revision) = self
            .gx_store
            .core
            .presentation()
            .loaded(&machine)
            .filter(|loaded| !loaded.last_seen && !loaded.from_read)
            .map(|loaded| loaded.revision)
        else {
            return;
        };
        let now = Instant::now();
        if !self
            .gx_store
            .last_seen
            .mark_dirty(machine_id, revision, now)
        {
            return;
        }
        self.gx_store_book_last_seen_write(now, cx);
    }

    fn gx_store_book_last_seen_write(&mut self, now: Instant, cx: &mut gpui::Context<Self>) {
        let Some((booking, delay)) = self.gx_store.last_seen.schedule_timer(now) else {
            return;
        };
        let background = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            background.timer(delay).await;
            let _ = this.update(cx, |this, cx| {
                if this.gx_store.last_seen.booking != booking {
                    return;
                }
                this.gx_store.last_seen.booked_due = None;
                let now = Instant::now();
                let due = this.gx_store.last_seen.take_due_dirty(now);
                this.gx_store_build_last_seen_machines(&due, now);
                this.gx_store_run_last_seen_writes(cx);
                // Re-arm for any remaining dirty machines whose cooldown expires later.
                this.gx_store_book_last_seen_write(now, cx);
            });
        })
        .detach();
    }

    /// Captures the specified machines' live snapshots for background serialization.
    fn gx_store_build_last_seen_machines(&mut self, machines: &[String], now: Instant) {
        for machine_id in machines {
            let machine = MachineId::Remote(machine_id.clone());
            let started = Instant::now();
            let built = self
                .gx_store
                .core
                .presentation()
                .machine(&machine)
                .filter(|entry| {
                    entry
                        .loaded()
                        .is_some_and(|loaded| !loaded.last_seen && !loaded.from_read)
                })
                .and_then(|entry| entry.to_storage_snapshot())
                .map(|snapshot| (snapshot.revision, Arc::new(snapshot)));
            let Some((revision, snapshot)) = built else {
                continue;
            };
            let elapsed = started.elapsed().as_micros() as u64;
            self.gx_store.last_seen.record_built(
                machine_id.clone(),
                revision,
                snapshot,
                elapsed,
                now,
            );
        }
    }

    /// Flushes any pending dirty snapshot for a remote machine that just disconnected so its final
    /// live state is saved immediately without waiting for the rest of the 60-second steady-state
    /// window. Runs serialization and SQLite I/O on the background executor so disconnect never
    /// blocks the UI thread.
    pub(super) fn gx_store_flush_machine_last_seen(
        &mut self,
        machine_id: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        let now = Instant::now();
        let was_dirty = self.gx_store.last_seen.take_machine_dirty(machine_id);
        let machine = MachineId::Remote(machine_id.to_string());
        let has_unwritten_live_revision = self
            .gx_store
            .core
            .presentation()
            .loaded(&machine)
            .filter(|loaded| !loaded.last_seen && !loaded.from_read)
            .is_some_and(|loaded| {
                self.gx_store.last_seen.written_revision.get(machine_id) != Some(&loaded.revision)
            });
        if was_dirty || has_unwritten_live_revision {
            self.gx_store_build_last_seen_machines(&[machine_id.to_string()], now);
        }
        if self.gx_store.last_seen.owed.contains_key(machine_id) {
            self.gx_store_run_last_seen_writes(cx);
        }
    }

    /// Serializes and hands everything owed (not already in flight) to the door on the background
    /// executor.
    fn gx_store_run_last_seen_writes(&mut self, cx: &mut gpui::Context<Self>) {
        let dispatch = self.gx_store.last_seen.next_writes_to_dispatch();
        if dispatch.is_empty() {
            return;
        }
        let now_ms = super::host::now_ms() as i64;
        for (machine_id, snapshot, last_written) in dispatch {
            let background = cx.background_executor().clone();
            cx.spawn(async move |this, cx| {
                let attempted = snapshot.clone();
                let (bytes, fingerprint, result) = background
                    .spawn({
                        let machine_id = machine_id.clone();
                        async move {
                            persist_snapshot_with(
                                &machine_id,
                                &snapshot,
                                last_written,
                                now_ms,
                                |key, raw, now_ms| write_record(STORE, key, raw, now_ms),
                            )
                        }
                    })
                    .await;
                let _ = this.update(cx, |this, cx| {
                    this.gx_store_note_last_seen_write(
                        &machine_id,
                        &attempted,
                        bytes,
                        fingerprint,
                        result,
                        cx,
                    );
                });
            })
            .detach();
        }
    }

    /// What one storage attempt came back with. A refusal is not retried, because the payload does
    /// not shrink by trying again; a failure is, because it is a lock race.
    fn gx_store_note_last_seen_write(
        &mut self,
        machine_id: &str,
        attempted: &Arc<PresentationSnapshot>,
        bytes: usize,
        fingerprint: PayloadFingerprint,
        result: Result<RecordWrite, &'static str>,
        cx: &mut gpui::Context<Self>,
    ) {
        let completion = self.gx_store.last_seen.note_write_outcome(
            machine_id,
            attempted,
            bytes,
            fingerprint,
            result,
        );
        if let Some(bound) = completion.refused_bound {
            self.gx_store.diagnostics.remote_last_seen_refused(bound);
        }
        if let Some(code) = completion.failed_code {
            self.gx_store.diagnostics.remote_last_seen_failed(code);
        }
        if completion.dispatch_newer {
            self.gx_store_run_last_seen_writes(cx);
        } else if completion.retry {
            self.gx_store_book_last_seen_retry(cx);
        }
    }

    fn gx_store_book_last_seen_retry(&mut self, cx: &mut gpui::Context<Self>) {
        let background = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            background.timer(WRITE_RETRY).await;
            let _ = this.update(cx, |this, cx| {
                this.gx_store_run_last_seen_writes(cx);
            });
        })
        .detach();
    }

    /// Stores whatever the copies still owe, synchronously, on the quit path.
    ///
    /// A machine whose rows moved inside the 60-second steady-state window has not been built yet,
    /// and a build whose background write is still in flight or lost a lock race is still owed;
    /// flushing both synchronously here ensures the next launch always seeds from what the
    /// computer last showed before closing.
    pub(crate) fn gx_store_flush_last_seen_writes(&mut self) {
        let now = Instant::now();
        self.gx_store.last_seen.booking += 1;
        self.gx_store.last_seen.booked_due = None;
        let mut to_build: BTreeSet<String> = self
            .gx_store
            .last_seen
            .take_all_dirty()
            .into_iter()
            .collect();
        for (machine, entry) in self.gx_store.core.presentation().machines() {
            let Some(machine_id) = machine.remote_id() else {
                continue;
            };
            let Some(loaded) = entry.loaded() else {
                continue;
            };
            if loaded.last_seen || loaded.from_read {
                continue;
            }
            if self.gx_store.last_seen.written_revision.get(machine_id) != Some(&loaded.revision) {
                to_build.insert(machine_id.to_string());
            }
        }
        let to_build: Vec<String> = to_build.into_iter().collect();
        self.gx_store_build_last_seen_machines(&to_build, now);
        let owed: Vec<(String, Arc<PresentationSnapshot>)> = self
            .gx_store
            .last_seen
            .owed
            .iter()
            .map(|(machine_id, snapshot)| (machine_id.clone(), snapshot.clone()))
            .collect();
        let now_ms = super::host::now_ms() as i64;
        for (machine_id, snapshot) in owed {
            self.gx_store.last_seen.counters.attempts += 1;
            let last_written = self
                .gx_store
                .last_seen
                .last_written_hash
                .get(&machine_id)
                .copied();
            let (bytes, fingerprint, result) = persist_snapshot_with(
                &machine_id,
                &snapshot,
                last_written,
                now_ms,
                |key, raw, now_ms| write_record(STORE, key, raw, now_ms),
            );
            let writer = &mut self.gx_store.last_seen;
            writer.counters.largest_bytes = writer.counters.largest_bytes.max(bytes as u64);
            writer.owed.remove(&machine_id);
            writer.in_flight.remove(&machine_id);
            match result {
                Ok(RecordWrite::Stored) => {
                    writer.counters.writes += 1;
                    writer.last_written_hash.insert(machine_id, fingerprint);
                }
                Ok(RecordWrite::Unchanged) => {
                    writer.counters.unchanged += 1;
                    writer.last_written_hash.insert(machine_id, fingerprint);
                }
                Ok(RecordWrite::Refused(bound)) => {
                    writer.counters.refusals += 1;
                    self.gx_store.diagnostics.remote_last_seen_refused(bound);
                }
                Err(code) => {
                    writer.counters.failures += 1;
                    self.gx_store.diagnostics.remote_last_seen_failed(code);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use ghostex_client_storage::{RecordUsage, initialize_client_storage};
    use ghostex_gx_core::protocol::PresentationSnapshot;
    use ghostex_gx_core::snapshot_storage_json;
    use rusqlite::Connection;
    use serde_json::json;

    use super::{
        INITIAL_WRITE_DELAY, RemoteLastSeenWriter, STEADY_WRITE_INTERVAL, STORE, machine_key,
        payload_fingerprint, persist_snapshot_with,
    };
    use crate::app::gx_store::records_storage::RecordWrite;

    fn sample_snapshot(
        revision: i64,
        session_count: usize,
        title_pad: usize,
    ) -> PresentationSnapshot {
        let pad = "x".repeat(title_pad);
        let at = format!("2026-12-29T04:00:{:02}.000Z", revision.rem_euclid(60));
        let sessions: Vec<serde_json::Value> = (0..session_count)
            .map(|i| {
                json!({
                    "sessionId": format!("sess-{i:04}"),
                    "projectId": format!("proj-{:03}", i % 20),
                    "groupId": "default",
                    "kind": "agent",
                    "surface": "workspace",
                    "zmxName": format!("S90-{i:04}"),
                    "sortKey": format!("{i:06}"),
                    "visibleInSidebarByDefault": true,
                    "alias": format!("Session {i} rev {revision} {pad}"),
                    "activity": "working",
                    "lifecycleState": "running",
                    "createdAt": at,
                    "updatedAt": at
                })
            })
            .collect();
        let snap: PresentationSnapshot = serde_json::from_value(json!({
            "revision": revision,
            "generatedAt": at,
            "projects": [],
            "groups": [],
            "sessions": sessions
        }))
        .expect("sample presentation snapshot");
        assert_eq!(snap.skipped_row_count(), 0);
        assert_eq!(snap.sessions.rows.len(), session_count);
        snap
    }

    #[test]
    fn first_arrival_persists_quickly_and_coalesces_initial_burst() {
        let mut writer = RemoteLastSeenWriter::default();
        let t0 = Instant::now();

        // First live snapshot for a never-persisted machine gets fast 2s delay.
        assert!(writer.mark_dirty("m1", 1, t0));
        let (booking1, delay1) = writer.schedule_timer(t0).expect("initial timer booked");
        assert_eq!(delay1, INITIAL_WRITE_DELAY);

        // Rapid follow-up deltas within 2s do not reset the timer or starve the initial write.
        assert!(!writer.mark_dirty("m1", 2, t0 + Duration::from_millis(500)));
        assert!(
            writer
                .schedule_timer(t0 + Duration::from_millis(500))
                .is_none()
        );
        assert!(!writer.mark_dirty("m1", 3, t0 + Duration::from_millis(1_500)));
        assert!(
            writer
                .take_due_dirty(t0 + Duration::from_millis(1_999))
                .is_empty()
        );

        // At t0 + 2s the machine is due and persists once.
        assert_eq!(writer.booking, booking1);
        writer.booked_due = None;
        let due = writer.take_due_dirty(t0 + INITIAL_WRITE_DELAY);
        assert_eq!(due, vec!["m1".to_string()]);
    }

    #[test]
    fn continuous_updates_throttle_to_steady_window_without_starvation() {
        let mut writer = RemoteLastSeenWriter::default();
        let t0 = Instant::now();
        let mut db_writes = 0usize;
        let mut write_times_secs = Vec::new();

        // Simulate 10 minutes (600s) of updates arriving every 2 seconds.
        for step in 0..=300 {
            let revision = step as i64 + 1;
            let now = t0 + Duration::from_secs(step * 2);
            writer.mark_dirty("m7-arch", revision, now);
            let _ = writer.schedule_timer(now);

            // Fire timer whenever booked_due <= now.
            if writer.booked_due.is_some_and(|due| due <= now) {
                writer.booked_due = None;
                let due = writer.take_due_dirty(now);
                for machine_id in due {
                    let snap = Arc::new(sample_snapshot(revision, 2, 16));
                    writer.record_built(machine_id.clone(), revision, snap, 10, now);
                }
                for (machine_id, snap, last_written) in writer.next_writes_to_dispatch() {
                    let (bytes, fp, res) = persist_snapshot_with(
                        &machine_id,
                        &snap,
                        last_written,
                        step as i64 * 2000,
                        |_, _, _| {
                            db_writes += 1;
                            Ok(RecordWrite::Stored)
                        },
                    );
                    writer.note_write_outcome(&machine_id, &snap, bytes, fp, res);
                    write_times_secs.push(step * 2);
                }
                let _ = writer.schedule_timer(now);
            }
        }

        // Initial fast write at 2s, then at most once per 60s (62s, 122s, ..., 542s) = 10 writes
        // over 10 minutes (vs 300 writes under the old 2s delay), with zero starvation.
        assert_eq!(db_writes, 10);
        assert_eq!(
            write_times_secs,
            vec![2, 62, 122, 182, 242, 302, 362, 422, 482, 542]
        );
        assert_eq!(writer.counters.writes, 10);
    }

    #[test]
    fn new_machine_persists_fast_while_busy_machine_cools_down() {
        let mut writer = RemoteLastSeenWriter::default();
        let t0 = Instant::now();

        // Busy machine m1 completes initial write at t = 2s.
        assert!(writer.mark_dirty("m1", 1, t0));
        let _ = writer.schedule_timer(t0);
        writer.booked_due = None;
        let _ = writer.take_due_dirty(t0 + INITIAL_WRITE_DELAY);
        writer.record_built(
            "m1".into(),
            1,
            Arc::new(sample_snapshot(1, 1, 8)),
            5,
            t0 + INITIAL_WRITE_DELAY,
        );

        // m1 dirties again at t = 4s -> due at t = 62s.
        let t4 = t0 + Duration::from_secs(4);
        assert!(writer.mark_dirty("m1", 2, t4));
        let (booking_m1, delay_m1) = writer.schedule_timer(t4).expect("m1 cooldown booked");
        assert_eq!(delay_m1, STEADY_WRITE_INTERVAL - Duration::from_secs(2));

        // Brand-new machine m2 arrives at t = 10s -> must rebook earlier for t = 12s!
        let t10 = t0 + Duration::from_secs(10);
        assert!(writer.mark_dirty("m2", 1, t10));
        let (booking_m2, delay_m2) = writer.schedule_timer(t10).expect("rebooked earlier for m2");
        assert!(booking_m2 > booking_m1);
        assert_eq!(delay_m2, INITIAL_WRITE_DELAY);

        // At t = 12s only m2 is due; m1 stays queued until t = 62s.
        let t12 = t0 + Duration::from_secs(12);
        writer.booked_due = None;
        assert_eq!(writer.take_due_dirty(t12), vec!["m2".to_string()]);
        let (_, remaining) = writer.schedule_timer(t12).expect("m1 re-armed");
        assert_eq!(remaining, Duration::from_secs(50));
    }

    #[test]
    fn identical_payload_skips_sqlite_write_completely() {
        let mut writer = RemoteLastSeenWriter::default();
        let t0 = Instant::now();
        let snap = Arc::new(sample_snapshot(42, 4, 32));
        let raw = snapshot_storage_json(&snap);

        // Case 1: seeded from disk at launch with identical bytes -> 0 SQLite calls.
        writer.note_seeded_raw("m1", &raw);
        writer.record_built("m1".into(), 42, snap.clone(), 5, t0);
        let calls = Cell::new(0usize);
        for (machine_id, owed, last_written) in writer.next_writes_to_dispatch() {
            let (bytes, fp, res) =
                persist_snapshot_with(&machine_id, &owed, last_written, 1000, |_, _, _| {
                    calls.set(calls.get() + 1);
                    Ok(RecordWrite::Stored)
                });
            writer.note_write_outcome(&machine_id, &owed, bytes, fp, res);
        }
        assert_eq!(calls.get(), 0);
        assert_eq!(writer.counters.writes, 0);
        assert_eq!(writer.counters.unchanged, 1);

        // Case 2: changed snapshot writes once; re-persisting same snapshot skips SQLite.
        let snap2 = Arc::new(sample_snapshot(43, 4, 32));
        writer.record_built(
            "m1".into(),
            43,
            snap2.clone(),
            5,
            t0 + STEADY_WRITE_INTERVAL,
        );
        for (machine_id, owed, last_written) in writer.next_writes_to_dispatch() {
            let (bytes, fp, res) =
                persist_snapshot_with(&machine_id, &owed, last_written, 2000, |_, _, _| {
                    calls.set(calls.get() + 1);
                    Ok(RecordWrite::Stored)
                });
            assert_eq!(fp, payload_fingerprint(&snapshot_storage_json(&snap2)));
            writer.note_write_outcome(&machine_id, &owed, bytes, fp, res);
        }
        assert_eq!(calls.get(), 1);
        assert_eq!(writer.counters.writes, 1);

        // Re-submitting byte-identical snapshot (e.g. reconnect/flush) skips SQLite again.
        writer.record_built(
            "m1".into(),
            43,
            Arc::new(sample_snapshot(43, 4, 32)),
            5,
            t0 + STEADY_WRITE_INTERVAL * 2,
        );
        for (machine_id, owed, last_written) in writer.next_writes_to_dispatch() {
            let (bytes, fp, res) =
                persist_snapshot_with(&machine_id, &owed, last_written, 3000, |_, _, _| {
                    calls.set(calls.get() + 1);
                    Ok(RecordWrite::Stored)
                });
            writer.note_write_outcome(&machine_id, &owed, bytes, fp, res);
        }
        assert_eq!(calls.get(), 1);
        assert_eq!(writer.counters.unchanged, 2);
    }

    #[test]
    fn disconnect_quit_and_removal_preserve_correct_persistence() {
        let mut writer = RemoteLastSeenWriter::default();
        let t0 = Instant::now();

        // Initial write for m1 and m2 at t = 2s.
        let t2 = t0 + INITIAL_WRITE_DELAY;
        for id in ["m1", "m2", "m3"] {
            writer.record_built(id.into(), 1, Arc::new(sample_snapshot(1, 1, 8)), 5, t2);
            for (mid, snap, last) in writer.next_writes_to_dispatch() {
                let (bytes, fp, res) = persist_snapshot_with(&mid, &snap, last, 2000, |_, _, _| {
                    Ok(RecordWrite::Stored)
                });
                writer.note_write_outcome(&mid, &snap, bytes, fp, res);
            }
        }

        // All three dirty at t = 10s (inside their 60s cooldown, due at t = 62s).
        let t10 = t0 + Duration::from_secs(10);
        for id in ["m1", "m2", "m3"] {
            assert!(writer.mark_dirty(id, 2, t10));
        }

        // Disconnect on m1 bypasses cooldown immediately.
        assert!(writer.take_machine_dirty("m1"));
        assert!(!writer.take_machine_dirty("m1"));

        // Machine removal on m2 clears all tracking so it won't flush and re-add starts fresh.
        writer.forget_machine("m2");
        assert!(!writer.dirty.contains_key("m2"));
        assert!(!writer.last_written_hash.contains_key("m2"));
        assert!(!writer.last_write_at.contains_key("m2"));
        assert!(writer.mark_dirty("m2", 2, t10));
        assert_eq!(writer.dirty.get("m2"), Some(&(t10 + INITIAL_WRITE_DELAY)));
        writer.forget_machine("m2");

        // App quit flushes remaining dirty machine m3 regardless of cooldown.
        assert_eq!(writer.take_all_dirty(), vec!["m3".to_string()]);
        assert!(writer.dirty.is_empty());
    }

    #[cfg(target_os = "linux")]
    fn proc_self_io_wchar() -> Option<u64> {
        let content = std::fs::read_to_string("/proc/self/io").ok()?;
        content.lines().find_map(|line| {
            line.strip_prefix("wchar:")
                .and_then(|value| value.trim().parse::<u64>().ok())
        })
    }

    #[test]
    fn sqlite_write_volume_drops_dramatically_on_realistic_remote_snapshot() {
        // Construct a realistic ~1.9 MB remote PresentationSnapshot (matching Mac16's m7-arch).
        // 2,600 sessions serialize to ~1.91 MB JSON.
        let sample = sample_snapshot(1, 2_600, 1_200);
        let sample_bytes = snapshot_storage_json(&sample).len();
        assert!(
            sample_bytes > 1_800_000 && sample_bytes < 2_100_000,
            "expected ~1.9 MB realistic snapshot, got {sample_bytes} bytes"
        );

        let measure = |throttle: bool, duration_secs: u64| -> (usize, u64, u64, Option<u64>) {
            let dir = std::env::temp_dir().join(format!(
                "ghostex-remote-last-seen-bench-{}-{}",
                std::process::id(),
                if throttle { "after" } else { "before" }
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let db_path = dir.join("client-storage.sqlite3");
            let wal_path = dir.join("client-storage.sqlite3-wal");
            initialize_client_storage(&db_path, None, 0).unwrap();
            let db = Connection::open(&db_path).unwrap();
            db.execute_batch("PRAGMA synchronous=NORMAL; PRAGMA journal_size_limit=524288;")
                .unwrap();

            let mut usage = RecordUsage::new();
            let mut writer = RemoteLastSeenWriter::default();
            let t0 = Instant::now();
            let mut db_writes = 0usize;
            let mut serialized_written_bytes = 0u64;
            let mut sqlite_wal_and_checkpoint_bytes = 0u64;
            #[cfg(target_os = "linux")]
            let wchar_start = proc_self_io_wchar();

            let key = machine_key("remote-mwfwexu1-67e0e");
            let steps = duration_secs / 2;
            for step in 1..=steps {
                let now = t0 + Duration::from_secs(step * 2);
                let revision = step as i64;
                if throttle {
                    writer.mark_dirty("remote-mwfwexu1-67e0e", revision, now);
                    let _ = writer.schedule_timer(now);
                    if !writer.booked_due.is_some_and(|due| due <= now) {
                        continue;
                    }
                    writer.booked_due = None;
                    let due = writer.take_due_dirty(now);
                    if due.is_empty() {
                        continue;
                    }
                }
                let snap = Arc::new(sample_snapshot(revision, 2_600, 1_200));
                let last_written = if throttle {
                    writer.record_built(
                        "remote-mwfwexu1-67e0e".into(),
                        revision,
                        snap.clone(),
                        0,
                        now,
                    );
                    writer
                        .next_writes_to_dispatch()
                        .into_iter()
                        .next()
                        .and_then(|(_, _, fp)| fp)
                } else {
                    None
                };
                let (bytes, fp, res) = persist_snapshot_with(
                    "remote-mwfwexu1-67e0e",
                    &snap,
                    last_written,
                    step as i64 * 2000,
                    |k, raw, ts| {
                        assert_eq!(k, key);
                        db_writes += 1;
                        serialized_written_bytes += raw.len() as u64;
                        let wal_before = std::fs::metadata(&wal_path).map(|m| m.len()).unwrap_or(0);
                        let db_before = std::fs::metadata(&db_path).map(|m| m.len()).unwrap_or(0);
                        let tx = db.unchecked_transaction().map_err(|_| "begin")?;
                        let r = usage.write(&tx, STORE, k, raw, ts);
                        match r {
                            Ok(RecordWrite::Stored) => tx.commit().map_err(|_| "commit")?,
                            _ => tx.rollback().map_err(|_| "rollback")?,
                        }
                        let wal_after = std::fs::metadata(&wal_path).map(|m| m.len()).unwrap_or(0);
                        let db_after = std::fs::metadata(&db_path).map(|m| m.len()).unwrap_or(0);
                        // When WAL grows, the delta is newly appended WAL frames. When an
                        // auto-checkpoint truncates the WAL back to journal_size_limit, the
                        // previous WAL frames were written into the main DB plus the new row's
                        // WAL frames.
                        sqlite_wal_and_checkpoint_bytes += if wal_after > wal_before {
                            (wal_after - wal_before) + db_after.saturating_sub(db_before)
                        } else {
                            wal_before + raw.len() as u64 + db_after.saturating_sub(db_before)
                        };
                        r
                    },
                );
                if throttle {
                    writer.note_write_outcome("remote-mwfwexu1-67e0e", &snap, bytes, fp, res);
                    let _ = writer.schedule_timer(now);
                }
            }
            drop(db);
            #[cfg(target_os = "linux")]
            let wchar_delta = wchar_start
                .and_then(|start| proc_self_io_wchar().map(|end| end.saturating_sub(start)));
            #[cfg(not(target_os = "linux"))]
            let wchar_delta = None;
            let _ = std::fs::remove_dir_all(&dir);
            (
                db_writes,
                serialized_written_bytes,
                sqlite_wal_and_checkpoint_bytes,
                wchar_delta,
            )
        };

        // 2-minute window (60 updates arriving every 2s):
        // Before: 60 full ~1.9 MB SQLite writes.
        // After:  2 writes (t=4s initial + t=64s steady).
        let (before_writes, before_bytes, before_wal_bytes, before_wchar) = measure(false, 120);
        let (after_writes, after_bytes, after_wal_bytes, after_wchar) = measure(true, 120);
        eprintln!(
            "remote_last_seen 120s benchmark (snapshot={sample_bytes} B): BEFORE writes={before_writes} payload_bytes={before_bytes} wal_and_ckpt_bytes={before_wal_bytes} os_wchar={before_wchar:?} | AFTER writes={after_writes} payload_bytes={after_bytes} wal_and_ckpt_bytes={after_wal_bytes} os_wchar={after_wchar:?}"
        );
        assert_eq!(before_writes, 60);
        assert_eq!(after_writes, 2);
        assert!(
            after_bytes * 20 < before_bytes,
            "expected >20x write reduction: before={before_bytes} after={after_bytes}"
        );
        assert!(
            after_wal_bytes * 15 < before_wal_bytes,
            "expected >15x WAL+checkpoint write reduction: before={before_wal_bytes} after={after_wal_bytes}"
        );
        if let (Some(bw), Some(aw)) = (before_wchar, after_wchar) {
            assert!(
                aw * 10 < bw,
                "expected >10x OS SQLite+WAL write reduction: before={bw} after={aw}"
            );
        }
    }
}
