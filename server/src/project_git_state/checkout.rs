//! A checkout's work that is not on its remote yet: what `readProjectGitState` answers with
//! `checkout: true`, and what `ghostex project status` reads on this computer and asks every
//! connected one for.
//!
//! CDXC:ProjectStatus 2026-11-15 WHY:
//! Before a release the Main Coordinator on the Mac has to know that m7-arch and the Windows PC hold
//! no uncommitted or unpushed Ghostex work (the user: "I don't want you to push a release and miss
//! including things from the other machines"), and every coordinator should be able to look at the
//! same project on the other computers ("something more general that you can use", user, Q3296).
//! The only way there was a terminal typed into on the other computer. The read is fixed git
//! plumbing on the project's own folder: the caller sends no command, path or ref, so another
//! computer's agents may run it (connected_computers/scope.rs).
//!
//! What counts as "not on origin": commits reachable from a checkout's HEAD (the main checkout,
//! every worktree, every submodule) that no remote-tracking branch has, minus commits whose patch
//! origin's main already has (worktree branches land on main as cherry-picks and squashes), and,
//! in a submodule, minus what the superproject's origin/main pins. Without those two the check
//! cried wolf: m7-arch's zed submodule showed 8 "unpushed" commits that were the very commit main
//! pins, in a clone that had never fetched that branch. Local branches nothing has checked out are
//! left out: the Mac has 349 of them, nearly all landed already, and they hide real work.
//! Reads only: `GIT_OPTIONAL_LOCKS=0` keeps `git status` from rewriting the index, and nothing
//! fetches, so "behind" is as of the checkout's last fetch (`lastFetchMs`).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant, UNIX_EPOCH};

use serde_json::{json, Value};

use crate::platform::process::{run_bounded, Keep, RunLimits};

/// How many changed files and commits one repository lists; the counts are always whole.
const LIST_LIMIT: usize = 20;

/// How long a scanned repository checkout snapshot stays reusable across concurrent or rapid
/// worktree reads for the same `commonDir`.
const CHECKOUT_CACHE_TTL: Duration = Duration::from_secs(8);

/// Maximum distinct repository snapshots kept in the short-TTL checkout cache.
const CHECKOUT_CACHE_MAX_ENTRIES: usize = 128;

/// Global cap on concurrent checkout `git` subprocesses across the entire daemon, preventing
/// unbounded nested fan-out when multiple checkout reads overlap.
const GLOBAL_CHECKOUT_GIT_WORKERS: usize = 8;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct CheckoutCacheKey {
    common_dir: String,
    origin_url: Option<String>,
}

struct CachedRepoCheckout {
    main_ref: Option<String>,
    last_fetch_ms: Option<i64>,
    stashes: Vec<Value>,
    main_repo_state: Option<Value>,
    main_submodules: Vec<Value>,
    /// Lazily populated submodule lists keyed by normalized worktree path for linked-worktree
    /// reads, so main-worktree reads do not scan every linked worktree's submodules while linked
    /// worktrees still report and cache their own submodule state.
    worktree_submodules: Mutex<HashMap<String, Vec<Value>>>,
    worktrees: Vec<Value>,
}

struct CachedCheckoutEntry {
    captured_at: Instant,
    snapshot: Arc<CachedRepoCheckout>,
}

#[derive(Default)]
struct CheckoutCacheState {
    entries: HashMap<CheckoutCacheKey, CachedCheckoutEntry>,
    in_flight: HashMap<CheckoutCacheKey, Arc<(Mutex<bool>, Condvar)>>,
}

fn checkout_cache() -> &'static Mutex<CheckoutCacheState> {
    static CACHE: OnceLock<Mutex<CheckoutCacheState>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

/// Releases a single-flight entry even if the leader panics so waiters never hang.
struct CheckoutInFlightGuard {
    key: CheckoutCacheKey,
    flight: Arc<(Mutex<bool>, Condvar)>,
}

impl Drop for CheckoutInFlightGuard {
    fn drop(&mut self) {
        {
            let mut state = checkout_cache()
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if state
                .in_flight
                .get(&self.key)
                .is_some_and(|current| Arc::ptr_eq(current, &self.flight))
            {
                state.in_flight.remove(&self.key);
            }
        }
        let (lock, cvar) = &*self.flight;
        let mut done = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        *done = true;
        cvar.notify_all();
    }
}

/// Counting semaphore bounding concurrent checkout `git` subprocesses across all callers.
struct CheckoutGitBudget {
    available: Mutex<usize>,
    cvar: Condvar,
}

struct CheckoutGitPermit(&'static CheckoutGitBudget);

impl Drop for CheckoutGitPermit {
    fn drop(&mut self) {
        let mut available = self
            .0
            .available
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *available += 1;
        self.0.cvar.notify_one();
    }
}

fn acquire_checkout_git_permit() -> CheckoutGitPermit {
    static BUDGET: OnceLock<CheckoutGitBudget> = OnceLock::new();
    let budget = BUDGET.get_or_init(|| CheckoutGitBudget {
        available: Mutex::new(GLOBAL_CHECKOUT_GIT_WORKERS),
        cvar: Condvar::new(),
    });
    let mut available = budget
        .available
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    while *available == 0 {
        available = budget
            .cvar
            .wait(available)
            .unwrap_or_else(|poisoned| poisoned.into_inner());
    }
    *available -= 1;
    CheckoutGitPermit(budget)
}

/// The checkout at `path`: `{"isRepo": false}` when it is none, and when `if_origin` names another
/// repository only `{"isRepo", "path", "originUrl", "matches": false}`, read with one git call.
pub fn read_checkout_state(path: &Path, if_origin: Option<&str>) -> Value {
    let Some((top, common_dir, own_dir)) = rev_parse_repo_paths(path) else {
        return json!({ "isRepo": false, "path": path.to_string_lossy() });
    };
    let origin_url = git(&top, &["remote", "get-url", "origin"]).map(|url| url.trim().to_string());
    // Evaluate `if_origin` before consulting the shared repo cache so different `ifOrigin`
    // filters never collide or leak a non-matching/matching verdict across callers.
    if let Some(wanted) = if_origin
        .map(normalize_origin)
        .filter(|url| !url.is_empty())
    {
        if origin_url.as_deref().map(normalize_origin).as_deref() != Some(wanted.as_str()) {
            return json!({
                "isRepo": true,
                "path": top.to_string_lossy(),
                "originUrl": origin_url,
                "matches": false,
            });
        }
    }
    let is_main_worktree = own_dir.is_some() && own_dir == common_dir;
    let snapshot = match common_dir.as_deref() {
        Some(dir) => read_repo_checkout_cached(&top, dir, origin_url.as_deref()),
        None => Arc::new(scan_repo_checkout(&top, None)),
    };
    assemble_checkout_state(&top, &snapshot, origin_url, common_dir, is_main_worktree)
}

/// Reads `top`, `commonDir`, and `ownDir` in a single `git rev-parse` spawn.
fn rev_parse_repo_paths(path: &Path) -> Option<(PathBuf, Option<String>, Option<String>)> {
    let output = git(
        path,
        &[
            "rev-parse",
            "--path-format=absolute",
            "--show-toplevel",
            "--git-common-dir",
            "--git-dir",
        ],
    )?;
    let mut lines = output
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty());
    let top = PathBuf::from(lines.next()?);
    let common_dir = lines.next().map(str::to_string);
    let own_dir = lines.next().map(str::to_string);
    Some((top, common_dir, own_dir))
}

/// Single-flight + short-TTL cached repo scan keyed by `(commonDir, originUrl)`. Concurrent
/// worktree reads for the same repository share one scan instead of running N full scans.
fn read_repo_checkout_cached(
    top: &Path,
    common_dir: &str,
    origin_url: Option<&str>,
) -> Arc<CachedRepoCheckout> {
    let key = CheckoutCacheKey {
        common_dir: common_dir.to_string(),
        origin_url: origin_url.map(str::to_string),
    };
    let cache = checkout_cache();
    let guard = loop {
        let waiter = {
            let mut state = cache
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(entry) = state.entries.get(&key) {
                if entry.captured_at.elapsed() < CHECKOUT_CACHE_TTL {
                    return entry.snapshot.clone();
                }
            }
            if let Some(flight) = state.in_flight.get(&key) {
                Some(flight.clone())
            } else {
                let flight = Arc::new((Mutex::new(false), Condvar::new()));
                state.in_flight.insert(key.clone(), flight.clone());
                break CheckoutInFlightGuard {
                    key: key.clone(),
                    flight,
                };
            }
        };
        if let Some(flight) = waiter {
            let (lock, cvar) = &*flight;
            let mut done = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            while !*done {
                done = cvar
                    .wait(done)
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
            }
        }
    };

    let snapshot = Arc::new(scan_repo_checkout(top, Some(common_dir)));
    {
        let mut state = cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if state.entries.len() >= CHECKOUT_CACHE_MAX_ENTRIES {
            state
                .entries
                .retain(|_, entry| entry.captured_at.elapsed() < CHECKOUT_CACHE_TTL);
            if state.entries.len() >= CHECKOUT_CACHE_MAX_ENTRIES {
                state.entries.clear();
            }
        }
        state.entries.insert(
            key,
            CachedCheckoutEntry {
                captured_at: Instant::now(),
                snapshot: snapshot.clone(),
            },
        );
    }
    drop(guard);
    snapshot
}

enum ScanTask {
    MainRepo(PathBuf),
    Submodule {
        top: PathBuf,
        marker: char,
        path: String,
        pin: Option<String>,
    },
    Worktree {
        path: PathBuf,
        branch: Option<String>,
        prunable: bool,
    },
}

enum ScanOutcome {
    MainRepo(Value),
    Submodule(Value),
    Worktree(Value),
}

fn scan_repo_checkout(top: &Path, common_dir: Option<&str>) -> CachedRepoCheckout {
    let main_ref = main_ref(top);
    let last_fetch_ms = last_fetch_ms(top, common_dir);
    let stashes = stashes(top);
    let (main_worktree_path, linked_worktrees) = list_worktrees(top);
    let primary_dir = main_worktree_path.as_deref().unwrap_or(top);
    let (submodule_entries, pinned_on_main) = list_submodules(primary_dir, main_ref.as_deref());

    let mut tasks = Vec::with_capacity(1 + submodule_entries.len() + linked_worktrees.len());
    let has_main_task = main_worktree_path
        .as_ref()
        .is_some_and(|path| path.is_dir());
    if let Some(main_path) = main_worktree_path.as_ref().filter(|path| path.is_dir()) {
        tasks.push(ScanTask::MainRepo(main_path.clone()));
    }
    for (marker, path) in submodule_entries {
        let pin = pinned_on_main.get(&path).cloned();
        tasks.push(ScanTask::Submodule {
            top: primary_dir.to_path_buf(),
            marker,
            path,
            pin,
        });
    }
    for (path, branch, prunable) in linked_worktrees {
        tasks.push(ScanTask::Worktree {
            path,
            branch,
            prunable,
        });
    }

    // One flat worker pool for main repo, submodules, and linked worktrees instead of nested
    // 8x8 thread scopes. Every underlying `git()` call also acquires the global checkout budget.
    let main_ref_ref = main_ref.as_deref();
    let outcomes = parallel_map(tasks, |task| match task {
        ScanTask::MainRepo(dir) => ScanOutcome::MainRepo(repository(&dir, main_ref_ref, &[])),
        ScanTask::Submodule {
            top,
            marker,
            path,
            pin,
        } => ScanOutcome::Submodule(scan_submodule(&top, marker, path, pin)),
        ScanTask::Worktree {
            path,
            branch,
            prunable,
        } => ScanOutcome::Worktree(scan_worktree(path, branch, prunable, main_ref_ref)),
    });

    let mut main_repo_state = None;
    let mut main_submodules = Vec::new();
    let mut worktrees = Vec::new();
    for outcome in outcomes {
        match outcome {
            ScanOutcome::MainRepo(value) => main_repo_state = Some(value),
            ScanOutcome::Submodule(value) => main_submodules.push(value),
            ScanOutcome::Worktree(value) => worktrees.push(value),
        }
    }
    if !has_main_task && main_repo_state.is_none() && find_worktree_state(&worktrees, top).is_none()
    {
        main_repo_state = Some(repository(top, main_ref_ref, &[]));
    }
    let mut worktree_submodules = HashMap::new();
    if main_worktree_path.is_none() {
        worktree_submodules.insert(
            normalize_checkout_path(&top.to_string_lossy()),
            main_submodules.clone(),
        );
    }

    CachedRepoCheckout {
        main_ref,
        last_fetch_ms,
        stashes,
        main_repo_state,
        main_submodules,
        worktree_submodules: Mutex::new(worktree_submodules),
        worktrees,
    }
}

fn scan_submodules(top: &Path, main_ref: Option<&str>) -> Vec<Value> {
    let (entries, pinned_on_main) = list_submodules(top, main_ref);
    if entries.is_empty() {
        return Vec::new();
    }
    parallel_map(entries, |(marker, path)| {
        let pin = pinned_on_main.get(&path).cloned();
        scan_submodule(top, marker, path, pin)
    })
}

fn submodules_for_worktree(
    snapshot: &CachedRepoCheckout,
    top: &Path,
    is_main_worktree: bool,
) -> Vec<Value> {
    if is_main_worktree {
        return snapshot.main_submodules.clone();
    }
    let key = normalize_checkout_path(&top.to_string_lossy());
    if let Some(cached) = snapshot
        .worktree_submodules
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&key)
        .cloned()
    {
        return cached;
    }
    let scanned = scan_submodules(top, snapshot.main_ref.as_deref());
    snapshot
        .worktree_submodules
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(key, scanned.clone());
    scanned
}

fn assemble_checkout_state(
    top: &Path,
    snapshot: &CachedRepoCheckout,
    origin_url: Option<String>,
    common_dir: Option<String>,
    is_main_worktree: bool,
) -> Value {
    let mut state = if is_main_worktree {
        snapshot
            .main_repo_state
            .clone()
            .unwrap_or_else(|| repository(top, snapshot.main_ref.as_deref(), &[]))
    } else {
        find_worktree_state(&snapshot.worktrees, top)
            .unwrap_or_else(|| repository(top, snapshot.main_ref.as_deref(), &[]))
    };
    let submodules = submodules_for_worktree(snapshot, top, is_main_worktree);
    let object = state.as_object_mut().expect("repository answers an object");
    object.remove("missing");
    object.insert("isRepo".into(), json!(true));
    object.insert("matches".into(), json!(true));
    object.insert("originUrl".into(), json!(origin_url));
    object.insert("mainRef".into(), json!(snapshot.main_ref));
    object.insert("lastFetchMs".into(), json!(snapshot.last_fetch_ms));
    object.insert("commonDir".into(), json!(common_dir));
    object.insert("isMainWorktree".into(), json!(is_main_worktree));
    object.insert("stashes".into(), json!(snapshot.stashes));
    object.insert("submodules".into(), json!(submodules));
    object.insert("worktrees".into(), json!(snapshot.worktrees));
    state
}

fn find_worktree_state(worktrees: &[Value], top: &Path) -> Option<Value> {
    let top_norm = normalize_checkout_path(&top.to_string_lossy());
    if let Some(found) = worktrees.iter().find(|entry| {
        entry.get("missing").and_then(Value::as_bool) != Some(true)
            && entry.get("unreadable").and_then(Value::as_bool) != Some(true)
            && entry
                .get("path")
                .and_then(Value::as_str)
                .is_some_and(|path| normalize_checkout_path(path) == top_norm)
    }) {
        return Some(found.clone());
    }
    let top_canon = std::fs::canonicalize(top).ok()?;
    worktrees
        .iter()
        .find(|entry| {
            entry.get("missing").and_then(Value::as_bool) != Some(true)
                && entry.get("unreadable").and_then(Value::as_bool) != Some(true)
                && entry
                    .get("path")
                    .and_then(Value::as_str)
                    .and_then(|path| std::fs::canonicalize(path).ok())
                    .is_some_and(|canon| canon == top_canon)
        })
        .cloned()
}

fn is_windows_path(path: &str) -> bool {
    let bytes = path.as_bytes();
    (bytes.len() >= 2
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes.len() == 2 || matches!(bytes[2], b'/' | b'\\')))
        || path.starts_with("\\\\")
        || path.starts_with("//")
}

pub fn normalize_checkout_path(path: &str) -> String {
    let trimmed = path.trim();
    let windows = is_windows_path(trimmed);
    let mut normalized = if windows {
        trimmed.replace('\\', "/")
    } else {
        trimmed.to_string()
    };
    while normalized.len() > 1 && normalized.ends_with('/') {
        if windows && normalized.len() == 3 && normalized.as_bytes()[1] == b':' {
            break;
        }
        normalized.pop();
    }
    if windows {
        normalized.make_ascii_lowercase();
    }
    normalized
}

/// `git@github.com:Owner/Repo.git`, `https://github.com/owner/repo` and `ssh://git@github.com/owner/repo/`
/// all read `github.com/owner/repo`, so two computers that cloned one repository differently match.
pub fn normalize_origin(url: &str) -> String {
    let mut url = url.trim().trim_end_matches('/').to_ascii_lowercase();
    for scheme in ["https://", "http://", "ssh://", "git://"] {
        if let Some(rest) = url.strip_prefix(scheme) {
            url = rest.to_string();
        }
    }
    if let Some((_, rest)) = url.split_once('@') {
        url = rest.to_string();
    }
    // scp form `host:owner/repo`; a port in `host:22/owner/repo` goes too.
    if let Some((host, rest)) = url.split_once(':') {
        let rest = rest
            .trim_start_matches(|c: char| c.is_ascii_digit())
            .trim_start_matches('/');
        url = format!("{host}/{rest}");
    }
    url.trim_end_matches(".git").to_string()
}

#[derive(Default)]
struct ParsedCheckoutStatus {
    branch: Option<String>,
    head: Option<String>,
    is_initial: bool,
    upstream: Option<String>,
    ahead_behind: Option<(u64, u64)>,
    changed: Vec<String>,
}

fn v2_xy_to_v1(xy: &str) -> String {
    xy.chars()
        .map(|ch| if ch == '.' { ' ' } else { ch })
        .collect()
}

/// Applies Git's `core.quotePath=false` C-style quoting so filenames containing control characters
/// (such as newlines), quotes, or backslashes match `git status --porcelain=v1` and never split
/// rendered lines.
fn quote_porcelain_v1_path(path: &str) -> std::borrow::Cow<'_, str> {
    let needs_quote = path
        .bytes()
        .any(|b| b < 0x20 || b == 0x7f || b == b'"' || b == b'\\');
    if !needs_quote {
        return std::borrow::Cow::Borrowed(path);
    }
    let mut quoted = String::with_capacity(path.len() + 4);
    quoted.push('"');
    for ch in path.chars() {
        match ch {
            '\\' => quoted.push_str("\\\\"),
            '"' => quoted.push_str("\\\""),
            '\x07' => quoted.push_str("\\a"),
            '\x08' => quoted.push_str("\\b"),
            '\t' => quoted.push_str("\\t"),
            '\n' => quoted.push_str("\\n"),
            '\x0b' => quoted.push_str("\\v"),
            '\x0c' => quoted.push_str("\\f"),
            '\r' => quoted.push_str("\\r"),
            c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                use std::fmt::Write as _;
                let _ = write!(quoted, "\\{:03o}", c as u32);
            }
            c => quoted.push(c),
        }
    }
    quoted.push('"');
    std::borrow::Cow::Owned(quoted)
}

/// Parses `git status --porcelain=v2 --branch -z --untracked-files=all --ignore-submodules=all`
/// into the exact branch, head, upstream, ahead/behind, and porcelain-v1 changed-file lines
/// `repository()` publishes.
fn parse_checkout_status_v2_z(stdout: &str) -> ParsedCheckoutStatus {
    let mut parsed = ParsedCheckoutStatus::default();
    let mut entries = stdout.split('\0');
    while let Some(entry) = entries.next() {
        if entry.is_empty() {
            continue;
        }
        if let Some(rest) = entry.strip_prefix("# ") {
            if let Some(oid) = rest.strip_prefix("branch.oid ") {
                let oid = oid.trim();
                if oid == "(initial)" {
                    parsed.is_initial = true;
                } else if !oid.is_empty() {
                    parsed.head = Some(oid.chars().take(10).collect());
                }
            } else if let Some(head) = rest.strip_prefix("branch.head ") {
                let head = head.trim();
                if !head.is_empty() && head != "(detached)" {
                    parsed.branch = Some(head.to_string());
                }
            } else if let Some(upstream) = rest.strip_prefix("branch.upstream ") {
                let upstream = upstream.trim();
                if !upstream.is_empty() {
                    parsed.upstream = Some(upstream.to_string());
                }
            } else if let Some(ab) = rest.strip_prefix("branch.ab ") {
                let mut parts = ab.split_whitespace();
                if let (Some(ahead), Some(behind)) = (
                    parts
                        .next()
                        .and_then(|value| value.strip_prefix('+'))
                        .and_then(|value| value.parse::<u64>().ok()),
                    parts
                        .next()
                        .and_then(|value| value.strip_prefix('-'))
                        .and_then(|value| value.parse::<u64>().ok()),
                ) {
                    parsed.ahead_behind = Some((ahead, behind));
                }
            }
        } else if let Some(path) = entry.strip_prefix("? ") {
            if !path.is_empty() {
                parsed
                    .changed
                    .push(format!("?? {}", quote_porcelain_v1_path(path)));
            }
        } else if entry.starts_with("1 ") {
            // `1 <XY> <sub> <mH> <mI> <mW> <hH> <hI> <path>`
            let mut parts = entry.splitn(9, ' ');
            let _tag = parts.next();
            if let (Some(xy), Some(path)) = (parts.next(), parts.nth(6)) {
                parsed.changed.push(format!(
                    "{} {}",
                    v2_xy_to_v1(xy),
                    quote_porcelain_v1_path(path)
                ));
            }
        } else if entry.starts_with("2 ") {
            // `2 <XY> <sub> <mH> <mI> <mW> <hH> <hI> <X><score> <path>\0<origPath>`
            let mut parts = entry.splitn(10, ' ');
            let _tag = parts.next();
            let xy = parts.next();
            let path = parts.nth(7);
            let orig_path = entries.next();
            if let (Some(xy), Some(path)) = (xy, path) {
                let xy_v1 = v2_xy_to_v1(xy);
                let quoted_path = quote_porcelain_v1_path(path);
                match orig_path {
                    Some(orig) if !orig.is_empty() => {
                        let quoted_orig = quote_porcelain_v1_path(orig);
                        parsed
                            .changed
                            .push(format!("{xy_v1} {quoted_orig} -> {quoted_path}"));
                    }
                    _ => parsed.changed.push(format!("{xy_v1} {quoted_path}")),
                }
            }
        } else if entry.starts_with("u ") {
            // `u <XY> <sub> <m1> <m2> <m3> <mW> <h1> <h2> <h3> <path>`
            let mut parts = entry.splitn(11, ' ');
            let _tag = parts.next();
            if let (Some(xy), Some(path)) = (parts.next(), parts.nth(8)) {
                parsed.changed.push(format!(
                    "{} {}",
                    v2_xy_to_v1(xy),
                    quote_porcelain_v1_path(path)
                ));
            }
        }
    }
    parsed
}

fn rev_list_ahead_behind(dir: &Path, base: &str) -> Option<(u64, u64)> {
    let counts = git(
        dir,
        &[
            "rev-list",
            "--left-right",
            "--count",
            &format!("HEAD...{base}"),
        ],
    )?;
    let mut parts = counts.split_whitespace().map(|n| n.parse::<u64>().ok());
    Some((parts.next()??, parts.next()??))
}

/// Branch, HEAD, the upstream's ahead/behind, changed files and the commits not on origin of the
/// repository at `dir`. `pins` are commits known to be pushed (a submodule's commits its
/// superproject's main records).
fn repository(dir: &Path, main_ref: Option<&str>, pins: &[String]) -> Value {
    // One `git status --porcelain=v2 --branch -z --untracked-files=all --ignore-submodules=all`
    // replaces five serial git spawns (`symbolic-ref`, `rev-parse HEAD`, `rev-parse @{upstream}`,
    // `rev-list --count`, `status --porcelain=v1`). Fall back to `rev-list --left-right --count`
    // only when detached, without an upstream, or when the tracking ref was pruned/gone.
    let status = git(
        dir,
        &[
            "status",
            "--porcelain=v2",
            "--branch",
            "-z",
            "--untracked-files=all",
            "--ignore-submodules=all",
        ],
    )
    .map(|raw| parse_checkout_status_v2_z(&raw))
    .unwrap_or_default();
    let mut upstream = status.upstream;
    let (ahead, behind) = if let Some((ahead, behind)) = status.ahead_behind {
        (json!(ahead), json!(behind))
    } else if !status.is_initial {
        let tried_upstream = upstream.clone();
        let counts = upstream
            .as_deref()
            .and_then(|base| rev_list_ahead_behind(dir, base))
            .or_else(|| {
                // `porcelain=v2` emits `branch.upstream` without `branch.ab` when the tracking ref
                // was pruned/gone (unlike `rev-parse @{upstream}`, which failed). Clear unresolved
                // upstreams and compare against `main_ref`.
                upstream = None;
                main_ref
                    .filter(|base| tried_upstream.as_deref() != Some(*base))
                    .and_then(|base| rev_list_ahead_behind(dir, base))
            });
        counts.map_or((Value::Null, Value::Null), |(ahead, behind)| {
            (json!(ahead), json!(behind))
        })
    } else {
        (Value::Null, Value::Null)
    };
    let (not_on_origin_count, not_on_origin) = if !status.is_initial {
        commits_not_on_origin(dir, main_ref, pins)
    } else {
        (0, Vec::new())
    };
    json!({
        "path": dir.to_string_lossy(),
        "branch": status.branch,
        "head": status.head,
        "upstream": upstream,
        "ahead": ahead,
        "behind": behind,
        "changedCount": status.changed.len(),
        "changed": status.changed.into_iter().take(LIST_LIMIT).collect::<Vec<_>>(),
        "notOnOriginCount": not_on_origin_count,
        "notOnOrigin": not_on_origin,
    })
}

/// The commits HEAD has that origin does not: on no remote-tracking branch, not one of `pins`'
/// ancestors, and not a patch origin's main already holds (`git cherry` marks those `-`).
/// The count, and the first `LIST_LIMIT` with their subjects.
fn commits_not_on_origin(
    dir: &Path,
    main_ref: Option<&str>,
    pins: &[String],
) -> (usize, Vec<Value>) {
    let mut args = vec!["rev-list", "--max-count=500", "HEAD", "--not", "--remotes"];
    args.extend(pins.iter().map(String::as_str));
    let Some(listed) = git(dir, &args) else {
        return (0, Vec::new());
    };
    let mut shas: Vec<String> = listed.lines().map(|sha| sha.trim().to_string()).collect();
    shas.retain(|sha| !sha.is_empty());
    if shas.is_empty() {
        return (0, Vec::new());
    }
    if let Some(base) = main_ref {
        if let Some(cherry) = git(dir, &["cherry", base, "HEAD"]) {
            let landed: std::collections::HashSet<&str> = cherry
                .lines()
                .filter_map(|line| line.strip_prefix("- "))
                .map(str::trim)
                .collect();
            shas.retain(|sha| !landed.contains(sha.as_str()));
        }
    }
    // Subjects of the listed ones only, in one call: a long-lived branch can hold hundreds.
    let listed: Vec<&str> = shas.iter().take(LIST_LIMIT).map(String::as_str).collect();
    let mut args = vec!["log", "--no-walk=unsorted", "--format=%H%x09%ct%x09%s"];
    args.extend(listed.iter().copied());
    let commits = git(dir, &args)
        .unwrap_or_default()
        .lines()
        .filter_map(|line| {
            let mut parts = line.splitn(3, '\t');
            let sha = parts.next()?;
            let time = parts.next()?;
            Some(json!({
                "sha": &sha[..sha.len().min(10)],
                "subject": parts.next().unwrap_or(""),
                "committedMs": time.trim().parse::<i64>().ok().map(|seconds| seconds * 1000),
            }))
        })
        .collect();
    (shas.len(), commits)
}

/// `refs/remotes/origin/HEAD`'s branch, else origin's main or master, as `origin/<name>`.
fn main_ref(dir: &Path) -> Option<String> {
    if let Some(head) = git(
        dir,
        &[
            "symbolic-ref",
            "--quiet",
            "--short",
            "refs/remotes/origin/HEAD",
        ],
    ) {
        let head = head.trim();
        if !head.is_empty() {
            return Some(head.to_string());
        }
    }
    ["origin/main", "origin/master"]
        .into_iter()
        .find_map(|name| {
            git(
                dir,
                &[
                    "rev-parse",
                    "--verify",
                    "--quiet",
                    &format!("refs/remotes/{name}"),
                ],
            )
            .map(|_| name.to_string())
        })
}

/// When the checkout last fetched (FETCH_HEAD's time), so "behind" can say how fresh it is.
fn last_fetch_ms(dir: &Path, common_dir: Option<&str>) -> Option<i64> {
    let owned_dir;
    let git_dir = match common_dir {
        Some(path) => path,
        None => {
            owned_dir = git(
                dir,
                &["rev-parse", "--path-format=absolute", "--git-common-dir"],
            )?;
            owned_dir.trim()
        }
    };
    std::fs::metadata(Path::new(git_dir).join("FETCH_HEAD"))
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|elapsed| elapsed.as_millis() as i64)
}

fn stashes(dir: &Path) -> Vec<Value> {
    git(dir, &["stash", "list", "--format=%gd%x09%s%x09%ct"])
        .unwrap_or_default()
        .lines()
        .filter_map(|line| {
            let mut parts = line.splitn(3, '\t');
            Some(json!({
                "ref": parts.next()?,
                "subject": parts.next()?,
                "createdMs": parts.next().and_then(|t| t.trim().parse::<i64>().ok()).map(|s| s * 1000),
            }))
        })
        .collect()
}

/// Lists submodules and the commits pinned on `project_main` in two cheap root calls.
fn list_submodules(
    top: &Path,
    project_main: Option<&str>,
) -> (Vec<(char, String)>, HashMap<String, String>) {
    let Some(status) = git(top, &["submodule", "status"]) else {
        return (Vec::new(), HashMap::new());
    };
    let entries: Vec<(char, String)> = status
        .lines()
        .filter_map(|line| {
            let marker = line.chars().next()?;
            let path = line.get(1..)?.split_whitespace().nth(1)?.to_string();
            Some((marker, path))
        })
        .collect();
    // The commit every submodule has on the superproject's main, read in one call.
    let mut pinned_on_main = HashMap::new();
    if let Some(base) = project_main {
        if !entries.is_empty() {
            let mut args = vec!["ls-tree", base, "--"];
            args.extend(entries.iter().map(|(_, path)| path.as_str()));
            for line in git(top, &args).unwrap_or_default().lines() {
                if let Some((meta, path)) = line.split_once('\t') {
                    if let Some(sha) = meta.split_whitespace().nth(2) {
                        pinned_on_main.insert(path.to_string(), sha.to_string());
                    }
                }
            }
        }
    }
    (entries, pinned_on_main)
}

/// Each initialised submodule: whether its checkout moved off what HEAD records, its changed
/// files, and its commits not on origin, counting what the superproject's main pins as pushed.
fn scan_submodule(top: &Path, marker: char, path: String, pin: Option<String>) -> Value {
    if marker == '-' {
        return json!({ "path": path, "initialized": false });
    }
    let dir = top.join(&path);
    if !answers(&dir) {
        return json!({ "path": path, "initialized": true, "unreadable": true });
    }
    let pins: Vec<String> = pin.into_iter().collect();
    let mut state = repository(&dir, main_ref(&dir).as_deref(), &pins);
    let object = state.as_object_mut().expect("repository answers an object");
    object.insert("path".into(), json!(path));
    object.insert("initialized".into(), json!(true));
    object.insert("pointerMoved".into(), json!(marker == '+'));
    object.insert("conflicted".into(), json!(marker == 'U'));
    state
}

/// Parses `git worktree list --porcelain` into `(main_worktree_path, linked_worktrees)`.
/// Git always emits the main worktree first (or a bare entry); remaining entries are linked
/// worktrees.
fn list_worktrees(top: &Path) -> (Option<PathBuf>, Vec<(PathBuf, Option<String>, bool)>) {
    let listed = git(top, &["worktree", "list", "--porcelain"]).unwrap_or_default();
    let mut main_worktree = None;
    let mut linked = Vec::new();
    for (index, block) in listed.split("\n\n").enumerate() {
        let mut path = None;
        let mut branch = None;
        let mut prunable = false;
        let mut bare = false;
        for line in block.lines() {
            if let Some(rest) = line.strip_prefix("worktree ") {
                path = Some(PathBuf::from(rest));
            } else if let Some(rest) = line.strip_prefix("branch ") {
                branch = Some(rest.trim_start_matches("refs/heads/").to_string());
            } else if line.starts_with("prunable") {
                prunable = true;
            } else if line == "bare" {
                bare = true;
            }
        }
        let Some(path) = path else {
            continue;
        };
        if bare {
            continue;
        }
        if index == 0 {
            main_worktree = Some(path);
        } else {
            linked.push((path, branch, prunable));
        }
    }
    (main_worktree, linked)
}

/// One linked worktree: branch or detached, changed files, and commits not on origin; a missing
/// folder is reported, not read.
fn scan_worktree(
    path: PathBuf,
    branch: Option<String>,
    prunable: bool,
    main_ref: Option<&str>,
) -> Value {
    if prunable || !path.is_dir() {
        return json!({ "path": path.to_string_lossy(), "branch": branch, "missing": true });
    }
    if !answers(&path) {
        return json!({ "path": path.to_string_lossy(), "branch": branch, "missing": false, "unreadable": true });
    }
    let mut state = repository(&path, main_ref, &[]);
    if let Some(object) = state.as_object_mut() {
        object.insert("missing".into(), json!(false));
    }
    state
}

/// How many git readers run at once: the Mac's checkout has 15 worktrees and 10 submodules, and
/// one after another they took seconds (each read is a handful of short git calls).
const READERS: usize = 8;

/// `items` through `read` on up to `READERS` threads, answers in the items' order.
pub fn parallel_map<T: Send, R: Send>(items: Vec<T>, read: impl Fn(T) -> R + Sync) -> Vec<R> {
    let total = items.len();
    let queue = std::sync::Mutex::new(items.into_iter().enumerate());
    let answers = std::sync::Mutex::new((0..total).map(|_| None).collect::<Vec<Option<R>>>());
    std::thread::scope(|scope| {
        for _ in 0..READERS.min(total) {
            scope.spawn(|| loop {
                let next = queue.lock().unwrap_or_else(|p| p.into_inner()).next();
                let Some((index, item)) = next else { break };
                let answer = read(item);
                answers.lock().unwrap_or_else(|p| p.into_inner())[index] = Some(answer);
            });
        }
    });
    answers
        .into_inner()
        .unwrap_or_else(|p| p.into_inner())
        .into_iter()
        .flatten()
        .collect()
}

/// How long one git call may take. Some folders block every read (on the Mac, projects under
/// ~/dev/references and on the offload volume hang `ls` itself); git there never returned, so the
/// whole read missed the relay's time limit and each call left a git process behind for good.
const GIT_CALL_TIMEOUT: Duration = Duration::from_secs(10);

/// One read-only git call in `dir`, ended after `GIT_CALL_TIMEOUT` with everything it started;
/// `None` when git is missing, the call fails or it ran out of time.
fn git(dir: &Path, args: &[&str]) -> Option<String> {
    let _permit = acquire_checkout_git_permit();
    let args = [
        &["-c", "safe.directory=*", "-c", "core.quotePath=false"][..],
        args,
    ]
    .concat();
    let mut command = crate::platform::git_program::git_command(dir, &args);
    command
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_TERMINAL_PROMPT", "0");
    let output = run_bounded(
        command,
        RunLimits {
            timeout: GIT_CALL_TIMEOUT,
            stdin: None,
            stdout: Keep::Head(32 << 20),
            stderr: Keep::Head(0),
        },
    )
    .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Whether git answers in `dir` at all: a worktree or submodule on a folder that blocks is
/// reported as unreadable after one call instead of costing every call its time limit.
fn answers(dir: &Path) -> bool {
    git(dir, &["rev-parse", "--git-dir"]).is_some()
}
