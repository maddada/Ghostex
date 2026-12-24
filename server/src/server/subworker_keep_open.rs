//! Whether a finished subworker may close by itself. Every check must positively say yes: anything
//! that cannot be read keeps the subworker open.
//!
//! CDXC:SubworkerSessions 2026-12-24 DECISION:
//! The self-closing "must never close a chat that is working, waiting for the user, pinned, holding
//! unmerged or uncommitted work, or whose state it can't read. When unsure, keep it open." So a
//! failed read is never taken for "closed", "done" or "nothing there", and all of it is read again
//! right before the close. Closing removes no files: a subworker kept open only stays folded.
//! SEE-ALSO: server/src/server/subworker_runtime.rs (who asks, and when the worker counts as done).

use super::*;

use std::path::Path;

use crate::coordinators::{SessionKey, ThreadState};
use crate::session_chat::SessionChatTurnLifecycleState;
use crate::session_chat_queue_runtime::SessionChatTranscriptGate;
use crate::session_git_status::run_git_probe_command_with_status;

/// The reason the subworker must stay open, or `None` when it may close. `shared_folder` is its
/// opener's folder when that is on this computer: work there is the opener's to finish.
pub(super) fn keep_open_reason(
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    key: &SessionKey,
    shared_folder: Option<&str>,
) -> Option<&'static str> {
    let Ok(Some(session)) = repository.get_session(&key.0, &key.1) else {
        return Some("its record can't be read");
    };
    // Another computer asks by session, without knowing what it became here since.
    if !matches!(
        crate::coordinators::read_thread(db, &key.0, &key.1),
        Ok(None)
    ) || !matches!(
        crate::coordinators::read_coordinator(db, &key.0, &key.1),
        Ok(None)
    ) || !matches!(
        crate::agents::lead_links::read_lead_link(db, &key.0, &key.1),
        Ok(None)
    ) {
        return Some("it has a place of its own now");
    }
    let now = crate::presentation::now_iso();
    if !matches!(
        crate::agents::subworker_links::subworker_state(&session, &now),
        ThreadState::Finished | ThreadState::Sleeping
    ) {
        return Some("it works or waits");
    }
    unreadable_state(&session)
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
        .or_else(|| open_turn(&session))
        .or_else(|| holds_work(repository, &session, shared_folder))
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
) -> Option<&'static str> {
    const HOLDS: Option<&str> = Some("it holds changes that are not merged, or git can't say");
    let own = crate::worktree_sessions::read_worktree_session_marker(session);
    if let Some(marker) = own.as_ref() {
        let folder = Path::new(&marker.path);
        let merged = match std::fs::metadata(folder) {
            Ok(_) => folder_is_merged(&marker.path),
            // Removed after its work landed; its branch may still hold commits.
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                folder.parent().is_some_and(Path::is_dir)
                    && repository
                        .get_project(session["projectId"].as_str().unwrap_or_default())
                        .ok()
                        .flatten()
                        .and_then(|project| project["path"].as_str().map(str::to_string))
                        .is_some_and(|project| branch_is_merged(&project, &marker.branch))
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
    if !Path::new(folder).is_dir() {
        return HOLDS;
    }
    let root = match git_root(folder) {
        Ok(Some(root)) => root,
        Ok(None) => return None,
        Err(_) => return HOLDS,
    };
    let shared = shared_folder.and_then(|folder| git_root(folder).ok().flatten());
    if shared.as_ref() == Some(&root) || folder_is_merged(folder) {
        None
    } else {
        HOLDS
    }
}

/// The folder at or above `folder` that git works in.
fn git_root(folder: &str) -> std::io::Result<Option<std::path::PathBuf>> {
    for folder in std::fs::canonicalize(folder)?.ancestors() {
        if folder.join(".git").try_exists()? {
            return Ok(Some(folder.to_path_buf()));
        }
    }
    Ok(None)
}

/// Nothing uncommitted, and every commit is on the remote's default branch.
fn folder_is_merged(folder: &str) -> bool {
    run_git_probe_command_with_status(folder, &["status", "--porcelain", "--untracked-files=all"])
        .is_some_and(|(code, output)| code == 0 && output.trim().is_empty())
        && is_on_default_branch(folder, "HEAD")
}

fn is_on_default_branch(folder: &str, commit: &str) -> bool {
    run_git_probe_command_with_status(
        folder,
        &[
            "merge-base",
            "--is-ancestor",
            commit,
            "refs/remotes/origin/HEAD",
        ],
    )
    .is_some_and(|(code, _)| code == 0)
}

/// The branch is gone, or all of it is on the default branch.
fn branch_is_merged(project: &str, branch: &str) -> bool {
    let branch = format!("refs/heads/{branch}");
    match run_git_probe_command_with_status(project, &["show-ref", "--verify", "--quiet", &branch])
    {
        Some((1, _)) => true,
        Some((0, _)) => is_on_default_branch(project, &branch),
        _ => false,
    }
}
