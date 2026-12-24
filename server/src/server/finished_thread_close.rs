//! Closes the session of a thread that was marked done by itself (coordinators/finished_by_itself.rs)
//! once nothing in it is left for anyone: quiet for an hour, asleep, nothing unsaved, nothing asked,
//! nothing running, and no word in it from the user.
//!
//! Closing keeps the conversation: the thread stays under Show recent in its coordinator's Workers
//! menu, and a message reopens it. Whatever cannot be read counts as a reason to leave it open.
//!
//! SEE-ALSO: cleanup/guards.rs (`inspect_session_protection`, the shared "may this chat go" rules),
//! work_cleanup_threads.rs (merged worktrees, whose threads stay asleep instead).

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Map, Value};

use super::finished_thread_backlog::mark_old_threads;
use super::route_http::sleep_work_cleanup_session;
use super::work_cleanup_threads::is_idle_thread;
use super::{dispatch_zmx_lifecycle_http_blocking, schedule_presentation_session_delta, AppState};
use crate::coordinators::{self, SessionKey};
use crate::domain::DomainRepository;
use crate::logging::{GxserverLogInput, LogLevel};
use crate::presentation::{build_presentation_session_delta, effective_lifecycle_state};
use crate::session_git_status::{
    cached_session_git_status, effective_session_git_cwd, run_git_probe_command,
    run_git_probe_command_with_status, PullRequestState,
};
use crate::session_links::{stored_session_links, SessionLinkKind, SessionLinkRef};
use crate::storage::open_gxserver_database;
use crate::work_mode::{cleaned_thread_holds_place, presentation_session_work};

const INTERVAL: Duration = Duration::from_secs(120);
/// How long a finished thread stays open for a follow-up or a look.
const QUIET_BEFORE_CLOSE_MS: i64 = 60 * 60 * 1000;
/// How many threads one pass looks into (their folder, chat and open questions) and how many it
/// closes, at most. The next pass goes on behind the last one, so a pile of old done threads goes a
/// few at a time and the ones that stay never hold up the rest.
const LOOKS_PER_PASS: usize = 8;
const CLOSES_PER_PASS: usize = 3;

/// What the pass does with one marked thread now.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Verdict {
    /// It was reopened, closed or removed: the mark has nothing left to do.
    Forget,
    /// Not its turn yet, and nothing beyond its records was looked into.
    Wait,
    /// Something is still in it; asked again next time.
    Keep,
    /// Only its agent still runs: it goes to sleep first, under the sleep's own rules.
    Sleep,
    Close,
}

/// The pass on a task of its own.
pub(crate) fn spawn_finished_thread_close_task(
    state: &Arc<AppState>,
) -> tokio::task::JoinHandle<()> {
    let state = state.clone();
    let mut shutdown = state.shutdown_tx.subscribe();
    let started_at = crate::presentation::now_iso();
    tokio::spawn(async move {
        let mut old_threads_marked = false;
        let mut last_looked_at = None;
        loop {
            if !old_threads_marked {
                old_threads_marked = mark_old_threads(&state, &started_at).await;
            }
            tokio::select! {
                _ = shutdown.recv() => break,
                _ = tokio::time::sleep(INTERVAL) => {}
            }
            run_once(&state, &mut last_looked_at).await;
        }
    })
}

/// `last_looked_at`: the last thread an earlier pass looked into.
async fn run_once(state: &Arc<AppState>, last_looked_at: &mut Option<SessionKey>) {
    let reader = state.clone();
    let Ok(mut marked) = tokio::task::spawn_blocking(move || {
        open_gxserver_database(&reader.paths)
            .map(|db| coordinators::list_finished_by_itself(&db))
            .unwrap_or_default()
    })
    .await
    else {
        return;
    };
    marked.sort();
    if let Some(last) = last_looked_at.as_ref() {
        let next = marked.partition_point(|key| key <= last);
        marked.rotate_left(next);
    }
    let (mut looks, mut closes) = (0, 0);
    for key in marked {
        let may_look = looks < LOOKS_PER_PASS && closes < CLOSES_PER_PASS;
        let verdict = step(state, &key, may_look).await;
        if matches!(verdict, Verdict::Forget | Verdict::Wait) {
            continue;
        }
        looks += 1;
        closes += usize::from(verdict != Verdict::Keep);
        if verdict == Verdict::Sleep {
            sleep_work_cleanup_session(state, &key.0, &key.1).await;
            // Every rule again, now against a session with no program running in it.
            step(state, &key, true).await;
        }
        *last_looked_at = Some(key);
    }
}

/// Judges one thread and, when it may go, forgets or closes it in the same breath.
async fn step(state: &Arc<AppState>, key: &SessionKey, may_look: bool) -> Verdict {
    let (state, key) = (state.clone(), key.clone());
    tokio::task::spawn_blocking(move || {
        let verdict = judge(&state, &key, may_look).unwrap_or(Verdict::Keep);
        match verdict {
            Verdict::Forget => forget(&state, &key),
            Verdict::Close => close(&state, &key),
            Verdict::Wait | Verdict::Keep | Verdict::Sleep => {}
        }
        verdict
    })
    .await
    .unwrap_or(Verdict::Keep)
}

fn forget(state: &AppState, key: &SessionKey) {
    if let Ok(db) = open_gxserver_database(&state.paths) {
        coordinators::forget_finished_by_itself(&db, &key.0, &key.1);
    }
}

/// BLOCKING. `None` when something could not be read, which keeps the thread. `may_look`: whether
/// this pass may still look beyond the thread's records.
fn judge(state: &AppState, key: &SessionKey, may_look: bool) -> Option<Verdict> {
    let (project_id, session_id) = (key.0.as_str(), key.1.as_str());
    let db = open_gxserver_database(&state.paths).ok()?;
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let Some(thread) = coordinators::read_thread(&db, project_id, session_id).ok()? else {
        return Some(Verdict::Forget);
    };
    let Some(session) = repository.get_session(project_id, session_id).ok()? else {
        return Some(Verdict::Forget);
    };
    let lifecycle = effective_lifecycle_state(&session);
    if !thread.is_resolved()
        || lifecycle == "stopped"
        || !coordinators::finished_by_itself_still_holds(&db, key).ok()?
    {
        return Some(Verdict::Forget);
    }
    let project = repository.get_project(project_id).ok()??;
    let asleep = lifecycle == "sleeping";

    // Only a session its coordinator started, never one of the user's own it was given; and never
    // one that coordinates threads itself.
    if !coordinators::started_by_coordinator(&session, &thread.coordinator_key())
        || coordinators::read_coordinator(&db, project_id, session_id)
            .ok()?
            .is_some()
        || !coordinators::list_threads_for(&db, project_id, session_id)
            .ok()?
            .is_empty()
        || coordinators::thread_owes_work(project_id, session_id)
    {
        return Some(Verdict::Wait);
    }
    let quiet_since =
        chrono::DateTime::parse_from_rfc3339(&crate::presentation::last_active_at(&session))
            .ok()?
            .timestamp_millis();
    if chrono::Utc::now().timestamp_millis() - quiet_since < QUIET_BEFORE_CLOSE_MS || !may_look {
        return Some(Verdict::Wait);
    }
    let presentation = build_presentation_session_delta(&db, &repository, project_id, session_id)
        .ok()?
        .get("session")
        .cloned()?;
    if !is_idle_thread(&presentation) {
        return Some(Verdict::Keep);
    }
    // Pins, tags, questions, approvals, pages, queued messages, background work, open work items…
    let now = crate::presentation::now_iso();
    let report =
        crate::cleanup::inspect_session_protection(state, &db, &repository, &session, &now);
    let only_awake = !asleep
        && report
            .reasons
            .iter()
            .all(|reason| reason == "activeOrUnknownLifecycle");
    if !report.eligible && !only_awake {
        return Some(Verdict::Keep);
    }
    // Never one someone is looking at.
    if !asleep {
        let zmx_name = crate::zmx::provider_zmx_session_name(&session).ok()?;
        if crate::zmx::zmx_session_has_visible_client(&zmx_name) != Some(false) {
            return Some(Verdict::Keep);
        }
    }
    if merged_worktree_answer_pending(&project, &session)
        || has_open_pull_request(&session)
        || user_wrote_in(state, project_id, session_id)
        || has_unsaved_work(&project, &session)
    {
        return Some(Verdict::Keep);
    }
    Some(if asleep {
        Verdict::Close
    } else {
        Verdict::Sleep
    })
}

/// Whether its pull request is still open, or its merged worktree is the coordinator's banner's to
/// answer. A thread whose worktree was cleaned up stays asleep, so Undo finds it
/// (CDXC:WorkMode 2026-12-16 DECISION in work_cleanup_threads.rs).
fn merged_worktree_answer_pending(project: &Value, session: &Value) -> bool {
    if cleaned_thread_holds_place(session) {
        return true;
    }
    presentation_session_work(project, session).is_some_and(|work| {
        work.get("offerCleanup").and_then(Value::as_bool) == Some(true)
            || work
                .pointer("/pullRequest/state")
                .and_then(Value::as_str)
                .is_some_and(|pull_request| !matches!(pull_request, "merged" | "closed"))
    })
}

/// Whether a pull request linked to the thread is open as last read, or was never read. Kept with
/// the thread, so it answers right after a start and when the thread's folder is gone.
fn has_open_pull_request(session: &Value) -> bool {
    let links = stored_session_links(session);
    links.items.iter().any(|item| {
        let key = item.link.key();
        let read = links.read.get(&key);
        let is_pull_request = matches!(
            item.link,
            SessionLinkRef::Github {
                kind: SessionLinkKind::PullRequest,
                ..
            } | SessionLinkRef::Gitlab { .. }
        );
        is_pull_request
            && !links.is_removed(&key)
            && read.is_none_or(|read| {
                read["finished"] != true
                    && !matches!(read["state"].as_str(), Some("merged" | "closed"))
            })
    })
}

/// Whether the user wrote in the thread, or its transcript cannot show that they did not.
fn user_wrote_in(state: &AppState, project_id: &str, session_id: &str) -> bool {
    crate::session_chat_read::session_transcript(state, project_id, session_id)
        .and_then(|(agent, path)| {
            crate::session_links::scan_transcript(agent, &path, project_id, session_id)
        })
        .is_none_or(|said| said.user_wrote || !said.agent_wrote_in)
}

/// Whether the thread's folder holds changes or commits that exist nowhere else, or its branch's
/// pull request is open. In the project's own folder the commits are on the branch the user works
/// on, so only uncommitted changes count there, whoever made them.
fn has_unsaved_work(project: &Value, session: &Value) -> bool {
    let Some(folder) = effective_session_git_cwd(session, Some(project)) else {
        return false;
    };
    match Path::new(&folder).try_exists() {
        Ok(true) => {}
        Ok(false) => return false,
        Err(_) => return true,
    }
    let ask = |args: &[&str]| run_git_probe_command_with_status(&folder, args);
    match ask(&["rev-parse", "--is-inside-work-tree"]) {
        Some((0, _)) => {}
        // Not a Git folder: nothing here is waiting to be saved. A repository Git refuses to read
        // still has its `.git`.
        Some((128, _)) => {
            return Path::new(&folder)
                .ancestors()
                .any(|parent| parent.join(".git").exists())
        }
        _ => return true,
    }
    if run_git_probe_command(
        &folder,
        &["status", "--porcelain", "--untracked-files=normal"],
    )
    .is_none_or(|status| !status.trim().is_empty())
    {
        return true;
    }
    if !super::session_links_sync::has_own_checkout(project, &folder) {
        return false;
    }
    if cached_session_git_status(&folder)
        .and_then(|git| git.pull_request)
        .is_some_and(|pull_request| {
            !matches!(
                pull_request.state,
                PullRequestState::Merged | PullRequestState::Closed
            )
        })
    {
        return true;
    }
    let branch = run_git_probe_command(&folder, &["symbolic-ref", "--quiet", "HEAD"])
        .map(|branch| branch.trim().to_string())
        .unwrap_or_default();
    run_git_probe_command(
        &folder,
        &[
            "for-each-ref",
            "--contains=HEAD",
            "--format=%(refname)",
            "refs/heads",
            "refs/remotes",
        ],
    )
    .is_none_or(|refs| {
        !refs
            .lines()
            .map(str::trim)
            .any(|name| !name.is_empty() && name != branch)
    })
}

/// BLOCKING. The close itself, as Mark Thread Done makes it. A close that is refused is tried again
/// on the next pass.
fn close(state: &AppState, key: &SessionKey) {
    let mut params = Map::new();
    params.insert("projectId".to_string(), json!(key.0));
    params.insert("sessionId".to_string(), json!(key.1));
    params.insert(
        "closeSource".to_string(),
        json!("server.threadFinishedByItself"),
    );
    let closed = dispatch_zmx_lifecycle_http_blocking(
        state,
        "/api/killSession".to_string(),
        "finished-thread-close".to_string(),
        params,
    )
    .response
    .status()
    .is_success();
    if !closed {
        let _ = state.logger.log(GxserverLogInput {
            level: LogLevel::Warn,
            event: "finishedThreadCloseFailed".to_string(),
            server_id: Some(state.metadata.server_id.clone()),
            request_id: None,
            client: None,
            duration_ms: None,
            error: None,
            details: Some(json!({ "projectId": key.0, "sessionId": key.1 })),
        });
        return;
    }
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return;
    };
    coordinators::forget_finished_by_itself(&db, &key.0, &key.1);
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let _ = schedule_presentation_session_delta(state, &db, &repository, &key.0, &key.1);
}
