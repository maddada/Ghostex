//! A project's Git answers read again only once something in its folder or its Git folders changed (Windows and macOS).
//!
//! CDXC:Git 2026-11-04 WHY:
//! The sidebar reads every visible project header's numbers on a cycle of about one project a second (apps/desktop/src/app/gx_store/git/poll.rs), and each read ran `git diff --numstat HEAD`: on Windows two git processes (Git for Windows' `cmd\git.exe` launcher, then the real git) plus a conhost and a Defender scan, about 0.85 a second with eight sessions open (measured 2026-11-03), whether or not anything had changed. The answer is kept per project until its folder or Git folder changes (`platform::folder_watch`).
//! CDXC:Git 2026-11-05 WHY:
//! The active project's full read (branch, status, numstat, untracked, upstream counts, remotes) ran every 15 seconds as well, about ten git processes each time and 0.4 s of CPU for `git status` alone in a repository with submodules (measured 2026-11-04 on macOS, issues-1027/macos-perf). It is kept the same way, with the shared Git folder watched too because the upstream counts read its refs. macOS watches with FSEvents. The GitHub CLI answer is never kept here; the client leases it.

use serde_json::Value;
use std::future::Future;

use crate::typed_operations::TypedOperationError;

/// `read` the project's diff stats, or the last answer for the same project when nothing it depends on changed since.
pub(super) async fn read_diff_stats_cached<F, Fut>(
    projects: &[Value],
    count_untracked_when_clean: bool,
    read: F,
) -> Result<Value, TypedOperationError>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = Result<Value, TypedOperationError>>,
{
    static CACHE: Cache<Value> = new_cache();
    read_change_gated(
        "projectDiffStats",
        &CACHE,
        projects,
        &count_untracked_when_clean.to_string(),
        false,
        read,
    )
    .await
}

/// `read` the project's local Git facts (the full read), or the last answer while nothing changed.
pub(super) async fn read_git_state_cached<F, Fut>(
    projects: &[Value],
    read: F,
) -> Result<Option<Value>, TypedOperationError>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = Result<Option<Value>, TypedOperationError>>,
{
    static CACHE: Cache<Option<Value>> = new_cache();
    read_change_gated("projectGitState", &CACHE, projects, "", true, read).await
}

/// `read` a multi-repo project's combined local Git facts, cached behind ONE shared watch on the
/// project root plus a fast pure-Rust Git metadata stamp (`git_meta_stamp`) across every sub-repo
/// (catching submodule/worktree fetches, commits, checkouts and config edits with zero extra
/// FSEvents streams).
pub(super) async fn read_multi_repo_git_state_cached<F, Fut>(
    project: &Value,
    set: &crate::multi_repo::RepoSet,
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
        use std::path::{Path, PathBuf};
        static CACHE: std::sync::OnceLock<ChangeGatedCache<(u64, Value)>> =
            std::sync::OnceLock::new();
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
                let in_flight = (!cache.unwatched(&key)).then(|| in_flight_lock(&key));
                let _same_project = match &in_flight {
                    Some(lock) => Some(lock.lock().await),
                    None => None,
                };
                let stamp_now = tokio::task::spawn_blocking({
                    let root = root_path.clone();
                    let repos = repo_paths.clone();
                    move || {
                        let refs: Vec<&Path> = repos.iter().map(PathBuf::as_path).collect();
                        git_meta_stamp(&refs, Some(&root))
                    }
                })
                .await
                .ok()
                .flatten();
                let ticket = match cache.look_watched(&key, &root_path, GitFolders::WithSharedRefs)
                {
                    Look::Kept((stamp, answer)) if stamp_now == Some(stamp) => return Ok(answer),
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
                if let Some(failure) = recent_timeout(&key) {
                    return Err(failure);
                }
                let result = capped(read).await;
                match &result {
                    Ok(answer) => {
                        if let (Some(ticket), Some(before)) = (ticket, stamp_now) {
                            let after = tokio::task::spawn_blocking({
                                let root = root_path.clone();
                                let repos = repo_paths;
                                move || {
                                    let refs: Vec<&Path> =
                                        repos.iter().map(PathBuf::as_path).collect();
                                    git_meta_stamp(&refs, Some(&root))
                                }
                            })
                            .await
                            .ok()
                            .flatten();
                            if after == Some(before) {
                                cache.remember(&key, ticket, (before, answer.clone()));
                            }
                        }
                    }
                    Err(error) if super::is_git_timeout(error) => note_timeout(&key, error),
                    Err(_) => {}
                }
                return result;
            }
        }
    }
    let _ = (project, set);
    capped(read).await
}

#[cfg(any(windows, target_os = "macos"))]
type Cache<V> = std::sync::OnceLock<crate::platform::folder_watch::ChangeGatedCache<V>>;
/// Linux has no folder watch here, so nothing is kept.
#[cfg(not(any(windows, target_os = "macos")))]
type Cache<V> = std::marker::PhantomData<V>;

const fn new_cache<V>() -> Cache<V> {
    #[cfg(any(windows, target_os = "macos"))]
    return std::sync::OnceLock::new();
    #[cfg(not(any(windows, target_os = "macos")))]
    return std::marker::PhantomData;
}

/// One kept answer per project folder (and `key`) in `cache`, dropped when the folder (and with
/// `shared_refs` the repository's shared Git folder) changes. A folder that cannot be watched is
/// read every time.
#[cfg_attr(not(any(windows, target_os = "macos")), allow(unused_variables))]
async fn read_change_gated<V, F, Fut>(
    kind: &'static str,
    cache: &'static Cache<V>,
    projects: &[Value],
    key: &str,
    shared_refs: bool,
    read: F,
) -> Result<V, TypedOperationError>
where
    V: Clone + Send + 'static,
    F: FnOnce() -> Fut,
    Fut: Future<Output = Result<V, TypedOperationError>>,
{
    #[cfg(any(windows, target_os = "macos"))]
    {
        use crate::platform::folder_watch::{ChangeGatedCache, GitFolders, Look};
        let path = projects
            .first()
            .and_then(|project| project.get("path"))
            .and_then(Value::as_str);
        if let Some(path) = path {
            let cache: &'static ChangeGatedCache<V> =
                cache.get_or_init(|| ChangeGatedCache::named(kind));
            let project_id = projects
                .first()
                .and_then(|project| project.get("projectId"))
                .and_then(Value::as_str);
            let key = format!("{path}\n{key}");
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
            let in_flight = (!cache.unwatched(&key)).then(|| in_flight_lock(&key));
            let _same_project = match &in_flight {
                Some(lock) => Some(lock.lock().await),
                None => None,
            };
            // A read made while the watch was starting is not kept: the watch did not see the
            // changes made before it started.
            let ticket = match cache.look(&key, std::path::Path::new(path), folders) {
                Look::Kept(answer) => return Ok(answer),
                Look::Read(ticket) => Some(ticket),
                Look::Start(claim) => start_watch(claim.for_project(project_id)).await,
                Look::Starting => None,
            };
            let Some(ticket) = ticket else {
                return capped(read).await;
            };
            // A read whose git just timed out answers the requests that waited behind it for a
            // few seconds, instead of each running its own read that times out the same way.
            if let Some(failure) = recent_timeout(&key) {
                return Err(failure);
            }
            let result = capped(read).await;
            match &result {
                Ok(answer) => cache.remember(&key, ticket, answer.clone()),
                Err(error) if super::is_git_timeout(error) => note_timeout(&key, error),
                Err(_) => {}
            }
            return result;
        }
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
const MAX_GIT_READ_WAIT: std::time::Duration = std::time::Duration::from_secs(8);
/// The longest a background read (its wait for a slot included) takes before it counts as timed out.
const MAX_GIT_READ_TIME: std::time::Duration = std::time::Duration::from_secs(50);

async fn capped<V, F, Fut>(read: F) -> Result<V, TypedOperationError>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = Result<V, TypedOperationError>>,
{
    static GIT_READS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(MAX_GIT_READS);
    // One deadline for the wait for a slot and the read together, under the desktop's 60 s wait
    // (gx_store/rpc.rs), so it sees the answer, and its retry finds a timeout kept
    // (`note_timeout`) instead of starting the read again; the git processes end with the read.
    let deadline = tokio::time::Instant::now() + MAX_GIT_READ_TIME;
    // The semaphore is never closed, so acquiring only waits; past the wait the read runs anyway.
    let turn = tokio::time::timeout(MAX_GIT_READ_WAIT, GIT_READS.acquire())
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
#[cfg(any(windows, target_os = "macos"))]
const TIMED_OUT_KEPT: std::time::Duration = std::time::Duration::from_secs(10);

#[cfg(any(windows, target_os = "macos"))]
fn timeouts() -> &'static std::sync::Mutex<
    std::collections::HashMap<String, (std::time::Instant, TypedOperationError)>,
> {
    static TIMEOUTS: std::sync::OnceLock<
        std::sync::Mutex<
            std::collections::HashMap<String, (std::time::Instant, TypedOperationError)>,
        >,
    > = std::sync::OnceLock::new();
    TIMEOUTS.get_or_init(Default::default)
}

#[cfg(any(windows, target_os = "macos"))]
fn recent_timeout(key: &str) -> Option<TypedOperationError> {
    let mut timeouts = timeouts().lock().ok()?;
    timeouts.retain(|_, (at, _)| at.elapsed() < TIMED_OUT_KEPT);
    timeouts.get(key).map(|(_, error)| error.clone())
}

#[cfg(any(windows, target_os = "macos"))]
fn note_timeout(key: &str, error: &TypedOperationError) {
    if let Ok(mut timeouts) = timeouts().lock() {
        timeouts.insert(key.to_string(), (std::time::Instant::now(), error.clone()));
    }
}

/// One lock per kept answer, held while its read runs.
#[cfg(any(windows, target_os = "macos"))]
fn in_flight_lock(key: &str) -> std::sync::Arc<tokio::sync::Mutex<()>> {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex, OnceLock};
    static LOCKS: OnceLock<Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>> = OnceLock::new();
    let Ok(mut locks) = LOCKS.get_or_init(Default::default).lock() else {
        return Arc::new(tokio::sync::Mutex::new(()));
    };
    // Locks nobody holds or waits on are dropped, so the map stays as small as the reads running.
    locks.retain(|_, lock| Arc::strong_count(lock) > 1);
    locks.entry(key.to_string()).or_default().clone()
}
