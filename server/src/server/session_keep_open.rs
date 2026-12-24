//! Whether a finished session may close by itself: a subworker whose worker is done
//! (subworker_runtime.rs), or a coordinator's worker two hours after it finished
//! (finished_worker_runtime.rs). Every check must positively say yes: anything that cannot be read
//! keeps the session open.
//!
//! CDXC:SubworkerSessions 2026-12-24 DECISION:
//! The self-closing "must never close a chat that is working, waiting for the user, pinned, holding
//! unmerged or uncommitted work, or whose state it can't read. When unsure, keep it open." So a
//! failed read is never taken for "closed", "done" or "nothing there", and all of it is read again
//! right before the close. Closing removes no files: a session kept open only stays folded.

use super::*;

use std::path::Path;

use crate::coordinators::{SessionKey, ThreadState};
use crate::session_chat::SessionChatTurnLifecycleState;
use crate::session_chat_queue_runtime::SessionChatTranscriptGate;
use crate::session_git_status::{run_gh_command, run_git_probe_command_with_status};
use crate::session_links::{SessionLinkKind, SessionLinkRef, SessionLinkSource};

const HOLDS_WORK: &str = "it holds changes that are not merged, or git can't say";

/// The reason a subworker must stay open, or `None` when it may close. `shared_folder` is its
/// opener's folder when that is on this computer: work there is the opener's to finish.
pub(super) fn subworker_keep_open_reason(
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    key: &SessionKey,
    shared_folder: Option<&str>,
) -> Option<&'static str> {
    // Another computer asks by session, without knowing what it became here since.
    if !matches!(
        crate::coordinators::read_thread(db, &key.0, &key.1),
        Ok(None)
    ) || leads_others(db, key)
    {
        return Some("it has a place of its own now");
    }
    match session_to_close(db, repository, key) {
        Err(reason) => Some(reason),
        Ok(session) => holds_work(repository, &session, shared_folder, false),
    }
}

/// Why a finished worker must stay open.
pub(super) enum KeepsWorker {
    /// Something that passes, or that the user did.
    State(&'static str),
    /// Work that is not merged, in words for its coordinator, who can do something about it.
    Work(String),
}

impl From<&'static str> for KeepsWorker {
    fn from(reason: &'static str) -> Self {
        Self::State(reason)
    }
}

/// The reason a coordinator's finished worker must stay open, or `None` when it may close. Work in
/// the project's own folder, which every session there shares, counts when this worker did it; its own
/// folder, the worktrees and branches it made and the pull requests it opened always do.
pub(super) fn worker_keep_open_reason(
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    key: &SessionKey,
) -> Option<KeepsWorker> {
    if leads_others(db, key) {
        return Some("it has a place of its own now".into());
    }
    // Its subworkers close by themselves once it is done; one that still works keeps it.
    match crate::agents::subworker_links::read_subworkers_of(db, key) {
        Ok(links)
            if !links.iter().any(|link| {
                link.closed_at.is_none() && matches!(link.state.as_str(), "working" | "waiting")
            }) => {}
        Ok(_) => return Some("a subworker of it still works".into()),
        Err(_) => return Some("its subworkers can't be read".into()),
    }
    let session = match session_to_close(db, repository, key) {
        Err(reason) => return Some(reason.into()),
        Ok(session) => session,
    };
    if crate::gbots::chat_of(&session).is_some() {
        return Some("it is a GBot's chat".into());
    }
    if asks_something(&session) {
        return Some("it waits for the user".into());
    }
    match crate::coordinators::read_thread(db, &key.0, &key.1) {
        // Its coordinator is on another computer, and started it there.
        Ok(None) => {}
        Ok(Some(thread))
            if crate::coordinators::started_by_coordinator(&session, &thread.coordinator_key()) => {
        }
        Ok(Some(_)) => return Some("it is a chat of the user's own".into()),
        Err(_) => return Some("its record can't be read".into()),
    }
    let Ok(Some(project)) = repository.get_project(&key.0) else {
        return Some("its project can't be read".into());
    };
    // Its coordinator's "N merged worktrees" line needs the session for its answer and its Undo.
    if crate::work_mode::presentation_session_work(&project, &session)
        .is_some_and(|work| work["offerCleanup"] == json!(true))
    {
        return Some("its merged worktree waits for Clean up or Keep".into());
    }
    if crate::work_mode::presentation_auto_cleaned(&session, chrono::Utc::now().timestamp_millis())
        .is_some()
    {
        return Some("the clean-up of its worktree can still be undone".into());
    }
    let shared = project["path"]
        .as_str()
        .filter(|_| project.get("worktree").is_none_or(Value::is_null));
    holds_work(repository, &session, shared, true)
        .map(|_| "its own folder has changes that are not merged or not committed".to_string())
        .or_else(|| super::session_made::left_work(&session, shared, main_checkout(&project)))
        .or_else(|| {
            open_pull_request(&project, &session)
                .map(|key| super::session_made::open_pull_request(&key))
        })
        .map(KeepsWorker::Work)
}

/// The project's checkout, or for a worktree the one it was made from, which outlives it.
fn main_checkout(project: &Value) -> Option<&str> {
    match project.get("worktree") {
        None | Some(Value::Null) => project["path"].as_str(),
        Some(worktree) => worktree["parentProjectPath"].as_str(),
    }
    .filter(|path| !path.trim().is_empty())
}

/// A question, page or to-do of its own is open. Its row stops counting them once the session sleeps,
/// and leaves out what was snoozed or marked read, so the record itself is asked.
fn asks_something(session: &Value) -> bool {
    crate::session_chat_async_questions::pending_question_count(session) > 0
        || !crate::session_chat_open_questions::open_question_ids(session).is_empty()
        || !crate::session_needs_you::NeedsYouRecord::of(session)
            .open
            .is_empty()
}

/// A coordinator or a lead's session (or unreadable as one).
fn leads_others(db: &rusqlite::Connection, key: &SessionKey) -> bool {
    !matches!(
        crate::coordinators::read_coordinator(db, &key.0, &key.1),
        Ok(None)
    ) || !matches!(
        crate::agents::lead_links::read_lead_link(db, &key.0, &key.1),
        Ok(None)
    )
}

/// The session, once everything but its folders says it may close.
fn session_to_close(
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    key: &SessionKey,
) -> Result<Value, &'static str> {
    let Ok(Some(session)) = repository.get_session(&key.0, &key.1) else {
        return Err("its record can't be read");
    };
    let now = crate::presentation::now_iso();
    if !matches!(
        crate::agents::subworker_links::subworker_state(&session, &now),
        ThreadState::Finished | ThreadState::Sleeping
    ) {
        return Err("it works or waits");
    }
    let keeps = unreadable_state(&session)
        .or_else(|| {
            crate::session_keep_awake::is_held_awake(&key.0, &key.1)
                .then_some("someone has it open")
        })
        .or_else(|| {
            match crate::presentation::build_presentation_session_delta(
                db, repository, &key.0, &key.1,
            ) {
                Ok(delta) => delta
                    .get("session")
                    .map_or(Some("its row can't be read"), kept_by_row),
                Err(_) => Some("its row can't be read"),
            }
        })
        .or_else(|| {
            (crate::empty_session_cleanup::holds_chat_text(db, &key.0, &key.1)
                || crate::session_chat_queue::session_has_pending_session_chat_queue(
                    db, &key.0, &key.1,
                )
                || queued_prompts(db, key) != Some(0))
            .then_some("a message is waiting in it")
        })
        .or_else(|| open_turn(&session));
    match keeps {
        Some(reason) => Err(reason),
        None => Ok(session),
    }
}

/// Its terminal and its agent's activity are both known, and the agent has worked and stopped.
fn unreadable_state(session: &Value) -> Option<&'static str> {
    if !matches!(
        crate::presentation::provider_session_state(session).as_str(),
        "exists" | "missing"
    ) {
        return Some("its terminal can't be read");
    }
    let activity = session.pointer("/runtimeSettings/agentActivity");
    if activity.and_then(|activity| activity["hasSeenWorking"].as_bool()) != Some(true) {
        return Some("it was never seen working");
    }
    // Hooks may be hours behind on a session whose terminal went away in the middle of a turn.
    match activity.and_then(|activity| activity["activity"].as_str()) {
        Some("idle" | "attention") => None,
        Some("working") => Some("it stopped in the middle of its work"),
        _ => Some("its activity can't be read"),
    }
}

/// What the user put on the chat, or what it still waits for.
fn kept_by_row(row: &Value) -> Option<&'static str> {
    let flag = |key: &str| row.get(key).and_then(Value::as_bool) == Some(true);
    let count = |key: &str| row.get(key).and_then(Value::as_u64).unwrap_or(0) > 0;
    let set = |key: &str| row.get(key).is_some_and(|value| !value.is_null());
    if flag("isPinned") || flag("isFavorite") || flag("isParked") || set("sessionNote") {
        return Some("the user kept it");
    }
    if flag("awaitingApproval")
        || flag("awaitingAnswer")
        || count("pendingQuestionCount")
        || set("blockedSince")
    {
        return Some("it waits for the user");
    }
    if set("backgroundWorkDetectedAt") {
        return Some("a background job runs in it");
    }
    if flag("hasComposerDraft")
        || count("queuedPromptCount")
        || count("queuedPromptFailedCount")
        || count("stashedPromptCount")
        || set("delayedSendDeadlineAt")
        || set("delayedSendRemainingMs")
        || flag("sendWhenAllProjectSessionsStopActive")
        || flag("sendWhenAgentStopsActive")
        || set("sendWhenSpecificAgentFinishes")
    {
        return Some("a message is waiting in it");
    }
    None
}

fn queued_prompts(db: &rusqlite::Connection, key: &SessionKey) -> Option<i64> {
    db.query_row(
        "SELECT COUNT(*) FROM session_chat_queued_prompts WHERE projectId = ?1 AND sessionId = ?2",
        [&key.0, &key.1],
        |row| row.get(0),
    )
    .ok()
}

/// Hooks miss turns (coordinators/live.rs), so the transcript has to say the last one ended.
fn open_turn(session: &Value) -> Option<&'static str> {
    let mut gate = SessionChatTranscriptGate::default();
    let Some(tail) = gate.tail(session, 24) else {
        return Some("its transcript can't be read");
    };
    if tail.messages.is_empty() {
        return Some("its transcript can't be read");
    }
    tail.lifecycle
        .as_ref()
        .is_some_and(|lifecycle| lifecycle.state == SessionChatTurnLifecycleState::Working)
        .then_some("its last turn has not ended")
}

fn holds_work(
    repository: &DomainRepository<'_>,
    session: &Value,
    shared_folder: Option<&str>,
    by_pull_request: bool,
) -> Option<&'static str> {
    const HOLDS: Option<&str> = Some(HOLDS_WORK);
    // Without its worktree, only the checkout it came from knows the branches it was on.
    let branches_merged = |marker: &str| {
        let last = session
            .pointer("/runtimeSettings/lastTurnBranch/branch")
            .and_then(Value::as_str);
        repository
            .get_project(session["projectId"].as_str().unwrap_or_default())
            .ok()
            .flatten()
            .and_then(|project| main_checkout(&project).map(str::to_string))
            .is_some_and(|main| {
                [Some(marker), last]
                    .into_iter()
                    .flatten()
                    .all(|branch| branch_is_merged(&main, branch, true))
            })
    };
    let own = crate::worktree_sessions::read_worktree_session_marker(session);
    if let Some(marker) = own.as_ref() {
        let folder = Path::new(&marker.path);
        let merged = match std::fs::metadata(folder) {
            Ok(_) => folder_is_merged(&marker.path, by_pull_request),
            Err(error) if by_pull_request && error.kind() == std::io::ErrorKind::NotFound => {
                branches_merged(&marker.branch)
            }
            // Removed after its work landed; its branch may still hold commits.
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                folder.parent().is_some_and(Path::is_dir)
                    && repository
                        .get_project(session["projectId"].as_str().unwrap_or_default())
                        .ok()
                        .flatten()
                        .and_then(|project| project["path"].as_str().map(str::to_string))
                        .is_some_and(|project| {
                            branch_is_merged(&project, &marker.branch, by_pull_request)
                        })
            }
            Err(_) => false,
        };
        return if merged { None } else { HOLDS };
    }
    let Some(folder) = session["cwd"]
        .as_str()
        .filter(|folder| !folder.trim().is_empty())
    else {
        return HOLDS;
    };
    match std::fs::metadata(folder) {
        Ok(folder) if folder.is_dir() => {}
        // Removed after its work landed; the branch its last turn was on may still hold commits.
        Err(error)
            if by_pull_request
                && error.kind() == std::io::ErrorKind::NotFound
                && shared_folder.is_some_and(|shared| {
                    session
                        .pointer("/runtimeSettings/lastTurnBranch/branch")
                        .and_then(Value::as_str)
                        .is_some_and(|branch| branch_is_merged(shared, branch, true))
                }) =>
        {
            return None;
        }
        _ => return HOLDS,
    }
    let root = match git_root(folder) {
        Ok(Some(root)) => root,
        Ok(None) => return None,
        Err(_) => return HOLDS,
    };
    let shared = shared_folder.and_then(|folder| git_root(folder).ok().flatten());
    if shared.as_ref() == Some(&root) || folder_is_merged(folder, by_pull_request) {
        None
    } else {
        HOLDS
    }
}

/// The folder at or above `folder` that git works in.
pub(super) fn git_root(folder: impl AsRef<Path>) -> std::io::Result<Option<std::path::PathBuf>> {
    for folder in std::fs::canonicalize(folder.as_ref())?.ancestors() {
        if folder.join(".git").try_exists()? {
            return Ok(Some(folder.to_path_buf()));
        }
    }
    Ok(None)
}

/// Nothing uncommitted, and every commit is merged.
pub(super) fn folder_is_merged(folder: &str, by_pull_request: bool) -> bool {
    run_git_probe_command_with_status(folder, &["status", "--porcelain", "--untracked-files=all"])
        .is_some_and(|(code, output)| code == 0 && output.trim().is_empty())
        && is_merged(folder, "HEAD", by_pull_request)
}

/// On the remote's default branch or, with `by_pull_request`, in a pull request that merged (a squash
/// or a rebase leaves the branch's own commits off the default branch, and the copy of it here may be
/// behind).
pub(super) fn is_merged(folder: &str, commit: &str, by_pull_request: bool) -> bool {
    let on_default_branch = run_git_probe_command_with_status(
        folder,
        &[
            "merge-base",
            "--is-ancestor",
            commit,
            "refs/remotes/origin/HEAD",
        ],
    )
    .is_some_and(|(code, _)| code == 0);
    if on_default_branch || !by_pull_request {
        return on_default_branch;
    }
    run_git_probe_command_with_status(folder, &["rev-parse", "--verify", commit])
        .filter(|(code, _)| *code == 0)
        .and_then(|(_, sha)| {
            run_gh_command(
                Some(folder),
                &[
                    "api",
                    &format!("repos/{{owner}}/{{repo}}/commits/{}/pulls", sha.trim()),
                    "--jq",
                    ".[] | select(.merged_at != null) | .number",
                ],
            )
        })
        .is_some_and(|merged| !merged.trim().is_empty())
}

/// The branch is gone, or all of it is merged.
pub(super) fn branch_is_merged(project: &str, branch: &str, by_pull_request: bool) -> bool {
    let branch = format!("refs/heads/{branch}");
    match run_git_probe_command_with_status(project, &["show-ref", "--verify", "--quiet", &branch])
    {
        Some((1, _)) => true,
        Some((0, _)) => is_merged(project, &branch, by_pull_request),
        _ => false,
    }
}

/// The pull request the session opened, or its branch's own, that is still open (or can't be read).
fn open_pull_request(project: &Value, session: &Value) -> Option<String> {
    crate::session_links::session_link_entries(project, session)
        .iter()
        .filter(|entry| {
            matches!(
                entry.source,
                SessionLinkSource::AgentOpened | SessionLinkSource::Branch
            ) && entry.link.kind() == SessionLinkKind::PullRequest
        })
        .map(|entry| entry.link.key())
        .find(|key| !link_is_finished(session, key))
}

/// Whether a pull request or issue is merged or closed, by what was last read about it, else by
/// asking GitHub. One that can't be read is not.
pub(super) fn link_is_finished(session: &Value, key: &str) -> bool {
    let read = &crate::session_links::stored_session_links(session).read;
    // A bare `#12` is not known to be an issue or a pull request.
    let keys = [key.to_string(), key.replacen("issue:", "pr:", 1)];
    if keys.iter().any(|key| {
        read.get(key)
            .is_some_and(|read| read["finished"] == json!(true))
    }) {
        return true;
    }
    let Some(SessionLinkRef::Github { repo, number, .. }) = SessionLinkRef::from_key(key) else {
        return false;
    };
    run_gh_command(
        None,
        &[
            "api",
            &format!("repos/{repo}/issues/{number}"),
            "--jq",
            ".state",
        ],
    )
    .is_some_and(|state| state.trim() == "closed")
}

/// Whether nothing began in the session since it was looked at: the quick checks once more, right
/// before the close.
pub(super) fn is_still_quiet(
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    key: &SessionKey,
) -> bool {
    session_to_close(db, repository, key).is_ok_and(|session| !asks_something(&session))
}

/// Closes a session as its own Close does. Whether it closed.
pub(super) fn close_by_itself(
    state: &AppState,
    key: &SessionKey,
    reason: &str,
    closed_by_ref: &str,
) -> bool {
    let mut params = Map::new();
    for (name, value) in [
        ("action", "close"),
        ("projectId", key.0.as_str()),
        ("sessionId", key.1.as_str()),
        ("reason", reason),
        ("closeSource", &format!("server.{reason}")),
        ("closedByRef", closed_by_ref),
    ] {
        params.insert(name.to_string(), json!(value));
    }
    dispatch_zmx_lifecycle_http_blocking(
        state,
        "/api/transitionSession".to_string(),
        Uuid::new_v4().to_string(),
        params,
    )
    .response
    .status()
    .is_success()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git(folder: &Path, args: &[&str]) {
        let done = std::process::Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(args)
            .current_dir(folder)
            .output()
            .unwrap();
        assert!(done.status.success(), "{args:?}: {done:?}");
    }

    /// A checkout whose one commit is on `origin/main`.
    fn checkout(root: &Path) -> PathBuf {
        let (origin, folder) = (root.join("origin"), root.join("app"));
        std::fs::create_dir_all(&origin).unwrap();
        git(&origin, &["init", "-q", "-b", "main"]);
        std::fs::write(origin.join("a.txt"), "a").unwrap();
        git(&origin, &["add", "."]);
        git(&origin, &["commit", "-qm", "one"]);
        git(root, &["clone", "-q", "origin", "app"]);
        folder
    }

    #[test]
    fn a_folder_with_uncommitted_or_unmerged_work_is_not_merged() {
        let root = tempfile::tempdir().unwrap();
        let folder = checkout(root.path());
        let path = folder.to_str().unwrap();
        assert!(folder_is_merged(path, false));
        std::fs::write(folder.join("new.txt"), "n").unwrap();
        assert!(!folder_is_merged(path, false));
        git(&folder, &["checkout", "-qb", "work"]);
        git(&folder, &["add", "."]);
        git(&folder, &["commit", "-qm", "two"]);
        assert!(!folder_is_merged(path, false));
        assert!(!branch_is_merged(path, "work", false));
        git(&folder, &["checkout", "-q", "main"]);
        assert!(folder_is_merged(path, false));
        assert!(branch_is_merged(path, "main", false));
        assert!(branch_is_merged(path, "never-made", false));
    }
}
