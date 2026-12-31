//! The Changes section: the lines the session's branch changed against the default branch,
//! uncommitted edits included, and the branch's pull request.
//!
//! CDXC:SessionDetails 2026-10-25 DECISION:
//! User (Q12): Changes counts "the branch against main, uncommitted included", the number the sidebar's git status already keeps (`probe_git_status_with`: `git diff --numstat <merge-base>` against the working tree; on the default branch that is the uncommitted work), with Create PR, View PR, or Commit on the default branch. The probe is the sidebar's own, but its answers stay in this module's cache: the sidebar's cache publishes a change only when its own pass sees one, so writing into it from here would hide that change from Sidebar V2.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use ghostex_gx_protocol::git_provider::GitHostProvider;
use serde_json::{json, Value};

use crate::session_git_status::{
    cached_session_git_status, parse_git_numstat, resolve_default_branch, run_git_probe_command,
    PullRequestState, SessionPullRequest,
};
use crate::source_control::pull_request::{provider_for, resolve_repo_provider_sync};

use super::async_cache::{AsyncSectionCache, SectionLoad};

/// How long a git answer is reused on platforms without a folder watch (or as a safety cap).
#[cfg(any(windows, target_os = "macos"))]
const GIT_FRESH_FOR: Duration = Duration::from_secs(60);
#[cfg(not(any(windows, target_os = "macos")))]
const GIT_FRESH_FOR: Duration = Duration::from_secs(20);
/// Hard cap for a synchronous (non-progressive) git wait.
const GIT_SYNC_WAIT: Duration = Duration::from_secs(4);
/// How long a pull request answer (a network call) is reused.
const PULL_REQUEST_FRESH_FOR: Duration = Duration::from_secs(5 * 60);

#[derive(Clone, Debug)]
struct GitChangesSnapshot {
    branch: Option<String>,
    default_branch: Option<String>,
    on_default: bool,
    additions: i64,
    deletions: i64,
    provider: GitHostProvider,
}

fn git_cache() -> &'static AsyncSectionCache<String, Option<GitChangesSnapshot>> {
    static CACHE: OnceLock<AsyncSectionCache<String, Option<GitChangesSnapshot>>> = OnceLock::new();
    CACHE.get_or_init(|| AsyncSectionCache::new(64))
}

fn pr_cache() -> &'static AsyncSectionCache<(String, String), Option<SessionPullRequest>> {
    static CACHE: OnceLock<AsyncSectionCache<(String, String), Option<SessionPullRequest>>> =
        OnceLock::new();
    CACHE.get_or_init(|| AsyncSectionCache::new(64))
}

#[cfg(any(windows, target_os = "macos"))]
fn folder_watch_dirty(cwd: &str) -> bool {
    use crate::platform::folder_watch::{ChangeGatedCache, GitFolders, Lookup};
    static WATCH: OnceLock<ChangeGatedCache<()>> = OnceLock::new();
    let watch = WATCH.get_or_init(|| ChangeGatedCache::named("sessionChanges"));
    let folder = Path::new(cwd);
    match watch.lookup(cwd, folder, GitFolders::WithSharedRefs) {
        Lookup::Kept(()) => false,
        Lookup::Read(ticket) => {
            if let Some(ticket) = ticket {
                watch.remember(cwd, ticket, ());
            }
            true
        }
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
fn folder_watch_dirty(_cwd: &str) -> bool {
    false
}

/// Resolves `(git_dir, common_dir)` for `cwd` by walking ancestors without spawning `git`.
/// Returns `None` if `cwd` is not inside a git work tree.
fn resolve_git_dirs(cwd: &Path) -> Option<(PathBuf, PathBuf)> {
    for dir in cwd.ancestors() {
        let dot_git = dir.join(".git");
        if dot_git.is_dir() {
            return Some((dot_git.clone(), dot_git));
        }
        if dot_git.is_file() {
            let text = fs::read_to_string(&dot_git).ok()?;
            let raw = text.lines().next()?.trim().strip_prefix("gitdir:")?.trim();
            if raw.is_empty() {
                return None;
            }
            let git_dir = if Path::new(raw).is_absolute() {
                PathBuf::from(raw)
            } else {
                dir.join(raw)
            };
            let common_dir = fs::read_to_string(git_dir.join("commondir"))
                .ok()
                .map(|c| c.trim().to_string())
                .filter(|c| !c.is_empty())
                .map(|c| {
                    if Path::new(&c).is_absolute() {
                        PathBuf::from(c)
                    } else {
                        git_dir.join(c)
                    }
                })
                .unwrap_or_else(|| git_dir.clone());
            return Some((git_dir, common_dir));
        }
    }
    None
}

/// Reads the current local branch from `.git/HEAD` without spawning `git`.
/// Returns `Some(Some(branch))` on a branch, `Some(None)` on detached HEAD, or `None` if unreadable.
fn read_head_branch_fast(git_dir: &Path) -> Option<Option<String>> {
    let text = fs::read_to_string(git_dir.join("HEAD")).ok()?;
    let line = text.lines().next()?.trim();
    if let Some(target) = line.strip_prefix("ref:") {
        let target = target.trim();
        return Some(target.strip_prefix("refs/heads/").map(str::to_string));
    }
    if line.len() >= 40 && line.chars().all(|c| c.is_ascii_hexdigit()) {
        return Some(None);
    }
    None
}

/// Reads the default branch (`(short_name, full_ref)`) directly from `.git` refs when possible,
/// avoiding up to 5 `git` subprocess spawns on the common case.
fn read_default_branch_fast(common_dir: &Path) -> Option<(String, String)> {
    if let Ok(text) = fs::read_to_string(common_dir.join("refs/remotes/origin/HEAD")) {
        if let Some(target) = text
            .lines()
            .next()
            .and_then(|line| line.trim().strip_prefix("ref:"))
            .map(str::trim)
        {
            if let Some(name) = target
                .strip_prefix("refs/remotes/origin/")
                .filter(|name| !name.is_empty())
            {
                return Some((name.to_string(), target.to_string()));
            }
        }
    }
    for name in ["main", "master"] {
        let full = format!("refs/remotes/origin/{name}");
        if common_dir.join(&full).is_file() {
            return Some((name.to_string(), full));
        }
    }
    for name in ["main", "master"] {
        let full = format!("refs/heads/{name}");
        if common_dir.join(&full).is_file() {
            return Some((name.to_string(), full));
        }
    }
    None
}

/// Fast local git probe for the Overview panel:
/// - Reads `.git/HEAD` and default branch directly from `.git` (0 spawns on the common path).
/// - Skips submodule working-tree recursion (`--ignore-submodules=dirty`), rename detection
///   (`--no-renames`), external diff drivers (`--no-ext-diff`) and textconv (`--no-textconv`).
/// - Never runs `gh` (pull request lookup runs independently in `pr_cache`).
fn probe_git_fast(cwd: &str) -> Option<GitChangesSnapshot> {
    let cwd_path = Path::new(cwd);
    if !cwd_path.is_dir() {
        return None;
    }
    let (git_dir, common_dir) = resolve_git_dirs(cwd_path)?;
    // A bare repository's folder has no working tree; confirm via git only if HEAD wasn't readable.
    let branch = match read_head_branch_fast(&git_dir) {
        Some(branch) => branch,
        None => {
            let inside = run_git_probe_command(cwd, &["rev-parse", "--is-inside-work-tree"])
                .is_some_and(|value| value.trim() == "true");
            if !inside {
                return None;
            }
            run_git_probe_command(cwd, &["symbolic-ref", "--quiet", "--short", "HEAD"])
                .map(|value| value.trim().to_string())
                .filter(|branch| !branch.is_empty())
        }
    };
    let layout = match crate::session_git_status::git_stamp::probe_repo_layout(cwd_path) {
        crate::session_git_status::git_stamp::RepoLayoutProbe::Found(layout) => Some(layout),
        _ => None,
    };
    let (default, default_oid) = if let Some(layout) = &layout {
        match crate::session_git_status::git_stamp::read_default_branch_fast(layout) {
            crate::session_git_status::git_stamp::FastDefaultBranch::Resolved(Some((
                branch,
                oid,
            ))) => (Some((branch.name, branch.git_ref)), oid),
            crate::session_git_status::git_stamp::FastDefaultBranch::Resolved(None) => (None, None),
            crate::session_git_status::git_stamp::FastDefaultBranch::FallbackToGit => (
                read_default_branch_fast(&common_dir).or_else(|| {
                    resolve_default_branch(&|args| run_git_probe_command(cwd, args))
                        .map(|branch| (branch.name, branch.git_ref))
                }),
                None,
            ),
        }
    } else {
        (
            read_default_branch_fast(&common_dir).or_else(|| {
                resolve_default_branch(&|args| run_git_probe_command(cwd, args))
                    .map(|branch| (branch.name, branch.git_ref))
            }),
            None,
        )
    };
    let default_branch = default.as_ref().map(|(name, _)| name.clone());
    let on_default = match (&branch, &default_branch) {
        (Some(branch), Some(default)) => branch == default,
        (Some(branch), None) => matches!(branch.as_str(), "main" | "master"),
        (None, _) => false,
    };
    let base = match (&default, on_default) {
        (Some((_, git_ref)), false) => {
            let head_oid = layout
                .as_ref()
                .and_then(|l| crate::session_git_status::git_stamp::read_head_info(l))
                .and_then(|info| info.oid);
            match (layout.as_ref(), default_oid.as_deref(), head_oid.as_deref()) {
                (Some(_), Some(def_oid), Some(h_oid)) if def_oid == h_oid => {
                    Some("HEAD".to_string())
                }
                (Some(layout), Some(def_oid), Some(h_oid)) => {
                    if let Some(cached) = crate::session_git_status::git_stamp::cached_merge_base(
                        &layout.common_dir,
                        def_oid,
                        h_oid,
                    ) {
                        Some(cached)
                    } else {
                        let computed = run_git_probe_command(cwd, &["merge-base", def_oid, h_oid])
                            .map(|value| value.trim().to_string())
                            .filter(|base| !base.is_empty());
                        if let Some(mb) = &computed {
                            crate::session_git_status::git_stamp::remember_merge_base(
                                &layout.common_dir,
                                def_oid,
                                h_oid,
                                mb.clone(),
                            );
                        }
                        computed
                    }
                }
                _ => run_git_probe_command(cwd, &["merge-base", git_ref.as_str(), "HEAD"])
                    .map(|value| value.trim().to_string())
                    .filter(|base| !base.is_empty()),
            }
        }
        _ => None,
    };
    let base = base.unwrap_or_else(|| "HEAD".to_string());
    let numstat = run_git_probe_command(
        cwd,
        &[
            "diff",
            "--numstat",
            "--no-renames",
            "--no-ext-diff",
            "--no-textconv",
            "--ignore-submodules=dirty",
            base.as_str(),
            "--",
        ],
    )
    .unwrap_or_default();
    let (additions, deletions) = parse_git_numstat(&numstat);
    let provider = resolve_repo_provider_sync(cwd).kind;
    Some(GitChangesSnapshot {
        branch,
        default_branch,
        on_default,
        additions,
        deletions,
        provider,
    })
}

fn pull_request_value(pull_request: &SessionPullRequest, provider: GitHostProvider) -> Value {
    json!({
        "number": pull_request.number,
        "provider": provider.wire_name(),
        "state": pull_request.state.as_wire(),
        "url": pull_request.url,
        "open": matches!(pull_request.state, PullRequestState::Open | PullRequestState::Draft),
    })
}

/// Seeds `git_cache` (as stale so a fresh read still happens in the background) from Sidebar V2's
/// already-probed read-only cache, so opening the Overview panel on a known repo shows Changes in < 1 ms.
fn seed_from_sidebar_cache(cwd: &str) {
    let Some(status) = cached_session_git_status(cwd) else {
        return;
    };
    let default_branch = resolve_git_dirs(Path::new(cwd))
        .and_then(|(_, common)| read_default_branch_fast(&common))
        .map(|(name, _)| name);
    let on_default = match (&status.branch, &default_branch) {
        (Some(branch), Some(default)) => branch == default,
        (Some(branch), None) => matches!(branch.as_str(), "main" | "master"),
        (None, _) => false,
    };
    let provider = crate::project_git_remote::cached_project_git_remote(cwd)
        .and_then(|remote| remote.origin_url)
        .as_deref()
        .and_then(crate::source_control::pull_request::detect_repo_provider_from_remote_url)
        .unwrap_or_default();
    let cache_key = crate::session_git_status::git_stamp::canonical_path_key(cwd);
    if let (Some(branch), Some(pr)) = (status.branch.clone(), status.pull_request.clone()) {
        pr_cache().seed_if_empty((cache_key.clone(), branch), Some(pr), Duration::ZERO);
    }
    git_cache().seed_if_empty(
        cache_key,
        Some(GitChangesSnapshot {
            branch: status.branch,
            default_branch,
            on_default,
            additions: status.additions,
            deletions: status.deletions,
            provider,
        }),
        GIT_FRESH_FOR,
    );
}

/// Non-blocking pull/merge request lookup: never holds up git diff numbers on provider CLI checks.
/// When a lookup finishes in the background it bumps the revision so the panel's button updates
/// to "View PR #N" / "View MR !N" automatically.
fn read_pull_request_nonblocking(
    cwd: &str,
    snapshot: &GitChangesSnapshot,
) -> Option<SessionPullRequest> {
    if snapshot.on_default {
        return None;
    }
    let branch = snapshot.branch.as_deref()?;
    let cache_key = crate::session_git_status::git_stamp::canonical_path_key(cwd);
    let key = (cache_key, branch.to_string());
    let cwd_owned = cwd.to_string();
    let branch_owned = branch.to_string();
    let provider_kind = snapshot.provider;
    match pr_cache().get_or_start(key, PULL_REQUEST_FRESH_FOR, false, move || {
        let provider = provider_for(provider_kind);
        if !provider.cached_cli_authenticated() && !provider.is_cli_authenticated() {
            return None;
        }
        provider.probe_branch_status(&cwd_owned, &branch_owned)
    }) {
        SectionLoad::Ready(pr) => pr,
        SectionLoad::Pending => None,
    }
}

fn format_changes(cwd: &str, snapshot: &GitChangesSnapshot) -> Value {
    let pull_request = read_pull_request_nonblocking(cwd, snapshot);
    json!({
        "branch": snapshot.branch,
        "defaultBranch": snapshot.default_branch,
        "onDefaultBranch": snapshot.on_default,
        "additions": snapshot.additions,
        "deletions": snapshot.deletions,
        "gitProvider": snapshot.provider.wire_name(),
        "pullRequest": pull_request
            .as_ref()
            .map(|pr| pull_request_value(pr, snapshot.provider)),
    })
}

/// Whether the kept answer for `cwd` names another branch than the folder's HEAD file does now.
///
/// CDXC:Git 2026-11-30 WHY:
/// Issue #876: after a `git switch` in a terminal the chat's branch chip kept the old branch. On Linux nothing watches the folder, so an answer was reused for [`GIT_FRESH_FOR`] whatever HEAD said, and the where pill's read right after the switch got the old branch back. HEAD is one small file, so the reuse checks it first.
fn branch_moved(cwd: &str, cache_key: &str) -> bool {
    let Some(Some(kept)) = git_cache().peek(&cache_key.to_string()) else {
        return false;
    };
    resolve_git_dirs(Path::new(cwd))
        .and_then(|(git_dir, _)| read_head_branch_fast(&git_dir))
        .is_some_and(|branch| branch != kept.branch)
}

/// Non-blocking progressive Changes lookup for `/api/readSessionDetails { progressive: true }`.
/// Returns `SectionLoad::Ready(Some(value))` when cached (or seeded from Sidebar V2),
/// `SectionLoad::Ready(None)` outside a git repo, or `SectionLoad::Pending` while a deduplicated
/// background git probe runs.
pub(super) fn read_changes_progressive(cwd: &str) -> SectionLoad<Option<Value>> {
    seed_from_sidebar_cache(cwd);
    let cache_key = crate::session_git_status::git_stamp::canonical_path_key(cwd);
    let dirty = folder_watch_dirty(cwd);
    let cwd_owned = cwd.to_string();
    match git_cache().get_or_start(cache_key, GIT_FRESH_FOR, dirty, move || {
        probe_git_fast(&cwd_owned)
    }) {
        SectionLoad::Ready(Some(snapshot)) => {
            SectionLoad::Ready(Some(format_changes(cwd, &snapshot)))
        }
        SectionLoad::Ready(None) => SectionLoad::Ready(None),
        SectionLoad::Pending => SectionLoad::Pending,
    }
}

/// `{branch, defaultBranch, additions, deletions, pullRequest}` for `cwd`, or `None` outside a git
/// checkout. Cached with folder-watch invalidation + stale-while-revalidate and time-boxed; never
/// blocks on `gh pr view`.
pub(crate) fn read_changes(cwd: &str) -> Option<Value> {
    let (snapshot, _) = lookup_changes(cwd, true)?;
    Some(format_changes(cwd, &snapshot?))
}

/// [`read_changes`] for somebody who looks now and won't ask again: it waits for the new lines, up to
/// [`GIT_SYNC_WAIT`]. `false` when they didn't come in time: beside the old ones, or beside `None` when
/// this folder was never read.
pub(crate) fn read_changes_now(cwd: &str) -> (Option<Value>, bool) {
    match lookup_changes(cwd, false) {
        Some((Some(snapshot), fresh)) => (Some(format_changes(cwd, &snapshot)), fresh),
        Some((None, _)) => (None, true),
        None => (None, false),
    }
}

/// The kept or new answer (`None` in it: no git checkout) and whether it is known to be a new one.
fn lookup_changes(cwd: &str, old_will_do: bool) -> Option<(Option<GitChangesSnapshot>, bool)> {
    seed_from_sidebar_cache(cwd);
    let cache_key = crate::session_git_status::git_stamp::canonical_path_key(cwd);
    let dirty = folder_watch_dirty(cwd) || branch_moved(cwd, &cache_key);
    let cwd_owned = cwd.to_string();
    let probe = move || probe_git_fast(&cwd_owned);
    if old_will_do {
        let kept = git_cache().get_or_wait(cache_key, GIT_FRESH_FOR, dirty, GIT_SYNC_WAIT, probe);
        return Some((kept?, false));
    }
    git_cache().wait_for_new(cache_key, GIT_FRESH_FOR, dirty, GIT_SYNC_WAIT, probe)
}
