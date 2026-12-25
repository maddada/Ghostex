//! A project's Git answers read again only once something in its folder or its Git folders changed.
//!
//! CDXC:Git 2026-11-04 WHY:
//! The sidebar reads every visible project header's numbers on a cycle of about one project a second (apps/desktop/src/app/gx_store/git/poll.rs), and each read ran `git diff --numstat HEAD`: on Windows two git processes (Git for Windows' `cmd\git.exe` launcher, then the real git) plus a conhost and a Defender scan, about 0.85 a second with eight sessions open (measured 2026-11-03), whether or not anything had changed. The answer is kept per project until its folder or Git folder changes (`platform::folder_watch`).
//! CDXC:Git 2026-11-05 WHY:
//! The active project's full read (branch, status, numstat, untracked, upstream counts, remotes) ran every 15 seconds as well, about ten git processes each time and 0.4 s of CPU for `git status` alone in a repository with submodules (measured 2026-11-04 on macOS, issues-1027/macos-perf). It is kept the same way, with the shared Git folder watched too because the upstream counts read its refs. macOS watches with FSEvents. The GitHub CLI answer is never kept here; the client leases it.
//!
//! On Linux (no recursive OS folder watch), answers are gated by a pure-Rust `.git` + bounded
//! worktree stat-stamp (`session_git_status::git_stamp`) with adaptive idle backoff and instant
//! invalidation on explicit refreshes, git mutations, and agent turn completions. Cache keys are
//! canonicalized by worktree root so duplicate project entries share one probe and in-flight lock.

use serde_json::Value;
use std::collections::HashMap;
use std::future::Future;
#[cfg(any(windows, target_os = "macos"))]
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use super::CacheWatchPlan;
use crate::session_git_status::git_stamp;
use crate::typed_operations::TypedOperationError;

/// Adaptive backoff policy for stat-stamp-gated caching (used on Linux and for complete-stamp
/// untouched sub-repos inside multi-repo reads).
#[derive(Clone, Copy)]
#[cfg_attr(any(windows, target_os = "macos"), allow(dead_code))]
enum StatCachePolicy {
    /// Sidebar project header `diffStatsOnly`: working 30s, idle 60s -> 120s -> 240s, complete
    /// small-repo stamp 300s.
    DiffStats,
    /// Full project / sub-repo git state: working 20s, idle 60s -> 120s, complete small-repo stamp
    /// 300s.
    FullState,
}

impl StatCachePolicy {
    #[cfg_attr(any(windows, target_os = "macos"), allow(dead_code))]
    fn ttl(
        self,
        worktree_root: &std::path::Path,
        unchanged_streak: u32,
        walked_all: bool,
    ) -> Duration {
        if walked_all {
            return Duration::from_secs(300);
        }
        if git_stamp::repo_has_working_session(worktree_root) {
            return match self {
                Self::DiffStats => Duration::from_secs(30),
                Self::FullState => Duration::from_secs(20),
            };
        }
        let secs = match self {
            Self::DiffStats => match unchanged_streak {
                0 => 60,
                1 => 120,
                _ => 240,
            },
            Self::FullState => match unchanged_streak {
                0 => 60,
                _ => 120,
            },
        };
        Duration::from_secs(secs)
    }
}

#[derive(Clone)]
struct StatEntry<V> {
    stamp: u64,
    walked_all: bool,
    invalidation_gen: u64,
    dirty_paths: Vec<String>,
    answer: V,
    probed_at: Instant,
    /// Hard expiry cap when this entry came from reusing a partial-walk (`!walked_all`) shared
    /// worktree fact so outer caches never extend its 10s lifetime.
    #[cfg_attr(any(windows, target_os = "macos"), allow(dead_code))]
    expires_at: Option<Instant>,
    #[cfg_attr(any(windows, target_os = "macos"), allow(dead_code))]
    unchanged_streak: u32,
}

struct StatGatedCache<V> {
    entries: Mutex<HashMap<String, StatEntry<V>>>,
    #[cfg_attr(any(windows, target_os = "macos"), allow(dead_code))]
    hints: Mutex<HashMap<String, Vec<String>>>,
}

impl<V> Default for StatGatedCache<V> {
    fn default() -> Self {
        Self {
            entries: Mutex::new(HashMap::new()),
            hints: Mutex::new(HashMap::new()),
        }
    }
}

const MAX_STAT_CACHE_ENTRIES: usize = 512;
const STAT_CACHE_UNUSED_EVICT: Duration = Duration::from_secs(15 * 60);

impl<V: Clone> StatGatedCache<V> {
    fn get(&self, key: &str) -> Option<StatEntry<V>> {
        self.entries.lock().ok()?.get(key).cloned()
    }

    fn insert(&self, key: String, entry: StatEntry<V>) {
        let Ok(mut entries) = self.entries.lock() else {
            return;
        };
        if entries.len() >= MAX_STAT_CACHE_ENTRIES && !entries.contains_key(&key) {
            entries.retain(|_, value| value.probed_at.elapsed() < STAT_CACHE_UNUSED_EVICT);
            if entries.len() >= MAX_STAT_CACHE_ENTRIES {
                entries.clear();
            }
        }
        entries.insert(key, entry);
    }

    #[cfg_attr(any(windows, target_os = "macos"), allow(dead_code))]
    fn hint(&self, key: &str) -> Vec<String> {
        self.hints
            .lock()
            .ok()
            .and_then(|map| map.get(key).cloned())
            .unwrap_or_default()
    }

    #[cfg_attr(any(windows, target_os = "macos"), allow(dead_code))]
    fn set_hint(&self, key: String, mut paths: Vec<String>) {
        paths.sort();
        paths.dedup();
        paths.truncate(git_stamp::MAX_TRACKED_DIRTY_PATHS);
        let Ok(mut map) = self.hints.lock() else {
            return;
        };
        if paths.is_empty() {
            map.remove(&key);
            return;
        }
        if map.len() >= MAX_STAT_CACHE_ENTRIES && !map.contains_key(&key) {
            map.clear();
        }
        map.insert(key, paths);
    }
}

/// `read` the project's diff stats, or the last answer for the same canonical project path when
/// nothing it depends on changed since.
pub(super) async fn read_diff_stats_cached<F, Fut>(
    projects: &[Value],
    count_untracked_when_clean: bool,
    bypass_backoff: bool,
    read: F,
) -> Result<Value, TypedOperationError>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = Result<(Value, CacheWatchPlan), TypedOperationError>>,
{
    #[cfg(any(windows, target_os = "macos"))]
    {
        static CACHE: Cache<(u64, Value)> = new_cache();
        return read_change_gated(
            "projectDiffStats",
            &CACHE,
            projects,
            &count_untracked_when_clean.to_string(),
            false,
            bypass_backoff,
            || async move { read().await.map(|(value, _)| value) },
        )
        .await;
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        static CACHE: OnceLock<StatGatedCache<Value>> = OnceLock::new();
        read_stat_gated_with_plan(
            CACHE.get_or_init(Default::default),
            projects,
            &count_untracked_when_clean.to_string(),
            StatCachePolicy::DiffStats,
            bypass_backoff,
            true,
            read,
        )
        .await
    }
}

/// `read` the project's local Git facts (the full read), or the last answer while nothing changed.
pub(super) async fn read_git_state_cached<F, Fut>(
    projects: &[Value],
    bypass_backoff: bool,
    read: F,
) -> Result<Option<Value>, TypedOperationError>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = Result<Option<Value>, TypedOperationError>>,
{
    #[cfg(any(windows, target_os = "macos"))]
    {
        static CACHE: Cache<(u64, Option<Value>)> = new_cache();
        return read_change_gated(
            "projectGitState",
            &CACHE,
            projects,
            "",
            true,
            bypass_backoff,
            read,
        )
        .await;
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        static CACHE: OnceLock<StatGatedCache<Option<Value>>> = OnceLock::new();
        read_stat_gated_with_plan(
            CACHE.get_or_init(Default::default),
            projects,
            "",
            StatCachePolicy::FullState,
            bypass_backoff,
            true,
            || async move {
                read()
                    .await
                    .map(|value| (value, CacheWatchPlan::WorktreeDefault))
            },
        )
        .await
    }
}

/// Per-sub-repo cache used inside `read_multi_repo_git_state` (without taking the outer `capped`
/// semaphore a second time). Ensures editing one repo in a multi-repo project never forces
/// untouched submodules to re-run `git status`.
pub(super) async fn read_sub_repo_git_state_cached<F, Fut>(
    projects: &[Value],
    skip_submodules: bool,
    bypass_backoff: bool,
    read: F,
) -> Result<Option<Value>, TypedOperationError>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = Result<Option<Value>, TypedOperationError>>,
{
    static CACHE: OnceLock<StatGatedCache<Option<Value>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    let suffix = if skip_submodules {
        "sub:skip"
    } else {
        "sub:full"
    };
    #[cfg(any(windows, target_os = "macos"))]
    {
        // On macOS/Windows the outer multi-repo watch only calls here when a file changed under
        // the root; only skip a sub-repo if our pure-Rust stat walk covered EVERY file in that
        // sub-repo and confirmed zero changes, preserving instant detection for deep edits inside
        // large submodules.
        read_stat_gated_complete_only(cache, projects, suffix, bypass_backoff, read).await
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        read_stat_gated_with_plan(
            cache,
            projects,
            suffix,
            StatCachePolicy::FullState,
            bypass_backoff,
            false,
            || async move {
                read()
                    .await
                    .map(|value| (value, CacheWatchPlan::WorktreeDefault))
            },
        )
        .await
    }
}

/// `read` a multi-repo project's combined local Git facts, cached behind ONE shared watch on the
/// project root plus a fast pure-Rust Git metadata stamp (`git_meta_stamp`) across every sub-repo
/// (catching submodule/worktree fetches, commits, checkouts and config edits with zero extra
/// FSEvents streams). On Linux, per-sub-repo stat-stamp caching inside `read` handles skipping
/// untouched repos while `in_flight_lock` coalesces concurrent reads.
pub(super) async fn read_multi_repo_git_state_cached<F, Fut>(
    project: &Value,
    set: &crate::multi_repo::RepoSet,
    bypass_backoff: bool,
    read: F,
) -> Result<Value, TypedOperationError>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = Result<Value, TypedOperationError>>,
{
    #[cfg(any(windows, target_os = "macos"))]
    {
        use crate::platform::folder_watch::{
            all_worktrees_under, git_meta_stamp, ChangeGatedCache, GitFolders, Look,
        };
        use std::path::Path;
        static CACHE: OnceLock<ChangeGatedCache<(u64, u64, Value)>> = OnceLock::new();
        let root_str = project.get("path").and_then(Value::as_str);
        if let Some(root_str) = root_str {
            let root_path = PathBuf::from(root_str);
            let repo_paths: Vec<PathBuf> = set
                .repos
                .iter()
                .map(|repo| PathBuf::from(&repo.path))
                .collect();
            let watchable = tokio::task::spawn_blocking({
                let root = root_path.clone();
                let repos = repo_paths.clone();
                move || {
                    let refs: Vec<&Path> = repos.iter().map(PathBuf::as_path).collect();
                    all_worktrees_under(&root, &refs)
                }
            })
            .await
            .unwrap_or(false);
            if watchable {
                let cache =
                    CACHE.get_or_init(|| ChangeGatedCache::named("projectMultiRepoGitState"));
                let project_id = project.get("projectId").and_then(Value::as_str);
                let repos_sig: String = set
                    .repos
                    .iter()
                    .map(|repo| repo.rel.as_str())
                    .collect::<Vec<_>>()
                    .join("\x1f");
                let key = format!("{root_str}\n{repos_sig}");
                let deadline = tokio::time::Instant::now() + MAX_GIT_READ_TIME;
                let in_flight = (!cache.unwatched(&key)).then(|| in_flight_lock(&key));
                let _same_project = match &in_flight {
                    Some(lock) => Some(lock_before_deadline(lock, deadline).await?),
                    None => None,
                };
                let (stamp_now, inv_gen_now) = tokio::task::spawn_blocking({
                    let root = root_path.clone();
                    let repos = repo_paths.clone();
                    move || {
                        let refs: Vec<&Path> = repos.iter().map(PathBuf::as_path).collect();
                        let stamp = git_meta_stamp(&refs, Some(&root));
                        let inv_gen = multi_repo_invalidation_gen(&repos);
                        (stamp, inv_gen)
                    }
                })
                .await
                .unwrap_or((None, 0));
                let ticket = match cache.look_watched(&key, &root_path, GitFolders::WithSharedRefs)
                {
                    Look::Kept((stamp, kept_gen, answer))
                        if stamp_now == Some(stamp) && kept_gen == inv_gen_now =>
                    {
                        return Ok(answer);
                    }
                    Look::Kept(_) => {
                        cache.invalidate_prefix(&key);
                        match cache.look_watched(&key, &root_path, GitFolders::WithSharedRefs) {
                            Look::Read(ticket) => Some(ticket),
                            _ => None,
                        }
                    }
                    Look::Read(ticket) => Some(ticket),
                    Look::Start(claim) => start_watch(claim.for_project(project_id)).await,
                    Look::Starting => None,
                };
                if !bypass_backoff {
                    if let Some(failure) = recent_timeout(&key) {
                        return Err(failure);
                    }
                }
                let result = capped_with_deadline(deadline, read).await;
                match &result {
                    Ok(answer) => {
                        clear_timeout(&key);
                        if let (Some(ticket), Some(before)) = (ticket, stamp_now) {
                            let (after, after_gen) = tokio::task::spawn_blocking({
                                let root = root_path.clone();
                                let repos = repo_paths;
                                move || {
                                    let refs: Vec<&Path> =
                                        repos.iter().map(PathBuf::as_path).collect();
                                    let stamp = git_meta_stamp(&refs, Some(&root));
                                    let inv_gen = multi_repo_invalidation_gen(&repos);
                                    (stamp, inv_gen)
                                }
                            })
                            .await
                            .unwrap_or((None, 0));
                            if after == Some(before) && after_gen == inv_gen_now {
                                cache.remember(&key, ticket, (before, inv_gen_now, answer.clone()));
                            }
                        }
                    }
                    Err(error) if super::is_git_timeout(error) => note_timeout(&key, error),
                    Err(_) => {}
                }
                return result;
            }
        }
        return capped(read).await;
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        if let Some(root_str) = project.get("path").and_then(Value::as_str) {
            let repos_sig: String = set
                .repos
                .iter()
                .map(|repo| repo.rel.as_str())
                .collect::<Vec<_>>()
                .join("\x1f");
            let key = format!("multi:{root_str}\n{repos_sig}");
            let deadline = tokio::time::Instant::now() + MAX_GIT_READ_TIME;
            let lock = in_flight_lock(&key);
            let _same_project = lock_before_deadline(&lock, deadline).await?;
            if !bypass_backoff {
                if let Some(failure) = recent_timeout(&key) {
                    return Err(failure);
                }
            }
            let result = capped_with_deadline(deadline, read).await;
            match &result {
                Ok(_) => clear_timeout(&key),
                Err(error) if super::is_git_timeout(error) => note_timeout(&key, error),
                Err(_) => {}
            }
            return result;
        }
        capped(read).await
    }
}

#[cfg(any(windows, target_os = "macos"))]
fn multi_repo_invalidation_gen(repos: &[PathBuf]) -> u64 {
    let mut max_gen = 0u64;
    for repo in repos {
        if let Some(layout) = git_stamp::resolve_repo_layout(repo) {
            max_gen = max_gen.max(git_stamp::invalidation_generation(&layout));
        }
    }
    max_gen
}

#[cfg(any(windows, target_os = "macos"))]
async fn read_stat_gated_complete_only<F, Fut>(
    cache: &'static StatGatedCache<Option<Value>>,
    projects: &[Value],
    suffix: &str,
    bypass_backoff: bool,
    read: F,
) -> Result<Option<Value>, TypedOperationError>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = Result<Option<Value>, TypedOperationError>>,
{
    let Some(path) = projects
        .first()
        .and_then(|project| project.get("path"))
        .and_then(Value::as_str)
    else {
        return read().await;
    };
    let path_owned = path.to_string();
    let (layout, canonical_base) = tokio::task::spawn_blocking(move || {
        let layout = git_stamp::resolve_repo_layout(std::path::Path::new(&path_owned));
        let base = git_stamp::canonical_path_key(&path_owned);
        (layout, base)
    })
    .await
    .unwrap_or((None, path.to_string()));
    let Some(layout) = layout else {
        return read().await;
    };
    let key = format!("{canonical_base}\n{suffix}");
    let lock = in_flight_lock(&key);
    let _guard = lock.lock().await;

    let inv_gen = git_stamp::invalidation_generation(&layout);
    let previous = cache.get(&key);
    if !bypass_backoff {
        if let Some(entry) = &previous {
            if entry.walked_all
                && entry.invalidation_gen == inv_gen
                && entry.probed_at.elapsed() < Duration::from_secs(300)
            {
                let check_layout = layout.clone();
                let watched = entry.dirty_paths.clone();
                let current = tokio::task::spawn_blocking(move || {
                    git_stamp::compute_repo_stamp(&check_layout, &watched)
                })
                .await
                .ok();
                if let Some(current) = current {
                    if current.walked_all && current.full == entry.stamp {
                        return Ok(entry.answer.clone());
                    }
                }
            }
        }
    }

    let pre = {
        let pre_layout = layout.clone();
        tokio::task::spawn_blocking(move || git_stamp::capture_pre_read_stamp(&pre_layout))
            .await
            .ok()
    };

    let result = read().await;
    if let (Ok(answer), Some(pre)) = (&result, pre) {
        let pre_inv_gen = pre.invalidation_gen;
        let post_layout = layout.clone();
        let validated = tokio::task::spawn_blocking(move || {
            let latest = git_stamp::known_dirty_paths(&post_layout.worktree_root);
            git_stamp::validate_post_read_stamp(&post_layout, &pre, Some(latest))
        })
        .await
        .ok()
        .flatten();
        if let Some((validated_stamp, validated_paths)) = validated {
            if validated_stamp.walked_all {
                cache.insert(
                    key,
                    StatEntry {
                        stamp: validated_stamp.full,
                        walked_all: true,
                        invalidation_gen: pre_inv_gen,
                        dirty_paths: validated_paths,
                        answer: answer.clone(),
                        probed_at: Instant::now(),
                        expires_at: None,
                        unchanged_streak: 0,
                    },
                );
            }
        }
    }
    result
}

#[cfg(not(any(windows, target_os = "macos")))]
#[allow(clippy::too_many_arguments)]
async fn read_stat_gated_with_plan<V, F, Fut>(
    cache: &'static StatGatedCache<V>,
    projects: &[Value],
    suffix: &str,
    policy: StatCachePolicy,
    bypass_backoff: bool,
    use_global_cap: bool,
    read: F,
) -> Result<V, TypedOperationError>
where
    V: Clone + PartialEq + Send + 'static,
    F: FnOnce() -> Fut,
    Fut: Future<Output = Result<(V, CacheWatchPlan), TypedOperationError>>,
{
    let Some(path) = projects
        .first()
        .and_then(|project| project.get("path"))
        .and_then(Value::as_str)
    else {
        return if use_global_cap {
            capped(|| async move { read().await.map(|(value, _)| value) }).await
        } else {
            read().await.map(|(value, _)| value)
        };
    };

    let path_owned = path.to_string();
    let (layout, base_key) = tokio::task::spawn_blocking(move || {
        let layout = git_stamp::resolve_repo_layout(std::path::Path::new(&path_owned));
        let base_key = git_stamp::canonical_path_key(&path_owned);
        (layout, base_key)
    })
    .await
    .unwrap_or((None, path.to_string()));

    let Some(layout) = layout else {
        // Non-repository or unsupported layout: `read` handles scope validation and falls back
        // to Git without stamp caching.
        return if use_global_cap {
            capped(|| async move { read().await.map(|(value, _)| value) }).await
        } else {
            read().await.map(|(value, _)| value)
        };
    };

    let key = format!("{base_key}\n{suffix}");
    let deadline = tokio::time::Instant::now() + MAX_GIT_READ_TIME;
    let lock = in_flight_lock(&key);
    let _same_project = if use_global_cap {
        lock_before_deadline(&lock, deadline).await?
    } else {
        lock.lock().await
    };

    let inv_gen = git_stamp::invalidation_generation(&layout);
    let previous = cache.get(&key);
    let mut stamp_matched = false;

    if !bypass_backoff {
        if let Some(entry) = &previous {
            if entry.invalidation_gen == inv_gen {
                let check_layout = layout.clone();
                let watched = entry.dirty_paths.clone();
                let current = tokio::task::spawn_blocking(move || {
                    git_stamp::compute_repo_stamp(&check_layout, &watched)
                })
                .await
                .ok();
                if let Some(current) = current {
                    if current.full == entry.stamp {
                        stamp_matched = true;
                        let ttl = policy.ttl(
                            &layout.worktree_root,
                            entry.unchanged_streak,
                            current.walked_all || entry.walked_all,
                        );
                        let within_ttl = entry.probed_at.elapsed() < ttl
                            && entry
                                .expires_at
                                .is_none_or(|expires_at| Instant::now() < expires_at);
                        if within_ttl {
                            return Ok(entry.answer.clone());
                        }
                    }
                }
            }
        }
        if let Some(failure) = recent_timeout(&key) {
            return Err(failure);
        }
    }

    let pre = {
        let pre_layout = layout.clone();
        let mut pre_watched = cache.hint(&key);
        if let Some(prev) = &previous {
            pre_watched.extend(prev.dirty_paths.iter().cloned());
        }
        tokio::task::spawn_blocking(move || {
            pre_watched.extend(git_stamp::known_dirty_paths(&pre_layout.worktree_root));
            git_stamp::capture_pre_read_stamp_with_paths(&pre_layout, pre_watched)
        })
        .await
        .ok()
    };

    let result = if use_global_cap {
        capped_with_deadline(deadline, read).await
    } else {
        read().await
    };

    match result {
        Ok((answer, watch_plan)) => {
            clear_timeout(&key);
            if let Some(pre) = pre {
                let pre_inv_gen = pre.invalidation_gen;
                match watch_plan {
                    CacheWatchPlan::DoNotCache => {}
                    CacheWatchPlan::ExactPaths(paths) => {
                        let post_layout = layout.clone();
                        let paths_for_val = paths.clone();
                        let validated = tokio::task::spawn_blocking(move || {
                            git_stamp::validate_post_read_stamp(
                                &post_layout,
                                &pre,
                                Some(paths_for_val),
                            )
                        })
                        .await
                        .ok()
                        .flatten();
                        if let Some((validated_stamp, validated_paths)) = validated {
                            cache.set_hint(key.clone(), validated_paths.clone());
                            let unchanged_streak = match &previous {
                                Some(prev)
                                    if !bypass_backoff
                                        && stamp_matched
                                        && prev.expires_at.is_none()
                                        && prev.answer == answer =>
                                {
                                    prev.unchanged_streak.saturating_add(1)
                                }
                                _ => 0,
                            };
                            cache.insert(
                                key,
                                StatEntry {
                                    stamp: validated_stamp.full,
                                    walked_all: validated_stamp.walked_all,
                                    invalidation_gen: pre_inv_gen,
                                    dirty_paths: validated_paths,
                                    answer: answer.clone(),
                                    probed_at: Instant::now(),
                                    expires_at: None,
                                    unchanged_streak,
                                },
                            );
                        } else if !paths.is_empty() {
                            // Remember counted/dirty paths for the next pre-read stamp without
                            // caching this unverified read.
                            cache.set_hint(key, paths);
                        }
                    }
                    CacheWatchPlan::ReusedPartialFact { paths, observed_at } => {
                        let expires_at = observed_at + git_stamp::PARTIAL_WORKTREE_FACT_MAX_AGE;
                        if Instant::now() < expires_at {
                            let post_layout = layout.clone();
                            let validated = tokio::task::spawn_blocking(move || {
                                git_stamp::validate_post_read_stamp(&post_layout, &pre, Some(paths))
                            })
                            .await
                            .ok()
                            .flatten();
                            if let Some((validated_stamp, validated_paths)) = validated {
                                cache.set_hint(key.clone(), validated_paths.clone());
                                cache.insert(
                                    key,
                                    StatEntry {
                                        stamp: validated_stamp.full,
                                        walked_all: validated_stamp.walked_all,
                                        invalidation_gen: pre_inv_gen,
                                        dirty_paths: validated_paths,
                                        answer: answer.clone(),
                                        probed_at: observed_at,
                                        expires_at: Some(expires_at),
                                        unchanged_streak: 0,
                                    },
                                );
                            }
                        }
                    }
                    CacheWatchPlan::WorktreeDefault => {
                        let post_layout = layout.clone();
                        let validated = tokio::task::spawn_blocking(move || {
                            let latest = git_stamp::known_dirty_paths(&post_layout.worktree_root);
                            git_stamp::validate_post_read_stamp(&post_layout, &pre, Some(latest))
                        })
                        .await
                        .ok()
                        .flatten();
                        if let Some((validated_stamp, validated_paths)) = validated {
                            cache.set_hint(key.clone(), validated_paths.clone());
                            let unchanged_streak = match &previous {
                                Some(prev)
                                    if !bypass_backoff
                                        && stamp_matched
                                        && prev.expires_at.is_none()
                                        && prev.answer == answer =>
                                {
                                    prev.unchanged_streak.saturating_add(1)
                                }
                                _ => 0,
                            };
                            cache.insert(
                                key,
                                StatEntry {
                                    stamp: validated_stamp.full,
                                    walked_all: validated_stamp.walked_all,
                                    invalidation_gen: pre_inv_gen,
                                    dirty_paths: validated_paths,
                                    answer: answer.clone(),
                                    probed_at: Instant::now(),
                                    expires_at: None,
                                    unchanged_streak,
                                },
                            );
                        }
                    }
                }
            }
            Ok(answer)
        }
        Err(error) => {
            if super::is_git_timeout(&error) {
                note_timeout(&key, &error);
            }
            Err(error)
        }
    }
}

#[cfg(any(windows, target_os = "macos"))]
type Cache<V> = OnceLock<crate::platform::folder_watch::ChangeGatedCache<V>>;

#[cfg(any(windows, target_os = "macos"))]
const fn new_cache<V>() -> Cache<V> {
    OnceLock::new()
}

/// One kept answer per canonical project path (and `key`) in `cache`, dropped when the folder (and
/// with `shared_refs` the repository's shared Git folder) changes or an explicit invalidation fires.
#[cfg(any(windows, target_os = "macos"))]
async fn read_change_gated<V, F, Fut>(
    kind: &'static str,
    cache: &'static Cache<(u64, V)>,
    projects: &[Value],
    key: &str,
    shared_refs: bool,
    bypass_backoff: bool,
    read: F,
) -> Result<V, TypedOperationError>
where
    V: Clone + Send + 'static,
    F: FnOnce() -> Fut,
    Fut: Future<Output = Result<V, TypedOperationError>>,
{
    use crate::platform::folder_watch::{ChangeGatedCache, GitFolders, Look};
    let path = projects
        .first()
        .and_then(|project| project.get("path"))
        .and_then(Value::as_str);
    if let Some(path) = path {
        let cache: &'static ChangeGatedCache<(u64, V)> =
            cache.get_or_init(|| ChangeGatedCache::named(kind));
        let project_id = projects
            .first()
            .and_then(|project| project.get("projectId"))
            .and_then(Value::as_str);
        let path_owned = path.to_string();
        let (canonical_base, watch_path, layout) = tokio::task::spawn_blocking(move || {
            let layout = git_stamp::resolve_repo_layout(std::path::Path::new(&path_owned));
            let watch_path = layout
                .as_ref()
                .map(|l| l.worktree_root.clone())
                .unwrap_or_else(|| PathBuf::from(&path_owned));
            let base = git_stamp::canonical_path_key(&path_owned);
            (base, watch_path, layout)
        })
        .await
        .unwrap_or_else(|_| (path.to_string(), PathBuf::from(path), None));

        let key = format!("{canonical_base}\n{key}");
        let folders = if shared_refs {
            GitFolders::WithSharedRefs
        } else {
            GitFolders::WorkTree
        };
        // A read of the same project already running answers this one too, unless something
        // changed again since. The cache is looked at only under the project's lock: a look
        // before it would take a change meant for this request, and the read running then
        // (from before the change) would come back as unchanged (review of 6bc6f491d). A
        // folder that cannot be watched keeps nothing to share, so it takes no lock.
        let deadline = tokio::time::Instant::now() + MAX_GIT_READ_TIME;
        let in_flight = (!cache.unwatched(&key)).then(|| in_flight_lock(&key));
        let _same_project = match &in_flight {
            Some(lock) => Some(lock_before_deadline(lock, deadline).await?),
            None => None,
        };
        // Sample the invalidation generation under the per-key lock so waiting requests observe
        // any invalidation that arrived while they queued behind an earlier read.
        let inv_gen = layout
            .as_ref()
            .map(git_stamp::invalidation_generation)
            .unwrap_or(0);
        // A read made while the watch was starting is not kept: the watch did not see the
        // changes made before it started.
        let ticket = match cache.look(&key, &watch_path, folders) {
            Look::Kept((kept_gen, answer)) if kept_gen == inv_gen => return Ok(answer),
            Look::Kept(_) => {
                cache.invalidate_prefix(&key);
                match cache.look(&key, &watch_path, folders) {
                    Look::Read(ticket) => Some(ticket),
                    _ => None,
                }
            }
            Look::Read(ticket) => Some(ticket),
            Look::Start(claim) => start_watch(claim.for_project(project_id)).await,
            Look::Starting => None,
        };
        let Some(ticket) = ticket else {
            return capped_with_deadline(deadline, read).await;
        };
        // A read whose git just timed out answers the requests that waited behind it for a
        // few seconds, instead of each running its own read that times out the same way.
        if !bypass_backoff {
            if let Some(failure) = recent_timeout(&key) {
                return Err(failure);
            }
        }
        let result = capped_with_deadline(deadline, read).await;
        match &result {
            Ok(answer) => {
                clear_timeout(&key);
                let post_inv_gen = layout
                    .as_ref()
                    .map(git_stamp::invalidation_generation)
                    .unwrap_or(0);
                if post_inv_gen == inv_gen {
                    cache.remember(&key, ticket, (inv_gen, answer.clone()));
                }
            }
            Err(error) if super::is_git_timeout(error) => note_timeout(&key, error),
            Err(_) => {}
        }
        return result;
    }
    capped(read).await
}

/// Background Git reads running at once across every project.
///
/// CDXC:Git 2026-11-18 WHY:
/// GitHub #666 (Windows, 14 projects, large repositories): nothing bounded the sidebar's Git
/// reads, and two misses for one project both ran git, so once reads took longer than the poll's
/// cycle they stacked up (eight git processes for each full read). A read of the same project
/// already running now answers the others (`in_flight_lock`), and at most `MAX_GIT_READS` reads
/// run at once; the rest wait for a slot at most `MAX_GIT_READ_WAIT`, and a read gives its slot
/// back once it has run `MAX_GIT_READ_WAIT` too, so a few projects whose git hangs cannot hold up
/// a healthy one. (A read can still wait behind its own project's running read, which answers it,
/// for as long as that read takes.) The Git state the titlebar reads after a commit comes through
/// here too; Git actions themselves (commit, push, checkout) do not.
const MAX_GIT_READS: usize = 4;
const MAX_GIT_READ_WAIT: Duration = Duration::from_secs(8);
/// The longest a background read (its wait for a slot included) takes before it counts as timed out.
const MAX_GIT_READ_TIME: Duration = Duration::from_secs(50);

async fn lock_before_deadline(
    lock: &tokio::sync::Mutex<()>,
    deadline: tokio::time::Instant,
) -> Result<tokio::sync::MutexGuard<'_, ()>, TypedOperationError> {
    tokio::time::timeout_at(deadline, lock.lock())
        .await
        .map_err(|_| super::git_timed_out())
}

async fn capped<V, F, Fut>(read: F) -> Result<V, TypedOperationError>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = Result<V, TypedOperationError>>,
{
    let deadline = tokio::time::Instant::now() + MAX_GIT_READ_TIME;
    capped_with_deadline(deadline, read).await
}

async fn capped_with_deadline<V, F, Fut>(
    deadline: tokio::time::Instant,
    read: F,
) -> Result<V, TypedOperationError>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = Result<V, TypedOperationError>>,
{
    static GIT_READS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(MAX_GIT_READS);
    let now = tokio::time::Instant::now();
    if now >= deadline {
        return Err(super::git_timed_out());
    }
    // One deadline covers the per-key lock wait, the semaphore wait, and the read together, under
    // the desktop's 60 s wait (gx_store/rpc.rs), so retries stay inside the desktop budget.
    let wait = MAX_GIT_READ_WAIT.min(deadline.saturating_duration_since(now));
    let turn = tokio::time::timeout(wait, GIT_READS.acquire())
        .await
        .ok()
        .and_then(Result::ok);
    let read = async {
        tokio::time::timeout_at(deadline, read())
            .await
            .unwrap_or_else(|_| Err(super::git_timed_out()))
    };
    tokio::pin!(read);
    if let Some(turn) = turn {
        tokio::select! {
            result = &mut read => return result,
            _ = tokio::time::sleep(MAX_GIT_READ_WAIT) => drop(turn),
        }
    }
    read.await
}

/// Starts the project's folder watch on a blocking thread and waits at most
/// `MAX_WATCH_START_WAIT`: the ticket for a read that keeps its answer, or `None` when the watch
/// was not started in time (it goes on there, holding the claim, and serves later reads).
///
/// CDXC:Git 2026-12-05 WHY:
/// The first look at a project started its folder watch on gxserver's async threads, and a watch
/// start waits on the disk and the system's file-event service. On a MacBook short on memory,
/// gxserver stopped answering for 30 s and more about 45 s after a start, its stall watch naming
/// two project Git reads that had run 73 s (past `MAX_GIT_READ_TIME`, which only times the git
/// part): every chat and terminal open failed meanwhile. Off the async threads a slow start holds
/// up only the read that claimed it, and only for `MAX_WATCH_START_WAIT`; that read and every read
/// of the project while the start goes on run git without keeping their answers
/// (`folder_watch::Look::Starting`), and no second start is begun.
#[cfg(any(windows, target_os = "macos"))]
async fn start_watch<V: Clone + Send + 'static>(
    claim: crate::platform::folder_watch::WatchClaim<'static, V>,
) -> Option<crate::platform::folder_watch::ReadTicket> {
    let start = tokio::task::spawn_blocking(move || claim.start());
    tokio::time::timeout(crate::platform::folder_watch::MAX_WATCH_START_WAIT, start)
        .await
        .ok()
        .and_then(Result::ok)
        .flatten()
}

/// How long a read whose git timed out answers the next requests for the same project.
const TIMED_OUT_KEPT: Duration = Duration::from_secs(10);

fn timeouts() -> &'static Mutex<HashMap<String, (Instant, TypedOperationError)>> {
    static TIMEOUTS: OnceLock<Mutex<HashMap<String, (Instant, TypedOperationError)>>> =
        OnceLock::new();
    TIMEOUTS.get_or_init(Default::default)
}

fn recent_timeout(key: &str) -> Option<TypedOperationError> {
    let mut timeouts = timeouts().lock().ok()?;
    timeouts.retain(|_, (at, _)| at.elapsed() < TIMED_OUT_KEPT);
    timeouts.get(key).map(|(_, error)| error.clone())
}

fn note_timeout(key: &str, error: &TypedOperationError) {
    if let Ok(mut timeouts) = timeouts().lock() {
        timeouts.insert(key.to_string(), (Instant::now(), error.clone()));
    }
}

fn clear_timeout(key: &str) {
    if let Ok(mut timeouts) = timeouts().lock() {
        timeouts.remove(key);
    }
}

/// One lock per kept answer, held while its read runs.
fn in_flight_lock(key: &str) -> Arc<tokio::sync::Mutex<()>> {
    static LOCKS: OnceLock<Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>> = OnceLock::new();
    let Ok(mut locks) = LOCKS.get_or_init(Default::default).lock() else {
        return Arc::new(tokio::sync::Mutex::new(()));
    };
    // Locks nobody holds or waits on are dropped, so the map stays as small as the reads running.
    locks.retain(|_, lock| Arc::strong_count(lock) > 1);
    locks.entry(key.to_string()).or_default().clone()
}
