//! What a person can do to a session's PR from its links list: merge it, mark a draft ready for
//! review or close it (Q5404), and the ready-made tasks the Fix and Resolve buttons put in the
//! chat box (Q5403). The app's links lists run them on a person's click; the phone reaches them
//! through `ghostex link merge|ready|close|task` (an agent with `gh` could do the same already).
//!
//! CDXC:SessionLinks 2026-12-03 DECISION:
//! User (28 Nov chat features page, Q5404 "Merge or mark a PR ready from the app", Build now; confirmed 3 Dec, Q5843 "Merge, Ready for review and Close on a chat's PR row, with the repo's merge method"). Merge uses a method the repo allows, a merge commit first, then squash, then rebase; the existing merged-PR cleanup then runs as before.
//! CDXC:SessionLinks 2026-12-03 DECISION:
//! User (28 Nov chat features page, Q5403 "Fix failing checks and Resolve conflicts in one click", Build now; confirmed 3 Dec, Q5842 "a click puts a ready task in that chat's box for you to send"). Fix reads the failing checks and the end of their logs, Resolve the files that conflict with the base branch, and both return a task the client puts in the chat box; nothing is sent until the person sends it.
//! SEE-ALSO: server/src/server/route_http/session_links.rs (`/api/sessionPullRequestAction`,
//! `/api/sessionPullRequestTask`).

use std::process::{Command, Stdio};
use std::time::Duration;

use serde_json::Value;

use crate::session_git_status::run_git_probe_command_with_status;

/// How long one `gh` action may take before the click is answered with an error.
const ACTION_TIMEOUT: Duration = Duration::from_secs(45);
/// Failing checks whose logs a Fix task quotes.
const MAX_FAILING_LOGS: usize = 3;
/// Lines of each failing log a Fix task quotes (the end, where the error usually is).
const LOG_TAIL_LINES: usize = 60;

/// A PR action a person clicked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PullRequestAction {
    Merge,
    Ready,
    Close,
}

impl PullRequestAction {
    pub(crate) fn from_wire(text: &str) -> Option<Self> {
        match text {
            "merge" => Some(Self::Merge),
            "ready" => Some(Self::Ready),
            "close" => Some(Self::Close),
            _ => None,
        }
    }
}

/// Runs `gh` with its error text kept, so a refused merge says why ("not mergeable", "required
/// status check"). `Err` carries what `gh` printed, or why it could not run.
pub(crate) fn run_gh_keeping_errors(cwd: Option<&str>, args: &[&str]) -> Result<String, String> {
    let mut command = Command::new("gh");
    command
        .args(args)
        .envs(ghostex_paths::git_safety::environment_for_git_users())
        .env("PATH", crate::managed_tools::run::job_path(&[]))
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .env("GH_PROMPT_DISABLED", "1")
        .env("NO_COLOR", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null());
    if let Some(cwd) = cwd {
        command.current_dir(cwd);
    }
    let output = match crate::platform::process_run::run_bounded(
        command,
        crate::platform::process_run::RunLimits {
            timeout: ACTION_TIMEOUT,
            stdin: None,
            stdout: crate::platform::process_run::Keep::Head(4 * 1024 * 1024),
            stderr: crate::platform::process_run::Keep::Head(256 * 1024),
        },
    ) {
        Ok(output) => output,
        Err(crate::platform::process_run::Unfinished::Start(error)) => {
            return Err(format!("Could not run gh: {error}"));
        }
        Err(_) => return Err("gh took too long to answer.".to_string()),
    };
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    if output.status.success() {
        return Ok(stdout);
    }
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    Err(if stderr.is_empty() {
        stdout.trim().to_string()
    } else {
        stderr
    })
}

/// The `gh pr merge` flag for the repo's merge method: a merge commit when the repo allows it,
/// else squash, else rebase.
pub(crate) fn merge_method_flag(repo_settings: &Value) -> &'static str {
    let allowed = |key: &str| repo_settings.get(key).and_then(Value::as_bool) != Some(false);
    if allowed("mergeCommitAllowed") {
        "--merge"
    } else if allowed("squashMergeAllowed") {
        "--squash"
    } else {
        "--rebase"
    }
}

/// Merges, readies or closes the PR at `url`. Returns what the person is told (a toast).
pub(crate) fn run_pull_request_action(
    action: PullRequestAction,
    url: &str,
    repo: Option<&str>,
) -> Result<String, String> {
    match action {
        PullRequestAction::Merge => {
            let settings = repo
                .and_then(|repo| {
                    run_gh_keeping_errors(
                        None,
                        &[
                            "repo",
                            "view",
                            repo,
                            "--json",
                            "mergeCommitAllowed,squashMergeAllowed,rebaseMergeAllowed",
                        ],
                    )
                    .ok()
                })
                .and_then(|output| serde_json::from_str::<Value>(output.trim()).ok())
                .unwrap_or(Value::Null);
            let flag = merge_method_flag(&settings);
            run_gh_keeping_errors(None, &["pr", "merge", url, flag])?;
            Ok(match flag {
                "--squash" => "Merged (squash).",
                "--rebase" => "Merged (rebase).",
                _ => "Merged.",
            }
            .to_string())
        }
        PullRequestAction::Ready => {
            run_gh_keeping_errors(None, &["pr", "ready", url])?;
            Ok("Marked ready for review.".to_string())
        }
        PullRequestAction::Close => {
            run_gh_keeping_errors(None, &["pr", "close", url])?;
            Ok("Closed.".to_string())
        }
    }
}

/// A GitHub Actions job's run and job ids from a check's link
/// (`https://github.com/o/r/actions/runs/123/job/456`).
fn actions_job_of_link(link: &str) -> Option<(String, String)> {
    let rest = link.split("/actions/runs/").nth(1)?;
    let mut parts = rest.split('/');
    let run = parts.next()?.to_string();
    let job = match (parts.next(), parts.next()) {
        (Some("job"), Some(job)) => job.split(['?', '#']).next()?.to_string(),
        _ => return None,
    };
    (run.chars().all(|ch| ch.is_ascii_digit()) && job.chars().all(|ch| ch.is_ascii_digit()))
        .then_some((run, job))
}

fn tail(text: &str, lines: usize) -> String {
    let all: Vec<&str> = text.lines().collect();
    all[all.len().saturating_sub(lines)..].join("\n")
}

/// The Fix task: which checks fail on the PR and the end of each failing GitHub Actions log.
pub(crate) fn fix_checks_task(label: &str, url: &str, repo: Option<&str>) -> String {
    // `gh pr checks` exits 8 while checks are pending and 1 when some fail, still printing its
    // JSON, so an error that parses is read too.
    let checks = match run_gh_keeping_errors(
        None,
        &["pr", "checks", url, "--json", "name,bucket,link,workflow"],
    ) {
        Ok(output) | Err(output) => serde_json::from_str::<Value>(output.trim()).ok(),
    }
    .and_then(|value| value.as_array().cloned())
    .unwrap_or_default();
    let failing: Vec<&Value> = checks
        .iter()
        .filter(|check| check.get("bucket").and_then(Value::as_str) == Some("fail"))
        .collect();
    let mut lines = vec![format!("Checks are failing on {label} ({url}).")];
    if failing.is_empty() {
        lines.push(String::new());
        lines.push(
            "Run gh pr checks to see which ones fail and gh run view --log-failed for their logs."
                .to_string(),
        );
    } else {
        let names: Vec<String> = failing
            .iter()
            .filter_map(|check| check.get("name").and_then(Value::as_str))
            .map(str::to_string)
            .collect();
        lines.push(format!("Failing: {}.", names.join(", ")));
        for check in failing.iter().take(MAX_FAILING_LOGS) {
            let name = check.get("name").and_then(Value::as_str).unwrap_or("check");
            let Some((_, job)) = check
                .get("link")
                .and_then(Value::as_str)
                .and_then(actions_job_of_link)
            else {
                continue;
            };
            let mut args = vec!["run", "view", "--job", job.as_str(), "--log-failed"];
            if let Some(repo) = repo {
                args.extend(["-R", repo]);
            }
            let Ok(log) = run_gh_keeping_errors(None, &args) else {
                continue;
            };
            let log = tail(log.trim_end(), LOG_TAIL_LINES);
            if log.trim().is_empty() {
                continue;
            }
            lines.push(String::new());
            lines.push(format!("End of the {name} log:"));
            lines.push("```".to_string());
            lines.push(log);
            lines.push("```".to_string());
        }
    }
    lines.push(String::new());
    lines.push(
        "Find the cause, fix it, run what failed locally where you can, and push.".to_string(),
    );
    lines.join("\n")
}

/// The files that conflict when `base` is merged into the checkout's HEAD, from
/// `git merge-tree --write-tree --name-only` (git 2.38 or later), which touches neither the
/// working tree nor the index. `None` when git could not say.
fn conflicting_files(cwd: &str, base: &str) -> Option<Vec<String>> {
    let (code, output) = run_git_probe_command_with_status(
        cwd,
        &[
            "merge-tree",
            "--write-tree",
            "--name-only",
            "--no-messages",
            "HEAD",
            base,
        ],
    )?;
    if code == 0 {
        return Some(Vec::new());
    }
    if code != 1 {
        return None;
    }
    // The first line is the tree's id; the conflicting files follow until a blank line.
    Some(
        output
            .lines()
            .skip(1)
            .take_while(|line| !line.trim().is_empty())
            .map(str::to_string)
            .collect(),
    )
}

/// The Resolve task: which files conflict with the base branch and how to bring it in.
pub(crate) fn resolve_conflicts_task(
    label: &str,
    url: &str,
    base: Option<&str>,
    cwd: Option<&str>,
) -> String {
    let base = base.unwrap_or("main");
    let remote_base = format!("origin/{base}");
    let files = cwd.and_then(|cwd| conflicting_files(cwd, &remote_base));
    let mut lines = vec![format!("{label} ({url}) conflicts with {base}.")];
    match files.as_deref() {
        Some([]) | None => {}
        Some(files) => {
            lines.push(String::new());
            lines.push(format!(
                "Files that conflict with {remote_base} as last fetched:"
            ));
            lines.extend(files.iter().map(|file| format!("- {file}")));
        }
    }
    lines.push(String::new());
    lines.push(format!(
        "Fetch, merge {remote_base} into this branch, resolve each conflict keeping what both sides meant, check that it builds, and push. Do not rebase or force-push."
    ));
    lines.join("\n")
}
