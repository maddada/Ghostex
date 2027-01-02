use super::{helpers, model::*};
use std::{
    collections::BTreeMap,
    path::Path,
    sync::{Arc, Mutex, RwLock},
    time::{Duration, Instant},
};
/// CDXC:AgentProviders 2026-09-11 WHY:
/// The discovered-usage snapshot is process-wide rather than a field of AccountRuntime because new-session launch (`launch::apply_new_session`) runs from automations, board start-work, worktree ops, and drafts, which hold only a database handle and no AppState, yet must pick the account with the most limit remaining.
static SNAPSHOT: RwLock<SnapshotCache> = RwLock::new(SnapshotCache {
    generation: 0,
    snapshot: Snapshot {
        accounts: Vec::new(),
        errors: BTreeMap::new(),
        fetched_at: None,
    },
});

#[derive(Default)]
struct SnapshotCache {
    generation: u64,
    snapshot: Snapshot,
}

impl SnapshotCache {
    fn invalidate(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.snapshot.fetched_at = None;
    }

    fn publish(&mut self, generation: u64, started: Instant, next: &mut Snapshot) -> Snapshot {
        // The login may have changed while HTTP was in flight. Keep the
        // invalidation visible to the next reader even after this poll finishes.
        next.fetched_at = (self.generation == generation).then_some(started);
        std::mem::replace(&mut self.snapshot, next.clone())
    }
}
/// The accounts last read. Empty while Don't allow is chosen, so a reading taken before the choice
/// shows nowhere and nothing claims a reset or switches on it (CDXC:AgentDataAccess 2026-11-29 in
/// agent_data_access.rs).
pub(crate) fn current_snapshot() -> Snapshot {
    if !crate::agent_data_access::sign_ins_allowed() {
        return Snapshot::default();
    }
    SNAPSHOT
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .snapshot
        .clone()
}
/// Changes the kept accounts reading in place without counting as a new read (`fetched_at` stays),
/// for usage an agent reported during a turn (`live_usage.rs`). `None` while Don't allow is chosen.
pub(crate) fn update_snapshot<T>(change: impl FnOnce(&mut Snapshot) -> T) -> Option<T> {
    if !crate::agent_data_access::sign_ins_allowed() {
        return None;
    }
    Some(change(
        &mut SNAPSHOT.write().unwrap_or_else(|e| e.into_inner()).snapshot,
    ))
}
/// CDXC:AgentProviders 2026-12-05 WHY:
/// Claude Swap reads an account's usage with the token in the account's own Claude profile, and while that token has expired it answers `token_expired` and never renews it itself: a Claude running on that account renews it the next time it works, and only then can the usage be read again. On 2026-12-05 the user's third account read so for hours (its profile's token was renewed at 00:32:18 UTC, the moment a switch started Claude on it), and the coordinator's warning offered "Switch to" it as "no usage reading right now". Each account read this way has its profile's login file watched, and the next accounts read after that file changes goes to Claude Swap at once instead of waiting out the two-minute cache: one read per renewal, never a new schedule, and Claude Swap still fetches only what its own plan says is due.
/// The login file is `.credentials.json`, which Claude writes only on Linux and Windows: on macOS
/// it keeps the token in the Keychain, so nothing is watched there and the two-minute cache stays.
type RenewalWatch = BTreeMap<std::path::PathBuf, Option<std::time::SystemTime>>;
fn renewal_watch() -> &'static Mutex<RenewalWatch> {
    static WATCH: std::sync::OnceLock<Mutex<RenewalWatch>> = std::sync::OnceLock::new();
    WATCH.get_or_init(Default::default)
}
fn modified(path: &Path) -> Option<std::time::SystemTime> {
    std::fs::metadata(path).ok()?.modified().ok()
}
/// Watches a login file of a Claude account Claude Swap could not read because its token expired.
/// A file that doesn't exist yet is watched too, so its first write counts as a renewal.
pub(crate) fn watch_token_renewal(login_file: std::path::PathBuf) {
    let at = modified(&login_file);
    renewal_watch()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(login_file, at);
}
/// Whether a watched login file was written (or first appeared) since the accounts were last read.
fn token_renewed() -> bool {
    renewal_watch()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .any(|(path, at)| modified(path).is_some_and(|now| Some(now) != *at))
}
/// Makes the next accounts read discover again, for callers without an `AccountRuntime`.
pub(crate) fn invalidate_snapshot() {
    SNAPSHOT
        .write()
        .unwrap_or_else(|e| e.into_inner())
        .invalidate();
}
#[derive(Default)]
pub(crate) struct AccountRuntime {
    // A pair of test servers shares one process and therefore the real snapshot.
    #[cfg(test)]
    pub(crate) thread_roster: std::sync::OnceLock<serde_json::Value>,
    pub setup_jobs: super::setup::SetupJobs,
    mutations: Mutex<()>,
    pub history: Arc<super::history::HistoryRuntime>,
    /// The Usage window's records and buckets (usage_summary.rs).
    pub usage_summary: Arc<super::usage_summary::UsageSummaryRuntime>,
    pub recovery: Arc<super::recovery::RecoverySignals>,
    poll_gate: Mutex<()>,
}
impl AccountRuntime {
    /// GitHub #410 WHY:
    /// `mutations` serialises account changes but guards no data: every holder re-reads the registry from SQLite under it. A panic while it was held (a login thread calling `tokio::spawn` without a runtime) poisoned it, and every later account operation and chat send then failed with "poisoned lock" until gxserver restarted, so a poisoned gate is taken as it stands.
    pub fn mutation_gate(&self) -> std::sync::MutexGuard<'_, ()> {
        self.mutations.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn invalidate(&self) {
        invalidate_snapshot();
    }
    pub fn snapshot(&self) -> Snapshot {
        current_snapshot()
    }
    pub fn refresh(&self, home: &Path, force: bool) -> Snapshot {
        if force {
            return self.refresh_since(home, Instant::now());
        }
        let cached = self.snapshot();
        if cached
            .fetched_at
            .is_some_and(|t| t.elapsed() < Duration::from_secs(120))
            && !token_renewed()
        {
            return cached;
        }
        let _gate = self.poll_gate.lock().unwrap_or_else(|e| e.into_inner());
        let cached = self.snapshot();
        if cached
            .fetched_at
            .is_some_and(|t| t.elapsed() < Duration::from_secs(120))
            && !token_renewed()
        {
            return cached;
        }
        self.discover_all(home)
    }
    /// Overlapping display refreshes can share a poll already in progress. A mutation
    /// or reset still uses refresh_since, which requires a poll started afterwards.
    pub(crate) fn refresh_display(&self, home: &Path) -> Snapshot {
        let before = self.snapshot().fetched_at;
        let _gate = self.poll_gate.lock().unwrap_or_else(|e| e.into_inner());
        let cached = self.snapshot();
        if cached.fetched_at.is_some() && cached.fetched_at != before && !token_renewed() {
            return cached;
        }
        self.discover_all(home)
    }

    /// A forced list already read Codex before pulling Claude limits from peers.
    /// Apply only the peer readings without advancing the discovery clock.
    pub(crate) fn apply_pulled_usage(&self) -> Snapshot {
        let _gate = self.poll_gate.lock().unwrap_or_else(|e| e.into_inner());
        let now = chrono::Utc::now();
        let Some((next, resets)) = update_snapshot(|snapshot| {
            let previous = snapshot.clone();
            for account in &mut snapshot.accounts {
                if account.provider == Provider::Claude
                    && account.long_token
                    && account.status == "ready"
                {
                    let id = super::endpoint::account_id(account);
                    super::long_token::usage::apply(&id, account, now);
                }
            }
            (
                snapshot.clone(),
                super::reset_used::reset_early(&previous, snapshot, now),
            )
        }) else {
            return Snapshot::default();
        };
        for (provider, account) in resets {
            self.recovery.note_reset(provider, account);
        }
        next
    }

    /// Refreshes unless the cached snapshot started after `since`, so a reading already in flight when a reset was claimed cannot stand in for the post-claim one.
    pub fn refresh_since(&self, home: &Path, since: Instant) -> Snapshot {
        let _gate = self.poll_gate.lock().unwrap_or_else(|e| e.into_inner());
        let cached = self.snapshot();
        if cached.fetched_at.is_some_and(|t| t > since) {
            return cached;
        }
        self.discover_all(home)
    }
    /// CDXC:AgentProviders 2026-12-10 WHY:
    /// `scope.spawn` panics when the system has no threads to give (EAGAIN at the user slice's pids.max), which took down the account recovery pass.
    /// The threads here and in helpers.rs and helper_tools.rs start through `thread::Builder`, so a thread that cannot start is logged and its provider, account or tool reads as not completed, the same as a thread that panicked.
    /// Supersedes CDXC:AgentProviders 2026-12-09, which read such a provider on the calling thread instead.
    fn discover_all(&self, home: &Path) -> Snapshot {
        let generation = SNAPSHOT
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .generation;
        let started = Instant::now();
        let mut next = Snapshot::default();
        // Don't allow on Settings › Accounts: no account is read, so nothing shows usage, claims a
        // reset or switches on it (CDXC:AgentDataAccess 2026-11-29 in agent_data_access.rs).
        let allowed = crate::agent_data_access::sign_ins_allowed();
        // This read decides again which accounts wait on a renewal (`watch_token_renewal`).
        renewal_watch()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        std::thread::scope(|scope| {
            if !allowed {
                return;
            }
            let tasks: Vec<_> = Provider::ALL
                .into_iter()
                .map(|provider| {
                    let task = std::thread::Builder::new()
                        .name(format!("gx-accounts-{}", provider.id()))
                        .spawn_scoped(scope, move || helpers::discover(home, provider))
                        .inspect_err(|error| {
                            eprintln!(
                                "Could not start the {} account discovery thread: {error}",
                                provider.id()
                            );
                        });
                    (provider, task)
                })
                .collect();
            for (provider, task) in tasks {
                match task.ok().and_then(|task| task.join().ok()) {
                    Some(Ok(rows)) => next.accounts.extend(rows),
                    Some(Err(error)) => {
                        next.errors.insert(provider, error);
                    }
                    None => {
                        next.errors
                            .insert(provider, "Account discovery did not complete.".into());
                    }
                }
            }
        });
        super::live_usage::apply_refusals(&mut next.accounts, chrono::Utc::now());
        let previous = SNAPSHOT
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .publish(generation, started, &mut next);
        crate::telemetry::note_accounts_discovered(&next);
        // A reset used outside Ghostex (or one whose Redeem answer was lost) shows first here.
        for (provider, account) in
            super::reset_used::reset_early(&previous, &next, chrono::Utc::now())
        {
            self.recovery.note_reset(provider, account);
        }
        next
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_poll_started_before_a_sign_in_cannot_satisfy_a_waiting_refresh() {
        let mut cache = SnapshotCache::default();
        let first = cache.generation;
        let started = Instant::now();
        cache.invalidate();
        let waiting = cache.snapshot.fetched_at;
        let mut next = Snapshot::default();
        cache.publish(first, started, &mut next);
        assert_eq!(cache.snapshot.fetched_at, None);
        assert_eq!(cache.snapshot.fetched_at, waiting);
        let second = Instant::now();
        cache.publish(cache.generation, second, &mut next);
        assert_eq!(cache.snapshot.fetched_at, Some(second));
    }

    /// GitHub #410: a panic while the gate was held must not block every later account operation.
    #[test]
    fn a_poisoned_mutation_gate_is_still_taken() {
        let runtime = Arc::new(AccountRuntime::default());
        let poisoner = Arc::clone(&runtime);
        let _ = std::thread::spawn(move || {
            let _gate = poisoner.mutation_gate();
            panic!("a holder failed");
        })
        .join();
        assert!(runtime.mutations.is_poisoned());
        drop(runtime.mutation_gate());
    }
}
