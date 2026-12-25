//! A short-lived cache of [`super::discover::discover`] answers, so a burst of requests (a
//! Changes refresh, the diff counts, the tray) reads the disk once, and presentation can publish
//! `repos` from memory alone. The background pass (`refresh`) prioritizes active/working/multi-repo
//! projects, gates rediscovery on cheap folder/git metadata mtime stamps, and backs off idle
//! unchanged projects so large project lists (hundreds of idle projects) do not churn the disk
//! every minute while new or opened repos are still discovered promptly.

use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, UNIX_EPOCH};

use super::RepoSet;

/// How long an answer is reused on the request path (`repo_set`).
const FRESH_FOR: Duration = Duration::from_secs(5);

/// How long after a request-path `repo_set` access a project stays in the active refresh tier.
const ACTIVE_ACCESS_WINDOW: Duration = Duration::from_secs(10 * 60);

/// Cheap metadata-stamp check interval for active, working, or multi-repo projects.
const ACTIVE_CHECK_INTERVAL: Duration = Duration::from_secs(60);

/// Adaptive backoff intervals (in seconds) between cheap metadata-stamp checks for idle unchanged
/// projects (2m -> 5m -> 10m -> 15m).
const IDLE_CHECK_BACKOFF_SECS: &[u64] = &[120, 300, 600, 900];

/// Check interval for idle projects whose last discovery returned `None` (missing directory or
/// subdirectory inside a repository).
const MISSING_IDLE_CHECK_INTERVAL: Duration = Duration::from_secs(30 * 60);

/// Safety full-rediscovery TTL when the cheap metadata stamp is unchanged (catches nested level-2
/// `git clone` / `git init` inside an existing subfolder or in-place submodule initialization).
const ACTIVE_FULL_REFRESH_COMPLEX_TTL: Duration = Duration::from_secs(5 * 60);
const ACTIVE_FULL_REFRESH_SIMPLE_TTL: Duration = Duration::from_secs(15 * 60);
const IDLE_FULL_REFRESH_COMPLEX_TTL: Duration = Duration::from_secs(30 * 60);
const IDLE_FULL_REFRESH_SIMPLE_TTL: Duration = Duration::from_secs(60 * 60);

/// Upper bounds per 60-second background pass so hundreds of projects spread smoothly over passes
/// instead of stalling the metadata worker.
const MAX_FULL_READS_PER_PASS: usize = 48;
const MAX_STAMP_CHECKS_PER_PASS: usize = 160;

const MAX_CACHE_ENTRIES: usize = 4096;

#[derive(Clone)]
struct CacheEntry {
    /// When `set` was last read from disk (controls `FRESH_FOR` on `repo_set` and safety full TTL).
    read_at: Instant,
    /// When the background pass last verified this entry (stamp hit or full read).
    checked_at: Instant,
    /// Last time the request path (`repo_set`) asked for this key.
    last_requested_at: Option<Instant>,
    /// Cheap folder + `.git` / `.gitmodules` / workspace / sub-repo metadata fingerprint.
    stamp: u64,
    /// Any `.code-workspace` file(s) observed during the last full read so the cheap stamp tracks
    /// in-place edits without `read_dir`.
    code_workspaces: Vec<PathBuf>,
    /// Whether any `.gitmodules` file existed in the scanned folder(s) during the last full read.
    has_gitmodules: bool,
    /// Canonical worktree roots observed during the last full read, for zero-syscall
    /// `repo_has_working_session` lookups during background planning.
    canonical_roots: Vec<PathBuf>,
    /// Consecutive background checks where neither stamp nor published repos changed.
    unchanged_streak: u32,
    set: Option<Arc<RepoSet>>,
}

impl CacheEntry {
    fn is_active(&self, now: Instant) -> bool {
        if self
            .last_requested_at
            .is_some_and(|at| now.saturating_duration_since(at) < ACTIVE_ACCESS_WINDOW)
        {
            return true;
        }
        if self.set.as_ref().is_some_and(|set| set.is_multi()) {
            return true;
        }
        self.canonical_roots
            .iter()
            .any(|root| crate::session_git_status::git_stamp::repo_has_working_session(root))
    }

    /// Plain single-repo project with no submodules or `.code-workspace` file: any new repo,
    /// `.gitmodules`, or `.code-workspace` changes the root folder's own metadata directly.
    fn is_simple_single_repo(&self) -> bool {
        self.set
            .as_ref()
            .is_some_and(|set| set.root_is_repo && !set.is_multi() && set.session.is_none())
            && !self.has_gitmodules
            && self.code_workspaces.is_empty()
    }

    fn check_interval(&self, is_active: bool) -> Duration {
        if is_active {
            return ACTIVE_CHECK_INTERVAL;
        }
        if self.set.is_none() {
            return MISSING_IDLE_CHECK_INTERVAL;
        }
        let idx = (self.unchanged_streak as usize).min(IDLE_CHECK_BACKOFF_SECS.len() - 1);
        Duration::from_secs(IDLE_CHECK_BACKOFF_SECS[idx])
    }

    fn full_refresh_ttl(&self, is_active: bool) -> Duration {
        if is_active {
            if self.is_simple_single_repo() {
                ACTIVE_FULL_REFRESH_SIMPLE_TTL
            } else {
                ACTIVE_FULL_REFRESH_COMPLEX_TTL
            }
        } else if self.set.is_none() {
            MISSING_IDLE_CHECK_INTERVAL
        } else if self.is_simple_single_repo() {
            IDLE_FULL_REFRESH_SIMPLE_TTL
        } else {
            IDLE_FULL_REFRESH_COMPLEX_TTL
        }
    }
}

fn cache() -> &'static Mutex<HashMap<String, CacheEntry>> {
    static CACHE: OnceLock<Mutex<HashMap<String, CacheEntry>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn key(path: &str) -> String {
    path.trim().trim_end_matches('/').to_string()
}

fn key_folders(normalized_key: &str) -> Vec<&Path> {
    match super::extras::split_key(normalized_key) {
        Some((main, extras)) => {
            let mut folders = Vec::with_capacity(1 + extras.len());
            folders.push(Path::new(main));
            folders.extend(extras.into_iter().map(Path::new));
            folders
        }
        None => vec![Path::new(normalized_key)],
    }
}

fn hash_metadata(hasher: &mut DefaultHasher, meta: &std::fs::Metadata) {
    true.hash(hasher);
    meta.len().hash(hasher);
    meta.is_dir().hash(hasher);
    meta.is_file().hash(hasher);
    if let Ok(mtime) = meta.modified() {
        if let Ok(dur) = mtime.duration_since(UNIX_EPOCH) {
            dur.as_secs().hash(hasher);
            dur.subsec_nanos().hash(hasher);
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        meta.ctime().hash(hasher);
        meta.ctime_nsec().hash(hasher);
        meta.ino().hash(hasher);
    }
}

fn hash_path_meta(hasher: &mut DefaultHasher, path: &Path) {
    match std::fs::symlink_metadata(path) {
        Ok(meta) => hash_metadata(hasher, &meta),
        Err(_) => false.hash(hasher),
    }
}

/// Cheap metadata-only fingerprint of the folder(s), `.git` / `.gitmodules` / worktree-record
/// markers, known `.code-workspace` files, and discovered sub-repo `.git` markers. Performs only
/// `lstat` calls (zero `read_dir` walks).
fn compute_key_stamp(
    normalized_key: &str,
    set: Option<&RepoSet>,
    code_workspaces: &[PathBuf],
) -> u64 {
    let mut hasher = DefaultHasher::new();
    normalized_key.hash(&mut hasher);
    for folder in key_folders(normalized_key) {
        hash_path_meta(&mut hasher, folder);
        hash_path_meta(&mut hasher, &folder.join(".git"));
        hash_path_meta(&mut hasher, &folder.join(".gitmodules"));
        hash_path_meta(&mut hasher, &folder.join(super::record::RECORD_FILE));
    }
    code_workspaces.len().hash(&mut hasher);
    for workspace in code_workspaces {
        workspace.hash(&mut hasher);
        hash_path_meta(&mut hasher, workspace);
    }
    if let Some(set) = set {
        set.root_is_repo.hash(&mut hasher);
        if let Some(session) = &set.session {
            let record_path = super::record::record_path(Path::new(&session.root));
            record_path.hash(&mut hasher);
            hash_path_meta(&mut hasher, &record_path);
        }
        set.repos.len().hash(&mut hasher);
        for repo in set.repos.iter().take(super::discover::MAX_REPOS) {
            let repo_path = Path::new(&repo.path);
            repo.path.hash(&mut hasher);
            hash_path_meta(&mut hasher, repo_path);
            hash_path_meta(&mut hasher, &repo_path.join(".git"));
        }
    } else {
        false.hash(&mut hasher);
    }
    hasher.finish()
}

/// What `key` covers on disk: a folder's repos, or for a project with extra folders
/// (extras.rs `repo_key`) its main folder's and theirs together.
fn read(key: &str) -> Option<RepoSet> {
    match super::extras::split_key(key) {
        Some((main, extras)) => super::extras::combine(main, &extras),
        None => super::discover::discover(Path::new(key)),
    }
}

struct ReadOutcome {
    set: Option<Arc<RepoSet>>,
    stamp: u64,
    code_workspaces: Vec<PathBuf>,
    has_gitmodules: bool,
    canonical_roots: Vec<PathBuf>,
}

fn read_with_stamp(normalized_key: &str) -> ReadOutcome {
    let set = read(normalized_key).map(Arc::new);
    let folders = key_folders(normalized_key);
    let mut code_workspaces = Vec::new();
    let mut has_gitmodules = false;
    let mut canonical_roots = Vec::new();
    let mut seen_roots = HashSet::new();

    for folder in &folders {
        if std::fs::symlink_metadata(folder.join(".gitmodules")).is_ok() {
            has_gitmodules = true;
        }
        if let Some(ws) = super::discover::code_workspace_file(folder) {
            code_workspaces.push(ws);
        }
        if let Ok(canonical) = std::fs::canonicalize(folder) {
            if seen_roots.insert(canonical.clone()) {
                canonical_roots.push(canonical);
            }
        }
    }
    if let Some(repo_set) = &set {
        for repo in repo_set.repos.iter().take(super::discover::MAX_REPOS) {
            if let Ok(canonical) = std::fs::canonicalize(&repo.path) {
                if seen_roots.insert(canonical.clone()) {
                    canonical_roots.push(canonical);
                }
            }
        }
    }

    let stamp = compute_key_stamp(normalized_key, set.as_deref(), &code_workspaces);
    ReadOutcome {
        set,
        stamp,
        code_workspaces,
        has_gitmodules,
        canonical_roots,
    }
}

fn store_outcome(
    normalized_key: &str,
    outcome: ReadOutcome,
    unchanged_streak: u32,
    mark_requested: bool,
) {
    let now = Instant::now();
    if let Ok(mut cache) = cache().lock() {
        if cache.len() > MAX_CACHE_ENTRIES && !cache.contains_key(normalized_key) {
            cache.clear();
        }
        let previous_requested = cache
            .get(normalized_key)
            .and_then(|entry| entry.last_requested_at);
        let last_requested_at = if mark_requested {
            Some(now)
        } else {
            previous_requested
        };
        cache.insert(
            normalized_key.to_string(),
            CacheEntry {
                read_at: now,
                checked_at: now,
                last_requested_at,
                stamp: outcome.stamp,
                code_workspaces: outcome.code_workspaces,
                has_gitmodules: outcome.has_gitmodules,
                canonical_roots: outcome.canonical_roots,
                unchanged_streak,
                set: outcome.set,
            },
        );
    }
}

/// The repos `path` covers, from the cache when fresh, else read from disk now.
pub fn repo_set(path: &str) -> Option<Arc<RepoSet>> {
    let path = key(path);
    if path.is_empty() {
        return None;
    }
    let now = Instant::now();
    if let Ok(mut cache) = cache().lock() {
        if let Some(entry) = cache.get_mut(&path) {
            entry.last_requested_at = Some(now);
            if now.saturating_duration_since(entry.read_at) < FRESH_FOR {
                return entry.set.clone();
            }
        }
    }
    let outcome = read_with_stamp(&path);
    let set = outcome.set.clone();
    store_outcome(&path, outcome, 0, true);
    set
}

/// The cached answer for `path`, however old, without reading the disk.
pub fn cached_repo_set(path: &str) -> Option<Arc<RepoSet>> {
    cache().lock().ok()?.get(&key(path))?.set.clone()
}

/// Whether `path` has a cached answer (with or without repos).
pub fn is_cached(path: &str) -> bool {
    cache()
        .lock()
        .map(|cache| cache.contains_key(&key(path)))
        .unwrap_or(true)
}

/// Forgets `path`, so the next read goes to the disk (after making or removing a session folder).
pub fn forget(path: &str) {
    if let Ok(mut cache) = cache().lock() {
        cache.remove(&key(path));
    }
}

enum RefreshAction {
    InitialRead,
    CheckStamp {
        entry: CacheEntry,
        force_full_read: bool,
    },
}

struct PlannedRefresh {
    priority: u8,
    checked_at: Option<Instant>,
    order_index: usize,
    original_path: String,
    normalized_key: String,
    action: RefreshAction,
}

fn published_repos_signature(set: &Option<Arc<RepoSet>>) -> Option<Vec<super::RepoEntry>> {
    set.as_ref()
        .filter(|set| set.is_multi())
        .map(|set| set.repos.clone())
}

/// Re-checks due project paths using cheap metadata stamps and adaptive idle backoff, returning
/// the paths whose published multi-repo set changed. Blocking; for the background pass.
pub fn refresh(paths: &[String]) -> Vec<String> {
    let now = Instant::now();
    let mut planned: Vec<PlannedRefresh> = Vec::new();
    {
        let Ok(cache) = cache().lock() else {
            return Vec::new();
        };
        let mut seen: HashSet<String> = HashSet::with_capacity(paths.len());
        for (order_index, original_path) in paths.iter().enumerate() {
            let normalized_key = key(original_path);
            if normalized_key.is_empty() || !seen.insert(normalized_key.clone()) {
                continue;
            }
            match cache.get(&normalized_key) {
                None => {
                    let main_folder = key_folders(&normalized_key)[0];
                    let priority = if crate::session_git_status::git_stamp::repo_has_working_session(
                        main_folder,
                    ) {
                        0
                    } else {
                        1
                    };
                    planned.push(PlannedRefresh {
                        priority,
                        checked_at: None,
                        order_index,
                        original_path: original_path.clone(),
                        normalized_key,
                        action: RefreshAction::InitialRead,
                    });
                }
                Some(entry) => {
                    let is_active = entry.is_active(now);
                    let check_interval = entry.check_interval(is_active);
                    if now.saturating_duration_since(entry.checked_at) < check_interval {
                        continue;
                    }
                    let full_ttl = entry.full_refresh_ttl(is_active);
                    let force_full_read = now.saturating_duration_since(entry.read_at) >= full_ttl;
                    planned.push(PlannedRefresh {
                        priority: if is_active { 0 } else { 2 },
                        checked_at: Some(entry.checked_at),
                        order_index,
                        original_path: original_path.clone(),
                        normalized_key,
                        action: RefreshAction::CheckStamp {
                            entry: entry.clone(),
                            force_full_read,
                        },
                    });
                }
            }
        }
    }

    if planned.is_empty() {
        return Vec::new();
    }

    planned.sort_by(|left, right| {
        left.priority
            .cmp(&right.priority)
            .then_with(|| left.checked_at.cmp(&right.checked_at))
            .then_with(|| left.order_index.cmp(&right.order_index))
    });

    let mut changed = Vec::new();
    let mut full_reads = 0usize;
    let mut stamp_checks = 0usize;

    for item in planned {
        match item.action {
            RefreshAction::InitialRead => {
                if full_reads >= MAX_FULL_READS_PER_PASS {
                    continue;
                }
                full_reads += 1;
                let before = cached_repo_set(&item.normalized_key);
                let outcome = read_with_stamp(&item.normalized_key);
                if published_repos_signature(&before) != published_repos_signature(&outcome.set) {
                    changed.push(item.original_path);
                }
                store_outcome(&item.normalized_key, outcome, 0, false);
            }
            RefreshAction::CheckStamp {
                entry,
                force_full_read,
            } => {
                if stamp_checks >= MAX_STAMP_CHECKS_PER_PASS {
                    continue;
                }
                stamp_checks += 1;
                let current_stamp = compute_key_stamp(
                    &item.normalized_key,
                    entry.set.as_deref(),
                    &entry.code_workspaces,
                );
                let stamp_unchanged = current_stamp == entry.stamp;
                if stamp_unchanged && !force_full_read {
                    if let Ok(mut cache) = cache().lock() {
                        if let Some(live) = cache.get_mut(&item.normalized_key) {
                            if live.stamp == entry.stamp {
                                live.checked_at = Instant::now();
                                live.unchanged_streak = live.unchanged_streak.saturating_add(1);
                            }
                        }
                    }
                    continue;
                }
                if full_reads >= MAX_FULL_READS_PER_PASS {
                    continue;
                }
                full_reads += 1;
                let before = cached_repo_set(&item.normalized_key);
                let outcome = read_with_stamp(&item.normalized_key);
                let repos_changed =
                    published_repos_signature(&before) != published_repos_signature(&outcome.set);
                if repos_changed {
                    changed.push(item.original_path);
                }
                let next_streak = if !repos_changed && stamp_unchanged {
                    entry.unchanged_streak.saturating_add(1)
                } else {
                    0
                };
                store_outcome(&item.normalized_key, outcome, next_streak, false);
            }
        }
    }

    changed
}

/// Reads `path` once when it has no answer yet (a project's first sighting), so it reaches the
/// sidebar with its repos already on it.
pub fn ensure(path: &str) {
    if !is_cached(path) {
        let _ = repo_set(path);
    }
}
