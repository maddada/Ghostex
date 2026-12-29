use super::*;
use crate::platform::process::COMMAND_READER_GRACE;
use std::hash::Hash;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Condvar};

const GIT_COMMAND_TIMEOUT: Duration = Duration::from_secs(5);
const GH_COMMAND_TIMEOUT: Duration = Duration::from_secs(10);
const COMMAND_POLL_INITIAL: Duration = Duration::from_micros(500);
const COMMAND_POLL_INTERVAL: Duration = Duration::from_millis(10);
/// Short-TTL coalescing window for working-tree `git diff --numstat` calls whose pre/post
/// repository stat-stamp covered the entire worktree (`walked_all == true`).
const NUMSTAT_WORKTREE_COALESCE_TTL: Duration = Duration::from_secs(1);
/// Longer coalescing window for commit-to-commit `git diff --numstat <oid1> <oid2>` calls.
const NUMSTAT_COMMIT_PAIR_COALESCE_TTL: Duration = Duration::from_secs(30);
const MAX_NUMSTAT_COALESCE_ENTRIES: usize = 256;

#[cfg(test)]
pub(crate) static GIT_DIFF_NUMSTAT_SPAWNS: AtomicUsize = AtomicUsize::new(0);

enum FlightSlotState<V> {
    Running,
    Done(V),
    Aborted,
}

struct FlightSlot<V> {
    state: Mutex<FlightSlotState<V>>,
    ready: Condvar,
    #[cfg(test)]
    waiters: AtomicUsize,
}

/// Panic-safe synchronous single-flight deduplicator. Concurrent callers sharing a key block on
/// the leader's `Condvar` and receive a clone of its result instead of spawning duplicate work.
pub(super) struct SingleFlight<K, V> {
    in_flight: Mutex<HashMap<K, Arc<FlightSlot<V>>>>,
}

impl<K, V> Default for SingleFlight<K, V> {
    fn default() -> Self {
        Self {
            in_flight: Mutex::new(HashMap::new()),
        }
    }
}

struct FlightLeaderGuard<'a, K: Eq + Hash, V> {
    flight: &'a SingleFlight<K, V>,
    key: Option<K>,
    slot: Arc<FlightSlot<V>>,
    completed: bool,
}

impl<K: Eq + Hash, V> Drop for FlightLeaderGuard<'_, K, V> {
    fn drop(&mut self) {
        if !self.completed {
            if let Some(key) = self.key.take() {
                let mut map = self
                    .flight
                    .in_flight
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                map.remove(&key);
            }
            let mut state = self
                .slot
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            *state = FlightSlotState::Aborted;
            self.slot.ready.notify_all();
        }
    }
}

impl<K: Eq + Hash + Clone, V: Clone> SingleFlight<K, V> {
    #[cfg(test)]
    pub(super) fn waiter_count(&self, key: &K) -> usize {
        self.in_flight
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(key)
            .map_or(0, |slot| slot.waiters.load(Ordering::SeqCst))
    }

    pub(super) fn call<F: FnOnce() -> V>(&self, key: K, compute: F) -> V {
        let mut compute = Some(compute);
        loop {
            let existing = {
                let mut map = self
                    .in_flight
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                if let Some(slot) = map.get(&key) {
                    Ok(Arc::clone(slot))
                } else {
                    let slot = Arc::new(FlightSlot {
                        state: Mutex::new(FlightSlotState::Running),
                        ready: Condvar::new(),
                        #[cfg(test)]
                        waiters: AtomicUsize::new(0),
                    });
                    map.insert(key.clone(), Arc::clone(&slot));
                    Err(slot)
                }
            };
            match existing {
                Ok(slot) => {
                    let mut state = slot
                        .state
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    #[cfg(test)]
                    slot.waiters.fetch_add(1, Ordering::SeqCst);
                    loop {
                        match &*state {
                            FlightSlotState::Running => {
                                state = slot
                                    .ready
                                    .wait(state)
                                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                            }
                            FlightSlotState::Done(value) => return value.clone(),
                            FlightSlotState::Aborted => break,
                        }
                    }
                    // Leader panicked before publishing; retry as leader or join next leader.
                    continue;
                }
                Err(slot) => {
                    let mut guard = FlightLeaderGuard {
                        flight: self,
                        key: Some(key.clone()),
                        slot: Arc::clone(&slot),
                        completed: false,
                    };
                    let value = (compute.take().expect("compute called once"))();
                    {
                        let mut map = self
                            .in_flight
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner());
                        if let Some(k) = guard.key.take() {
                            map.remove(&k);
                        }
                    }
                    {
                        let mut state = slot
                            .state
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner());
                        *state = FlightSlotState::Done(value.clone());
                        slot.ready.notify_all();
                    }
                    guard.completed = true;
                    return value;
                }
            }
        }
    }
}

type NumstatKey = (std::path::PathBuf, Vec<String>);
/// Single-flight key includes the caller's `(invalidation_gen, repo_stamp)` freshness snapshot so
/// a caller arriving after a file edit or worktree invalidation never joins a pre-edit flight.
type NumstatFlightKey = (std::path::PathBuf, Vec<String>, u64, u64);

#[derive(Clone)]
enum CachedNumstatValidation {
    ImmutableCommitPair,
    WorktreeStamp {
        layout: git_stamp::RepoLayout,
        invalidation_gen: u64,
        stamp: u64,
        dirty_paths: Vec<String>,
    },
}

#[derive(Clone)]
struct CachedNumstatEntry {
    output: String,
    probed_at: Instant,
    validation: CachedNumstatValidation,
}

fn numstat_flight() -> &'static SingleFlight<NumstatFlightKey, Option<String>> {
    static FLIGHT: OnceLock<SingleFlight<NumstatFlightKey, Option<String>>> = OnceLock::new();
    FLIGHT.get_or_init(Default::default)
}

fn numstat_coalesce_cache() -> &'static Mutex<HashMap<NumstatKey, CachedNumstatEntry>> {
    static CACHE: OnceLock<Mutex<HashMap<NumstatKey, CachedNumstatEntry>>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

fn is_git_diff_numstat_args(args: &[&str]) -> bool {
    let mut saw_diff = false;
    let mut saw_numstat = false;
    for arg in args {
        if *arg == "--" {
            break;
        }
        if !saw_diff {
            if *arg == "diff" {
                saw_diff = true;
            } else if !arg.starts_with('-') {
                return false;
            }
        } else if *arg == "--numstat" {
            saw_numstat = true;
        }
    }
    saw_diff && saw_numstat
}

fn is_full_hex_oid(token: &str) -> bool {
    (token.len() == 40 || token.len() == 64) && token.bytes().all(|b| b.is_ascii_hexdigit())
}

fn is_immutable_commit_pair_numstat(args: &[&str]) -> bool {
    let mut positional = Vec::new();
    let mut after_diff = false;
    for arg in args {
        if *arg == "--" {
            break;
        }
        if !after_diff {
            if *arg == "diff" {
                after_diff = true;
            }
            continue;
        }
        if arg.starts_with('-') {
            continue;
        }
        positional.push(*arg);
    }
    positional.len() == 2 && positional.iter().all(|p| is_full_hex_oid(p))
}

fn lookup_numstat_coalesced(key: &NumstatKey) -> Option<String> {
    let entry = numstat_coalesce_cache().lock().ok()?.get(key).cloned()?;
    match &entry.validation {
        CachedNumstatValidation::ImmutableCommitPair => {
            if entry.probed_at.elapsed() < NUMSTAT_COMMIT_PAIR_COALESCE_TTL {
                return Some(entry.output);
            }
        }
        CachedNumstatValidation::WorktreeStamp {
            layout,
            invalidation_gen,
            stamp,
            dirty_paths,
        } => {
            if entry.probed_at.elapsed() < NUMSTAT_WORKTREE_COALESCE_TTL
                && git_stamp::invalidation_generation(layout) == *invalidation_gen
            {
                let current = git_stamp::compute_repo_stamp(layout, dirty_paths);
                if current.walked_all && current.full == *stamp {
                    return Some(entry.output);
                }
            }
        }
    }
    None
}

fn store_numstat_coalesced(key: NumstatKey, entry: CachedNumstatEntry) {
    let Ok(mut map) = numstat_coalesce_cache().lock() else {
        return;
    };
    if map.len() >= MAX_NUMSTAT_COALESCE_ENTRIES && !map.contains_key(&key) {
        map.retain(|_, v| match v.validation {
            CachedNumstatValidation::ImmutableCommitPair => {
                v.probed_at.elapsed() < NUMSTAT_COMMIT_PAIR_COALESCE_TTL
            }
            CachedNumstatValidation::WorktreeStamp { .. } => {
                v.probed_at.elapsed() < NUMSTAT_WORKTREE_COALESCE_TTL
            }
        });
        if map.len() >= MAX_NUMSTAT_COALESCE_ENTRIES {
            map.clear();
        }
    }
    map.insert(key, entry);
}

fn run_git_diff_numstat_single_flight(
    cwd: &str,
    args: &[&str],
    abandoned_readers: &'static AtomicUsize,
) -> Option<String> {
    let canonical_cwd = git_stamp::canonical_path_buf(std::path::Path::new(cwd));
    let canonical_cwd_str = canonical_cwd.to_string_lossy().into_owned();
    let cache_key: NumstatKey = (
        canonical_cwd.clone(),
        args.iter().map(|arg| (*arg).to_string()).collect(),
    );
    if let Some(cached) = lookup_numstat_coalesced(&cache_key) {
        return Some(cached);
    }
    let commit_pair = is_immutable_commit_pair_numstat(args);
    let pre_layout_stamp = if commit_pair {
        None
    } else {
        match git_stamp::probe_repo_layout(&canonical_cwd) {
            git_stamp::RepoLayoutProbe::Found(layout) => {
                let pre = git_stamp::capture_pre_read_stamp(&layout);
                Some((layout, pre))
            }
            _ => None,
        }
    };
    let (flight_inv_gen, flight_stamp) = match &pre_layout_stamp {
        Some((_, pre)) => (pre.invalidation_gen, pre.stamp.full),
        None => (0, 0),
    };
    let flight_key: NumstatFlightKey = (
        canonical_cwd.clone(),
        cache_key.1.clone(),
        flight_inv_gen,
        flight_stamp,
    );
    let args_owned: Vec<String> = cache_key.1.clone();
    numstat_flight().call(flight_key, move || {
        // Re-check after winning leadership in case a previous leader just populated it.
        if let Some(cached) = lookup_numstat_coalesced(&cache_key) {
            return Some(cached);
        }
        #[cfg(test)]
        GIT_DIFF_NUMSTAT_SPAWNS.fetch_add(1, Ordering::SeqCst);
        let arg_refs: Vec<&str> = args_owned.iter().map(String::as_str).collect();
        // Execute git in the exact same canonical directory used for keying and stamp validation.
        let output =
            run_git_probe_command_counted(&canonical_cwd_str, &arg_refs, abandoned_readers)?;
        if commit_pair {
            store_numstat_coalesced(
                cache_key,
                CachedNumstatEntry {
                    output: output.clone(),
                    probed_at: Instant::now(),
                    validation: CachedNumstatValidation::ImmutableCommitPair,
                },
            );
        } else if let Some((layout, pre)) = pre_layout_stamp {
            let observed_paths = if args_owned.iter().any(|a| a == "-z") {
                Some(parse_git_numstat_z(&output).paths)
            } else {
                None
            };
            if let Some((validated, validated_paths)) =
                git_stamp::validate_post_read_stamp(&layout, &pre, observed_paths)
            {
                if validated.walked_all {
                    store_numstat_coalesced(
                        cache_key,
                        CachedNumstatEntry {
                            output: output.clone(),
                            probed_at: Instant::now(),
                            validation: CachedNumstatValidation::WorktreeStamp {
                                layout,
                                invalidation_gen: pre.invalidation_gen,
                                stamp: validated.full,
                                dirty_paths: validated_paths,
                            },
                        },
                    );
                }
            }
        }
        Some(output)
    })
}

/// Draining threads abandoned because their pipe outlived the command that
/// owned it. See `run_command_bounded`.
pub(super) static ABANDONED_COMMAND_READERS: AtomicUsize = AtomicUsize::new(0);

/// The same fact for the per-project `origin` probe, counted apart so the two
/// passes are distinguishable in the log: a leaked helper under
/// `project_git_remote` points at a different command set (and a different
/// user-visible symptom) than one under the session git-status probe, and one
/// shared counter would report both under the other's name.
pub(super) static ABANDONED_PROJECT_GIT_REMOTE_READERS: AtomicUsize = AtomicUsize::new(0);

// ---------------------------------------------------------------------------
// the real prober
// ---------------------------------------------------------------------------

pub struct SystemSessionGitStatusProber;

impl SessionGitStatusProber for SystemSessionGitStatusProber {
    fn supports_pull_requests(&self) -> bool {
        crate::source_control::pull_request::any_provider_cli_authenticated()
    }

    /// On Windows and macOS the last probe of `cwd` is kept until its folder or its Git folders change (`platform::folder_watch`), since every pass probed every session's folder with up to six git starts.
    fn probe_git(&self, cwd: &str) -> Option<SessionGitProbe> {
        self.probe_git_with_meta(cwd).map(|(probe, _)| probe)
    }

    fn probe_git_with_meta(&self, cwd: &str) -> Option<(SessionGitProbe, bool)> {
        // CDXC:MultiRepo 2026-11-27: a folder with several repos (a session folder, or a project
        // folder of repos) shows the sum of its repos' counts, on the session folder's branch.
        if let Some((branch, repos)) = multi_repo_probe_paths(cwd) {
            let probes: Vec<(SessionGitProbe, bool)> = repos
                .iter()
                .filter_map(|path| probe_one_git_folder_with_meta(path))
                .collect();
            if probes.is_empty() {
                return None;
            }
            let reused_partial = probes.iter().any(|(_, partial)| *partial);
            return Some((
                SessionGitProbe {
                    branch: branch
                        .or_else(|| probes.iter().find_map(|(probe, _)| probe.branch.clone())),
                    additions: probes.iter().map(|(probe, _)| probe.additions).sum(),
                    deletions: probes.iter().map(|(probe, _)| probe.deletions).sum(),
                },
                reused_partial,
            ));
        }
        probe_one_git_folder_with_meta(cwd)
    }

    fn probe_pull_request(&self, cwd: &str, branch: &str) -> Option<SessionPullRequest> {
        let resolved = crate::source_control::pull_request::resolve_repo_provider_sync(cwd);
        resolved.provider().probe_branch_status(cwd, branch)
    }

    fn probe_pull_requests(&self, wanted: &[(String, String)]) -> Vec<Option<SessionPullRequest>> {
        crate::source_control::pull_request::probe_pull_requests_by_provider(wanted)
    }
}

/*
`gh` detection is a whole-machine fact, so it is cached process-wide instead of
per cwd. `gh auth status` is the only check that answers both halves of the
question ("installed" and "logged in") and it exits non-zero for either failure,
so a machine without `gh` degrades to no PR badges with one cheap spawn every
`GH_AVAILABILITY_TTL`.
*/
fn gh_availability_cache() -> &'static Mutex<Option<(Instant, bool)>> {
    static CACHE: OnceLock<Mutex<Option<(Instant, bool)>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(None))
}

static GH_CLI_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

pub(crate) fn gh_cli_generation() -> u64 {
    GH_CLI_GEN.load(std::sync::atomic::Ordering::Acquire)
}

fn note_gh_cli_changed() {
    GH_CLI_GEN.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
}

/// What the last `gh auth status` answered, without running it: for projections, which must not
/// spawn. `false` until something has asked [`gh_cli_is_available`] once (the background passes do
/// within a minute of start).
pub(crate) fn cached_gh_cli_available() -> bool {
    #[cfg(test)]
    if let Some(assumed) = GH_ASSUMED_AVAILABLE.with(|assumed| assumed.get()) {
        return assumed;
    }
    gh_availability_cache()
        .lock()
        .ok()
        .and_then(|cache| cache.map(|(_, is_available)| is_available))
        .unwrap_or_else(|| GH_LAST_RUN_ANSWER.load(Ordering::Relaxed))
}

/// CDXC:WorkMode 2026-11-16 WHY: `gh` being signed in turns Issues Workflow on for every project,
/// and gxserver knew it only from the first `gh auth status` after a start, seconds after the first
/// snapshots went out without it. So every restart re-published every project and every open
/// session of them once that answer came in (498 project deltas on one computer, and the app read
/// its whole HUD once per delta, gpui-host-lifecycle.log 2026-11-16). The last answer is kept in a
/// file and seeds [`cached_gh_cli_available`] at start, so the first snapshots already say what the
/// last run knew; the first real check still runs as before, and a different answer is published
/// like any change.
static GH_LAST_RUN_ANSWER: AtomicBool = AtomicBool::new(false);
static GH_LAST_RUN_ANSWER_FILE: OnceLock<std::path::PathBuf> = OnceLock::new();

/// Reads the last run's `gh auth status` answer (`state/gh-signed-in`, `1` or `0`) before the
/// first snapshot, and has every later answer written there when it changes.
pub(crate) fn seed_gh_cli_available_from_last_run(paths: &crate::paths::GxserverPaths) {
    let file = paths.app_state_dir.join("gh-signed-in");
    let last = std::fs::read_to_string(&file).is_ok_and(|text| text.trim() == "1");
    GH_LAST_RUN_ANSWER.store(last, Ordering::Relaxed);
    note_gh_cli_changed();
    let _ = GH_LAST_RUN_ANSWER_FILE.set(file);
}

fn remember_gh_answer_for_next_run(is_available: bool) {
    if GH_LAST_RUN_ANSWER.swap(is_available, Ordering::Relaxed) == is_available {
        return;
    }
    if let Some(file) = GH_LAST_RUN_ANSWER_FILE.get() {
        let _ = std::fs::write(file, if is_available { "1" } else { "0" });
    }
}

#[cfg(test)]
thread_local! {
    static GH_ASSUMED_AVAILABLE: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// Puts `gh_cli_is_available` and `cached_gh_cli_available` back to what they were when dropped.
#[cfg(test)]
#[must_use = "bind it for the whole test: `let _gh = ...`; a bare `_` drops it at once"]
pub(crate) struct GhAssumedAvailable {
    previous: Option<bool>,
}

#[cfg(test)]
impl Drop for GhAssumedAvailable {
    fn drop(&mut self) {
        GH_ASSUMED_AVAILABLE.with(|assumed| assumed.set(self.previous));
        note_gh_cli_changed();
    }
}

/// CDXC:SessionLinks 2026-10-28 WHY:
/// A test that needs `gh` signed in says so for its own thread, for as long as it holds the guard. The process-wide answer is shared by every test and tests run in parallel, so on a computer without `gh` another test's `gh auth status` probe could start before a seeded `true` and store `false` after it. A guard rather than a flag that stays set, because libtest runs a test on the harness thread when it cannot spawn one, and a flag left set would leak into the next test run there.
#[cfg(test)]
pub(crate) fn assume_gh_cli_available_for_test() -> GhAssumedAvailable {
    let previous = GH_ASSUMED_AVAILABLE.with(|assumed| assumed.replace(Some(true)));
    note_gh_cli_changed();
    GhAssumedAvailable { previous }
}

/// `assume_gh_cli_available_for_test` for a test that needs `gh` signed out, so nothing it runs
/// reaches GitHub.
#[cfg(test)]
pub(crate) fn assume_gh_cli_signed_out_for_test() -> GhAssumedAvailable {
    let previous = GH_ASSUMED_AVAILABLE.with(|assumed| assumed.replace(Some(false)));
    note_gh_cli_changed();
    GhAssumedAvailable { previous }
}

pub(crate) fn gh_cli_is_available() -> bool {
    #[cfg(test)]
    if let Some(assumed) = GH_ASSUMED_AVAILABLE.with(|assumed| assumed.get()) {
        return assumed;
    }
    let cache = gh_availability_cache();
    if let Ok(cache) = cache.lock() {
        if let Some((probed_at, is_available)) = *cache {
            if probed_at.elapsed() < GH_AVAILABILITY_TTL {
                return is_available;
            }
        }
    }
    let is_available = run_gh_command(None, &["auth", "status"]).is_some();
    let changed = if let Ok(mut cache) = cache.lock() {
        let changed = cache.map(|(_, prev)| prev) != Some(is_available);
        *cache = Some((Instant::now(), is_available));
        changed
    } else {
        false
    };
    if changed {
        note_gh_cli_changed();
    }
    remember_gh_answer_for_next_run(is_available);
    is_available
}

fn glab_availability_cache() -> &'static Mutex<Option<(Instant, bool)>> {
    static CACHE: OnceLock<Mutex<Option<(Instant, bool)>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(None))
}

/// What the last `glab auth status` answered, without spawning.
pub(crate) fn cached_glab_cli_available() -> bool {
    #[cfg(test)]
    if GH_ASSUMED_AVAILABLE.with(|assumed| assumed.get()) == Some(false) {
        return false;
    }
    glab_availability_cache()
        .lock()
        .ok()
        .and_then(|cache| cache.map(|(_, is_available)| is_available))
        .unwrap_or(false)
}

/// Whether `glab` is installed and signed in, cached process-wide for [`GH_AVAILABILITY_TTL`].
pub(crate) fn glab_cli_is_available() -> bool {
    #[cfg(test)]
    if GH_ASSUMED_AVAILABLE.with(|assumed| assumed.get()) == Some(false) {
        return false;
    }
    let cache = glab_availability_cache();
    if let Ok(cache) = cache.lock() {
        if let Some((probed_at, is_available)) = *cache {
            if probed_at.elapsed() < GH_AVAILABILITY_TTL {
                return is_available;
            }
        }
    }
    let is_available = run_glab_command(None, &["auth", "status"]).is_some();
    let changed = if let Ok(mut cache) = cache.lock() {
        let changed = cache.map(|(_, prev)| prev) != Some(is_available);
        *cache = Some((Instant::now(), is_available));
        changed
    } else {
        false
    };
    if changed {
        note_gh_cli_changed();
    }
    is_available
}

/*
The shared git-probe runner: time-boxed, process-tree killed on timeout, output
drained by a helper thread (see `run_command_bounded`). `project_git_remote` runs
its `origin` probe through this same plumbing (via
`run_project_git_remote_probe_command`) rather than mirroring the hardening, so
there is exactly one place where a background git spawn's safety rules live.

The only thing the two surfaces do NOT share is the abandoned-reader counter:
each passes its own, so a stranded pipe is reported under the pass that caused
it instead of under whichever pass happened to own the counter.
*/
pub fn run_git_probe_command(cwd: &str, args: &[&str]) -> Option<String> {
    if is_git_diff_numstat_args(args) {
        return run_git_diff_numstat_single_flight(cwd, args, &ABANDONED_COMMAND_READERS);
    }
    run_git_probe_command_counted(cwd, args, &ABANDONED_COMMAND_READERS)
}

/// The `project_git_remote` probe's entry point into the shared runner. Same
/// hardening, own abandoned-reader counter (see `run_git_probe_command`).
pub fn run_project_git_remote_probe_command(cwd: &str, args: &[&str]) -> Option<String> {
    run_git_probe_command_counted(cwd, args, &ABANDONED_PROJECT_GIT_REMOTE_READERS)
}

/// Status-and-stderr-preserving variant for `project_git_remote`: returns
/// `Some((code, stdout, stderr))` only when git spawned and exited normally, and `None` on spawn
/// failure, timeout, signal termination, or abandoned output reader so transient failures never
/// masquerade as "not a git repository". Forces `LC_ALL=C` so stderr messages are deterministic.
pub fn run_project_git_remote_probe_command_with_output(
    cwd: &str,
    args: &[&str],
) -> Option<(i32, String, String)> {
    let mut command =
        crate::platform::git_program::own_git_command(std::path::Path::new(cwd), args);
    command
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("LC_ALL", "C");
    let (status, stdout, stderr) = run_command_bounded_with_output(
        command,
        GIT_COMMAND_TIMEOUT,
        COMMAND_READER_GRACE,
        &ABANDONED_PROJECT_GIT_REMOTE_READERS,
    )?;
    status.code().map(|code| (code, stdout, stderr))
}

fn run_git_probe_command_counted(
    cwd: &str,
    args: &[&str],
    abandoned_readers: &'static AtomicUsize,
) -> Option<String> {
    // Every probe only reads, so it starts the real git (`git_for_reads`).
    let mut command =
        crate::platform::git_program::own_git_command(std::path::Path::new(cwd), args);
    command
        /*
        `git diff` normally refreshes the index, which takes `.git/index.lock`.
        A background probe must never contend with the user's own git, so it
        reads without taking optional locks and never blocks on a credential
        prompt.
        */
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_TERMINAL_PROMPT", "0");
    run_command_with_timeout(command, GIT_COMMAND_TIMEOUT, abandoned_readers)
}

pub(crate) fn run_gh_command(cwd: Option<&str>, args: &[&str]) -> Option<String> {
    run_command_with_timeout(
        gh_command(cwd, args),
        GH_COMMAND_TIMEOUT,
        &ABANDONED_COMMAND_READERS,
    )
}

/// `gh` whose output matters even when it exits non-zero: `gh api` exits 1 on a 304 Not Modified
/// (the headers `-i` prints still say so) and on a GraphQL answer that carries errors beside its
/// data. `None` only when it could not run or timed out.
pub(crate) fn run_gh_command_any_status(cwd: Option<&str>, args: &[&str]) -> Option<String> {
    run_command_bounded_keeping_output(
        gh_command(cwd, args),
        GH_COMMAND_TIMEOUT,
        COMMAND_READER_GRACE,
        &ABANDONED_COMMAND_READERS,
        true,
    )
}

/// `gh` processes started since the last `take_gh_command_count`: what the links and work mode
/// passes log per pass.
static GH_COMMANDS: AtomicUsize = AtomicUsize::new(0);

pub(crate) fn take_gh_command_count() -> usize {
    GH_COMMANDS.swap(0, Ordering::Relaxed)
}

pub(crate) fn run_glab_command(cwd: Option<&str>, args: &[&str]) -> Option<String> {
    let mut command = Command::new("glab");
    command
        .args(args)
        .envs(ghostex_paths::git_safety::environment_for_git_users())
        .env("PATH", crate::managed_tools::run::job_path(&[]))
        .env("NO_PROMPT", "true")
        .env("GLAB_NO_PROMPT", "1")
        .env("GLAB_CHECK_UPDATE", "false")
        .env("NO_COLOR", "1")
        .env("GIT_TERMINAL_PROMPT", "0");
    if let Some(cwd) = cwd {
        command.current_dir(cwd);
    }
    run_command_with_timeout(command, GH_COMMAND_TIMEOUT, &ABANDONED_COMMAND_READERS)
}

fn gh_command(cwd: Option<&str>, args: &[&str]) -> Command {
    GH_COMMANDS.fetch_add(1, Ordering::Relaxed);
    let mut command = Command::new("gh");
    command
        .args(args)
        .envs(ghostex_paths::git_safety::environment_for_git_users())
        .env("PATH", crate::managed_tools::run::job_path(&[]))
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .env("GH_PROMPT_DISABLED", "1")
        .env("NO_COLOR", "1")
        .env("GIT_TERMINAL_PROMPT", "0");
    if let Some(cwd) = cwd {
        command.current_dir(cwd);
    }
    command
}

/*
Time-boxed capture. stdout is drained by a helper thread for the whole lifetime
of the child: `git diff --numstat` on a large branch easily exceeds a pipe
buffer, and a poll-then-read loop would deadlock against a child blocked writing
into a full pipe. On timeout the child's whole process tree (its process group
on Unix, its job on Windows: `ProcessTree`) is killed and the child is reaped,
and the caller sees the same `None` as any other failure — probes degrade to
"no git status", never to a wedged worker.

Killing the tree rather than only the child is what makes the time box real: a
killed `git` can leave a grandchild behind (an external diff driver, a
credential helper) still holding the write end of the pipe, and the draining
thread's `read_to_end` then never returns. For anything that survives even that
— a helper that detached itself out of the group or broke away from the job —
the parent waits no longer than `COMMAND_READER_GRACE` for the drained output
and abandons the thread otherwise, so one pathological checkout can never wedge
the refresh pass (a tokio blocking worker) permanently. Abandonments are counted
so the leak shows up in the log instead of being silent.
*/
fn run_command_with_timeout(
    command: Command,
    timeout: Duration,
    abandoned_readers: &'static AtomicUsize,
) -> Option<String> {
    run_command_bounded(command, timeout, COMMAND_READER_GRACE, abandoned_readers)
}

pub(super) fn run_command_bounded(
    command: Command,
    timeout: Duration,
    reader_grace: Duration,
    abandoned_readers: &'static AtomicUsize,
) -> Option<String> {
    run_command_bounded_keeping_output(command, timeout, reader_grace, abandoned_readers, false)
}

fn run_command_bounded_keeping_output(
    command: Command,
    timeout: Duration,
    reader_grace: Duration,
    abandoned_readers: &'static AtomicUsize,
    keep_failed_output: bool,
) -> Option<String> {
    let (status, output) = run_command_bounded_with_status(
        command,
        timeout,
        reader_grace,
        abandoned_readers,
        keep_failed_output,
    )?;
    (status.success() || keep_failed_output).then_some(output)
}

/// A read-only git probe (`run_git_probe_command`'s hardening) that also says how git exited:
/// `Some((code, stdout))` when it finished (its stdout kept whatever the code), `None` when it
/// could not run, timed out or its output was abandoned. For a probe whose non-zero exit is an
/// answer (`git check-ignore` exits 1 when nothing is ignored, 128 when it failed).
pub fn run_git_probe_command_with_status(cwd: &str, args: &[&str]) -> Option<(i32, String)> {
    let mut command =
        crate::platform::git_program::own_git_command(std::path::Path::new(cwd), args);
    command
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_TERMINAL_PROMPT", "0");
    let (status, output) = run_command_bounded_with_status(
        command,
        GIT_COMMAND_TIMEOUT,
        COMMAND_READER_GRACE,
        &ABANDONED_COMMAND_READERS,
        true,
    )?;
    Some((status.code().unwrap_or(-1), output))
}

/// The bounded run itself: the exit status and, when it succeeded or `keep_failed_output`, its
/// stdout (empty otherwise, without waiting for the reader).
fn run_command_bounded_with_status(
    mut command: Command,
    timeout: Duration,
    reader_grace: Duration,
    abandoned_readers: &'static AtomicUsize,
    keep_failed_output: bool,
) -> Option<(std::process::ExitStatus, String)> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut tree = crate::platform::process::ProcessTree::spawn(&mut command).ok()?;
    let mut stdout = tree.child().stdout.take()?;
    let (output_tx, output_rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut buffer = Vec::new();
        let _ = stdout.read_to_end(&mut buffer);
        let _ = output_tx.send(buffer);
    });

    let deadline = Instant::now() + timeout;
    let mut poll_sleep = COMMAND_POLL_INITIAL;
    let status = loop {
        match tree.child().try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {
                let now = Instant::now();
                if now >= deadline {
                    tree.end();
                    break None;
                }
                std::thread::sleep(poll_sleep.min(deadline - now));
                poll_sleep = (poll_sleep * 2).min(COMMAND_POLL_INTERVAL);
            }
            Err(_) => {
                tree.end();
                break None;
            }
        }
    };
    /*
    A failed or timed-out command has no output worth waiting for, so the
    receiver is dropped here: the draining thread ends with the pipe the tree
    kill just closed, and nothing blocks in the meantime.
    */
    let status = status?;
    if !status.success() && !keep_failed_output {
        return Some((status, String::new()));
    }
    let Ok(output) = output_rx.recv_timeout(reader_grace) else {
        abandoned_readers.fetch_add(1, Ordering::Relaxed);
        return None;
    };
    Some((status, String::from_utf8_lossy(&output).trim().to_string()))
}

const MAX_CAPTURED_STDERR_BYTES: usize = 4096;

/// Bounded run that drains both stdout and stderr concurrently (keeping at most
/// `MAX_CAPTURED_STDERR_BYTES` of stderr in memory while draining the rest to EOF so the child
/// can never block on a full pipe).
fn run_command_bounded_with_output(
    mut command: Command,
    timeout: Duration,
    reader_grace: Duration,
    abandoned_readers: &'static AtomicUsize,
) -> Option<(std::process::ExitStatus, String, String)> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut tree = crate::platform::process::ProcessTree::spawn(&mut command).ok()?;
    let mut stdout = tree.child().stdout.take()?;
    let mut stderr = tree.child().stderr.take()?;

    let (stdout_tx, stdout_rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut buffer = Vec::new();
        let _ = stdout.read_to_end(&mut buffer);
        let _ = stdout_tx.send(buffer);
    });

    let (stderr_tx, stderr_rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut captured = Vec::new();
        let mut chunk = [0u8; 1024];
        loop {
            match stderr.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(read) => {
                    let remaining = MAX_CAPTURED_STDERR_BYTES.saturating_sub(captured.len());
                    if remaining > 0 {
                        captured.extend_from_slice(&chunk[..read.min(remaining)]);
                    }
                }
            }
        }
        let _ = stderr_tx.send(captured);
    });

    let deadline = Instant::now() + timeout;
    let mut poll_sleep = COMMAND_POLL_INITIAL;
    let status = loop {
        match tree.child().try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {
                let now = Instant::now();
                if now >= deadline {
                    tree.end();
                    break None;
                }
                std::thread::sleep(poll_sleep.min(deadline - now));
                poll_sleep = (poll_sleep * 2).min(COMMAND_POLL_INTERVAL);
            }
            Err(_) => {
                tree.end();
                break None;
            }
        }
    };
    let status = status?;
    let Ok(stdout_bytes) = stdout_rx.recv_timeout(reader_grace) else {
        abandoned_readers.fetch_add(1, Ordering::Relaxed);
        return None;
    };
    let Ok(stderr_bytes) = stderr_rx.recv_timeout(reader_grace) else {
        abandoned_readers.fetch_add(1, Ordering::Relaxed);
        return None;
    };
    Some((
        status,
        String::from_utf8_lossy(&stdout_bytes).trim().to_string(),
        String::from_utf8_lossy(&stderr_bytes).trim().to_string(),
    ))
}

/// Drains the abandoned-reader count so the refresh pass can log it. Zero on a
/// healthy machine, and a non-zero value means some probe command left output
/// readers stranded rather than that the pass itself failed.
pub fn take_abandoned_command_readers() -> usize {
    ABANDONED_COMMAND_READERS.swap(0, Ordering::Relaxed)
}

/// The same drain for the per-project `origin` probe, so its leaks are logged
/// under their own event instead of being attributed to the git-status pass.
pub fn take_abandoned_project_git_remote_readers() -> usize {
    ABANDONED_PROJECT_GIT_REMOTE_READERS.swap(0, Ordering::Relaxed)
}

/// The repos to sum for `cwd`, with the branch to show: a session folder's record (its branch),
/// else a project folder of repos already in the repos cache (never a disk scan here).
fn multi_repo_probe_paths(cwd: &str) -> Option<(Option<String>, Vec<String>)> {
    if let Some((root, record)) = crate::multi_repo::record::find(std::path::Path::new(cwd)) {
        // Only the folder the session works in, not a repo inside it on its own.
        let project_dir = crate::multi_repo::join_rel(&root, &record.project_rel);
        if std::path::Path::new(cwd) != project_dir.as_path() {
            return None;
        }
        let paths = record
            .repos
            .iter()
            .map(|repo| {
                crate::multi_repo::join_rel(&root, &repo.rel)
                    .to_string_lossy()
                    .to_string()
            })
            .collect();
        return Some((Some(record.branch), paths));
    }
    let set = crate::multi_repo::cache::cached_repo_set(cwd).filter(|set| set.is_multi())?;
    if set.root_is_repo {
        // A repo with submodules: its own counts already include the submodule pointers.
        return None;
    }
    Some((
        None,
        set.repos.iter().map(|repo| repo.path.clone()).collect(),
    ))
}

/// Fast, canonical-worktree-deduplicated probe of one git folder (pure-Rust `.git` resolution,
/// memoized `merge-base`, clean-tree diff reuse, and platform/stat-stamp caching).
pub(crate) fn probe_git_folder_fast(cwd: &str) -> Option<SessionGitProbe> {
    probe_one_git_folder_with_meta(cwd).map(|(probe, _)| probe)
}

#[cfg(not(any(windows, target_os = "macos")))]
fn normalize_dirty_paths_for_worktree(
    worktree_root: &std::path::Path,
    canonical_cwd: &std::path::Path,
    paths: Vec<String>,
) -> Vec<String> {
    if canonical_cwd == worktree_root {
        return paths;
    }
    let Ok(rel_prefix) = canonical_cwd.strip_prefix(worktree_root) else {
        return Vec::new();
    };
    paths
        .into_iter()
        .filter_map(|raw| {
            // With `diff.relative=true`, Git outputs paths relative to `cwd`; with it off, paths
            // are already relative to `worktree_root`.
            if canonical_cwd.join(&raw).symlink_metadata().is_ok() {
                Some(rel_prefix.join(&raw).to_string_lossy().into_owned())
            } else if worktree_root.join(&raw).symlink_metadata().is_ok() {
                Some(raw)
            } else {
                None
            }
        })
        .collect()
}

/// Probes one git folder and returns `(probe, reused_partial_fact)` where `reused_partial_fact`
/// is true when the answer came from a 10s-capped partial-walk (`!walked_all`) shared worktree
/// fact and must not be extended into long outer-cache backoff.
fn probe_one_git_folder_with_meta(cwd: &str) -> Option<(SessionGitProbe, bool)> {
    let layout = match git_stamp::probe_repo_layout(std::path::Path::new(cwd)) {
        git_stamp::RepoLayoutProbe::Found(layout) => layout,
        git_stamp::RepoLayoutProbe::NotARepo => return None,
        git_stamp::RepoLayoutProbe::Unsupported => {
            return probe_git_status_with(&|args| run_git_probe_command(cwd, args))
                .map(|probe| (probe, false));
        }
    };
    let canonical_cwd_buf = git_stamp::canonical_path_buf(std::path::Path::new(cwd));
    let canonical_cwd = canonical_cwd_buf.to_string_lossy().into_owned();
    let is_worktree_root = canonical_cwd_buf == layout.worktree_root;
    let invalidation_gen = git_stamp::invalidation_generation(&layout);

    let run_probe = |layout: &git_stamp::RepoLayout,
                     probe_cwd: &str,
                     invalidation_gen: u64,
                     is_worktree_root: bool|
     -> Option<FastGitProbeOutcome> {
        let owned_cwd = probe_cwd.to_string();
        probe_git_status_fast_with(
            layout,
            invalidation_gen,
            Duration::from_secs(60),
            is_worktree_root,
            &move |args: &[&str]| run_git_probe_command(&owned_cwd, args),
        )
    };

    #[cfg(any(windows, target_os = "macos"))]
    {
        use crate::platform::folder_watch::{ChangeGatedCache, GitFolders, Lookup};
        use std::sync::OnceLock;
        static CACHE: OnceLock<ChangeGatedCache<(u64, SessionGitProbe)>> = OnceLock::new();
        let cache = CACHE.get_or_init(|| ChangeGatedCache::named("sessionGitStatus"));
        let ticket = match cache.lookup(
            &canonical_cwd,
            &layout.worktree_root,
            GitFolders::WithSharedRefs,
        ) {
            Lookup::Kept((kept_gen, answer)) if kept_gen == invalidation_gen => {
                return Some((answer, false))
            }
            Lookup::Kept(_) => {
                cache.invalidate_prefix(&canonical_cwd);
                match cache.lookup(
                    &canonical_cwd,
                    &layout.worktree_root,
                    GitFolders::WithSharedRefs,
                ) {
                    Lookup::Read(ticket) => ticket,
                    Lookup::Kept(_) => None,
                }
            }
            Lookup::Read(ticket) => ticket,
        };
        let outcome = run_probe(&layout, &canonical_cwd, invalidation_gen, is_worktree_root)?;
        if let Some(ticket) = ticket {
            if git_stamp::invalidation_generation(&layout) == invalidation_gen {
                cache.remember(
                    &canonical_cwd,
                    ticket,
                    (invalidation_gen, outcome.probe.clone()),
                );
            }
        }
        Some((outcome.probe, false))
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        #[derive(Clone)]
        struct LinuxCachedProbe {
            stamp: u64,
            walked_all: bool,
            invalidation_gen: u64,
            dirty_paths: Vec<String>,
            probe: SessionGitProbe,
            probed_at: Instant,
            expires_at: Option<Instant>,
            unchanged_streak: u32,
        }

        const MAX_ENTRIES: usize = 512;
        const UNUSED_EVICT: Duration = Duration::from_secs(15 * 60);
        static CACHE: OnceLock<Mutex<HashMap<std::path::PathBuf, LinuxCachedProbe>>> =
            OnceLock::new();
        let cache = CACHE.get_or_init(Default::default);

        let previous = cache
            .lock()
            .ok()
            .and_then(|map| map.get(&canonical_cwd_buf).cloned());

        if let Some(entry) = &previous {
            if entry.invalidation_gen == invalidation_gen {
                let current = git_stamp::compute_repo_stamp(&layout, &entry.dirty_paths);
                if current.full == entry.stamp {
                    let ttl = if current.walked_all || entry.walked_all {
                        Duration::from_secs(300)
                    } else if git_stamp::repo_has_working_session(&layout.worktree_root) {
                        Duration::from_secs(45)
                    } else {
                        let secs = match entry.unchanged_streak {
                            0 => 120,
                            1 => 240,
                            _ => 300,
                        };
                        Duration::from_secs(secs)
                    };
                    let within_ttl = entry.probed_at.elapsed() < ttl
                        && entry
                            .expires_at
                            .is_none_or(|expires_at| Instant::now() < expires_at);
                    if within_ttl {
                        return Some((entry.probe.clone(), entry.expires_at.is_some()));
                    }
                }
            }
        }

        let mut pre_watched = git_stamp::known_dirty_paths(&layout.worktree_root);
        if let Some(prev) = &previous {
            pre_watched.extend(prev.dirty_paths.iter().cloned());
        }
        let caller_pre = git_stamp::capture_pre_read_stamp_with_paths(&layout, pre_watched);

        type FolderFlightKey = (std::path::PathBuf, u64, u64);
        static FLIGHT: OnceLock<SingleFlight<FolderFlightKey, Option<(SessionGitProbe, bool)>>> =
            OnceLock::new();
        let flight = FLIGHT.get_or_init(Default::default);
        let flight_key: FolderFlightKey = (
            canonical_cwd_buf.clone(),
            caller_pre.invalidation_gen,
            caller_pre.stamp.full,
        );
        flight.call(flight_key, || {
            // Re-check cache after becoming leader in case a previous leader just populated it.
            let inv_gen = git_stamp::invalidation_generation(&layout);
            let previous = cache
                .lock()
                .ok()
                .and_then(|map| map.get(&canonical_cwd_buf).cloned());
            let mut stamp_matched = false;
            if let Some(entry) = &previous {
                if entry.invalidation_gen == inv_gen {
                    let current = git_stamp::compute_repo_stamp(&layout, &entry.dirty_paths);
                    if current.full == entry.stamp {
                        stamp_matched = true;
                        let ttl = if current.walked_all || entry.walked_all {
                            Duration::from_secs(300)
                        } else if git_stamp::repo_has_working_session(&layout.worktree_root) {
                            Duration::from_secs(45)
                        } else {
                            let secs = match entry.unchanged_streak {
                                0 => 120,
                                1 => 240,
                                _ => 300,
                            };
                            Duration::from_secs(secs)
                        };
                        let within_ttl = entry.probed_at.elapsed() < ttl
                            && entry
                                .expires_at
                                .is_none_or(|expires_at| Instant::now() < expires_at);
                        if within_ttl {
                            return Some((entry.probe.clone(), entry.expires_at.is_some()));
                        }
                    }
                }
            }

            let pre = caller_pre;

            let outcome = run_probe(
                &layout,
                &canonical_cwd,
                pre.invalidation_gen,
                is_worktree_root,
            )?;
            let reused_partial_observed_at = outcome.reused_partial_observed_at;
            let partial_expires_at = reused_partial_observed_at
                .map(|observed_at| observed_at + git_stamp::PARTIAL_WORKTREE_FACT_MAX_AGE);
            let can_cache_partial = partial_expires_at.is_none_or(|exp| Instant::now() < exp);
            let observed_paths = normalize_dirty_paths_for_worktree(
                &layout.worktree_root,
                &canonical_cwd_buf,
                outcome.dirty_paths,
            );
            if can_cache_partial {
                if let Some((validated_stamp, validated_paths)) =
                    git_stamp::validate_post_read_stamp(&layout, &pre, Some(observed_paths))
                {
                    let unchanged_streak = match &previous {
                        Some(prev)
                            if partial_expires_at.is_none()
                                && stamp_matched
                                && prev.expires_at.is_none()
                                && prev.probe == outcome.probe =>
                        {
                            prev.unchanged_streak.saturating_add(1)
                        }
                        _ => 0,
                    };
                    let probed_at = reused_partial_observed_at.unwrap_or_else(Instant::now);
                    if let Ok(mut map) = cache.lock() {
                        if map.len() >= MAX_ENTRIES && !map.contains_key(&canonical_cwd_buf) {
                            map.retain(|_, entry| entry.probed_at.elapsed() < UNUSED_EVICT);
                            if map.len() >= MAX_ENTRIES {
                                map.clear();
                            }
                        }
                        map.insert(
                            canonical_cwd_buf.clone(),
                            LinuxCachedProbe {
                                stamp: validated_stamp.full,
                                walked_all: validated_stamp.walked_all,
                                invalidation_gen: pre.invalidation_gen,
                                dirty_paths: validated_paths,
                                probe: outcome.probe.clone(),
                                probed_at,
                                expires_at: partial_expires_at,
                                unchanged_streak,
                            },
                        );
                    }
                }
            }
            Some((outcome.probe, reused_partial_observed_at.is_some()))
        })
    }
}
