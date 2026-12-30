//! A running cloud session's status: what claude.ai reports for it (remote.rs: working, needs
//! you, done, its branch), read every few seconds, and its branch's pushes and pull request on
//! GitHub, read with `gh` about once a minute, turned into the row's status line, its dot and a
//! notification.
//!
//! CDXC:ClaudeCloud 2026-10-23 DECISION:
//! User picked status "from the branch and pull request": "pushed 3 commits", "PR opened", with a blue dot and a notification. The claude.ai page, while Ghostex's Browser shows it, adds working and needs-you on top (page_status.rs).
//! CDXC:ClaudeCloud 2026-10-26 WHY: claude.ai's sessions API now answers for the session's own login (remote.rs), so working, needs-you and a finished turn no longer wait for the page to be open; the branch and pull request lines stay for what the API does not say.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};
use tokio::sync::Notify;

use super::github::{read_branch, status_line, BranchReport};
use super::page_status::{apply_observed, Observed};
use super::record::{session_cloud_record, CloudState};
use super::remote::{self, RemoteStatus};
use super::start::{load, open, save};
use crate::domain::DomainRepository;
use crate::server::AppState;

/// One look at every running cloud session on claude.ai.
const TICK: Duration = Duration::from_secs(30);
/// The look while one of them is working, so its turn's end shows soon.
const WORKING_TICK: Duration = Duration::from_secs(10);
/// One look at every running cloud session's branch on GitHub.
const GITHUB_TICK: Duration = Duration::from_secs(60);
/// The look at a cloud session's branch while claude.ai shows it unchanged and not working.
///
/// CDXC:ClaudeCloud 2026-11-05 WHY:
/// Every running cloud session's branch was read on GitHub every minute, also when its row was stopped and nothing had happened on claude.ai for days (nine such rows on the Mac, each look several `gh` starts). Only work on claude.ai moves the branch, so a session that works or changed there is still read every minute; one that did not is read every ten minutes, for a pull request merged or reviewed on GitHub, and not at all once its pull request is merged and nothing changed since.
const IDLE_GITHUB_TICK: Duration = Duration::from_secs(10 * 60);
/// With no running cloud session the loop only waits for `wake_claude_cloud_poller`.
const IDLE_WAIT: Duration = Duration::from_secs(600);
/// A start older than this that is no longer running in this gxserver failed with it.
const STALE_START_SECS: i64 = 10 * 60;

fn wake() -> &'static Notify {
    static WAKE: OnceLock<Notify> = OnceLock::new();
    WAKE.get_or_init(Notify::new)
}

/// Looks again now (a cloud session just started or was created).
pub(crate) fn wake_claude_cloud_poller() {
    wake().notify_one();
}

struct Watched {
    project_id: String,
    session_id: String,
    repo: Option<String>,
    branch: Option<String>,
    /// The last GitHub look found the branch's pull request merged.
    merged: bool,
    /// A worker opened it and waits for its pull request, so GitHub is read every minute.
    subworker: bool,
}

/// When a cloud session's branch was last read on GitHub, and what claude.ai said about the
/// session then (`updated_at`).
struct GithubLook {
    at: Instant,
    remote_updated_at: Option<String>,
}

fn github_looks() -> &'static Mutex<HashMap<(String, String), GithubLook>> {
    static LOOKS: OnceLock<Mutex<HashMap<(String, String), GithubLook>>> = OnceLock::new();
    LOOKS.get_or_init(Default::default)
}

/// Whether the branch is worth a GitHub look now (`IDLE_GITHUB_TICK`).
fn github_look_due(
    last: Option<&GithubLook>,
    status: Option<RemoteStatus>,
    remote_updated_at: Option<&str>,
    merged: bool,
) -> bool {
    let Some(last) = last else {
        return true;
    };
    let changed = status == Some(RemoteStatus::Working)
        || remote_updated_at.is_some_and(|at| last.remote_updated_at.as_deref() != Some(at));
    changed || (!merged && last.at.elapsed() >= IDLE_GITHUB_TICK)
}

/// The cloud sessions worth a look, settling starts that died with an earlier gxserver.
fn watched_sessions(state: &AppState) -> Vec<Watched> {
    let Ok(db) = open(state) else {
        return Vec::new();
    };
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    // Only rows with a cloud record can pass `session_cloud_record`.
    let Ok(sessions) = repository.list_sessions_with_runtime_object(super::record::RECORD_KEY)
    else {
        return Vec::new();
    };
    let mut watched = Vec::new();
    for session in sessions {
        let Some(mut record) = session_cloud_record(&session) else {
            continue;
        };
        let text = |key: &str| session.get(key).and_then(Value::as_str).unwrap_or_default();
        let (project_id, session_id) =
            (text("projectId").to_string(), text("sessionId").to_string());
        if record.state == CloudState::Starting
            && !super::start::is_starting(&project_id, &session_id)
            && record
                .raw
                .get("startRequestedAt")
                .and_then(Value::as_str)
                .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
                .is_none_or(|at| chrono::Utc::now().timestamp() - at.timestamp() > STALE_START_SECS)
        {
            record.state = CloudState::Failed;
            record.error = Some(
                "Ghostex stopped while this session was starting. Start it again.".to_string(),
            );
            let _ = save(state, &db, &repository, &project_id, &session_id, &record);
            continue;
        }
        if record.state != CloudState::Running {
            continue;
        }
        let merged = record
            .raw
            .get("githubSeen")
            .and_then(Value::as_str)
            .is_some_and(|seen| seen.ends_with(":MERGED"));
        watched.push(Watched {
            subworker: super::subworker::is_subworker(&db, &project_id, &session_id),
            project_id,
            session_id,
            repo: record.repo.clone(),
            branch: record.branch.clone(),
            merged,
        });
    }
    watched
}

/// What a report says, as one comparable string.
fn report_key(report: &BranchReport) -> String {
    let pull = report
        .pull_request
        .as_ref()
        .map(|(number, _, state)| format!("{number}:{state}"))
        .unwrap_or_default();
    format!(
        "{}|{}|{pull}",
        report.head.as_deref().unwrap_or_default(),
        report.ahead_by.unwrap_or_default()
    )
}

/// Applies one report; returns whether the user should hear about it.
fn apply_report(state: &AppState, watched: &Watched, branch: &str, report: &BranchReport) -> bool {
    let Some(line) = status_line(branch, report) else {
        return false;
    };
    let Ok(db) = open(state) else {
        return false;
    };
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let Ok((_, mut record)) = load(&repository, &watched.project_id, &watched.session_id) else {
        return false;
    };
    if record.state != CloudState::Running || record.branch.as_deref() != Some(branch) {
        return false;
    }
    let key = report_key(report);
    if record.raw.get("githubSeen").and_then(Value::as_str) == Some(key.as_str()) {
        return false;
    }
    // A migrated or newly watched session takes what GitHub already shows without a notification.
    let quiet = record.raw.remove("quietFirstLook").is_some();
    record.raw.insert("githubSeen".to_string(), json!(key));
    record.status_text = Some(line);
    record.pr_url = report.pull_request.as_ref().map(|(_, url, _)| url.clone());
    save(
        state,
        &db,
        &repository,
        &watched.project_id,
        &watched.session_id,
        &record,
    )
    .is_ok()
        && !quiet
}

/// Reads the session on claude.ai and applies what it reports; its status and when it last
/// changed there, or `None` when claude.ai could not be asked or did not say.
fn read_remote(
    state: &AppState,
    watched: &Watched,
) -> Option<(Option<RemoteStatus>, Option<String>)> {
    let (login, cloud_session_id) = {
        let db = open(state).ok()?;
        let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
        let (_, record) = load(&repository, &watched.project_id, &watched.session_id).ok()?;
        let cloud_session_id = record.cloud_session_id()?;
        (
            remote::login_for(&state.paths.home_dir, &db, &record).ok()?,
            cloud_session_id,
        )
    };
    let session = remote::read_session(&login, &cloud_session_id).ok()?;
    super::subworker::note_read(&watched.project_id, &watched.session_id);
    let observed = Observed {
        status: session
            .status
            .map_or("unknown", RemoteStatus::page_status)
            .to_string(),
        branch: session.branch.clone(),
        pr_url: None,
        limit_seen: false,
        status_text: session.status_line(),
        remote: session
            .status
            .map(|status| (status.as_str().to_string(), session.updated_at.clone())),
    };
    let _ = apply_observed(state, &watched.project_id, &watched.session_id, &observed);
    Some((session.status, session.updated_at))
}

/// Puts the row in attention, the same path a local agent's needs-you takes (sidebar dot, the
/// notification feed and the desktop's banner); the feed's text is the row's status line
/// (`notification_text`).
pub(super) fn send_activity(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    activity: &str,
    turn_complete: bool,
) {
    let mut params = Map::new();
    params.insert("projectId".to_string(), json!(project_id));
    params.insert("sessionId".to_string(), json!(session_id));
    params.insert("agentName".to_string(), json!(super::CLAUDE_CLOUD_AGENT_ID));
    params.insert("activity".to_string(), json!(activity));
    if turn_complete {
        params.insert(
            "attentionSource".to_string(),
            json!(crate::session_status::TURN_COMPLETE_ATTENTION_SOURCE),
        );
    }
    let _ = crate::server::dispatch_agent_http_blocking(
        state,
        "/api/updateAgentActivity".to_string(),
        "claude-cloud-status".to_string(),
        params,
    );
}

/// What the notification feed says for a cloud session: its latest status line.
pub(crate) fn notification_text(session: &Value) -> Option<String> {
    session_cloud_record(session)?.status_text
}

/// Starts the poller: a claude.ai look at every running cloud session every 10 to 30 seconds and a
/// `gh` look about once a minute, and nothing while none runs.
pub(crate) fn start_claude_cloud_poller(state: Arc<AppState>) {
    let mut shutdown = state.shutdown_tx.subscribe();
    tokio::spawn(async move {
        let migrating = state.clone();
        let _ = tokio::task::spawn_blocking(move || {
            super::work::migrate_work_cloud_records(&migrating)
        })
        .await;
        let mut github_read_at: Option<Instant> = None;
        loop {
            let reader = state.clone();
            let watched = tokio::task::spawn_blocking(move || watched_sessions(&reader))
                .await
                .unwrap_or_default();
            let github_due = github_read_at.is_none_or(|at| at.elapsed() >= GITHUB_TICK);
            if github_due {
                github_read_at = Some(Instant::now());
            }
            let mut working = false;
            let idle = watched.is_empty();
            for session in watched {
                let worker = state.clone();
                let status = tokio::task::spawn_blocking(move || {
                    let (status, remote_updated_at) =
                        read_remote(&worker, &session).unwrap_or_default();
                    let (Some(repo), Some(branch)) = (&session.repo, &session.branch) else {
                        return status;
                    };
                    if !github_due {
                        return status;
                    }
                    let key = (session.project_id.clone(), session.session_id.clone());
                    let Ok(mut looks) = github_looks().lock() else {
                        return status;
                    };
                    if !(session.subworker && !session.merged)
                        && !github_look_due(
                            looks.get(&key),
                            status,
                            remote_updated_at.as_deref(),
                            session.merged,
                        )
                    {
                        return status;
                    }
                    looks.insert(
                        key,
                        GithubLook {
                            at: Instant::now(),
                            remote_updated_at,
                        },
                    );
                    drop(looks);
                    let Some(report) = read_branch(repo, branch) else {
                        return status;
                    };
                    // A subworker's pull request is its worker's news.
                    if apply_report(&worker, &session, branch, &report) && !session.subworker {
                        send_activity(
                            &worker,
                            &session.project_id,
                            &session.session_id,
                            "attention",
                            false,
                        );
                    }
                    status
                })
                .await
                .ok()
                .flatten();
                working |= status == Some(RemoteStatus::Working);
            }
            // Also with none running: a start that failed is news too.
            super::subworker::tell_workers(&state, github_due).await;
            let delay = if idle {
                IDLE_WAIT
            } else if working {
                WORKING_TICK
            } else {
                TICK
            };
            tokio::select! {
                _ = shutdown.recv() => break,
                _ = tokio::time::sleep(delay) => {}
                _ = wake().notified() => {}
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn look(ago: Duration, remote_updated_at: &str) -> GithubLook {
        GithubLook {
            at: Instant::now() - ago,
            remote_updated_at: Some(remote_updated_at.to_string()),
        }
    }

    /// A session that works or changed on claude.ai is read every minute; an unchanged one every
    /// ten, and an unchanged one whose pull request is merged not at all.
    #[test]
    fn only_work_on_claude_ai_keeps_the_github_look_every_minute() {
        assert!(github_look_due(None, None, None, true));
        let recent = look(Duration::from_secs(90), "t1");
        assert!(!github_look_due(
            Some(&recent),
            Some(RemoteStatus::Idle),
            Some("t1"),
            false
        ));
        assert!(!github_look_due(Some(&recent), None, None, false));
        assert!(github_look_due(
            Some(&recent),
            Some(RemoteStatus::Working),
            Some("t1"),
            false
        ));
        assert!(github_look_due(
            Some(&recent),
            Some(RemoteStatus::Idle),
            Some("t2"),
            true
        ));
        let old = look(IDLE_GITHUB_TICK, "t1");
        assert!(github_look_due(
            Some(&old),
            Some(RemoteStatus::Idle),
            Some("t1"),
            false
        ));
        assert!(!github_look_due(
            Some(&old),
            Some(RemoteStatus::Idle),
            Some("t1"),
            true
        ));
    }
}
