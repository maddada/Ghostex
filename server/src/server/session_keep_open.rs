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

use std::io::BufRead;
use std::path::{Path, PathBuf};

use crate::coordinators::{SessionKey, ThreadState};
use crate::session_chat::SessionChatTurnLifecycleState;
use crate::session_chat_queue_runtime::SessionChatTranscriptGate;
use crate::session_git_status::{run_gh_command, run_git_probe_command_with_status};
use crate::session_links::{SessionLinkKind, SessionLinkRef, SessionLinkSource};

/// The one reason its coordinator can do something about.
pub(super) const HOLDS_WORK: &str = "it holds changes that are not merged, or git can't say";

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

/// The reason a coordinator's finished worker must stay open, or `None` when it may close. Work in
/// the project's own folder, which every session there shares, does not count; its own folder, the
/// worktrees it made and the pull requests it opened do.
pub(super) fn worker_keep_open_reason(
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    key: &SessionKey,
) -> Option<&'static str> {
    if leads_others(db, key) {
        return Some("it has a place of its own now");
    }
    // Its subworkers close by themselves once it is done; one that still works keeps it.
    if crate::agents::subworker_links::list_subworker_links(db)
        .iter()
        .any(|link| {
            link.opener_key() == *key
                && link.closed_at.is_none()
                && matches!(link.state.as_str(), "working" | "waiting")
        })
    {
        return Some("a subworker of it still works");
    }
    let session = match session_to_close(db, repository, key) {
        Err(reason) => return Some(reason),
        Ok(session) => session,
    };
    if crate::coordinators::thread_owes_work(&key.0, &key.1) {
        return Some("it works or waits");
    }
    let Ok(Some(project)) = repository.get_project(&key.0) else {
        return Some("its project can't be read");
    };
    let shared = project["path"]
        .as_str()
        .filter(|_| project.get("worktree").is_none_or(Value::is_null));
    holds_work(repository, &session, shared, true).or_else(|| {
        let made = Made::by(&session, shared);
        (made.unmerged_files
            || made
                .worktrees
                .iter()
                .any(|folder| !folder_is_merged(folder, true))
            || has_open_pull_request(&project, &session))
        .then_some(HOLDS_WORK)
    })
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
    if crate::gbots::session::chat_of(&session).is_some() {
        return Err("it is a GBot's chat");
    }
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
    let own = crate::worktree_sessions::read_worktree_session_marker(session);
    if let Some(marker) = own.as_ref() {
        let folder = Path::new(&marker.path);
        let merged = match std::fs::metadata(folder) {
            Ok(_) => folder_is_merged(&marker.path, by_pull_request),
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
fn git_root(folder: &str) -> std::io::Result<Option<std::path::PathBuf>> {
    for folder in std::fs::canonicalize(folder)?.ancestors() {
        if folder.join(".git").try_exists()? {
            return Ok(Some(folder.to_path_buf()));
        }
    }
    Ok(None)
}

/// Nothing uncommitted, and every commit is merged.
fn folder_is_merged(folder: &str, by_pull_request: bool) -> bool {
    run_git_probe_command_with_status(folder, &["status", "--porcelain", "--untracked-files=all"])
        .is_some_and(|(code, output)| code == 0 && output.trim().is_empty())
        && is_merged(folder, "HEAD", by_pull_request)
}

/// On the remote's default branch or, with `by_pull_request`, in a pull request that merged (a squash
/// or a rebase leaves the branch's own commits off the default branch, and the copy of it here may be
/// behind).
fn is_merged(folder: &str, commit: &str, by_pull_request: bool) -> bool {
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
fn branch_is_merged(project: &str, branch: &str, by_pull_request: bool) -> bool {
    let branch = format!("refs/heads/{branch}");
    match run_git_probe_command_with_status(project, &["show-ref", "--verify", "--quiet", &branch])
    {
        Some((1, _)) => true,
        Some((0, _)) => is_merged(project, &branch, by_pull_request),
        _ => false,
    }
}

/// What the session's own commands and edits left behind, which Ghostex does not record: it knows
/// the folder a session runs in, not the worktrees its agent makes or the files it changes.
#[derive(Default)]
struct Made {
    /// Worktrees, clones and copies of a checkout it made that are still there.
    worktrees: Vec<String>,
    /// It changed a file that is uncommitted in the folder it shares with other sessions, or that
    /// can't be told.
    unmerged_files: bool,
}

impl Made {
    fn by(session: &Value, shared: Option<&str>) -> Self {
        let mut made = Self::default();
        let Some(uncommitted) = shared.map_or(Some(Vec::new()), uncommitted_files) else {
            made.unmerged_files = true;
            return made;
        };
        let Some(file) = crate::session_chat::resolve_session_chat_transcript_agent(
            crate::session_chat_follower::session_chat_agent_for_session(session).as_deref(),
        )
        .and_then(|agent| {
            crate::session_chat::resolve_session_chat_transcript_path(
                agent,
                crate::presentation::read_runtime_text(session, "agentSessionId").as_deref(),
                crate::presentation::read_runtime_text(session, "agentSessionPath").as_deref(),
            )
        })
        // One file per session; a database holds everyone's.
        .filter(|path| {
            path.extension()
                .is_some_and(|kind| kind == "jsonl" || kind == "json")
        })
        .and_then(|path| std::fs::File::open(path).ok()) else {
            // What it did can't be read, so any uncommitted file may be its own.
            made.unmerged_files = !uncommitted.is_empty();
            return made;
        };
        let from: Vec<PathBuf> = [session["cwd"].as_str(), shared]
            .into_iter()
            .flatten()
            .map(PathBuf::from)
            .collect();
        let mut reader = std::io::BufReader::with_capacity(256 * 1024, file);
        let mut line = Vec::new();
        loop {
            match reader.read_until(b'\n', &mut line) {
                Ok(0) => break,
                Ok(_) => {}
                Err(_) => {
                    made.unmerged_files = true;
                    break;
                }
            }
            let text = String::from_utf8_lossy(&line);
            for folder in made_checkouts(&text, &from) {
                if !made.worktrees.contains(&folder) {
                    made.worktrees.push(folder);
                }
            }
            made.unmerged_files = made.unmerged_files || edits_one_of(&text, &uncommitted);
            line.clear();
        }
        made
    }
}

/// The files `git status` lists in `folder`: none outside git, `None` when git can't say.
fn uncommitted_files(folder: &str) -> Option<Vec<String>> {
    if git_root(folder).ok()?.is_none() {
        return Some(Vec::new());
    }
    run_git_probe_command_with_status(folder, &["status", "--porcelain", "--untracked-files=all"])
        .filter(|(code, _)| *code == 0)
        .map(|(_, output)| {
            output
                .lines()
                .filter_map(|line| line.get(3..))
                .map(|file| file.rsplit(" -> ").next().unwrap_or(file))
                .map(|file| file.trim_matches('"').to_string())
                .filter(|file| !file.is_empty())
                .collect()
        })
}

/// Whether a transcript line is an edit of one of `files`, or a command that writes files and names
/// one.
fn edits_one_of(line: &str, files: &[String]) -> bool {
    const EDITS: &[&str] = &[
        "\"Edit\"",
        "\"Write\"",
        "\"MultiEdit\"",
        "\"NotebookEdit\"",
        "apply_patch",
        "*** Update File",
        "*** Add File",
        "sed -i",
        "perl -",
        "cat >",
        "tee ",
        "'w'",
        "write_text",
        "writeFileSync",
        "git mv",
    ];
    !files.is_empty()
        && EDITS.iter().any(|edit| line.contains(edit))
        && files.iter().any(|file| {
            ["/", " ", "'", "\""]
                .iter()
                .any(|before| line.contains(&format!("{before}{file}")))
        })
}

/// The existing checkouts the commands in one transcript line made: a worktree, a clone, or a copy of
/// a folder. Never one of `from`, where the session itself runs.
fn made_checkouts(line: &str, from: &[PathBuf]) -> Vec<String> {
    ["worktree add", "git clone", "cp -", "rsync -"]
        .iter()
        .flat_map(move |command| line.match_indices(command))
        .flat_map(move |(at, command)| {
            let rest = &line[at + command.len()..];
            let end = ["&&", ";", "|", "\\n"]
                .iter()
                .filter_map(|stop| rest.find(stop))
                .min()
                .unwrap_or(rest.len());
            rest[..end].split_whitespace().filter_map(move |word| {
                let word = word.trim_matches(|c| matches!(c, '"' | '\'' | '\\' | ',' | '}'));
                let home = word
                    .strip_prefix("~/")
                    .or_else(|| word.strip_prefix("$HOME/"))
                    .and_then(|rest| Some(PathBuf::from(std::env::var_os("HOME")?).join(rest)));
                let folders: Vec<PathBuf> = match home {
                    Some(folder) => vec![folder],
                    None if word.contains('/') => {
                        from.iter().map(|folder| folder.join(word)).collect()
                    }
                    None => Vec::new(),
                };
                folders
                    .into_iter()
                    .filter_map(|folder| std::fs::canonicalize(folder).ok())
                    .find(|folder| {
                        folder.join(".git").exists()
                            && !from.iter().any(|own| {
                                std::fs::canonicalize(own).is_ok_and(|own| own == *folder)
                            })
                    })
                    .map(|folder| folder.to_string_lossy().into_owned())
            })
        })
        .collect()
}

/// Whether a pull request the session opened, or its branch's own, is still open (or can't be read).
fn has_open_pull_request(project: &Value, session: &Value) -> bool {
    crate::session_links::session_link_entries(project, session)
        .iter()
        .filter(|entry| {
            matches!(
                entry.source,
                SessionLinkSource::AgentOpened | SessionLinkSource::Branch
            ) && entry.link.kind() == SessionLinkKind::PullRequest
        })
        .any(|entry| !link_is_finished(session, &entry.link.key()))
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
    session_to_close(db, repository, key).is_ok()
        && !crate::coordinators::thread_owes_work(&key.0, &key.1)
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
        assert_eq!(uncommitted_files(path).unwrap(), ["new.txt"]);
        assert_eq!(uncommitted_files("/nowhere/at/all"), None);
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

    #[test]
    fn checkouts_an_agent_made_are_found_in_its_commands() {
        let root = tempfile::tempdir().unwrap();
        let folder = checkout(root.path());
        git(&folder, &["worktree", "add", "-q", "-b", "x", "../wt-x"]);
        let wt = root.path().join("wt-x");
        let line = format!(
            r#"{{"command":"git worktree add -b x {} origin/main 2>&1 | tail -1\ncd elsewhere"}}"#,
            wt.display()
        );
        assert_eq!(made_checkouts(&line, &[]), [wt.to_str().unwrap()]);
        let relative = r#"{"command":"git worktree add ../wt-x -b x"}"#;
        assert_eq!(made_checkouts(relative, &[folder.clone()]).len(), 1);
        // A removed one is gone, and the folder it runs in is not one it made.
        let gone = r#"{"command":"git worktree add ../gone && ls ../wt-x"}"#;
        assert!(made_checkouts(gone, &[folder.clone()]).is_empty());
        git(root.path(), &["clone", "-q", "origin", "copy"]);
        let copy = r#"{"command":"cp -a ../app ../copy; ls"}"#;
        assert_eq!(made_checkouts(copy, &[folder]).len(), 1);
    }

    #[test]
    fn only_an_edit_of_an_uncommitted_file_counts() {
        let files = ["src/main.rs".to_string()];
        assert!(edits_one_of(
            r#"{"name":"Edit","input":{"file_path":"/w/app/src/main.rs"}}"#,
            &files
        ));
        assert!(edits_one_of("*** Update File: src/main.rs", &files));
        assert!(!edits_one_of(
            r#"{"name":"Read","input":{"file_path":"/w/app/src/main.rs"}}"#,
            &files
        ));
        assert!(edits_one_of(
            r#"{"command":"cd /w/app; sed -i s/a/b/ src/main.rs"}"#,
            &files
        ));
        assert!(!edits_one_of(
            r#"{"name":"Edit","input":{"file_path":"/w/app/src/lib.rs"}}"#,
            &files
        ));
    }
}
