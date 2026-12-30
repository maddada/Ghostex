//! GitHub through `gh`: a linked PR's state and checks, and a linked issue's state, behind TTL
//! caches the presentation projection only reads.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

use serde_json::Value;

use crate::session_git_status::{parse_gh_pull_request_state, run_gh_command, PullRequestState};

/// Checks finish within minutes, so a linked PR is re-read every two.
const PULL_REQUEST_TTL: Duration = Duration::from_secs(120);
const ISSUE_TTL: Duration = Duration::from_secs(5 * 60);
/// A checkout's `origin` rarely changes.
const REPO_TTL: Duration = Duration::from_secs(60 * 60);
/// `gh` calls one background pass may make.
pub(crate) const MAX_GH_CALLS_PER_PASS: usize = 12;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct WorkPullRequestInfo {
    pub(crate) number: u64,
    pub(crate) state: PullRequestState,
    pub(crate) url: Option<String>,
    /// `passing`, `failing` or `pending`; `None` for a PR without checks.
    pub(crate) checks: Option<&'static str>,
    pub(crate) title: Option<String>,
    /// `reviewRequired`, `approved` or `changesRequested`; `None` when no review is asked for.
    pub(crate) review: Option<&'static str>,
    /// URLs of the issues the PR closes when merged (`closingIssuesReferences`).
    pub(crate) closing_issues: Vec<String>,
    /// The PR's branch (`headRefName`), which a link's hover card names under its title.
    pub(crate) head_ref: Option<String>,
    /// The branch it merges into (`baseRefName`), which Resolve names in its task.
    pub(crate) base_ref: Option<String>,
    /// `Some(true)` while the branch conflicts with its base (`mergeable` is `CONFLICTING`),
    /// `Some(false)` when it merges cleanly, `None` while GitHub has not worked it out yet.
    pub(crate) conflicts: Option<bool>,
    /// Reviews plus comments on the PR, which Watch compares between reads to see that someone
    /// reviewed or commented; `None` when the read did not count them.
    pub(crate) activity: Option<u64>,
    /// The commit the PR's branch is at, which Watch compares between reads to see new commits;
    /// `None` when the read did not say (GitHub reads; a GitLab merge request's `sha`).
    pub(crate) head_sha: Option<String>,
    /// Who is asked to review it (logins, or a team's slug), which Watch compares between reads
    /// to see a reviewer added; `None` when the read did not say.
    pub(crate) reviewers: Option<Vec<String>>,
    /// Who it is assigned to (logins); `None` when the read did not say.
    pub(crate) assignees: Option<Vec<String>>,
    /// Whether the user's own GitHub account may merge in its repository; `None` when the read did
    /// not say (only the batch asks).
    pub(crate) viewer_can_merge: Option<bool>,
    /// The commit its branch is at, which a question whether to merge is about; `None` when the read
    /// did not say. Not `head_sha`, whose changes Watch reports.
    pub(crate) head_commit: Option<String>,
    /// Who opened it and who did what on it lately, for Watch to tell the user's own comments and
    /// reviews from everyone else's (issue #2372).
    pub(crate) people: PullRequestPeople,
}

/// The people on a PR as a read saw them; every field is empty when the read did not say.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct PullRequestPeople {
    pub(crate) author: Option<String>,
    /// The latest reviews and comments (GitHub; GitLab's are asked for only when needed).
    pub(crate) acts: Option<Vec<PullRequestAct>>,
    /// Every act up to this time was counted in `activity`: the newest act on GitHub, a GitLab
    /// merge request's `updated_at`.
    pub(crate) acts_at: Option<String>,
    /// Who approves it right now (GitLab).
    pub(crate) approved_by: Option<Vec<String>>,
}

/// One review or comment.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PullRequestAct {
    /// `None` for an account that is gone.
    pub(crate) by: Option<String>,
    pub(crate) at: String,
    /// `approved` or `changesRequested`, for a review that says so.
    pub(crate) verdict: Option<&'static str>,
    /// Whether `activity` counts it (GitLab's own notes about a verdict are not).
    pub(crate) counted: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct WorkGithubIssueInfo {
    pub(crate) number: u64,
    pub(crate) title: Option<String>,
    /// `open` or `closed`.
    pub(crate) state: Option<String>,
    pub(crate) url: Option<String>,
}

pub(super) struct Cached<T> {
    pub(super) value: T,
    pub(super) fetched_at: Instant,
    /// When it was read, as a wall clock, which survives a restart in `sessionLinks.read`.
    pub(super) read_at: SystemTime,
    /// The REST ETag of the last read, sent back as `If-None-Match` (github_batch.rs).
    pub(super) etag: Option<String>,
}

impl<T> Cached<T> {
    pub(super) fn now(value: T) -> Self {
        Self {
            value,
            fetched_at: Instant::now(),
            read_at: SystemTime::now(),
            etag: None,
        }
    }
}

#[derive(Default)]
pub(super) struct GithubCache {
    pub(super) pull_requests: HashMap<String, Cached<Option<WorkPullRequestInfo>>>,
    pub(super) issues: HashMap<String, Cached<Option<WorkGithubIssueInfo>>>,
    /// `owner/repo` (lowercase) of each checkout's `origin`.
    repos: HashMap<String, Cached<Option<String>>>,
    /// `owner/repo` (lowercase) of each checkout's `upstream` remote, the repo a fork comes from.
    upstream_repos: HashMap<String, Cached<Option<String>>>,
    /// `host/group/project` (lowercase) of each checkout whose `origin` is on a GitLab
    /// (crate::session_links::gitlab_project_of_remote_url).
    gitlab_projects: HashMap<String, Cached<Option<String>>>,
}

pub(super) fn cache() -> &'static Mutex<GithubCache> {
    static CACHE: OnceLock<Mutex<GithubCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(GithubCache::default()))
}

/// A PR is asked about by number from the session's checkout, or by URL from anywhere.
pub(crate) fn cache_key(cwd: &str, selector: &str) -> String {
    if selector.starts_with("http") {
        selector.to_string()
    } else {
        format!("{cwd}\u{1f}{selector}")
    }
}

pub(crate) fn cached_work_pull_request(cwd: &str, selector: &str) -> Option<WorkPullRequestInfo> {
    let cache = cache().lock().ok()?;
    cache
        .pull_requests
        .get(&cache_key(cwd, selector))
        .and_then(|cached| cached.value.clone())
}

pub(crate) fn cached_work_github_issue(cwd: &str, number: u64) -> Option<WorkGithubIssueInfo> {
    let cache = cache().lock().ok()?;
    cache
        .issues
        .get(&cache_key(cwd, &number.to_string()))
        .and_then(|cached| cached.value.clone())
}

/// `owner/repo` (lowercase) of a checkout, as the background pass last read it.
pub(crate) fn cached_work_repo(cwd: &str) -> Option<String> {
    let cache = cache().lock().ok()?;
    cache.repos.get(cwd).and_then(|cached| cached.value.clone())
}

#[cfg(test)]
pub(crate) fn seed_work_github(
    cwd: &str,
    repo: Option<&str>,
    issues: Vec<WorkGithubIssueInfo>,
    pull_requests: Vec<WorkPullRequestInfo>,
) {
    let mut cache = cache().lock().unwrap();
    cache
        .repos
        .insert(cwd.to_string(), Cached::now(repo.map(str::to_string)));
    for issue in issues {
        let key = cache_key(cwd, &issue.number.to_string());
        cache.issues.insert(key, Cached::now(Some(issue)));
    }
    for pull_request in pull_requests {
        let key = cache_key(cwd, &pull_request.number.to_string());
        cache
            .pull_requests
            .insert(key, Cached::now(Some(pull_request)));
    }
}

/// Re-reads a checkout's repo when stale (a local `git remote`, no network).
pub(crate) fn refresh_work_repo(cwd: &str) {
    if cache().lock().ok().is_some_and(|cache| {
        cache
            .repos
            .get(cwd)
            .is_some_and(|cached| cached.fetched_at.elapsed() < REPO_TTL)
    }) {
        return;
    }
    let origin =
        crate::session_git_status::run_git_probe_command(cwd, &["remote", "get-url", "origin"]);
    let repo = origin.as_deref().and_then(super::github_repo_of_remote_url);
    let gitlab = origin
        .as_deref()
        .filter(|url| {
            crate::source_control::pull_request::detect_repo_provider_from_remote_url(url.trim())
                == Some(ghostex_gx_protocol::git_provider::GitHostProvider::GitLab)
        })
        .and_then(crate::session_links::gitlab_project_of_remote_url);
    let upstream = super::work_remote_repo_of(cwd, "upstream");
    if let Ok(mut cache) = cache().lock() {
        cache.repos.insert(cwd.to_string(), Cached::now(repo));
        cache
            .upstream_repos
            .insert(cwd.to_string(), Cached::now(upstream));
        cache
            .gitlab_projects
            .insert(cwd.to_string(), Cached::now(gitlab));
    }
}

/// `host/group/project` (lowercase) of a checkout on a GitLab, as the pass last read it.
pub(crate) fn cached_work_gitlab_project(cwd: &str) -> Option<String> {
    let cache = cache().lock().ok()?;
    cache
        .gitlab_projects
        .get(cwd)
        .and_then(|cached| cached.value.clone())
}

/// `owner/repo` (lowercase) of a checkout's `upstream` remote, as the pass last read it.
pub(crate) fn cached_work_upstream_repo(cwd: &str) -> Option<String> {
    let cache = cache().lock().ok()?;
    cache
        .upstream_repos
        .get(cwd)
        .and_then(|cached| cached.value.clone())
}

/// The GitHub repos a checkout belongs to, as the pass last read them: its `origin`, and the
/// `upstream` it was forked from when it has one. Only links in these join a session by
/// themselves or are suggested (CDXC:SessionLinks 2026-10-24 in server/src/session_links/reference.rs).
pub(crate) fn cached_work_repos(cwd: &str) -> Vec<String> {
    let Ok(cache) = cache().lock() else {
        return Vec::new();
    };
    let mut repos: Vec<String> = [
        cache.repos.get(cwd),
        cache.upstream_repos.get(cwd),
        cache.gitlab_projects.get(cwd),
    ]
    .into_iter()
    .flatten()
    .filter_map(|cached| cached.value.clone())
    .collect();
    repos.dedup();
    repos
}

/// Stores a PR the Work details just read (by URL), unless the cache already knows it, so a card
/// that newly links it shows it without another `gh` call. Returns whether it was stored.
pub(crate) fn remember_work_pull_request(info: WorkPullRequestInfo) -> bool {
    let Some(url) = info.url.clone().filter(|url| url.starts_with("http")) else {
        return false;
    };
    let Ok(mut cache) = cache().lock() else {
        return false;
    };
    if cache
        .pull_requests
        .get(&url)
        .is_some_and(|cached| cached.value.is_some())
    {
        return false;
    }
    cache.pull_requests.insert(url, Cached::now(Some(info)));
    true
}

/// Re-reads a PR when stale. Returns whether `gh` ran.
pub(crate) fn refresh_work_pull_request(cwd: &str, selector: &str) -> bool {
    let key = cache_key(cwd, selector);
    if cache().lock().ok().is_some_and(|cache| {
        cache
            .pull_requests
            .get(&key)
            .is_some_and(|cached| cached.fetched_at.elapsed() < PULL_REQUEST_TTL)
    }) {
        return false;
    }
    let info = run_gh_command(
        (!cwd.is_empty()).then_some(cwd),
        &[
            "pr",
            "view",
            selector,
            "--json",
            // CDXC:SessionLinks 2026-10-24 DECISION: User answered "yes" to reading review status (review requested, approved, changes requested); it comes in the same call, and so do the issues the PR closes, which join the session's links.
            "number,state,url,isDraft,statusCheckRollup,title,reviewDecision,closingIssuesReferences,headRefName,headRefOid,baseRefName,mergeable",
        ],
    )
    .and_then(|output| parse_pull_request(&output));
    if let Ok(mut cache) = cache().lock() {
        // This read doesn't say who may merge: what the batch said of it stands.
        let known = (cache.pull_requests.get(&key))
            .and_then(|cached| cached.value.as_ref()?.viewer_can_merge);
        let info = info.map(|info| WorkPullRequestInfo {
            viewer_can_merge: info.viewer_can_merge.or(known),
            ..info
        });
        cache.pull_requests.insert(key, Cached::now(info));
    }
    true
}

/// Re-reads an issue when stale. Returns whether `gh` ran.
pub(crate) fn refresh_work_github_issue(cwd: &str, number: u64) -> bool {
    refresh_work_github_issue_selector(cwd, &number.to_string())
}

/// An issue asked about by URL, from anywhere (the session links of any repo).
pub(crate) fn cached_work_github_issue_url(url: &str) -> Option<WorkGithubIssueInfo> {
    let cache = cache().lock().ok()?;
    cache
        .issues
        .get(&cache_key("", url))
        .and_then(|cached| cached.value.clone())
}

/// Re-reads an issue named by number (from `cwd`'s repo) or by URL when stale. Returns whether
/// `gh` ran.
pub(crate) fn refresh_work_github_issue_selector(cwd: &str, selector: &str) -> bool {
    let key = cache_key(cwd, selector);
    if cache().lock().ok().is_some_and(|cache| {
        cache
            .issues
            .get(&key)
            .is_some_and(|cached| cached.fetched_at.elapsed() < ISSUE_TTL)
    }) {
        return false;
    }
    let info = run_gh_command(
        (!cwd.is_empty()).then_some(cwd),
        &[
            "issue",
            "view",
            selector,
            "--json",
            "number,title,state,url",
        ],
    )
    .and_then(|output| serde_json::from_str::<Value>(output.trim()).ok())
    .and_then(|value| {
        Some(WorkGithubIssueInfo {
            number: value.get("number").and_then(Value::as_u64)?,
            title: value
                .get("title")
                .and_then(Value::as_str)
                .map(str::to_string),
            state: value
                .get("state")
                .and_then(Value::as_str)
                .map(|state| state.to_ascii_lowercase()),
            url: value.get("url").and_then(Value::as_str).map(str::to_string),
        })
    });
    if let Ok(mut cache) = cache().lock() {
        cache.issues.insert(key, Cached::now(info));
    }
    true
}

fn parse_pull_request(output: &str) -> Option<WorkPullRequestInfo> {
    parse_pull_request_value(&serde_json::from_str(output.trim()).ok()?)
}

/// A PR as `gh pr view --json` names its fields; the GraphQL batch maps its answer onto the same
/// shape (github_batch.rs).
pub(super) fn parse_pull_request_value(value: &Value) -> Option<WorkPullRequestInfo> {
    let number = value.get("number").and_then(Value::as_u64)?;
    let is_draft = value
        .get("isDraft")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let state = parse_gh_pull_request_state(value.get("state").and_then(Value::as_str)?, is_draft)?;
    Some(WorkPullRequestInfo {
        number,
        state,
        url: value.get("url").and_then(Value::as_str).map(str::to_string),
        checks: value.get("statusCheckRollup").and_then(checks_state),
        title: value
            .get("title")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|title| !title.is_empty())
            .map(str::to_string),
        review: match value.get("reviewDecision").and_then(Value::as_str) {
            Some("REVIEW_REQUIRED") => Some("reviewRequired"),
            Some("APPROVED") => Some("approved"),
            Some("CHANGES_REQUESTED") => Some("changesRequested"),
            _ => None,
        },
        closing_issues: value
            .get("closingIssuesReferences")
            .and_then(Value::as_array)
            .map(|issues| {
                issues
                    .iter()
                    .filter_map(|issue| issue.get("url").and_then(Value::as_str))
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default(),
        head_ref: value
            .get("headRefName")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|branch| !branch.is_empty())
            .map(str::to_string),
        base_ref: value
            .get("baseRefName")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|branch| !branch.is_empty())
            .map(str::to_string),
        conflicts: match value.get("mergeable").and_then(Value::as_str) {
            Some("CONFLICTING") => Some(true),
            Some("MERGEABLE") => Some(false),
            _ => None,
        },
        activity: value.get("activity").and_then(Value::as_u64),
        head_sha: None,
        reviewers: names_of(value.get("reviewers")),
        assignees: names_of(value.get("assignees")),
        viewer_can_merge: value
            .get("viewerPermission")
            .and_then(Value::as_str)
            .map(|may| matches!(may, "ADMIN" | "MAINTAIN" | "WRITE")),
        head_commit: value
            .get("headRefOid")
            .and_then(Value::as_str)
            .map(str::to_string),
        people: people_of(value),
    })
}

fn people_of(value: &Value) -> PullRequestPeople {
    let acts: Option<Vec<PullRequestAct>> =
        value.get("acts").and_then(Value::as_array).map(|acts| {
            acts.iter()
                .map(|act| PullRequestAct {
                    by: act.get("by").and_then(Value::as_str).map(str::to_string),
                    at: act
                        .get("at")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    verdict: match act.get("state").and_then(Value::as_str) {
                        Some("APPROVED") => Some("approved"),
                        Some("CHANGES_REQUESTED") => Some("changesRequested"),
                        _ => None,
                    },
                    counted: true,
                })
                .collect()
        });
    PullRequestPeople {
        author: value
            .pointer("/author/login")
            .and_then(Value::as_str)
            .map(str::to_string),
        // GitHub writes every time as `2026-12-26T18:04:52Z`, so the text order is the time order.
        acts_at: acts
            .iter()
            .flatten()
            .map(|act| act.at.clone())
            .max()
            .filter(|at| !at.is_empty()),
        acts,
        approved_by: None,
    }
}

/// A list of names (`["octocat", "core-team"]`), sorted, as Watch compares it; `None` when the
/// read did not carry the list at all.
pub(crate) fn names_of(value: Option<&Value>) -> Option<Vec<String>> {
    let mut names: Vec<String> = value?
        .as_array()?
        .iter()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .collect();
    names.sort();
    names.dedup();
    Some(names)
}

/// One word for all of a PR's checks: any failure fails it, anything unfinished keeps it pending.
pub(crate) fn checks_state(rollup: &Value) -> Option<&'static str> {
    let items = rollup.as_array()?;
    if items.is_empty() {
        return None;
    }
    let upper = |item: &Value, key: &str| {
        item.get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_ascii_uppercase()
    };
    let mut pending = false;
    for item in items {
        let conclusion = upper(item, "conclusion");
        let status = upper(item, "status");
        let state = upper(item, "state");
        if matches!(
            conclusion.as_str(),
            "FAILURE" | "TIMED_OUT" | "CANCELLED" | "ACTION_REQUIRED" | "STARTUP_FAILURE"
        ) || matches!(state.as_str(), "FAILURE" | "ERROR")
        {
            return Some("failing");
        }
        if (!status.is_empty() && status != "COMPLETED")
            || matches!(state.as_str(), "PENDING" | "EXPECTED")
        {
            pending = true;
        }
    }
    Some(if pending { "pending" } else { "passing" })
}
