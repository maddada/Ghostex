//! GitLab merge requests a session is linked to (`SessionLinkRef::Gitlab`), read and acted on
//! through `glab` the way GitHub PRs go through `gh`: what the links lists show (state, pipeline,
//! approval, conflicts), what Watch compares, Merge / Ready / Close, and the Fix task.
//!
//! CDXC:SessionLinks 2026-12-10 WHY:
//! Issue #1552 asked for merge requests to work with session links like GitHub PRs (#1086) through the `glab` provider (#799). One `glab api` read per merge request gives its state, draft, pipeline (`head_pipeline`), conflicts, notes count and head commit; open ones add the approvals read. Reads land in the same `WorkPullRequestInfo` shape as a GitHub PR, so the presentation, Watch and the clients need no GitLab branch of their own.
//! SEE-ALSO: server/src/session_links/reference.rs (`SessionLinkRef::Gitlab`),
//! server/src/server/session_links_sync.rs (the pass that reads them),
//! server/src/server/session_links_watch.rs (Watch), server/src/source_control/pull_request/gitlab.rs
//! (the branch MR probe).

use std::collections::HashMap;
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::session_git_status::{run_glab_command, PullRequestState};
use crate::work_mode::{PullRequestAct, PullRequestPeople, WorkPullRequestInfo};

use super::{PullRequestAction, SessionLinkRef};

/// A read that got no answer (glab signed out, the MR gone) is tried again after this long.
const FAILED_READ_RETRY: Duration = Duration::from_secs(10 * 60);
/// How long one `glab` action may take before the click is answered with an error.
const ACTION_TIMEOUT: Duration = Duration::from_secs(45);
/// Failing jobs whose logs a Fix task quotes.
const MAX_FAILING_LOGS: usize = 3;
/// Lines of each failing job log a Fix task quotes (the end, where the error usually is).
const LOG_TAIL_LINES: usize = 60;

struct CachedMergeRequest {
    info: Option<WorkPullRequestInfo>,
    fetched_at: Instant,
}

/// Every merge request read, by its web URL.
fn cache() -> &'static Mutex<HashMap<String, CachedMergeRequest>> {
    static CACHE: OnceLock<Mutex<HashMap<String, CachedMergeRequest>>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

/// `(host, project, number)` of a GitLab link.
fn parts(link: &SessionLinkRef) -> Option<(&str, &str, u64)> {
    match link {
        SessionLinkRef::Gitlab {
            host,
            project,
            number,
        } => Some((host.as_str(), project.as_str(), *number)),
        _ => None,
    }
}

/// The project as GitLab's API names it: its path with each `/` encoded.
fn api_project(project: &str) -> String {
    project.replace('/', "%2F")
}

/// `glab api` against the link's own host (`--hostname`), so a self-hosted GitLab is asked, not
/// gitlab.com.
fn glab_api(host: &str, path: &str) -> Option<String> {
    run_glab_command(None, &["api", "--hostname", host, path])
}

/// What was last read about a merge request; `None` before its first answered read.
pub(crate) fn cached_gitlab_merge_request(link: &SessionLinkRef) -> Option<WorkPullRequestInfo> {
    let url = link.web_url()?;
    cache().lock().ok()?.get(&url)?.info.clone()
}

/// Whether the merge request was never read, or its read is older than `max_age` (`None`: read
/// once). A read without an answer waits `FAILED_READ_RETRY`.
pub(crate) fn gitlab_merge_request_read_due(
    link: &SessionLinkRef,
    max_age: Option<Duration>,
) -> bool {
    let Some(url) = link.web_url() else {
        return false;
    };
    let Ok(cache) = cache().lock() else {
        return false;
    };
    match cache.get(&url) {
        None => true,
        // A list just opened (`max_age` of a wanted session) checks again at once, so signing
        // `glab` back in clears a watched link's error without waiting the full retry.
        Some(cached) if cached.info.is_none() => {
            let retry = match max_age {
                Some(max_age) if max_age <= crate::work_mode::WANTED_MAX_AGE => max_age,
                _ => FAILED_READ_RETRY,
            };
            cached.fetched_at.elapsed() >= retry
        }
        Some(cached) => max_age.is_some_and(|max_age| cached.fetched_at.elapsed() >= max_age),
    }
}

/// Reads the merge requests given, in order, at most `budget` of them. Returns how many were read.
pub(crate) fn refresh_gitlab_merge_requests(links: &[SessionLinkRef], budget: usize) -> usize {
    let mut reads = 0;
    for link in links.iter().take(budget) {
        let (Some(url), Some((host, project, number))) = (link.web_url(), parts(link)) else {
            continue;
        };
        let info = read_gitlab_merge_request(host, project, number);
        if info.is_some() {
            super::clear_link_read_error(&url);
        } else {
            super::note_link_read_error(&url, gitlab_read_error(host));
        }
        if let Ok(mut cache) = cache().lock() {
            cache.insert(
                url,
                CachedMergeRequest {
                    info,
                    fetched_at: Instant::now(),
                },
            );
        }
        reads += 1;
    }
    reads
}

/// Why a merge request read got no answer, in the words a watched link shows (issue #1736). Only
/// asked after a failed read, which waits `FAILED_READ_RETRY` before the next. Cached briefly per
/// host so multiple failed links on an unreachable or unauthenticated host do not each run a 45 s
/// `glab auth status` probe.
fn gitlab_read_error(host: &str) -> String {
    if !crate::session_git_status::glab_cli_is_available() {
        return "GitLab CLI (glab) isn't installed on this computer.".to_string();
    }
    static AUTH_STATUS: OnceLock<Mutex<HashMap<String, (bool, Instant)>>> = OnceLock::new();
    let cache = AUTH_STATUS.get_or_init(Default::default);
    let signed_in = if let Some((ok, at)) = cache.lock().ok().and_then(|c| c.get(host).copied()) {
        if at.elapsed() < Duration::from_secs(120) {
            Some(ok)
        } else {
            None
        }
    } else {
        None
    };
    let signed_in = signed_in.unwrap_or_else(|| {
        let ok = run_glab_keeping_errors(&["auth", "status", "--hostname", host]).is_ok();
        if let Ok(mut map) = cache.lock() {
            map.insert(host.to_string(), (ok, Instant::now()));
        }
        ok
    });
    if !signed_in {
        format!("glab isn't signed in to {host}. Run glab auth login --hostname {host}.")
    } else {
        format!("{host} didn't answer for this merge request.")
    }
}

/// The username `glab` is signed in as on `host`, for Watch to see "you were asked to review"
/// (issue #1736). Read once an hour per host; a failed read is tried again after ten minutes.
pub(crate) fn gitlab_viewer_username(host: &str) -> Option<String> {
    static VIEWERS: OnceLock<Mutex<HashMap<String, (Option<String>, Instant)>>> = OnceLock::new();
    let viewers = VIEWERS.get_or_init(Default::default);
    if let Some((name, at)) = viewers.lock().ok()?.get(host).cloned() {
        let fresh = match &name {
            Some(_) => at.elapsed() < Duration::from_secs(60 * 60),
            None => at.elapsed() < FAILED_READ_RETRY,
        };
        if fresh {
            return name;
        }
    }
    let name = glab_api(host, "user")
        .and_then(|output| serde_json::from_str::<Value>(output.trim()).ok())
        .and_then(|user| user.get("username")?.as_str().map(str::to_string));
    if let Ok(mut viewers) = viewers.lock() {
        viewers.insert(host.to_string(), (name.clone(), Instant::now()));
    }
    name
}

fn read_gitlab_merge_request(
    host: &str,
    project: &str,
    number: u64,
) -> Option<WorkPullRequestInfo> {
    let path = format!("projects/{}/merge_requests/{number}", api_project(project));
    let merge_request = serde_json::from_str::<Value>(glab_api(host, &path)?.trim()).ok()?;
    // Approvals matter only while it is open; a merged or closed one is read once.
    let open = merge_request.get("state").and_then(Value::as_str) == Some("opened");
    let approvals = open
        .then(|| glab_api(host, &format!("{path}/approvals")))
        .flatten()
        .and_then(|output| serde_json::from_str::<Value>(output.trim()).ok());
    parse_gitlab_merge_request(&merge_request, approvals.as_ref())
}

/// A merge request from GitLab's API (`GET projects/:id/merge_requests/:iid`, and its
/// `/approvals` while open), as a PR the links lists and Watch understand.
pub(crate) fn parse_gitlab_merge_request(
    value: &Value,
    approvals: Option<&Value>,
) -> Option<WorkPullRequestInfo> {
    let text = |key: &str| {
        value
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_string)
    };
    let number = value
        .get("iid")
        .and_then(Value::as_u64)
        .filter(|n| *n > 0)?;
    let draft = value
        .get("draft")
        .or_else(|| value.get("work_in_progress"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let state = match text("state")?.as_str() {
        "opened" if draft => PullRequestState::Draft,
        "opened" => PullRequestState::Open,
        "merged" => PullRequestState::Merged,
        "closed" | "locked" => PullRequestState::Closed,
        _ => return None,
    };
    let checks = value
        .get("head_pipeline")
        .and_then(|pipeline| pipeline.get("status"))
        .and_then(Value::as_str)
        .and_then(|status| match status {
            "success" => Some("passing"),
            "failed" => Some("failing"),
            "running"
            | "pending"
            | "created"
            | "preparing"
            | "waiting_for_resource"
            | "waiting_for_callback"
            | "scheduled" => Some("pending"),
            _ => None,
        });
    let approved = approvals
        .and_then(|approvals| approvals.get("approved"))
        .and_then(Value::as_bool)
        == Some(true)
        && approvals
            .and_then(|approvals| approvals.get("approved_by"))
            .and_then(Value::as_array)
            .is_some_and(|by| !by.is_empty());
    let merge_status = text("detailed_merge_status");
    let review = if merge_status.as_deref() == Some("requested_changes") {
        Some("changesRequested")
    } else if approved {
        Some("approved")
    } else if merge_status.as_deref() == Some("not_approved") {
        Some("reviewRequired")
    } else {
        None
    };
    let conflicts = value
        .get("has_conflicts")
        .and_then(Value::as_bool)
        .or_else(|| (merge_status.as_deref() == Some("conflict")).then_some(true));
    Some(WorkPullRequestInfo {
        number,
        state,
        url: text("web_url"),
        checks,
        title: text("title"),
        review,
        closing_issues: Vec::new(),
        head_ref: text("source_branch"),
        base_ref: text("target_branch"),
        conflicts,
        activity: value.get("user_notes_count").and_then(Value::as_u64),
        head_sha: text("sha"),
        reviewers: usernames(value.get("reviewers")),
        assignees: usernames(value.get("assignees")),
        viewer_can_merge: None,
        head_commit: None,
        people: PullRequestPeople {
            author: value
                .pointer("/author/username")
                .and_then(Value::as_str)
                .map(str::to_string),
            acts: None,
            acts_at: text("updated_at"),
            approved_by: approvals
                .and_then(|approvals| approvals.get("approved_by"))
                .and_then(Value::as_array)
                .map(|by| {
                    by.iter()
                        .filter_map(|by| by.pointer("/user/username")?.as_str())
                        .map(str::to_string)
                        .collect()
                }),
        },
    })
}

/// The merge request's newest comments and verdicts, for Watch to see whose they are (issue
/// #2372). One `glab` call, made only when Watch is about to report them.
pub(crate) fn read_gitlab_merge_request_acts(link: &SessionLinkRef) -> Option<Vec<PullRequestAct>> {
    let (host, project, number) = parts(link)?;
    let path = format!(
        "projects/{}/merge_requests/{number}/notes?sort=desc&order_by=created_at&per_page=100",
        api_project(project)
    );
    let notes = serde_json::from_str::<Value>(glab_api(host, &path)?.trim()).ok()?;
    parse_gitlab_notes(&notes)
}

fn parse_gitlab_notes(notes: &Value) -> Option<Vec<PullRequestAct>> {
    let text = |note: &Value, pointer: &str| {
        note.pointer(pointer)
            .and_then(Value::as_str)
            .map(str::to_string)
    };
    Some(
        notes
            .as_array()?
            .iter()
            .map(|note| {
                // GitLab's own notes record a verdict; `user_notes_count` leaves them out.
                let system = note.get("system").and_then(Value::as_bool) == Some(true);
                let body = text(note, "/body").unwrap_or_default();
                PullRequestAct {
                    by: text(note, "/author/username"),
                    at: text(note, "/created_at").unwrap_or_default(),
                    verdict: match body.trim() {
                        "approved this merge request" if system => Some("approved"),
                        "requested changes" if system => Some("changesRequested"),
                        _ => None,
                    },
                    counted: !system,
                }
            })
            .collect(),
    )
}

/// GitLab's users (`[{"username": "…"}]`) as the sorted names Watch compares.
fn usernames(value: Option<&Value>) -> Option<Vec<String>> {
    let names: Vec<Value> = value?
        .as_array()?
        .iter()
        .filter_map(|user| user.get("username").cloned())
        .collect();
    crate::work_mode::names_of(Some(&Value::Array(names)))
}

/// Runs `glab` with its error text kept, so a refused merge says why. `Err` carries what `glab`
/// printed, or why it could not run.
fn run_glab_keeping_errors(args: &[&str]) -> Result<String, String> {
    let mut command = Command::new("glab");
    command
        .args(args)
        .env("PATH", crate::managed_tools::run::job_path(&[]))
        .env("NO_PROMPT", "true")
        .env("GLAB_NO_PROMPT", "1")
        .env("GLAB_CHECK_UPDATE", "false")
        .env("NO_COLOR", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null());
    let output = match crate::platform::process::run_bounded(
        command,
        crate::platform::process::RunLimits {
            timeout: ACTION_TIMEOUT,
            stdin: None,
            stdout: crate::platform::process::Keep::Head(4 * 1024 * 1024),
            stderr: crate::platform::process::Keep::Head(256 * 1024),
        },
    ) {
        Ok(output) => output,
        Err(crate::platform::process::Unfinished::Start(error)) => {
            return Err(format!("Could not run glab: {error}"));
        }
        Err(_) => return Err("glab took too long to answer.".to_string()),
    };
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    if output.status.success() {
        return Ok(stdout);
    }
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    let stdout = stdout.trim().to_string();
    Err(match (stderr.is_empty(), stdout.is_empty()) {
        (false, _) => stderr,
        (true, false) => stdout,
        (true, true) => "glab refused it without saying why.".to_string(),
    })
}

/// Merges, readies or closes the merge request. Returns what the person is told (a toast).
/// `glab` is pointed at the project by its full URL (`-R https://host/group/project`), which it
/// reads for any host, where `host/group/project` would read the host as a group.
pub(crate) fn run_gitlab_merge_request_action(
    action: PullRequestAction,
    link: &SessionLinkRef,
) -> Result<String, String> {
    let (host, project, number) =
        parts(link).ok_or_else(|| "That link is not a merge request.".to_string())?;
    let repo = format!("https://{host}/{project}");
    let number = number.to_string();
    match action {
        PullRequestAction::Merge => {
            let output = run_glab_keeping_errors(&["mr", "merge", &number, "-R", &repo, "--yes"])?;
            // Newer glab sets auto-merge while the pipeline still runs instead of merging.
            let lower = output.to_ascii_lowercase();
            Ok(
                if lower.contains("pipeline succeeds") || lower.contains("auto-merge") {
                    "Will merge when the pipeline passes."
                } else {
                    "Merged."
                }
                .to_string(),
            )
        }
        PullRequestAction::Ready => {
            run_glab_keeping_errors(&["mr", "update", &number, "-R", &repo, "--ready"])?;
            Ok("Marked ready for review.".to_string())
        }
        PullRequestAction::Close => {
            run_glab_keeping_errors(&["mr", "close", &number, "-R", &repo])?;
            Ok("Closed.".to_string())
        }
    }
}

fn tail(text: &str, lines: usize) -> String {
    let all: Vec<&str> = text.lines().collect();
    all[all.len().saturating_sub(lines)..].join("\n")
}

/// The Fix task for a merge request: which jobs of its pipeline fail and the end of each failing
/// job's log.
pub(crate) fn gitlab_fix_pipeline_task(label: &str, url: &str, link: &SessionLinkRef) -> String {
    let failing = parts(link)
        .and_then(|(host, project, number)| failing_jobs(host, project, number))
        .unwrap_or_default();
    let mut lines = vec![format!("The pipeline is failing on {label} ({url}).")];
    if failing.is_empty() {
        lines.push(String::new());
        lines.push(
            "Run glab ci view to see which jobs fail and glab ci trace <job> for their logs."
                .to_string(),
        );
    } else {
        let names: Vec<&str> = failing.iter().map(|(name, _)| name.as_str()).collect();
        lines.push(format!("Failing: {}.", names.join(", ")));
        for (name, log) in failing.iter().take(MAX_FAILING_LOGS) {
            let Some(log) = log.as_deref().filter(|log| !log.trim().is_empty()) else {
                continue;
            };
            lines.push(String::new());
            lines.push(format!("End of the {name} log:"));
            lines.push("```".to_string());
            lines.push(log.to_string());
            lines.push("```".to_string());
        }
    }
    lines.push(String::new());
    lines.push(
        "Find the cause, fix it, run what failed locally where you can, and push.".to_string(),
    );
    lines.join("\n")
}

/// The failing jobs of the merge request's head pipeline, with the end of the first few logs.
fn failing_jobs(host: &str, project: &str, number: u64) -> Option<Vec<(String, Option<String>)>> {
    let project = api_project(project);
    let merge_request = glab_api(host, &format!("projects/{project}/merge_requests/{number}"))
        .and_then(|output| serde_json::from_str::<Value>(output.trim()).ok())?;
    let pipeline = merge_request
        .get("head_pipeline")
        .and_then(|pipeline| pipeline.get("id"))
        .and_then(Value::as_u64)?;
    let jobs = glab_api(
        host,
        &format!("projects/{project}/pipelines/{pipeline}/jobs?scope[]=failed&per_page=50"),
    )
    .and_then(|output| serde_json::from_str::<Value>(output.trim()).ok())?;
    Some(
        jobs.as_array()?
            .iter()
            .enumerate()
            .filter_map(|(index, job)| {
                let name = job.get("name").and_then(Value::as_str)?.to_string();
                let log = (index < MAX_FAILING_LOGS)
                    .then(|| job.get("id").and_then(Value::as_u64))
                    .flatten()
                    .and_then(|id| glab_api(host, &format!("projects/{project}/jobs/{id}/trace")))
                    .map(|log| tail(log.trim_end(), LOG_TAIL_LINES));
                Some((name, log))
            })
            .collect(),
    )
}
