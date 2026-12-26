//! What Watch leaves out because it came from here (issue #2372): the signed-in user's own
//! comments and verdicts on a PR somebody else opened, and new commits another session on this
//! computer already has. The decision is in session_links_watch.rs.

use std::collections::HashMap;

use chrono::{DateTime, FixedOffset};
use rusqlite::Connection;
use serde_json::Value;

use super::session_links_watch::WatchEvent;
use crate::session_git_status::{
    cached_session_git_status, effective_session_git_cwd, run_git_probe_command_with_status,
};
use crate::session_links::SessionLinkRef;
use crate::work_mode::{cached_work_repos, PullRequestAct, PullRequestPeople};

/// Takes out of `events` the review and comment events that are only the signed-in user's own
/// (`viewer`). Whatever cannot be told apart (no known author or viewer, a comment list that does
/// not reach back to the last read) stays. `read_acts` asks for the comments a read did not carry
/// (GitLab), and runs only when they decide something.
pub(super) fn leave_out_own_activity(
    events: &mut Vec<WatchEvent>,
    before: &Value,
    now: &Value,
    people: &PullRequestPeople,
    viewer: Option<&str>,
    read_acts: impl FnOnce() -> Option<Vec<PullRequestAct>>,
) {
    let (Some(author), Some(viewer)) = (people.author.as_deref(), viewer) else {
        return;
    };
    // On their own PR a person comments by hand to steer the agent.
    if author.eq_ignore_ascii_case(viewer) {
        return;
    }
    let approved = events.contains(&WatchEvent::Approved);
    let changes_requested = events.contains(&WatchEvent::ChangesRequested);
    if !approved && !changes_requested && !events.contains(&WatchEvent::NewActivity) {
        return;
    }
    let count = |snapshot: &Value| snapshot.get("activity").and_then(Value::as_u64);
    let grew = match (count(before), count(now)) {
        (Some(before), Some(now)) => now.saturating_sub(before),
        _ => 0,
    };
    let acts = if grew > 0 || changes_requested || people.approved_by.is_none() {
        people.acts.clone().or_else(read_acts)
    } else {
        None
    };
    let new = acts.and_then(|acts| acts_since(before, acts));
    let is_viewer = |name: Option<&str>| name.is_some_and(|name| name.eq_ignore_ascii_case(viewer));
    let own_comments = new.as_ref().is_some_and(|new| {
        let counted: Vec<_> = new.iter().filter(|act| act.counted).collect();
        grew > 0
            && counted.len() as u64 >= grew
            && counted.iter().all(|act| is_viewer(act.by.as_deref()))
    });
    let own_verdict = |verdict: &str| {
        let by: Vec<Option<&str>> = match &people.approved_by {
            Some(names) if verdict == "approved" => {
                let known: Vec<&str> = before
                    .get("approvedBy")
                    .and_then(Value::as_array)
                    .map(|names| names.iter().filter_map(Value::as_str).collect())
                    .unwrap_or_default();
                names
                    .iter()
                    .map(String::as_str)
                    .filter(|name| !known.contains(name))
                    .map(Some)
                    .collect()
            }
            _ => new
                .iter()
                .flatten()
                .filter(|act| act.verdict == Some(verdict))
                .map(|act| act.by.as_deref())
                .collect(),
        };
        !by.is_empty() && by.into_iter().all(is_viewer)
    };
    let own_approval = approved && own_verdict("approved");
    let own_request = changes_requested && own_verdict("changesRequested");
    events.retain(|event| match event {
        WatchEvent::Approved => !own_approval,
        WatchEvent::ChangesRequested => !own_request,
        WatchEvent::NewActivity => !own_comments,
        _ => true,
    });
    // The verdict stood for the new comments too; somebody else's are still news.
    if (own_approval || own_request) && grew > 0 && !own_comments {
        events.push(WatchEvent::NewActivity);
    }
}

/// The acts made after the read `before` was taken from; `None` when that cannot be told.
fn acts_since(before: &Value, acts: Vec<PullRequestAct>) -> Option<Vec<PullRequestAct>> {
    let time =
        |text: &str| -> Option<DateTime<FixedOffset>> { DateTime::parse_from_rfc3339(text).ok() };
    let last = match before.get("activityAt").and_then(Value::as_str) {
        Some(at) => Some(time(at)?),
        // Nobody had commented yet, so all of them are new.
        None if before.get("activity").and_then(Value::as_u64) == Some(0) => None,
        None => return None,
    };
    let mut new = Vec::new();
    for act in acts {
        let at = time(&act.at)?;
        if last.is_none_or(|last| at > last) {
            new.push(act);
        }
    }
    Some(new)
}

/// Whether the new commits (`head_sha`) came from another session here: one on the PR's branch, in
/// the PR's repo or a thread of the watching coordinator (`watcher`), whose checkout already has
/// them. A thread that only reviews the branch does not have somebody else's push yet, so that one
/// is still told.
pub(super) fn pushed_from_here(
    db: &Connection,
    link: &SessionLinkRef,
    watcher: (&str, &str),
    head_ref: Option<&str>,
    head_sha: Option<&str>,
    projects_by_id: &HashMap<String, &Value>,
    sessions: &[Value],
) -> bool {
    let (Some(head_ref), Some(head_sha)) = (head_ref, head_sha) else {
        return false;
    };
    if head_sha.is_empty() || !head_sha.chars().all(|ch| ch.is_ascii_hexdigit()) {
        return false;
    }
    let threads: Vec<(String, String)> =
        crate::coordinators::list_threads_for(db, watcher.0, watcher.1)
            .unwrap_or_default()
            .into_iter()
            .map(|thread| (thread.project_id, thread.session_id))
            .collect();
    let mut asked: Vec<String> = Vec::new();
    sessions.iter().any(|session| {
        let id = |key: &str| session.get(key).and_then(Value::as_str).unwrap_or_default();
        let (project_id, session_id) = (id("projectId"), id("sessionId"));
        let Some(cwd) = effective_session_git_cwd(session, projects_by_id.get(project_id).copied())
        else {
            return false;
        };
        if asked.contains(&cwd) {
            return false;
        }
        let on_branch = cached_session_git_status(&cwd)
            .and_then(|git| git.branch)
            .is_some_and(|branch| branch == head_ref);
        if !on_branch {
            return false;
        }
        let is_thread = threads
            .iter()
            .any(|(project, thread)| project == project_id && thread == session_id);
        if !is_thread && !link.in_repos(&cached_work_repos(&cwd)) {
            return false;
        }
        let has_commit = run_git_probe_command_with_status(
            &cwd,
            &["merge-base", "--is-ancestor", head_sha, "HEAD"],
        )
        .is_some_and(|(code, _)| code == 0);
        asked.push(cwd);
        has_commit
    })
}
