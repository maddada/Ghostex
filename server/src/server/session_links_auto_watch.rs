//! Watch turned on by itself (Settings > Browser > Links > Watch pull requests automatically,
//! `autoWatchPullRequests`): for each open PR or merge request one owner session watches it, so
//! several sessions on the same PR don't all react to the same comment (issue #1736).
//!
//! CDXC:SessionLinks 2026-12-17 WHY:
//! Issue #1736: a session's own merge request joined its links (From branch) but its agent never heard of a colleague's review because Watch is opt in per PR (CDXC:SessionLinks 2026-12-03 in session_links_watch.rs), and a review session had to be told to watch. The setting is Off by default, which keeps that decision for everyone who does not turn it on. On, Watch picks one owner per PR among the open sessions linked to it: the session whose agent opened it, then one on its branch now, then one that was on its branch earlier, then one that linked it on purpose (a person or the agent added it: a review session). Coordinator hands that owner's watch to the coordinator that started the session (the link joins the coordinator's links as From thread). A PR some session already watches, or that a person switched Watch off for anywhere, is left alone, so a person's choice always wins and the owner never moves once picked.
//! SEE-ALSO: server/src/session_links/store.rs (`set_watched_automatically`, `watch_declined`),
//! server/src/session_links/watchers.rs (who watches what, for the other sessions' hint).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use rusqlite::Connection;
use serde_json::Value;

use super::AppState;
use crate::domain::{DomainRepository, DomainStateError};
use crate::session_git_status::{effective_session_git_cwd, PullRequestDisposition};
use crate::session_links::{
    pull_request_info, session_link_entries, session_link_session_title, stored_session_links,
    write_session_links, SessionLinkKind, SessionLinkRef, SessionLinkSource, StoredSessionLink,
};

/// `autoWatchPullRequests`: who watches a PR by itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AutoWatch {
    /// Nobody: Watch is switched on by hand only (the default).
    Off,
    /// The session that opened the PR or works on its branch, or a review session.
    Session,
    /// The same, but a coordinator's thread hands its watch to its coordinator.
    Coordinator,
}

pub(crate) fn auto_watch_setting(settings: Option<&Value>) -> AutoWatch {
    match settings
        .and_then(|settings| settings.get("autoWatchPullRequests"))
        .and_then(Value::as_str)
    {
        Some("session") => AutoWatch::Session,
        Some("coordinator") => AutoWatch::Coordinator,
        _ => AutoWatch::Off,
    }
}

/// How strongly a session owns a PR; lower wins. `None`: it never watches it by itself.
fn owner_rank(source: SessionLinkSource, current_branch: bool, from_ticket: bool) -> Option<u8> {
    match source {
        SessionLinkSource::AgentOpened => Some(0),
        SessionLinkSource::Branch if current_branch && !from_ticket => Some(1),
        SessionLinkSource::Branch => Some(2),
        // Linked on purpose: a review session, or a person's own link.
        SessionLinkSource::AgentReported | SessionLinkSource::User => Some(3),
        SessionLinkSource::Closes | SessionLinkSource::Mentioned | SessionLinkSource::Thread => {
            None
        }
    }
}

struct Candidate {
    rank: u8,
    last_active: String,
    project_id: String,
    session_id: String,
    link: SessionLinkRef,
}

/// One pass: picks an owner for every open PR nobody watches yet and switches Watch on there.
/// Blocking; runs in the session links pass before Watch compares (session_links_sync.rs).
pub(crate) fn run_pull_request_auto_watch(
    state: &Arc<AppState>,
    db: &Connection,
    projects_by_id: &HashMap<String, &Value>,
    sessions: &[Value],
) -> Result<(), DomainStateError> {
    let settings = crate::shared_settings_file::read_shared_settings(&state.paths);
    let mode = auto_watch_setting(settings.as_ref());
    if mode == AutoWatch::Off {
        return Ok(());
    }
    let open: HashMap<(String, String), &Value> = sessions
        .iter()
        .filter_map(|session| {
            Some((
                (
                    session.get("projectId")?.as_str()?.to_string(),
                    session.get("sessionId")?.as_str()?.to_string(),
                ),
                session,
            ))
        })
        .collect();
    // PRs some session watches, or a person switched off somewhere: never picked again.
    let mut settled: HashSet<String> = HashSet::new();
    for session in sessions {
        let stored = stored_session_links(session);
        settled.extend(stored.watched);
        settled.extend(stored.watch_declined);
    }
    let mut candidates: HashMap<String, Candidate> = HashMap::new();
    for ((project_id, session_id), session) in &open {
        let Some(project) = projects_by_id.get(project_id) else {
            continue;
        };
        let cwd = effective_session_git_cwd(session, Some(project));
        let last_active = session
            .get("lastActiveAt")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        for entry in session_link_entries(project, session) {
            if entry.link.kind() != SessionLinkKind::PullRequest {
                continue;
            }
            let key = entry.link.key();
            if settled.contains(&key) {
                continue;
            }
            let Some(rank) = owner_rank(entry.source, entry.current_branch, entry.from_ticket)
            else {
                continue;
            };
            // Only open work, and only once it was read (a merged PR is never watched).
            let open_now = pull_request_info(&entry.link, cwd.as_deref())
                .is_some_and(|info| info.state.disposition() == PullRequestDisposition::Open);
            if !open_now {
                continue;
            }
            let better = candidates.get(&key).is_none_or(|known| {
                (rank, std::cmp::Reverse(&last_active))
                    < (known.rank, std::cmp::Reverse(&known.last_active))
            });
            if better {
                candidates.insert(
                    key,
                    Candidate {
                        rank,
                        last_active: last_active.clone(),
                        project_id: project_id.clone(),
                        session_id: session_id.clone(),
                        link: entry.link.clone(),
                    },
                );
            }
        }
    }
    if candidates.is_empty() {
        return Ok(());
    }
    let repository = DomainRepository::new(db, state.metadata.server_id.as_str());
    for (key, candidate) in candidates {
        let owner = (candidate.project_id.clone(), candidate.session_id.clone());
        let mut target = owner.clone();
        let mut thread_title = None;
        if mode == AutoWatch::Coordinator {
            if let Some(coordinator) = open
                .get(&owner)
                .and_then(|session| coordinator_of(db, session, &owner))
                .filter(|coordinator| open.contains_key(coordinator))
            {
                thread_title = open
                    .get(&owner)
                    .map(|session| session_link_session_title(session));
                target = coordinator;
            }
        }
        let Some(current) = repository.get_session(&target.0, &target.1)? else {
            continue;
        };
        let mut stored = stored_session_links(&current);
        let mut changed = false;
        if let Some(thread) = thread_title {
            // The coordinator gets the thread's PR among its links, unless a person removed it
            // there: then the thread keeps its own watch.
            if stored.is_removed(&key) {
                target = owner.clone();
                let Some(owner_session) = repository.get_session(&owner.0, &owner.1)? else {
                    continue;
                };
                stored = stored_session_links(&owner_session);
            } else {
                changed |= stored.add_found(StoredSessionLink {
                    link: candidate.link.clone(),
                    source: SessionLinkSource::Thread,
                    via: Some(thread),
                    url: None,
                    added_at: Some(crate::session_links::now_iso()),
                });
            }
        }
        changed |= stored.set_watched_automatically(&key);
        if changed {
            write_session_links(db, &target.0, &target.1, &stored)?;
            super::schedule_presentation_session_delta(
                state,
                db,
                &repository,
                &target.0,
                &target.1,
            )?;
        }
    }
    Ok(())
}

/// The coordinator that started the session (`startedByCoordinator`), else the one it is a thread
/// of.
fn coordinator_of(
    db: &Connection,
    session: &Value,
    (project_id, session_id): &(String, String),
) -> Option<(String, String)> {
    let started = session.pointer(&format!(
        "/runtimeSettings/{}",
        crate::coordinators::STARTED_BY_COORDINATOR_KEY
    ));
    if let Some(started) = started {
        if let (Some(project), Some(session)) = (
            started.get("coordinatorProjectId").and_then(Value::as_str),
            started.get("coordinatorSessionId").and_then(Value::as_str),
        ) {
            return Some((project.to_string(), session.to_string()));
        }
    }
    crate::coordinators::read_thread(db, project_id, session_id)
        .ok()
        .flatten()
        .map(|thread| (thread.coordinator_project_id, thread.coordinator_session_id))
}
