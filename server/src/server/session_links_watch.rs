//! Watch a PR (Q5405): a PR a person switched Watch on for tells its session's agent when it
//! changes. Runs at the end of the session links pass (session_links_sync.rs), on what that pass
//! just read, so it costs no `gh` call of its own.
//!
//! CDXC:SessionLinks 2026-12-03 DECISION:
//! User (28 Nov chat features page, Q5405 "Watch a PR and wake the agent", Build now; "Watching PRs: on by default or opt in?" answered "Opt in per PR"; confirmed Build now on 3 Dec, Q5844). A watched PR sends the agent one message when its checks fail or pass, someone reviews or comments, the branch starts to conflict with its base, or it is merged or closed. "Someone" is not the user on a PR somebody else opened: User (27 Dec, Q3064, issue #2372): "Skip them on other people’s pull requests, start a thread and post the reply". There, comments, approvals and change requests that are only the signed-in account's own are left out; if anybody else also did something, or the author or the account is not known, the message is sent. On the user's own PRs nothing is left out, because people comment there by hand to steer the agent. New commits pushed by another session here are left out too (session_links_watch_own.rs). The first read after Watch is switched on only records where the PR stands; a merged or closed PR stops being watched once the agent was told. This is the opt-in exception to the 2026-10-24 "dot-only" rule in session_links_sync.rs, which still holds for every PR nobody watches.
//! SEE-ALSO: server/src/session_links/store.rs (`set_watched`, `watch_seen`),
//! server/src/server/route_http/session_links.rs (`/api/watchSessionLink`).

use std::collections::HashMap;
use std::sync::Arc;

use rusqlite::Connection;
use serde_json::{json, Value};

use super::session_links_watch_own::{leave_out_own_activity, pushed_from_here};
use super::AppState;
use crate::domain::{DomainRepository, DomainStateError};
use crate::session_git_status::effective_session_git_cwd;
use crate::session_links::{
    pull_request_info, session_link_entries, session_repo, stored_session_links,
    write_session_links, SessionLinkKind, SessionLinkRef,
};
use crate::work_mode::WorkPullRequestInfo;

/// The first line of every watch message. Clients may draw a message that starts with it as a
/// PR update rather than as something the person typed.
pub(crate) const PULL_REQUEST_WATCH_PREFIX: &str = "Ghostex PR watch:";

/// What a watched PR is compared by between reads.
pub(crate) fn watch_snapshot(info: &WorkPullRequestInfo) -> Value {
    let mut snapshot = json!({
        "state": info.state.as_wire(),
        "checks": info.checks,
        "review": info.review,
        "conflicts": info.conflicts,
        "activity": info.activity,
    });
    // Only when the read says it, so a GitHub PR's snapshot stays what it was.
    if let Some(head) = &info.head_sha {
        snapshot["head"] = json!(head);
    }
    // Likewise only when the read lists them (issue #1736: a review session waits for these).
    if let Some(reviewers) = &info.reviewers {
        snapshot["reviewers"] = json!(reviewers);
    }
    if let Some(assignees) = &info.assignees {
        snapshot["assignees"] = json!(assignees);
    }
    // Up to when `activity` counted, and who approved: whose the next ones are is told from these
    // (session_links_watch_own.rs).
    if let Some(at) = &info.people.acts_at {
        snapshot["activityAt"] = json!(at);
    }
    if let Some(names) = &info.people.approved_by {
        snapshot["approvedBy"] = json!(names);
    }
    snapshot
}

/// One thing that changed on a watched PR.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum WatchEvent {
    Merged,
    Closed,
    ChecksFailing,
    ChecksPassed,
    Approved,
    ChangesRequested,
    Conflicts,
    NewActivity,
    /// New commits on its branch (a GitLab merge request's head moved), for a session that
    /// reviews someone else's MR (issue #1552).
    NewCommits,
    /// A draft was marked ready for review (issue #1736).
    ReadyForReview,
    /// The account `gh` or `glab` is signed in as was asked to review it (issue #1736).
    ReviewRequestedFromYou(String),
    /// Someone else was asked to review it.
    ReviewersAdded(Vec<String>),
    /// It was assigned to the signed-in account.
    AssignedToYou(String),
    /// It was assigned to someone else.
    AssigneesAdded(Vec<String>),
}

impl WatchEvent {
    fn words(&self, base: &str) -> String {
        match self {
            Self::Merged => "it was merged".to_string(),
            Self::Closed => "it was closed without merging".to_string(),
            Self::ChecksFailing => "checks are failing".to_string(),
            Self::ChecksPassed => "checks passed".to_string(),
            Self::Approved => "it was approved".to_string(),
            Self::ChangesRequested => "a reviewer asked for changes".to_string(),
            Self::Conflicts => format!("the branch now conflicts with {base}"),
            Self::NewActivity => "there is a new review or comment".to_string(),
            Self::NewCommits => "there are new commits on its branch".to_string(),
            Self::ReadyForReview => "it was marked ready for review".to_string(),
            Self::ReviewRequestedFromYou(login) => {
                format!("{login} (the account you work as) was asked to review it")
            }
            Self::ReviewersAdded(names) => format!("review asked of {}", names.join(", ")),
            Self::AssignedToYou(login) => {
                format!("it was assigned to {login} (the account you work as)")
            }
            Self::AssigneesAdded(names) => format!("assigned to {}", names.join(", ")),
        }
    }

    /// What to do next, with `glab` commands for a GitLab merge request (`gitlab`).
    fn advice(&self, base: &str, gitlab: bool) -> Option<String> {
        match self {
            Self::ChecksFailing if gitlab => Some(
                "Read the failing job logs (glab ci view, then glab ci trace <job>), fix the cause and push."
                    .to_string(),
            ),
            Self::ChecksFailing => Some(
                "Read the failing logs (gh pr checks, then gh run view --log-failed), fix the cause and push."
                    .to_string(),
            ),
            Self::Conflicts => Some(format!(
                "Merge {base} into the branch, resolve the conflicts, check that it still builds and push. Do not force-push."
            )),
            Self::ChangesRequested | Self::NewActivity if gitlab => Some(
                "Read the new review threads and comments (glab mr view --comments) and address what they ask."
                    .to_string(),
            ),
            Self::ChangesRequested | Self::NewActivity => Some(
                "Read the new review and comments (gh pr view --comments) and address what they ask."
                    .to_string(),
            ),
            Self::NewCommits => Some(
                "Fetch the branch and review what changed since you last looked.".to_string(),
            ),
            Self::ReviewRequestedFromYou(_) | Self::ReadyForReview if gitlab => Some(
                "If you are its reviewer, review it now: read the changes and the discussion (glab mr diff, glab mr view --comments) and leave your review."
                    .to_string(),
            ),
            Self::ReviewRequestedFromYou(_) | Self::ReadyForReview => Some(
                "If you are its reviewer, review it now: read the changes and the discussion (gh pr diff, gh pr view --comments) and leave your review."
                    .to_string(),
            ),
            Self::Merged
            | Self::Closed
            | Self::ChecksPassed
            | Self::Approved
            | Self::ReviewersAdded(_)
            | Self::AssignedToYou(_)
            | Self::AssigneesAdded(_) => None,
        }
    }
}

/// What changed between two snapshots of the same PR, most important first. `viewer` is the
/// account `gh` or `glab` is signed in as, when known, so a review asked of it reads as yours.
pub(crate) fn watch_events(before: &Value, now: &Value, viewer: Option<&str>) -> Vec<WatchEvent> {
    let text = |snapshot: &Value, key: &str| {
        snapshot
            .get(key)
            .and_then(Value::as_str)
            .map(str::to_string)
    };
    let mut events = Vec::new();
    let (state_before, state_now) = (text(before, "state"), text(now, "state"));
    if state_before != state_now {
        match state_now.as_deref() {
            Some("merged") => events.push(WatchEvent::Merged),
            Some("closed") => events.push(WatchEvent::Closed),
            Some("open") if state_before.as_deref() == Some("draft") => {
                events.push(WatchEvent::ReadyForReview)
            }
            _ => {}
        }
    }
    if events
        .iter()
        .any(|event| matches!(event, WatchEvent::Merged | WatchEvent::Closed))
    {
        // A merge or a close says it all; its last checks and comments no longer matter.
        return events;
    }
    let (checks_before, checks_now) = (text(before, "checks"), text(now, "checks"));
    if checks_before != checks_now {
        match checks_now.as_deref() {
            Some("failing") => events.push(WatchEvent::ChecksFailing),
            Some("passing") => events.push(WatchEvent::ChecksPassed),
            _ => {}
        }
    }
    let conflicts = |snapshot: &Value| snapshot.get("conflicts").and_then(Value::as_bool);
    if conflicts(now) == Some(true) && conflicts(before) != Some(true) {
        events.push(WatchEvent::Conflicts);
    }
    let (review_before, review_now) = (text(before, "review"), text(now, "review"));
    let mut reviewed = false;
    if review_before != review_now {
        match review_now.as_deref() {
            Some("approved") => {
                events.push(WatchEvent::Approved);
                reviewed = true;
            }
            Some("changesRequested") => {
                events.push(WatchEvent::ChangesRequested);
                reviewed = true;
            }
            _ => {}
        }
    }
    let activity = |snapshot: &Value| snapshot.get("activity").and_then(Value::as_u64);
    if let (Some(before), Some(now)) = (activity(before), activity(now)) {
        if now > before && !reviewed {
            events.push(WatchEvent::NewActivity);
        }
    }
    // Only a read that says where the branch is (a GitLab merge request) can see new commits; a
    // snapshot from before `head` was kept says nothing.
    let (head_before, head_now) = (text(before, "head"), text(now, "head"));
    if head_before.is_some() && head_now.is_some() && head_before != head_now {
        events.push(WatchEvent::NewCommits);
    }
    // Names added to the reviewers or the assignees; a snapshot from before they were kept says
    // nothing, and a reviewer leaving the list (they reviewed) is no news of its own.
    let added = |key: &str| -> Vec<String> {
        let names = |snapshot: &Value| -> Option<Vec<String>> {
            snapshot.get(key)?.as_array().map(|names| {
                names
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
        };
        match (names(before), names(now)) {
            (Some(before), Some(now)) => now
                .into_iter()
                .filter(|name| !before.contains(name))
                .collect(),
            _ => Vec::new(),
        }
    };
    let is_viewer = |name: &str| viewer.is_some_and(|viewer| viewer.eq_ignore_ascii_case(name));
    let reviewers = added("reviewers");
    if let Some(me) = reviewers.iter().find(|name| is_viewer(name)) {
        events.push(WatchEvent::ReviewRequestedFromYou(me.clone()));
    }
    let others: Vec<String> = reviewers
        .into_iter()
        .filter(|name| !is_viewer(name))
        .collect();
    if !others.is_empty() {
        events.push(WatchEvent::ReviewersAdded(others));
    }
    let assignees = added("assignees");
    if let Some(me) = assignees.iter().find(|name| is_viewer(name)) {
        events.push(WatchEvent::AssignedToYou(me.clone()));
    }
    let others: Vec<String> = assignees
        .into_iter()
        .filter(|name| !is_viewer(name))
        .collect();
    if !others.is_empty() {
        events.push(WatchEvent::AssigneesAdded(others));
    }
    events
}

/// The account a PR's provider is signed in as here: `gh`'s login for a GitHub PR, `glab`'s
/// username on the merge request's host.
fn watch_viewer(link: &SessionLinkRef) -> Option<String> {
    match link {
        SessionLinkRef::Gitlab { host, .. } => crate::session_links::gitlab_viewer_username(host),
        _ => github_viewer_login(),
    }
}

/// `gh`'s login: what work mode's feeds already read, else asked once an hour.
fn github_viewer_login() -> Option<String> {
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};
    if let Some(login) = crate::work_mode::cached_github_viewer_login() {
        return Some(login);
    }
    static LOGIN: OnceLock<Mutex<Option<(Option<String>, Instant)>>> = OnceLock::new();
    let cell = LOGIN.get_or_init(Default::default);
    if let Some((login, at)) = cell.lock().ok()?.clone() {
        if at.elapsed() < Duration::from_secs(60 * 60) {
            return login;
        }
    }
    let login = crate::session_git_status::run_gh_command(None, &["api", "user", "--jq", ".login"])
        .map(|output| output.trim().to_string())
        .filter(|login| !login.is_empty());
    if let Ok(mut cell) = cell.lock() {
        *cell = Some((login.clone(), Instant::now()));
    }
    login
}

/// The message the agent gets for one PR's changes.
pub(crate) fn watch_message(
    label: &str,
    info: &WorkPullRequestInfo,
    url: Option<&str>,
    events: &[WatchEvent],
    gitlab: bool,
) -> String {
    let base = info.base_ref.as_deref().unwrap_or("the base branch");
    let mut header = format!("{PULL_REQUEST_WATCH_PREFIX} {label}");
    if let Some(title) = info.title.as_deref() {
        header.push(' ');
        header.push_str(title);
    }
    let changed = events
        .iter()
        .map(|event| event.words(base))
        .collect::<Vec<_>>()
        .join("; ");
    let mut lines = vec![header];
    if let Some(url) = url {
        lines.push(url.to_string());
    }
    lines.push(String::new());
    lines.push(format!("What changed: {changed}."));
    let advice: Vec<String> = events
        .iter()
        .filter_map(|event| event.advice(base, gitlab))
        .fold(Vec::new(), |mut kept, advice| {
            if !kept.contains(&advice) {
                kept.push(advice);
            }
            kept
        });
    if advice.is_empty() {
        lines.push(
            "Nothing to do unless you were waiting for this; carry on or wrap up.".to_string(),
        );
    } else {
        lines.extend(advice);
    }
    lines.join("\n")
}

/// Compares every watched PR with what it was last seen as and sends its session's agent a
/// message for what changed. Blocking (the links pass runs on the blocking pool); the sends run on
/// the server's runtime.
pub(crate) fn run_pull_request_watch(
    state: &Arc<AppState>,
    db: &Connection,
    projects_by_id: &HashMap<String, &Value>,
    sessions: &[Value],
) -> Result<(), DomainStateError> {
    let repository = DomainRepository::new(db, state.metadata.server_id.as_str());
    let mut sends: Vec<(String, String, String)> = Vec::new();
    for session in sessions {
        if stored_session_links(session).watched.is_empty() {
            continue;
        }
        let (Some(project_id), Some(session_id)) = (
            session.get("projectId").and_then(Value::as_str),
            session.get("sessionId").and_then(Value::as_str),
        ) else {
            continue;
        };
        let Some(project) = projects_by_id.get(project_id) else {
            continue;
        };
        // Read again right before writing, so a pin, a removal or a Watch switched meanwhile is
        // kept.
        let current = repository
            .get_session(project_id, session_id)?
            .unwrap_or_else(|| session.clone());
        let mut stored = stored_session_links(&current);
        let cwd = effective_session_git_cwd(&current, Some(project));
        let repo = session_repo(project, &current);
        let agent_session =
            crate::session_chat_follower::session_chat_display_agent_for_session(&current)
                .is_some();
        let mut changed = false;
        for key in stored.watched.clone() {
            let Some(link) = SessionLinkRef::from_key(&key) else {
                continue;
            };
            let Some(info) = pull_request_info(&link, cwd.as_deref()) else {
                continue;
            };
            let now = watch_snapshot(&info);
            let before = stored.watch_seen.get(&key).cloned();
            if before.as_ref() == Some(&now) {
                continue;
            }
            stored.watch_seen.insert(key.clone(), now.clone());
            changed = true;
            let Some(before) = before else {
                // Watch was just switched on: this is where the PR stands, nothing changed yet.
                continue;
            };
            let viewer = watch_viewer(&link);
            let mut events = watch_events(&before, &now, viewer.as_deref());
            // New commits on the branch this session is on are its own pushes.
            if on_branch(cwd.as_deref(), info.head_ref.as_deref()) {
                events.retain(|event| *event != WatchEvent::NewCommits);
            }
            if events.contains(&WatchEvent::NewCommits)
                && pushed_from_here(
                    db,
                    &link,
                    (project_id, session_id),
                    info.head_ref.as_deref(),
                    info.head_sha.as_deref(),
                    projects_by_id,
                    sessions,
                )
            {
                events.retain(|event| *event != WatchEvent::NewCommits);
            }
            leave_out_own_activity(
                &mut events,
                &before,
                &now,
                &info.people,
                viewer.as_deref(),
                || crate::session_links::read_gitlab_merge_request_acts(&link),
            );
            if events.is_empty() {
                continue;
            }
            if agent_session {
                stored
                    .watch_sent
                    .insert(key.clone(), json!(crate::session_links::now_iso()));
                let url = info.url.clone().or_else(|| link.web_url());
                let gitlab = matches!(link, SessionLinkRef::Gitlab { .. });
                sends.push((
                    project_id.to_string(),
                    session_id.to_string(),
                    watch_message(
                        &link.label(repo.as_deref()),
                        &info,
                        url.as_deref(),
                        &events,
                        gitlab,
                    ),
                ));
            }
            if events
                .iter()
                .any(|event| matches!(event, WatchEvent::Merged | WatchEvent::Closed))
            {
                stored.set_watched(&key, false);
            }
        }
        if changed {
            write_session_links(db, project_id, session_id, &stored)?;
            super::schedule_presentation_session_delta(
                state,
                db,
                &repository,
                project_id,
                session_id,
            )?;
        }
    }
    if sends.is_empty() {
        return Ok(());
    }
    let Ok(runtime) = tokio::runtime::Handle::try_current() else {
        return Ok(());
    };
    for (project_id, session_id, text) in sends {
        let state = state.clone();
        runtime.spawn(async move {
            if let Err(error) = crate::carry_on_compaction::send_like_coordinator(
                &state,
                &project_id,
                &session_id,
                &text,
            )
            .await
            {
                super::session_links_sync::log_session_links_refresh_failure(
                    &state,
                    &format!("PR watch could not message {project_id}/{session_id}: {error}"),
                );
            }
        });
    }
    Ok(())
}

/// Whether the session's checkout is on the PR's own branch.
fn on_branch(cwd: Option<&str>, head_ref: Option<&str>) -> bool {
    let (Some(cwd), Some(head_ref)) = (cwd, head_ref) else {
        return false;
    };
    crate::session_git_status::cached_session_git_status(cwd)
        .and_then(|git| git.branch)
        .is_some_and(|branch| branch == head_ref)
}

/// What a PR is seen as right now, for `/api/watchSessionLink` to record when Watch is switched
/// on, so the next pass compares against that and not against nothing.
pub(crate) fn current_watch_snapshot(
    project: &Value,
    session: &Value,
    link: &SessionLinkRef,
) -> Option<Value> {
    let cwd = effective_session_git_cwd(session, Some(project));
    pull_request_info(link, cwd.as_deref()).map(|info| watch_snapshot(&info))
}

/// Where each PR linked in a project with a PR-change automation stood at the last pass, keyed by
/// project and link (automations/events.rs: memory only, so a restart's first pass only records).
fn automation_seen() -> &'static std::sync::Mutex<HashMap<(String, String), Value>> {
    static SEEN: std::sync::OnceLock<std::sync::Mutex<HashMap<(String, String), Value>>> =
        std::sync::OnceLock::new();
    SEEN.get_or_init(Default::default)
}

/// Tells automations with a `pullRequestChanged` trigger what changed on the PRs and merge
/// requests linked to their project's open sessions, watched or not, on what this pass just read.
pub(crate) fn observe_pull_requests_for_automations(
    projects_by_id: &HashMap<String, &Value>,
    sessions: &[Value],
) {
    let mut seen_now: HashMap<(String, String), (Value, String, String)> = HashMap::new();
    for session in sessions {
        let Some(project_id) = session.get("projectId").and_then(Value::as_str) else {
            continue;
        };
        if !crate::automations::listens_for_pull_requests(project_id) {
            continue;
        }
        let Some(project) = projects_by_id.get(project_id) else {
            continue;
        };
        let cwd = effective_session_git_cwd(session, Some(project));
        let repo = session_repo(project, session);
        for entry in session_link_entries(project, session) {
            if entry.link.kind() != SessionLinkKind::PullRequest {
                continue;
            }
            let key = (project_id.to_string(), entry.link.key());
            if seen_now.contains_key(&key) {
                continue;
            }
            let Some(info) = pull_request_info(&entry.link, cwd.as_deref()) else {
                continue;
            };
            let base = info.base_ref.as_deref().unwrap_or("the base branch");
            let mut label = entry.link.label(repo.as_deref());
            if let Some(title) = info.title.as_deref() {
                label = format!("{label} \"{title}\"");
            }
            if let Some(url) = info.url.clone().or_else(|| entry.link.web_url()) {
                label = format!("{label} ({url})");
            }
            seen_now.insert(key, (watch_snapshot(&info), label, base.to_string()));
        }
    }
    let Ok(mut seen) = automation_seen().lock() else {
        return;
    };
    for (key, (now, label, base)) in &seen_now {
        let before = seen.insert(key.clone(), now.clone());
        let Some(before) = before.filter(|before| before != now) else {
            continue;
        };
        let events = watch_events(&before, now, None);
        if events.is_empty() {
            continue;
        }
        let what = events
            .iter()
            .map(|event| event.words(base))
            .collect::<Vec<_>>()
            .join(", ");
        crate::automations::observe_pull_request_change(&key.0, format!("PR {label}: {what}."));
    }
    // Forget PRs no longer linked in a listening project, so the map stays small.
    seen.retain(|key, _| seen_now.contains_key(key));
}
