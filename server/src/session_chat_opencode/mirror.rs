use super::{decode_messages, error, safe_id, Client};
use crate::{domain::DomainStateError, session_chat::*, session_chat_options::*};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, OnceLock,
    },
    time::{Duration, Instant},
};

/// Total time limit for one background chunk of an OpenCode conversation refresh. Long histories
/// keep the pages already read and resume from the last cursor on the next pass so they still
/// arrive without stalling other chats. Interactive callers (`snapshot`, `Client::send`) do not
/// pass this limit so long chats can still send.
pub(crate) const BACKGROUND_FETCH_BUDGET: Duration = Duration::from_secs(15);
const BACKGROUND_BACKOFF_BASE: Duration = Duration::from_secs(15);
const BACKGROUND_BACKOFF_MAX: Duration = Duration::from_secs(120);
/// Shortest distance between two routine background reads of one conversation while it works;
/// slow histories wait at least as long as their last full read took (capped below), while turn
/// ends and prompt events bypass this cooldown immediately.
const BACKGROUND_MIN_INTERVAL: Duration = Duration::from_secs(2);
const BACKGROUND_MAX_INTERVAL: Duration = Duration::from_secs(120);
/// Maximum lifetime of saved partial pagination progress before starting over from page 1.
const MAX_PARTIAL_AGE: Duration = Duration::from_secs(600);
/// Conversations tracked for lightweight change checks and backoff before LRU eviction forgets them.
const MAX_TRACKED_SLOTS: usize = 256;
/// Full message snapshots kept in memory at once; older idle slots keep only their lightweight
/// summary and the mirror file on disk.
const MAX_FULL_SNAPSHOTS: usize = 32;
/// Maximum in-flight resumable partial histories kept in memory at once.
const MAX_PARTIAL_FETCHES: usize = 16;

#[derive(Clone)]
pub(crate) struct Snapshot {
    pub(crate) info: Value,
    pub(crate) messages: Vec<Value>,
    pub(crate) permissions: Vec<Value>,
    pub(crate) forms: Vec<Value>,
    /// Whether the lead conversation itself runs: it is in `/api/session/active`. A shell still
    /// running in it is not counted (CDXC:SessionStatus 2026-11-26 at `fetch_lead_summary`).
    pub(crate) working: bool,
}

#[derive(Clone, PartialEq)]
pub(crate) struct LeadSummary {
    pub(crate) info: Value,
    pub(crate) permissions: Vec<Value>,
    pub(crate) forms: Vec<Value>,
    pub(crate) working: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MirrorRefresh {
    /// Already fresh, pacing-cooled, or confirmed unchanged without rewriting the mirror file.
    Unchanged,
    /// Skipped because an earlier background read failed without progress and backoff has not
    /// elapsed.
    BackedOff,
    /// Made page progress within the chunk budget (or another refresher is currently fetching this
    /// conversation); saved cursor progress will resume on the next pass without failure backoff.
    InProgress,
    /// Fetched from OpenCode and wrote a changed mirror file to disk.
    Updated,
}

struct PartialFetch {
    progress: super::client::MessagePageProgress,
    /// The small endpoints as they were before the first page: what this read is known to cover.
    started_summary: LeadSummary,
    started_ticket: u64,
    started_urgent: u64,
    started_at: Instant,
    elapsed: Duration,
    started_changes: u64,
    started_invalidation: u64,
    started_connect_gen: u64,
    started_rewrites: u64,
}

#[derive(Default)]
struct Cached {
    snapshot: Option<Arc<Snapshot>>,
    /// The small endpoints before the first page of the last full read. Only that read sets it, so
    /// `idle_unchanged` never compares with a state whose messages were not read.
    summary: Option<LeadSummary>,
    /// The small endpoints as last read by anyone (`lead_summary`).
    lead: Option<LeadSummary>,
    lead_fetched: Option<Instant>,
    lead_changes: u64,
    fetched: Option<Instant>,
    /// `events::follow` when this snapshot or summary was last read/revalidated.
    changes: u64,
    /// `Slot::invalidation` observed at the start of the last fetch.
    invalidation: u64,
    /// Combined urgent counter (`Slot::urgent + events::urgent_seq`) last satisfied.
    urgent_seen: u64,
    /// When the last full message fetch finished, and how long all its chunks took.
    last_background_read: Option<Instant>,
    last_fetch_duration: Duration,
    /// Saved page progress from a slow conversation whose chunk budget expired mid-pagination.
    partial: Option<PartialFetch>,
    /// Failure backoff for bounded background refreshes that made zero progress.
    consecutive_failures: u32,
    retry_after: Option<Instant>,
    failed_invalidation: u64,
    failed_connect_generation: u64,
    failed_events_urgent: u64,
    /// Last access time for LRU eviction of full snapshots and slots.
    last_used: Option<Instant>,
}

#[derive(Default)]
struct Slot {
    /// Incremented lock-free by `invalidate(id)` so invalidation never blocks behind a slow fetch
    /// and an invalidation arriving mid-fetch is never overwritten when that fetch finishes.
    invalidation: AtomicU64,
    /// Incremented lock-free by `request_confirmation(id)`, so a finished turn's read bypasses
    /// per-chat pacing without resetting real failure backoff. Its value is that request's ticket.
    urgent: AtomicU64,
    /// The newest ticket a delivery still waits for (`0`: none).
    awaited: AtomicU64,
    /// Since when every attempt to reach OpenCode for this conversation failed.
    unreachable_since: Mutex<Option<Instant>>,
    /// Readable while a fetch holds `state`.
    covered: Mutex<Covered>,
    state: Mutex<Cached>,
}

type Cache = Mutex<HashMap<String, Arc<Slot>>>;
static CACHE: OnceLock<Cache> = OnceLock::new();

fn slot(id: &str) -> Arc<Slot> {
    let mut cache = CACHE
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if !cache.contains_key(id) && cache.len() >= MAX_TRACKED_SLOTS {
        let oldest = cache
            .iter()
            .filter(|(_, entry)| Arc::strong_count(entry) == 1)
            .filter_map(|(key, entry)| {
                entry
                    .state
                    .try_lock()
                    .ok()
                    .map(|entry| (key.clone(), entry.last_used.or(entry.fetched)))
            })
            .min_by_key(|(_, at)| *at)
            .map(|(key, _)| key);
        if let Some(oldest) = oldest {
            cache.remove(&oldest);
            super::events::forget(&oldest);
        }
    }
    cache.entry(id.into()).or_default().clone()
}

fn trim_full_snapshots(keep_id: &str) {
    let cache = CACHE
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let mut held: Vec<(Option<Instant>, Arc<Slot>)> = Vec::new();
    let mut partials: Vec<(Instant, Arc<Slot>)> = Vec::new();
    let mut kept_has_snapshot = false;
    let mut kept_has_partial = false;
    for (key, entry) in cache.iter() {
        let Ok(state) = entry.state.try_lock() else {
            continue;
        };
        if state.snapshot.is_some() {
            if key == keep_id {
                kept_has_snapshot = true;
            } else {
                held.push((state.last_used.or(state.fetched), Arc::clone(entry)));
            }
        }
        if let Some(partial) = state.partial.as_ref() {
            if key == keep_id {
                kept_has_partial = true;
            } else {
                partials.push((partial.started_at, Arc::clone(entry)));
            }
        }
    }
    drop(cache);
    let total = held.len() + usize::from(kept_has_snapshot);
    if total > MAX_FULL_SNAPSHOTS {
        let drop_count = total - MAX_FULL_SNAPSHOTS;
        held.sort_by_key(|(at, _)| *at);
        for (_, entry) in held.into_iter().take(drop_count) {
            let guard = entry.state.try_lock();
            if let Ok(mut state) = guard {
                state.snapshot = None;
            }
        }
    }
    let total_partials = partials.len() + usize::from(kept_has_partial);
    if total_partials > MAX_PARTIAL_FETCHES {
        let drop_count = total_partials - MAX_PARTIAL_FETCHES;
        partials.sort_by_key(|(at, _)| *at);
        for (_, entry) in partials.into_iter().take(drop_count) {
            let guard = entry.state.try_lock();
            if let Ok(mut state) = guard {
                state.partial = None;
            }
        }
    }
}

pub(crate) fn invalidate(id: &str) {
    let entry = slot(id);
    entry.invalidation.fetch_add(1, Ordering::AcqRel);
    entry.urgent.fetch_add(1, Ordering::AcqRel);
    let guard = entry.state.try_lock();
    if let Ok(mut state) = guard {
        state.fetched = None;
        state.lead_fetched = None;
        state.partial = None;
        state.last_background_read = None;
        state.retry_after = None;
        state.consecutive_failures = 0;
    }
}

/// What the mirror file is known to cover, for a delivery that must not send an interim line as a
/// finished turn's report.
#[derive(Clone, Copy, Default)]
struct Covered {
    /// The last complete read, as OpenCode stood before its first page.
    read: Option<CoveredRead>,
    /// The conversation as last seen by anyone.
    seen: Option<LeadPoint>,
}

#[derive(Clone, Copy)]
struct CoveredRead {
    ticket: u64,
    at: LeadPoint,
}

#[derive(Clone, Copy)]
struct LeadPoint {
    /// OpenCode works on it by itself. A turn that waits for an approval or an answer stays in its
    /// active set, but nothing goes on there until somebody answers.
    working: bool,
    idle: Option<i64>,
}

impl LeadPoint {
    fn of(summary: &LeadSummary) -> Self {
        Self {
            working: summary.working && summary.permissions.is_empty() && summary.forms.is_empty(),
            idle: summary.info["time"]["idle"].as_i64(),
        }
    }
}

/// Where the complete read a delivery asked for stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Confirmation {
    /// A complete read that started after the request is on disk and its turn is over. `at`: when
    /// that turn ended (ms).
    Ended {
        at: Option<i64>,
    },
    /// The same, but the turn is not over: OpenCode works on it, or never marked its end.
    StillOpen {
        working: bool,
    },
    Waiting {
        unreachable_since: Option<Instant>,
    },
    /// The conversation's slot was evicted meanwhile: ask again.
    Forgotten,
}

/// Asks the background refresher for a complete read of `id` that starts from now on. Its
/// `confirmation` is checked with the returned ticket. Never asks OpenCode itself.
pub(crate) fn request_confirmation(id: &str) -> u64 {
    let entry = slot(id);
    let ticket = entry.urgent.fetch_add(1, Ordering::AcqRel) + 1;
    entry.awaited.store(ticket, Ordering::Release);
    ticket
}

pub(crate) fn confirmation(id: &str, ticket: u64) -> Confirmation {
    let entry = slot(id);
    if entry.urgent.load(Ordering::Acquire) < ticket {
        return Confirmation::Forgotten;
    }
    let covered = *entry.covered.lock().unwrap_or_else(|e| e.into_inner());
    let unreachable_since = *entry
        .unreachable_since
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    // A later turn that somebody already saw end is not in the file yet.
    let behind = |read: &CoveredRead| covered.seen.is_some_and(|seen| read.at.idle < seen.idle);
    match covered.read {
        Some(read)
            if read.ticket >= ticket
                && !behind(&read)
                && !(read.at.working && unreachable_since.is_some()) =>
        {
            if read.at.working {
                Confirmation::StillOpen { working: true }
            } else if mirror_turn_open(&mirror_path(id)) {
                Confirmation::StillOpen { working: false }
            } else {
                Confirmation::Ended { at: read.at.idle }
            }
        }
        _ => Confirmation::Waiting { unreachable_since },
    }
}

/// When the turn the mirror file ends with ended (ms), if the file reaches the last end anyone saw
/// in OpenCode. For a service that went away after the turn was read.
pub(crate) fn covered_turn_end(id: &str) -> Option<i64> {
    let covered = *slot(id).covered.lock().unwrap_or_else(|e| e.into_inner());
    let (read, seen) = (covered.read?.at, covered.seen?);
    (!read.working
        && !seen.working
        && read.idle >= seen.idle
        && !mirror_turn_open(&mirror_path(id)))
    .then_some(read.idle)
    .flatten()
}

/// Whether a delivery waited for the read that just finished; true once per request.
pub(crate) fn take_awaited_confirmation(id: &str) -> bool {
    let entry = slot(id);
    let awaited = entry.awaited.load(Ordering::Acquire);
    let read = entry.covered.lock().unwrap_or_else(|e| e.into_inner()).read;
    awaited != 0
        && read.is_some_and(|read| read.ticket >= awaited)
        && entry
            .awaited
            .compare_exchange(awaited, 0, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
}

/// Whether the mirror file's newest turn has not ended. Its last line, a short one, says so
/// (`write_mirror_to`).
fn mirror_turn_open(path: &Path) -> bool {
    use std::io::{Read, Seek, SeekFrom};
    const TAIL: u64 = 4096;
    let tail = || -> std::io::Result<Vec<u8>> {
        let mut file = fs::File::open(path)?;
        let length = file.metadata()?.len();
        file.seek(SeekFrom::Start(length.saturating_sub(TAIL)))?;
        let mut bytes = Vec::new();
        file.take(TAIL).read_to_end(&mut bytes)?;
        Ok(bytes)
    };
    tail()
        .unwrap_or_default()
        .rsplit(|byte| *byte == b'\n')
        .find(|line| !line.is_empty())
        .and_then(|line| serde_json::from_slice::<Value>(line).ok())
        .is_some_and(|line| line["opencodeLifecycle"]["state"] == "working")
}

fn note_unreachable(entry: &Slot) {
    entry
        .unreachable_since
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get_or_insert_with(Instant::now);
}

/// Lets OpenCode be unreachable for `by` longer. Returns whether it is unreachable at all.
#[cfg(test)]
pub(crate) fn age_unreachable_for_test(id: &str, by: Duration) -> bool {
    let entry = slot(id);
    let mut since = entry
        .unreachable_since
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    *since = since.and_then(|since| since.checked_sub(by));
    since.is_some()
}

fn note_seen(entry: &Slot, summary: &LeadSummary) {
    *entry
        .unreachable_since
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = None;
    entry.covered.lock().unwrap_or_else(|e| e.into_inner()).seen = Some(LeadPoint::of(summary));
}

fn note_covered(entry: &Slot, ticket: u64, started: &LeadSummary) {
    entry.covered.lock().unwrap_or_else(|e| e.into_inner()).read = Some(CoveredRead {
        ticket,
        at: LeadPoint::of(started),
    });
}

fn background_cooldown(cached: &Cached) -> Duration {
    cached
        .last_fetch_duration
        .clamp(BACKGROUND_MIN_INTERVAL, BACKGROUND_MAX_INTERVAL)
}

fn backoff_reset(
    cached: &Cached,
    inv: u64,
    stream_connected: bool,
    connect_gen: u64,
    events_urgent: u64,
) -> bool {
    inv != cached.failed_invalidation
        || events_urgent != cached.failed_events_urgent
        || (stream_connected && connect_gen != cached.failed_connect_generation)
}

/// Non-blocking scheduling hint for the background mirror refresher:
/// `(skip_now, priority_tier, consecutive_failures)`.
/// Priority tiers: `0` = urgent & healthy, `1` = healthy, `2` = resumable partial, `3` = retrying.
pub(crate) fn background_retry_priority(id: &str) -> (bool, u8, u32) {
    let cache = CACHE
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let Some(entry) = cache.get(id).cloned() else {
        return (false, 1, 0);
    };
    drop(cache);
    let inv = entry.invalidation.load(Ordering::Acquire);
    let slot_urgent = entry.urgent.load(Ordering::Acquire);
    let connected = super::events::connected();
    let connect_gen = super::events::connect_generation();
    let changes = super::events::follow(id);
    let events_urgent = super::events::urgent_seq(id);
    let urgent = slot_urgent.wrapping_add(events_urgent);
    let guard = entry.state.try_lock();
    let Ok(state) = guard else {
        return (true, 3, 0);
    };
    let reset = backoff_reset(&state, inv, connected, connect_gen, events_urgent);
    if !reset
        && state
            .retry_after
            .is_some_and(|until| Instant::now() < until)
    {
        return (true, 3, state.consecutive_failures);
    }
    let failures = if reset { 0 } else { state.consecutive_failures };
    if state.partial.is_some() {
        return (false, 2, failures);
    }
    let invalidated = state.fetched.is_none() || state.invalidation != inv;
    let urgent_changed = state.urgent_seen != urgent;
    let freshness = freshness_for(connected);
    if !invalidated && !urgent_changed {
        if state.changes == changes && state.fetched.is_some_and(|at| at.elapsed() < freshness) {
            return (true, 1, failures);
        }
        if state.changes != changes
            && state
                .last_background_read
                .is_some_and(|at| at.elapsed() < background_cooldown(&state))
        {
            return (true, 1, failures);
        }
    }
    let tier = if failures > 0 {
        3
    } else if urgent_changed {
        0
    } else {
        1
    };
    (false, tier, failures)
}

fn backoff_delay(consecutive_failures: u32, base: Duration, max: Duration) -> Duration {
    let shift = consecutive_failures.saturating_sub(1).min(10);
    let factor = 1u32.checked_shl(shift).unwrap_or(u32::MAX);
    base.saturating_mul(factor).min(max)
}

/// How long a read stays current. While the event stream is connected it reports every change,
/// so the limit only bounds the cost of an event kind this reader does not know.
fn freshness_for(stream_connected: bool) -> Duration {
    if stream_connected {
        Duration::from_secs(15)
    } else {
        Duration::from_millis(500)
    }
}

fn fetch_lead_summary(
    client: &Client,
    id: &str,
    deadline: Option<Instant>,
) -> Result<LeadSummary, DomainStateError> {
    let info = client.session_until(id, "", "GET", None, deadline)?["data"].clone();
    if info["id"].as_str() != Some(id) {
        return Err(error("OpenCode returned a different session."));
    }
    let permissions = client.session_until(id, "/permission", "GET", None, deadline)?["data"]
        .as_array()
        .cloned()
        .ok_or_else(|| error("Invalid OpenCode permissions response."))?;
    let forms = client.session_until(id, "/form", "GET", None, deadline)?["data"]
        .as_array()
        .cloned()
        .ok_or_else(|| error("Invalid OpenCode forms response."))?;
    // CDXC:SessionStatus 2026-11-26 WHY:
    // GitHub #721: finished OpenCode sessions read as working everywhere (the sidebar, `ghostex sessions`, the close prompt's "in the middle of a turn"), and sessions two weeks old kept getting a fresh `workingStartedAt`. A shell left running after the turn (a `shell` message with status `running`, which OpenCode 2.3.2 marks `metadata.background` and leaves out of `/api/session/active`) counted as working here. So the turn observer (opencode_turn_activity.rs) sent `SessionBusy` a few seconds after anything set the session idle, and never sent the `Stop` that ends it. A background shell after the turn is not working (CDXC:SessionStatus 2026-09-22 in presentation/session_attributes.rs), so only the conversation's own run counts. Interrupt and resolve still stop those shells (prompts.rs `stop_session_shells`).
    let active = client.request_until("GET", "/api/session/active", None, deadline)?;
    let working = active["data"].get(id).is_some();
    Ok(LeadSummary {
        info,
        permissions,
        forms,
        working,
    })
}

/// Reads only the four small O(1) endpoints (`info`, `/permission`, `/form`, `/api/session/active`)
/// without fetching message pages and without blocking behind an active background message fetch.
/// Used by `opencode_turn_activity.rs` so long histories never stall `SessionBusy` / `Stop`.
pub(crate) fn lead_summary(id: &str, force_fresh: bool) -> Result<LeadSummary, DomainStateError> {
    if !safe_id(id) {
        return Err(error("Invalid OpenCode session ID."));
    }
    super::events::ensure_started();
    lead_summary_with(
        id,
        force_fresh,
        super::events::connected(),
        Client::discover,
    )
}

fn lead_summary_with(
    id: &str,
    force_fresh: bool,
    stream_connected: bool,
    discover: impl FnOnce() -> Result<Client, DomainStateError>,
) -> Result<LeadSummary, DomainStateError> {
    let changes = super::events::follow(id);
    let entry = slot(id);
    let inv = entry.invalidation.load(Ordering::Acquire);
    if !force_fresh {
        let freshness = freshness_for(stream_connected);
        let guard = entry.state.try_lock();
        if let Ok(state) = guard {
            let valid = state.invalidation == inv
                && state.lead_changes == changes
                && state
                    .lead_fetched
                    .is_some_and(|at| at.elapsed() < freshness);
            if valid {
                if let Some(summary) = state.lead.clone() {
                    return Ok(summary);
                }
            }
        }
    }
    let summary = discover()
        .and_then(|client| {
            fetch_lead_summary(&client, id, Some(Instant::now() + BACKGROUND_FETCH_BUDGET))
        })
        .inspect_err(|_| note_unreachable(&entry))?;
    note_seen(&entry, &summary);
    let guard = entry.state.try_lock();
    if let Ok(mut state) = guard {
        state.lead = Some(summary.clone());
        state.lead_fetched = Some(Instant::now());
        state.lead_changes = changes;
        state.last_used = Some(Instant::now());
    }
    Ok(summary)
}

struct FetchResult {
    snapshot: Option<Arc<Snapshot>>,
    mirror_updated: bool,
    backed_off: bool,
    in_progress: bool,
}

#[derive(Clone, Copy)]
struct FetchOptions {
    need_snapshot: bool,
    is_background: bool,
    budget: Option<Duration>,
    respect_backoff: bool,
    record_backoff: Option<(Duration, Duration)>,
    stream_connected: bool,
    changes: u64,
    connect_gen: u64,
    events_urgent: u64,
    rewrites: u64,
}

fn record_backoff_failure(
    cached: &mut Cached,
    inv: u64,
    stream_connected: bool,
    connect_gen: u64,
    events_urgent: u64,
    backoff: Option<(Duration, Duration)>,
) {
    let Some((base, max)) = backoff else {
        return;
    };
    if backoff_reset(cached, inv, stream_connected, connect_gen, events_urgent) {
        cached.consecutive_failures = 0;
    }
    cached.consecutive_failures = cached.consecutive_failures.saturating_add(1);
    cached.retry_after =
        Some(Instant::now() + backoff_delay(cached.consecutive_failures, base, max));
    cached.failed_invalidation = inv;
    cached.failed_connect_generation = connect_gen;
    cached.failed_events_urgent = events_urgent;
}

/// CDXC:SessionChat 2026-12-30 WHY:
/// Reading a long OpenCode conversation fetches 200 records per page from the first message on.
/// Keeping full snapshots in `Arc<Snapshot>` avoids copying the whole history on cache hits,
/// keeping lightweight `LeadSummary` metadata lets an idle conversation whose SSE event stream
/// stayed connected with no reported change confirm nothing moved with O(1) session/active/prompt
/// checks instead of re-reading every message page every 15 seconds, and saving partial cursor
/// progress lets long histories (>15s) finish across chunks without discarding work or stalling
/// other chats. Background refreshes skip delta-only mirror rewrites and respect per-chat pacing
/// (`max(2s, last_fetch_duration)`), while turn-end / prompt events and explicit `invalidate(id)`
/// run immediately (`opencode_turn_activity.rs`, `prompts.rs`, `controls.rs`).
fn fetch_or_revalidate(
    id: &str,
    path: &Path,
    options: FetchOptions,
    discover: impl FnOnce() -> Result<Client, DomainStateError>,
) -> Result<FetchResult, DomainStateError> {
    if !safe_id(id) {
        return Err(error("Invalid OpenCode session ID."));
    }
    let entry = slot(id);
    let inv = entry.invalidation.load(Ordering::Acquire);
    let ticket = entry.urgent.load(Ordering::Acquire);
    let urgent = ticket.wrapping_add(options.events_urgent);
    let mut cached = entry.state.lock().unwrap_or_else(|e| e.into_inner());
    cached.last_used = Some(Instant::now());

    // Drop any partial progress that was invalidated, reconnected, rewritten, or too old.
    if let Some(partial) = cached.partial.as_ref() {
        let valid = partial.started_invalidation == inv
            && partial.started_connect_gen == options.connect_gen
            && partial.started_rewrites == options.rewrites
            && partial.started_at.elapsed() <= MAX_PARTIAL_AGE;
        if !valid {
            cached.partial = None;
        }
    }

    let has_partial = cached.partial.is_some();
    let invalidated = cached.fetched.is_none() || cached.invalidation != inv;
    let urgent_changed = cached.urgent_seen != urgent;
    let freshness = freshness_for(options.stream_connected);
    // A delivery's request is answered by asking OpenCode, never by a read that began before it.
    if !has_partial
        && !invalidated
        && !(options.is_background && urgent_changed)
        && cached.changes == options.changes
        && cached.fetched.is_some_and(|at| at.elapsed() < freshness)
    {
        if options.is_background && !options.need_snapshot && path.is_file() {
            return Ok(FetchResult {
                snapshot: None,
                mirror_updated: false,
                backed_off: false,
                in_progress: false,
            });
        }
        let (live, live_changed) = super::events::live(id, None);
        if options.need_snapshot {
            if let Some(snapshot) = cached.snapshot.as_ref().map(Arc::clone) {
                let mirror_updated = if live_changed || !path.is_file() {
                    write_mirror_to(path, &snapshot, &live).map_err(|e| {
                        error(format!("Could not update the OpenCode transcript: {e}"))
                    })?
                } else {
                    false
                };
                return Ok(FetchResult {
                    snapshot: Some(snapshot),
                    mirror_updated,
                    backed_off: false,
                    in_progress: false,
                });
            }
        } else if !live_changed && path.is_file() {
            return Ok(FetchResult {
                snapshot: None,
                mirror_updated: false,
                backed_off: false,
                in_progress: false,
            });
        } else if let Some(snapshot) = cached.snapshot.as_ref().map(Arc::clone) {
            let mirror_updated = write_mirror_to(path, &snapshot, &live)
                .map_err(|e| error(format!("Could not update the OpenCode transcript: {e}")))?;
            return Ok(FetchResult {
                snapshot: None,
                mirror_updated,
                backed_off: false,
                in_progress: false,
            });
        }
    }

    // Per-chat pacing for routine background updates while a chat works: wait at least
    // `max(2s, last_fetch_duration)` between full reads, while turn ends, prompts, and explicit
    // delivery checks bypass the cooldown immediately.
    if options.is_background
        && !options.need_snapshot
        && !has_partial
        && !invalidated
        && !urgent_changed
        && cached.changes != options.changes
        && path.is_file()
        && cached
            .last_background_read
            .is_some_and(|at| at.elapsed() < background_cooldown(&cached))
    {
        return Ok(FetchResult {
            snapshot: None,
            mirror_updated: false,
            backed_off: false,
            in_progress: false,
        });
    }

    if options.respect_backoff {
        let reset = backoff_reset(
            &cached,
            inv,
            options.stream_connected,
            options.connect_gen,
            options.events_urgent,
        );
        if !reset
            && cached
                .retry_after
                .is_some_and(|until| Instant::now() < until)
        {
            if !options.need_snapshot {
                return Ok(FetchResult {
                    snapshot: None,
                    mirror_updated: false,
                    backed_off: true,
                    in_progress: false,
                });
            }
            if let Some(snapshot) = cached.snapshot.as_ref().map(Arc::clone) {
                return Ok(FetchResult {
                    snapshot: Some(snapshot),
                    mirror_updated: false,
                    backed_off: true,
                    in_progress: false,
                });
            }
            return Err(error(
                "OpenCode conversation refresh is waiting after a failed read.",
            ));
        }
    }

    let attempt_started = Instant::now();
    let deadline = options.budget.map(|budget| attempt_started + budget);
    let client = match discover() {
        Ok(client) => client,
        Err(err) => {
            note_unreachable(&entry);
            record_backoff_failure(
                &mut cached,
                inv,
                options.stream_connected,
                options.connect_gen,
                options.events_urgent,
                options.record_backoff,
            );
            return Err(err);
        }
    };
    let summary = match fetch_lead_summary(&client, id, deadline) {
        Ok(summary) => summary,
        Err(err) => {
            note_unreachable(&entry);
            record_backoff_failure(
                &mut cached,
                inv,
                options.stream_connected,
                options.connect_gen,
                options.events_urgent,
                options.record_backoff,
            );
            return Err(err);
        }
    };
    note_seen(&entry, &summary);
    cached.lead = Some(summary.clone());
    cached.lead_fetched = Some(Instant::now());
    cached.lead_changes = options.changes;
    let idle_unchanged = !has_partial
        && !invalidated
        && options.stream_connected
        && cached.changes == options.changes
        && cached.summary.as_ref() == Some(&summary)
        && !summary.working
        && summary.permissions.is_empty()
        && summary.forms.is_empty()
        && path.is_file();
    if idle_unchanged {
        let now = Instant::now();
        note_covered(&entry, ticket, &summary);
        cached.fetched = Some(now);
        cached.invalidation = inv;
        cached.urgent_seen = urgent;
        cached.consecutive_failures = 0;
        cached.retry_after = None;
        if options.is_background && !options.need_snapshot {
            return Ok(FetchResult {
                snapshot: None,
                mirror_updated: false,
                backed_off: false,
                in_progress: false,
            });
        }
        let (live, live_changed) = super::events::live(id, None);
        if options.need_snapshot {
            if let Some(snapshot) = cached.snapshot.as_ref().map(Arc::clone) {
                let mirror_updated = if live_changed {
                    write_mirror_to(path, &snapshot, &live).map_err(|e| {
                        error(format!("Could not update the OpenCode transcript: {e}"))
                    })?
                } else {
                    false
                };
                return Ok(FetchResult {
                    snapshot: Some(snapshot),
                    mirror_updated,
                    backed_off: false,
                    in_progress: false,
                });
            }
        } else if !live_changed {
            return Ok(FetchResult {
                snapshot: None,
                mirror_updated: false,
                backed_off: false,
                in_progress: false,
            });
        }
    }

    let existing_partial = cached.partial.take();
    let resume;
    let partial_started_at;
    let prev_elapsed;
    let started_changes;
    let started_summary;
    let started_ticket;
    let started_urgent;
    match existing_partial {
        Some(partial) => {
            resume = Some(partial.progress);
            partial_started_at = partial.started_at;
            prev_elapsed = partial.elapsed;
            started_changes = partial.started_changes;
            started_summary = partial.started_summary;
            started_ticket = partial.started_ticket;
            started_urgent = partial.started_urgent;
        }
        None => {
            resume = None;
            partial_started_at = attempt_started;
            prev_elapsed = Duration::ZERO;
            started_changes = options.changes;
            started_summary = summary.clone();
            started_ticket = ticket;
            started_urgent = urgent;
        }
    }
    let messages = match client.messages_until_resumable(id, deadline, resume) {
        Ok(super::client::MessagesFetch::Complete(messages)) => messages,
        Ok(super::client::MessagesFetch::Partial {
            progress,
            failed,
            error: err,
        }) => {
            cached.partial = Some(PartialFetch {
                progress,
                started_summary,
                started_ticket,
                started_urgent,
                started_at: partial_started_at,
                elapsed: prev_elapsed.saturating_add(attempt_started.elapsed()),
                started_changes,
                started_invalidation: inv,
                started_connect_gen: options.connect_gen,
                started_rewrites: options.rewrites,
            });
            if failed {
                // The pages read so far stay; the failed one is asked for again after the wait.
                record_backoff_failure(
                    &mut cached,
                    inv,
                    options.stream_connected,
                    options.connect_gen,
                    options.events_urgent,
                    options.record_backoff,
                );
            } else {
                cached.consecutive_failures = 0;
                cached.retry_after = None;
            }
            drop(cached);
            trim_full_snapshots(id);
            if failed || options.need_snapshot {
                return Err(err);
            }
            return Ok(FetchResult {
                snapshot: None,
                mirror_updated: false,
                backed_off: false,
                in_progress: true,
            });
        }
        Err(err) => {
            cached.partial = None;
            record_backoff_failure(
                &mut cached,
                inv,
                options.stream_connected,
                options.connect_gen,
                options.events_urgent,
                options.record_backoff,
            );
            return Err(err);
        }
    };

    let total_elapsed = prev_elapsed.saturating_add(attempt_started.elapsed());
    let snapshot = Arc::new(Snapshot {
        info: summary.info.clone(),
        messages,
        permissions: summary.permissions.clone(),
        forms: summary.forms.clone(),
        working: summary.working,
    });
    let (live, _) = super::events::live(id, Some(&snapshot.messages));
    let mirror_updated = write_mirror_to(path, &snapshot, &live)
        .map_err(|e| error(format!("Could not update the OpenCode transcript: {e}")))?;
    let now = Instant::now();
    cached.snapshot = Some(Arc::clone(&snapshot));
    note_covered(&entry, started_ticket, &started_summary);
    cached.summary = Some(started_summary);
    cached.fetched = Some(now);
    // Read before the first chunk's requests, so a change reported while they ran makes the next
    // read refetch.
    cached.changes = started_changes;
    cached.invalidation = inv;
    // The same for a turn's end or a delivery's request that came while it ran.
    cached.urgent_seen = started_urgent;
    cached.last_background_read = Some(now);
    cached.last_fetch_duration = total_elapsed;
    cached.partial = None;
    cached.consecutive_failures = 0;
    cached.retry_after = None;
    drop(cached);
    trim_full_snapshots(id);
    Ok(FetchResult {
        snapshot: options.need_snapshot.then_some(snapshot),
        mirror_updated,
        backed_off: false,
        in_progress: false,
    })
}

pub(crate) fn snapshot(id: &str) -> Result<Arc<Snapshot>, DomainStateError> {
    if !safe_id(id) {
        return Err(error("Invalid OpenCode session ID."));
    }
    super::events::ensure_started();
    let changes = super::events::follow(id);
    let result = fetch_or_revalidate(
        id,
        &mirror_path(id),
        FetchOptions {
            need_snapshot: true,
            is_background: false,
            budget: None,
            respect_backoff: false,
            record_backoff: None,
            stream_connected: super::events::connected(),
            changes,
            connect_gen: super::events::connect_generation(),
            events_urgent: super::events::urgent_seq(id),
            rewrites: super::events::rewrite_seq(id),
        },
        Client::discover,
    )?;
    result
        .snapshot
        .ok_or_else(|| error("Could not read the OpenCode conversation."))
}

/// Bounded background snapshot read for periodic observers (`opencode_turn_activity.rs` child check).
pub(crate) fn snapshot_background(id: &str) -> Result<Arc<Snapshot>, DomainStateError> {
    snapshot_with_budget(
        id,
        BACKGROUND_FETCH_BUDGET,
        Some((BACKGROUND_BACKOFF_BASE, BACKGROUND_BACKOFF_MAX)),
    )
}

/// Bounded snapshot read with optional failure backoff.
pub(crate) fn snapshot_with_budget(
    id: &str,
    budget: Duration,
    backoff: Option<(Duration, Duration)>,
) -> Result<Arc<Snapshot>, DomainStateError> {
    if !safe_id(id) {
        return Err(error("Invalid OpenCode session ID."));
    }
    super::events::ensure_started();
    let changes = super::events::follow(id);
    let result = fetch_or_revalidate(
        id,
        &mirror_path(id),
        FetchOptions {
            need_snapshot: true,
            is_background: true,
            budget: Some(budget),
            respect_backoff: backoff.is_some(),
            record_backoff: backoff,
            stream_connected: super::events::connected(),
            changes,
            connect_gen: super::events::connect_generation(),
            events_urgent: super::events::urgent_seq(id),
            rewrites: super::events::rewrite_seq(id),
        },
        Client::discover,
    )?;
    result
        .snapshot
        .ok_or_else(|| error("Could not read the OpenCode conversation."))
}

fn mirror_refresh_of(result: FetchResult) -> MirrorRefresh {
    if result.backed_off {
        MirrorRefresh::BackedOff
    } else if result.in_progress {
        MirrorRefresh::InProgress
    } else if result.mirror_updated {
        MirrorRefresh::Updated
    } else {
        MirrorRefresh::Unchanged
    }
}

/// Updates the mirror file on disk for `id` in the background with a chunked fetch budget,
/// resumable pagination, per-chat pacing, and exponential failure backoff on zero-progress errors.
pub(crate) fn refresh_mirror_background(id: &str) -> Result<MirrorRefresh, DomainStateError> {
    if !safe_id(id) {
        return Err(error("Invalid OpenCode session ID."));
    }
    super::events::ensure_started();
    let changes = super::events::follow(id);
    let result = fetch_or_revalidate(
        id,
        &mirror_path(id),
        FetchOptions {
            need_snapshot: false,
            is_background: true,
            budget: Some(BACKGROUND_FETCH_BUDGET),
            respect_backoff: true,
            record_backoff: Some((BACKGROUND_BACKOFF_BASE, BACKGROUND_BACKOFF_MAX)),
            stream_connected: super::events::connected(),
            changes,
            connect_gen: super::events::connect_generation(),
            events_urgent: super::events::urgent_seq(id),
            rewrites: super::events::rewrite_seq(id),
        },
        Client::discover,
    )?;
    Ok(mirror_refresh_of(result))
}

fn refresh_mirror_unbounded(id: &str) -> Result<MirrorRefresh, DomainStateError> {
    if !safe_id(id) {
        return Err(error("Invalid OpenCode session ID."));
    }
    super::events::ensure_started();
    let changes = super::events::follow(id);
    let result = fetch_or_revalidate(
        id,
        &mirror_path(id),
        FetchOptions {
            need_snapshot: false,
            is_background: false,
            budget: None,
            respect_backoff: false,
            record_backoff: None,
            stream_connected: super::events::connected(),
            changes,
            connect_gen: super::events::connect_generation(),
            events_urgent: super::events::urgent_seq(id),
            rewrites: super::events::rewrite_seq(id),
        },
        Client::discover,
    )?;
    Ok(mirror_refresh_of(result))
}

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn refresh_mirror_for_test(
    client: &Client,
    id: &str,
    path: &Path,
    budget: Option<Duration>,
    backoff: Option<(Duration, Duration)>,
    stream_connected: bool,
    connect_gen: u64,
    expire_freshness: bool,
) -> Result<MirrorRefresh, DomainStateError> {
    refresh_mirror_for_test_with_opts(
        client,
        id,
        path,
        budget,
        backoff.is_some(),
        backoff,
        stream_connected,
        connect_gen,
        expire_freshness,
    )
}

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn refresh_mirror_for_test_with_opts(
    client: &Client,
    id: &str,
    path: &Path,
    budget: Option<Duration>,
    respect_backoff: bool,
    record_backoff: Option<(Duration, Duration)>,
    stream_connected: bool,
    connect_gen: u64,
    expire_freshness: bool,
) -> Result<MirrorRefresh, DomainStateError> {
    let changes = super::events::follow(id);
    if expire_freshness {
        let entry = slot(id);
        let mut state = entry.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.fetched.is_some() {
            state.fetched = Instant::now().checked_sub(Duration::from_secs(60));
        }
    }
    let result = fetch_or_revalidate(
        id,
        path,
        FetchOptions {
            need_snapshot: false,
            is_background: true,
            budget,
            respect_backoff,
            record_backoff,
            stream_connected,
            changes,
            connect_gen,
            events_urgent: super::events::urgent_seq(id),
            rewrites: super::events::rewrite_seq(id),
        },
        || Ok(client.clone()),
    )?;
    Ok(mirror_refresh_of(result))
}

#[cfg(test)]
pub(crate) fn set_last_fetch_duration_for_test(id: &str, duration: Duration) {
    let entry = slot(id);
    let mut state = entry.state.lock().unwrap_or_else(|e| e.into_inner());
    state.last_fetch_duration = duration;
    state.last_background_read = Some(Instant::now());
}

#[cfg(test)]
pub(crate) fn lead_summary_for_test(
    client: &Client,
    id: &str,
    force_fresh: bool,
    stream_connected: bool,
) -> Result<LeadSummary, DomainStateError> {
    lead_summary_with(id, force_fresh, stream_connected, || Ok(client.clone()))
}

#[cfg(test)]
pub(crate) fn snapshot_for_test(
    client: &Client,
    id: &str,
    path: &Path,
    budget: Option<Duration>,
    stream_connected: bool,
    connect_gen: u64,
    expire_freshness: bool,
) -> Result<Arc<Snapshot>, DomainStateError> {
    let changes = super::events::follow(id);
    if expire_freshness {
        let entry = slot(id);
        let mut state = entry.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.fetched.is_some() {
            state.fetched = Instant::now().checked_sub(Duration::from_secs(60));
        }
    }
    let result = fetch_or_revalidate(
        id,
        path,
        FetchOptions {
            need_snapshot: true,
            is_background: false,
            budget,
            respect_backoff: false,
            record_backoff: None,
            stream_connected,
            changes,
            connect_gen,
            events_urgent: super::events::urgent_seq(id),
            rewrites: super::events::rewrite_seq(id),
        },
        || Ok(client.clone()),
    )?;
    result
        .snapshot
        .ok_or_else(|| error("Could not read the OpenCode conversation."))
}

pub(crate) fn mirror_path(id: &str) -> PathBuf {
    ghostex_paths::GhostexPaths::resolve()
        .gxserver_state_dir()
        .join("opencode-chat-mirror")
        .join(format!("{id}.jsonl"))
}

fn write_mirror_to(
    path: &Path,
    snapshot: &Snapshot,
    live: &super::events::LiveText,
) -> std::io::Result<bool> {
    let mut output = Vec::new();
    let rows = if live.is_empty() {
        decode_messages(&snapshot.messages)
    } else {
        decode_messages(&live.apply(&snapshot.messages))
    };
    for row in &rows {
        serde_json::to_writer(&mut output, row)?;
        output.push(b'\n');
    }
    if let Some(turn) = rows
        .iter()
        .rev()
        .find(|row| row.role == SessionChatRole::User)
    {
        let idle = snapshot.messages.iter().rev().find(|m| m["type"] == "idle");
        serde_json::to_writer(
            &mut output,
            &json!({"opencodeLifecycle": {
                "state": if snapshot.working || snapshot.info["time"]["idle"].as_i64().zip(turn.timestamp).is_none_or(|(idle, sent)|idle < sent) { "working" } else if idle.is_some_and(|m|m["outcome"] == "interrupted") { "interrupted" } else { "completed" },
                "turnId": turn.id, "timestamp": snapshot.info["time"]["idle"].as_i64().or(turn.timestamp)
            }}),
        )?;
        output.push(b'\n');
    }
    let previous = fs::read(path).unwrap_or_default();
    if previous == output && path.is_file() {
        return Ok(false);
    }
    fs::create_dir_all(path.parent().unwrap())?;
    // Mutable parts and revert alter earlier rows. Atomic replacement makes the existing
    // follower publish one replacement snapshot instead of duplicating streaming text.
    let mut temp = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
    temp.write_all(&output)?;
    temp.persist(path).map_err(|e| e.error)?;
    Ok(true)
}

pub(crate) fn resolve_transcript(id: &str) -> Option<PathBuf> {
    if !safe_id(id) {
        return None;
    }
    let path = mirror_path(id);
    if refresh_mirror_unbounded(id).is_ok() || path.is_file() {
        Some(path)
    } else {
        None
    }
}

/// The mirror file already written for `id`, without asking OpenCode over HTTP.
pub(crate) fn existing_transcript(id: &str) -> Option<PathBuf> {
    if !safe_id(id) {
        return None;
    }
    let path = mirror_path(id);
    path.is_file().then_some(path)
}

pub(crate) fn refresh_for_path(path: &Path) {
    if crate::acp::driver_opencode::is_mirror_path(path) {
        return;
    }
    if let Some(id) = path.file_stem().and_then(|s| s.to_str()) {
        let _ = refresh_mirror_unbounded(id);
    }
}

/// Whether OpenCode's live service says the lead conversation's last turn has finished (idle after
/// its newest user turn, no pending permission/form, no child subagent working), ignoring leftover
/// idle shells. `None` when the session has no OpenCode conversation id or the service is not
/// reachable.
pub(crate) fn lead_turn_finished(session: &Value) -> Option<bool> {
    let id = super::session_id(session).ok()?;
    invalidate(&id);
    let current = snapshot(&id).ok()?;
    if current.working || !current.permissions.is_empty() || !current.forms.is_empty() {
        return Some(false);
    }
    match super::fleet(&id, &current.messages) {
        Ok(Some(fleet)) if fleet.is_working() => return Some(false),
        Ok(_) => {}
        Err(_) => return Some(false),
    }
    let last_user_ts = current
        .messages
        .iter()
        .rev()
        .find(|message| message["type"] == "user")
        .and_then(|message| message["time"]["created"].as_i64())?;
    let idle_at = current.info["time"]["idle"].as_i64()?;
    Some(idle_at >= last_user_ts)
}

pub(crate) fn detect(session: &Value) -> SessionChatTerminalDetection {
    let id = match super::session_id(session) {
        Ok(id) => id,
        Err(_) if just_created(session) => {
            return problem(session).unwrap_or(SessionChatTerminalDetection {
                attempted: true,
                captured: true,
                ..Default::default()
            })
        }
        // The first send gives it a conversation (conversation.rs) when no terminal runs OpenCode.
        Err(_) if !terminal_running(session) => {
            return problem(session).unwrap_or_else(awaiting_first_message)
        }
        Err(e) => return problem(session).unwrap_or_else(|| unavailable(&e.message)),
    };
    let snapshot = match snapshot(&id) {
        Ok(snapshot) => snapshot,
        Err(e) => {
            return problem(session).unwrap_or_else(|| {
                if super::awaits_first_message(&id) {
                    awaiting_first_message()
                } else {
                    unavailable(&e.message)
                }
            })
        }
    };
    let choice = |value: &str, label: &str| SessionChatDetectedChoice {
        value: value.into(),
        label: label.into(),
        source: SessionChatOptionEvidence::Transcript,
    };
    let catalog = Client::discover()
        .and_then(|client| super::model_catalog(&client, &snapshot.info))
        .ok();
    let last_reply = snapshot
        .messages
        .iter()
        .rev()
        .find(|message| message["type"] == "assistant");
    let model = detected_model(&snapshot.info, &snapshot.messages, catalog.as_ref());
    let mut context_usage = super::usage(&snapshot);
    if let Some(usage) = context_usage.as_mut() {
        usage.window_size = model
            .as_ref()
            .and_then(|model| catalog_row(catalog.as_ref(), &model.value))
            .and_then(|row| row["contextWindow"].as_u64())
            .filter(|size| *size > 0);
        usage.used_percentage = usage
            .used_tokens
            .zip(usage.window_size)
            .map(|(used, size)| {
                ((used as f64 / size as f64 * 100.0).round()).clamp(0.0, 100.0) as u32
            });
    }
    let selection = SessionChatDetectedSelection {
        model_catalog: catalog,
        context_usage,
        effort: model
            .as_ref()
            .and_then(|model| model.variant.as_deref())
            .map(|variant| choice(variant, variant)),
        model: model.map(|model| choice(&model.value, &model.label)),
        mode: snapshot.info["agent"]
            .as_str()
            .or_else(|| last_reply.and_then(|m| m["agent"].as_str()))
            .map(|mode| choice(mode, mode)),
        ..Default::default()
    };
    SessionChatTerminalDetection {
        captured: true,
        attempted: true,
        notice: (!snapshot.forms.is_empty() && super::interactive_prompt(&snapshot).is_none())
            .then(|| {
                // Only an external (browser sign-in) step keeps a form out of the chat now.
                let link = snapshot.forms[0]["fields"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|field| field["type"] == "external")
                    .and_then(|field| field["url"].as_str());
                match link {
                    Some(url) => handoff(
                        "Complete this OpenCode form in the terminal",
                        &format!("It includes a sign-in step: open {url}, then finish the form in the terminal."),
                    ),
                    None => handoff(
                        "Complete this OpenCode form in the terminal",
                        "This form includes an external sign-in step.",
                    ),
                }
            }),
        tasks: super::tasks(&snapshot),
        fleet: super::fleet(&id, &snapshot.messages).ok().flatten(),
        fleet_observed: true,
        options: Some(SessionChatDetectedOptions {
            selection,
            detected_at: chrono::Utc::now().to_rfc3339(),
        }),
        prompt: super::interactive_prompt(&snapshot),
        composer: composer(&snapshot),
        ..Default::default()
    }
}

pub(crate) struct DetectedModel {
    /// `provider/model`, the value the picker and `select` use.
    pub(crate) value: String,
    pub(crate) label: String,
    pub(crate) variant: Option<String>,
}

fn catalog_row<'a>(catalog: Option<&'a Value>, value: &str) -> Option<&'a Value> {
    catalog?["agents"]["opencode"]["models"]
        .as_array()?
        .iter()
        .find(|row| row["value"] == value)
}

/// CDXC:SessionChat 2026-10-25 WHY:
/// User: "im using opencode and im using deepseek model but it's saying a different model in the chat view composer". The model is the conversation's own selection (`session.model`, set by every switch from the TUI, the picker or `/model`), else the model of its latest reply; a session that has neither has no model yet and the pill names OpenCode instead of guessing a default. Only an object counts, so a `null` selection falls through to the reply. The label is the catalog's display name for that exact provider and model; a model the catalog does not list (another provider's DeepSeek, a local model) shows its own id rather than any other model's name.
pub(crate) fn detected_model(
    info: &Value,
    messages: &[Value],
    catalog: Option<&Value>,
) -> Option<DetectedModel> {
    let reference = |model: &Value| -> Option<(String, String, Option<String>)> {
        let provider = model["providerID"].as_str().filter(|s| !s.is_empty())?;
        let id = model["id"]
            .as_str()
            .or_else(|| model["modelID"].as_str())
            .filter(|s| !s.is_empty())?;
        Some((
            format!("{provider}/{id}"),
            id.to_string(),
            model["variant"].as_str().map(str::to_string),
        ))
    };
    let (value, id, variant) = reference(&info["model"]).or_else(|| {
        messages
            .iter()
            .rev()
            .filter(|message| message["type"] == "assistant")
            .find_map(|message| reference(&message["model"]))
    })?;
    let label = catalog_row(catalog, &value)
        .and_then(|row| row["label"].as_str())
        .filter(|label| !label.trim().is_empty())
        .map(str::to_string)
        .unwrap_or(id);
    Some(DetectedModel {
        value,
        label,
        variant: variant.filter(|variant| variant != "default"),
    })
}

/// CDXC:SessionChat 2026-10-20 WHY:
/// OpenCode takes chat sends through its server API, so its input box is "ready" once the conversation answers idle with no permission or form waiting. A new chat's first message (and an orchestrator's skill line) is a startup send that waits for a Ready composer; this reading replaces the screen capture for OpenCode, and leaving it Unknown held those sends in the queue forever.
fn composer(snapshot: &Snapshot) -> crate::session_chat_composer::SessionChatComposerReadiness {
    use crate::session_chat_composer::{SessionChatComposerReadiness, SessionChatComposerState};
    let mut composer = SessionChatComposerReadiness::default();
    if !snapshot.working && snapshot.permissions.is_empty() && snapshot.forms.is_empty() {
        composer.state = SessionChatComposerState::Ready;
    }
    composer
}

/// CDXC:SessionChat 2026-10-20 WHY:
/// A new OpenCode TUI has no conversation until Ghostex's plugin creates one a few seconds after it starts (`ghostex-v2/tui.js`), so for its first minute a missing conversation is a start, not a screen someone must fix. Showing "OpenCode chat is not connected" then made an orchestrator report a fresh OpenCode thread as waiting for an answer.
fn just_created(session: &Value) -> bool {
    session["createdAt"]
        .as_str()
        .and_then(|created| chrono::DateTime::parse_from_rfc3339(created).ok())
        .is_some_and(|created| {
            chrono::Utc::now().signed_duration_since(created) < chrono::Duration::seconds(60)
        })
}

fn handoff(title: &str, detail: &str) -> crate::session_chat_notice::SessionChatTerminalNotice {
    use crate::session_chat_notice::*;
    SessionChatTerminalNotice::new(
        "opencodeInputBlocked",
        SessionChatTerminalNoticeSeverity::Warning,
        SessionChatTerminalNoticeSource::Screen,
        title,
    )
    .with_detail(detail)
    .with_input_blocking(true)
    .with_actions(vec![SessionChatTerminalNoticeAction::switch_to_terminal(
        "Open terminal",
    )])
}

/// Why this session's chat cannot connect, when Ghostex can tell (agent_cli/opencode.rs): an OpenCode
/// before 2, an install that cannot start, none at all, or the OpenCode 2 install it started.
fn problem(session: &Value) -> Option<SessionChatTerminalDetection> {
    use crate::agent_cli::opencode::{self, InstallState, Problem};
    use crate::session_chat_notice::{
        SessionChatTerminalNoticeAction, SessionChatTerminalNoticeActionKind,
    };
    let action = |id: &str, label: &str| SessionChatTerminalNoticeAction {
        id: id.into(),
        label: label.into(),
        // Rides the answer every chat client already sends (session_chat_agent_restart.rs).
        kind: SessionChatTerminalNoticeActionKind::RestartAgent,
        send: None,
    };
    let installable = opencode::install_command().is_some();
    let install = |label: &str| {
        installable
            .then(|| action(opencode::ACTION_INSTALL, label))
            .into_iter()
            .collect::<Vec<_>>()
    };
    let no_installer = if installable {
        ""
    } else {
        " Install OpenCode 2 from Settings > Agents, then restart this session."
    };
    let (title, detail, actions) = match opencode::install_state() {
        Some(InstallState::Running) => (
            "Installing OpenCode 2…".to_string(),
            "Ghostex is running OpenCode's official installer and restarts this session on OpenCode 2 when it finishes.".to_string(),
            Vec::new(),
        ),
        state => {
            let home = crate::resume_lookup::home_dir();
            let zmx_name = session["zmxName"].as_str();
            let problem = opencode::diagnose_cached(zmx_name, &home)?;
            let restart = opencode::launch_executable(&home).is_ok();
            let mut found = match &problem {
                Problem::Older { version, path } if restart => (
                    format!("OpenCode {version} isn't supported"),
                    format!("This session runs OpenCode {version} ({path}). Ghostex's chat works with OpenCode 2, which is installed too. Restart this session on OpenCode 2 to use the chat."),
                    vec![action(opencode::ACTION_RESTART, "Restart on OpenCode 2")],
                ),
                Problem::Older { version, path } => (
                    format!("OpenCode {version} isn't supported"),
                    format!("This session runs OpenCode {version} ({path}). Ghostex's chat works with OpenCode 2 only. Install OpenCode 2 and Ghostex restarts this session on it; OpenCode {version} stays installed.{no_installer}"),
                    install("Install OpenCode 2"),
                ),
                Problem::Unusable { path } => (
                    "OpenCode can't start".to_string(),
                    format!("{path} is installed but doesn't start. An npm install with ignore-scripts turned on skips the step that downloads OpenCode 2's program. Install OpenCode 2 with its official installer and Ghostex restarts this session on it.{no_installer}"),
                    install("Install OpenCode 2"),
                ),
                Problem::Missing => (
                    "OpenCode 2 isn't installed".to_string(),
                    format!("Install OpenCode 2 and Ghostex restarts this session on it.{no_installer}"),
                    install("Install OpenCode 2"),
                ),
            };
            if let Some(InstallState::Failed(error)) = state {
                found = (
                    "OpenCode 2 could not be installed".to_string(),
                    format!("The official installer failed: {error}"),
                    install("Try again"),
                );
            }
            found
        }
    };
    let mut actions = actions;
    actions.push(SessionChatTerminalNoticeAction::switch_to_terminal(
        "Open terminal",
    ));
    Some(SessionChatTerminalDetection {
        attempted: true,
        captured: true,
        notice: Some(handoff(&title, &detail).with_actions(actions)),
        ..Default::default()
    })
}

fn terminal_running(session: &Value) -> bool {
    crate::server::read_session_text(session, "lifecycleState").as_deref() == Some("running")
}

/// A chat whose conversation the first message creates: nothing to show yet, and ready to send.
fn awaiting_first_message() -> SessionChatTerminalDetection {
    let mut composer = crate::session_chat_composer::SessionChatComposerReadiness::default();
    composer.state = crate::session_chat_composer::SessionChatComposerState::Ready;
    SessionChatTerminalDetection {
        attempted: true,
        captured: true,
        composer,
        ..Default::default()
    }
}

fn unavailable(detail: &str) -> SessionChatTerminalDetection {
    SessionChatTerminalDetection {
        attempted: true,
        captured: true,
        notice: Some(handoff("OpenCode chat is not connected", detail)),
        ..Default::default()
    }
}
