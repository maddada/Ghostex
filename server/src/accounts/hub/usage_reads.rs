//! When each hub account's usage is read through the hub, and the last reading of each.
//!
//! CDXC:AgentProviders 2026-11-19 WHY:
//! A hub's usage reads go to Anthropic's and ChatGPT's usage endpoints with the account's own token, the same endpoints Claude Code, Codex and cswap poll and that answer 429 when read too often. Like Claude reset status (claude_resets.rs), each account is read at most every 15 minutes (30 after a 429), one account after another rather than all at once, and not at all while the user hid it from the sidebar or while it is a saved Claude Swap or Codex Swap login here, whose own reading it shows instead. The hub's account list itself (`auth-files`, the hub's own state) is still read every two minutes.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use chrono::Utc;
use serde_json::Value;

use super::{
    account_from_file, client, google_logins, readings, store, AccountReading, Reading, Wait,
};
use crate::accounts::model::UsageWindow;
use crate::paths::GxserverPaths;

const EVERY: Duration = Duration::from_secs(15 * 60);
const AFTER_RATE_LIMIT: Duration = Duration::from_secs(30 * 60);
/// The pause between two accounts' reads.
const GAP: Duration = Duration::from_secs(2);
const HIDDEN: &str =
    "Ghostex doesn't read this account's usage while it's hidden from the sidebar.";

#[derive(Clone)]
struct Read {
    usage: Vec<UsageWindow>,
    error: Option<String>,
    at: Instant,
    rate_limited: bool,
}

fn reads() -> &'static Mutex<HashMap<String, Read>> {
    static READS: OnceLock<Mutex<HashMap<String, Read>>> = OnceLock::new();
    READS.get_or_init(Default::default)
}

fn key(hub: &store::Hub, account: &AccountReading) -> String {
    format!("{}:{}", hub.id, account.auth_index)
}

/// Forget a removed hub or replaced management key. Serialize with both roster
/// and meter publication so neither can resurrect an invalidated reading.
pub(super) fn forget(hub_id: &str) {
    let state = refresh_state(hub_id);
    let mut queue = state.queue.lock().unwrap_or_else(|e| e.into_inner());
    queue.in_flight = None;
    queue.pending = None;
    state.changed.notify_all();
    super::forget_reading(hub_id);
    let prefix = format!("{hub_id}:");
    reads()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .retain(|key, _| !key.starts_with(&prefix));
}

/// The saved Swap login of this computer `account` is, by provider, email and Codex workspace:
/// its usage windows. `None` when it is none of them, or the user turned it off.
fn swap_twin(paths: &GxserverPaths, account: &AccountReading) -> Option<Vec<UsageWindow>> {
    if !account.name.contains('@') {
        return None;
    }
    let db = crate::storage::open_gxserver_database(paths).ok()?;
    let registry = crate::accounts::store::read(&db).ok()?;
    let snapshot = crate::accounts::runtime::current_snapshot();
    snapshot
        .accounts
        .iter()
        .filter(|found| found.provider.id() == account.provider)
        // Only a signed-in Swap login's fresh reading stands in for the hub's.
        .filter(|found| {
            found.status == "ready" && found.usage_error.is_none() && !found.usage_stale
        })
        .filter(|found| found.email.eq_ignore_ascii_case(&account.name))
        .filter(|found| {
            account.workspace.as_deref().is_none_or(|workspace| {
                crate::accounts::codex_identity::codex_account_part(&found.identity) == workspace
                    || found.provider.id() != "codex"
            })
        })
        .find(|found| {
            let id = crate::accounts::endpoint::account_id(found);
            registry
                .accounts
                .iter()
                .any(|saved| saved.id == id && !saved.user_disabled)
        })
        .map(|found| found.usage.clone())
}

/// Serialize roster reads separately from the usage worker. A roster can update
/// credentials and eligibility without sending older requests to the back.
#[derive(Default)]
struct Refresh {
    polling: AtomicBool,
    listing: Mutex<()>,
    queue: Mutex<Queue>,
    changed: Condvar,
}

#[derive(Default)]
struct Queue {
    round: u64,
    in_flight: Option<u64>,
    running: bool,
    pending: Option<Batch>,
}

struct Batch {
    key: String,
    files: Vec<Value>,
    due: Vec<Due>,
}

struct Due {
    id: String,
    // First roster that queued this read. Later rosters keep its place.
    round: u64,
}

impl Queue {
    fn update(&mut self, key: String, files: Vec<Value>, due: Vec<String>) {
        self.round += 1;
        let mut waiting = self.pending.take().map(|b| b.due).unwrap_or_default();
        let mut new: HashSet<_> = due.iter().collect();
        waiting.retain(|read| new.remove(&read.id));
        for id in &due {
            if new.remove(id) {
                waiting.push(Due {
                    id: id.clone(),
                    round: self.round,
                });
            }
        }
        if !waiting.is_empty() || self.running {
            self.pending = Some(Batch {
                key,
                files,
                due: waiting,
            });
        }
    }

    fn outstanding(&self, through: u64) -> bool {
        self.in_flight.is_some_and(|round| round <= through)
            || self
                .pending
                .as_ref()
                .and_then(|batch| batch.due.first())
                .is_some_and(|read| read.round <= through)
    }
}

fn refresh_state(id: &str) -> Arc<Refresh> {
    static STATES: OnceLock<Mutex<HashMap<String, Arc<Refresh>>>> = OnceLock::new();
    STATES
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .entry(id.to_owned())
        .or_default()
        .clone()
}

impl Refresh {
    fn current_round(&self) -> u64 {
        self.queue.lock().unwrap_or_else(|e| e.into_inner()).round
    }

    fn wait_through(&self, round: u64) {
        let queue = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        drop(
            self.changed
                .wait_while(queue, |q| q.outstanding(round))
                .unwrap_or_else(|e| e.into_inner()),
        );
    }
}

pub(super) fn wait_for_usage(id: &str) {
    let state = refresh_state(id);
    state.wait_through(state.current_round());
}

/// Slow hub replies can span several sidebar polls. Only one background
/// reader may queue behind an edit, and it rechecks freshness once admitted.
pub(super) fn poll_list(paths: &GxserverPaths, hub: &store::Hub) {
    let (paths, hub) = (paths.clone(), hub.clone());
    let state = refresh_state(&hub.id);
    let _ = start_poll(state, move || refresh_list(&paths, &hub, Wait::FirstRead));
}

struct PollGuard(Arc<Refresh>);

impl Drop for PollGuard {
    fn drop(&mut self) {
        self.0.polling.store(false, Ordering::Release);
    }
}

fn start_poll(
    state: Arc<Refresh>,
    request: impl FnOnce() + Send + 'static,
) -> Option<std::thread::JoinHandle<()>> {
    if state.polling.swap(true, Ordering::AcqRel) {
        return None;
    }
    let guard = PollGuard(state);
    std::thread::Builder::new()
        .spawn(move || {
            let _guard = guard;
            request();
        })
        .ok()
}

pub(super) fn refresh(paths: &GxserverPaths, hub: &store::Hub) {
    refresh_list(paths, hub, Wait::Never);
}

/// Ordinary lists wait at most for the hub's roster. Explicit Refresh waits for
/// due meters too, including work already started by the sidebar or a first list.
pub(super) fn refresh_list(paths: &GxserverPaths, hub: &store::Hub, wait: Wait) {
    let state = refresh_state(&hub.id);
    let listing = state.listing.lock().unwrap_or_else(|e| e.into_inner());
    // Only a normal list can reuse a concurrent roster. An edit or explicit
    // refresh must run after a request that may have started before the change.
    let needs_list = wait != Wait::FirstRead
        || readings()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&hub.id)
            .is_none_or(|r| r.fetched_at.elapsed() >= super::FRESH_FOR);
    if needs_list {
        if let Some(saved) = store::find(paths, &hub.id).filter(|h| !h.management_key.is_empty()) {
            read_list(paths, &saved, &state);
        }
    }
    // Take the cutoff before another caller can publish its roster. A slow
    // pool can otherwise keep Refresh waiting across many usage intervals.
    if wait == Wait::Always {
        let round = state.current_round();
        drop(listing);
        state.wait_through(round);
    }
}

fn read_list(paths: &GxserverPaths, hub: &store::Hub, state: &Arc<Refresh>) {
    let listed = store::open_key(paths, &hub.management_key)
        .and_then(|key| client::auth_files(&hub.url, &key).map(|files| (key, files)))
        .map(|(key, files)| {
            let routing = client::read_routing(&hub.url, &key).unwrap_or_default();
            (key, files, routing)
        });
    // Check after all HTTP calls, including failures. A removed or reconfigured
    // hub must not reappear, and the latest sidebar choices apply to this list.
    let mut queue = state.queue.lock().unwrap_or_else(|e| e.into_inner());
    let Some(current) = store::find(paths, &hub.id) else {
        return;
    };
    if current.management_key != hub.management_key {
        return;
    }
    let (key, files, routing) = match listed {
        Ok(result) => result,
        Err(error) => {
            let mut map = readings().lock().unwrap_or_else(|e| e.into_inner());
            let reading = map.entry(hub.id.clone()).or_insert_with(|| Reading {
                error: None,
                accounts: Vec::new(),
                session_affinity: None,
                routing_strategy: None,
                updated_at: None,
                fetched_at: Instant::now(),
                google_logins: Vec::new(),
            });
            reading.error = Some(error);
            reading.fetched_at = Instant::now();
            return;
        }
    };
    let now = Utc::now();
    let mut accounts: Vec<_> = files
        .iter()
        .filter_map(|file| account_from_file(file, now))
        .collect();
    // Publish a complete roster and its due set together. A usage result cannot
    // land between copying the cache and replacing the displayed accounts.
    let due = fill_cached(paths, &current, &mut accounts);
    readings().lock().unwrap_or_else(|e| e.into_inner()).insert(
        hub.id.clone(),
        Reading {
            error: None,
            accounts,
            session_affinity: routing.session_affinity,
            routing_strategy: routing.strategy,
            updated_at: Some(now.to_rfc3339()),
            fetched_at: Instant::now(),
            google_logins: google_logins(&files),
        },
    );
    queue.update(key, files, due);
    state.changed.notify_all();
    if !queue.running && queue.pending.is_some() {
        queue.running = true;
        let (worker, hub) = (state.clone(), hub.clone());
        if std::thread::Builder::new()
            .spawn(move || {
                let _guard = WorkerGuard(&worker);
                fetch_due(&worker, &hub);
            })
            .is_err()
        {
            queue.pending = None;
            queue.running = false;
            state.changed.notify_all();
        }
    }
}

/// Fills each account's usage from its last cached reading or a Swap twin's reading without
/// performing any network I/O, returning the IDs of accounts whose usage reading is due.
fn fill_cached(
    paths: &GxserverPaths,
    hub: &store::Hub,
    accounts: &mut [AccountReading],
) -> Vec<String> {
    let mut due = Vec::new();
    for account in accounts {
        if account.status == "disabled" {
            continue;
        }
        if hub.hidden_in_sidebar.contains(&account.auth_index) {
            account.usage_error = Some(HIDDEN.to_string());
            continue;
        }
        if let Some(usage) = swap_twin(paths, account) {
            account.usage = usage;
            continue;
        }
        let last = reads()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&key(hub, account))
            .cloned();
        if let Some(last) = &last {
            account.usage = last.usage.clone();
            account.usage_error = last.error.clone();
        }
        let wait = if last.as_ref().is_some_and(|l| l.rate_limited) {
            AFTER_RATE_LIMIT
        } else {
            EVERY
        };
        if last.is_none_or(|l| l.at.elapsed() >= wait) {
            due.push(account.auth_index.clone());
        }
    }
    due
}

// Wake explicit Refresh callers even if a request panics.
struct WorkerGuard<'a>(&'a Refresh);

impl Drop for WorkerGuard<'_> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            let mut queue = self.0.queue.lock().unwrap_or_else(|e| e.into_inner());
            queue.pending = None;
            queue.in_flight = None;
            queue.running = false;
            self.0.changed.notify_all();
        }
    }
}

/// Only this worker makes usage calls for a hub. Revisit the latest queue after
/// each gap so newly hidden, disabled or removed accounts are skipped.
fn fetch_due(state: &Refresh, hub: &store::Hub) {
    let mut queue = state.queue.lock().unwrap_or_else(|e| e.into_inner());
    while let Some(batch) = queue.pending.as_mut() {
        let Some(next) = batch.due.first() else {
            break;
        };
        let id = next.id.clone();
        let round = next.round;
        let Some(file) = batch
            .files
            .iter()
            .find(|file| file.get("auth_index").and_then(Value::as_str) == Some(&id))
            .cloned()
        else {
            batch.due.remove(0);
            state.changed.notify_all();
            continue;
        };
        let key_text = batch.key.clone();
        queue.in_flight = Some(round);
        drop(queue);
        let result = client::usage(&hub.url, &key_text, &file);
        queue = state.queue.lock().unwrap_or_else(|e| e.into_inner());
        // Only this worker can start a request. Forgetting the hub clears
        // in_flight, so an old reply cannot populate a replacement hub.
        if queue.in_flight.take().is_some() {
            let mut map = readings().lock().unwrap_or_else(|e| e.into_inner());
            let Some(reading) = map.get_mut(&hub.id) else {
                break;
            };
            // A newer roster can include the in-flight account again. Consume
            // its request just once, preserving hidden accounts and Swap twins.
            let Some(batch) = queue.pending.as_mut() else {
                break;
            };
            let still_due = batch.due.iter().any(|read| read.id == id);
            batch.due.retain(|read| read.id != id);
            if let Some(account) = reading.accounts.iter_mut().find(|a| a.auth_index == id) {
                let mut cache = reads().lock().unwrap_or_else(|e| e.into_inner());
                let cache_key = key(hub, account);
                let read = match result {
                    Ok(usage) => Read {
                        usage: usage.unwrap_or_default(),
                        error: None,
                        at: Instant::now(),
                        rate_limited: false,
                    },
                    Err(error) => Read {
                        // A newer roster can hide the displayed meters during the request.
                        usage: cache
                            .get(&cache_key)
                            .map(|last| last.usage.clone())
                            .unwrap_or_default(),
                        error: Some(error.message),
                        at: Instant::now(),
                        rate_limited: error.rate_limited,
                    },
                };
                if still_due {
                    account.usage = read.usage.clone();
                    account.usage_error = read.error.clone();
                }
                cache.insert(cache_key, read);
            }
            if batch.due.is_empty() {
                break;
            }
        }
        if queue.pending.is_none() {
            break;
        }
        state.changed.notify_all();
        drop(queue);
        std::thread::sleep(GAP);
        queue = state.queue.lock().unwrap_or_else(|e| e.into_inner());
    }
    queue.pending = None;
    queue.running = false;
    state.changed.notify_all();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{atomic::AtomicUsize, mpsc};

    #[test]
    fn titlebar_polls_share_one_slow_list_request() {
        let state = Arc::new(Refresh::default());
        let requests = Arc::new(AtomicUsize::new(0));
        let (started, ready) = mpsc::channel();
        let (release, blocked) = mpsc::channel();
        let count = requests.clone();
        let reader = start_poll(state.clone(), move || {
            count.fetch_add(1, Ordering::Relaxed);
            started.send(()).unwrap();
            blocked.recv().unwrap();
        })
        .unwrap();
        ready.recv().unwrap();
        for _ in 0..8 {
            let count = requests.clone();
            assert!(start_poll(state.clone(), move || {
                count.fetch_add(1, Ordering::Relaxed);
            })
            .is_none());
        }
        release.send(()).unwrap();
        reader.join().unwrap();
        assert_eq!(requests.load(Ordering::Relaxed), 1);
        start_poll(state, || {}).unwrap().join().unwrap();
    }
}
