//! Why a project's folder is missing, published on the project as `pathProblem`, and the watch
//! that republishes a project when its folder goes missing, comes back or changes cause.
//!
//! CDXC:Projects 2026-11-20 DECISION: User picked (Q4244) a slashed computer on the header of a
//! project whose folder is missing, "only on the project header, not on the actual sessions",
//! that opens a popover for that one project with its cause and fixes; no pop-up and no banner
//! anywhere. Every client draws the mark from the project's `pathState` and words the popover from
//! `pathProblem` (`cause` renamed, link, drive or gone; `found`, the folder Ghostex found where the
//! missing one went; `missing` and `renamedTo`, the folder along the path that was renamed and its
//! new name; `link` and `linkTarget`; `drive`), so the disk is read here once
//! (ghostex_paths::missing_folder). Use <found> calls `/api/relocateProject`, which moves the
//! project's sessions with it.
//!
//! CDXC:Projects 2026-11-20 WHY: `pathState` was only read when a project was published, so a
//! folder renamed or a drive unplugged while gxserver ran stayed "available" until something else
//! touched the project. The watch reads listed projects' folders every 15 seconds (a stat each;
//! the diagnosis only for a missing one) and publishes a project only when its state or cause
//! changed, so a quiet machine sends nothing. Which folders it may read, so that it never wakes a
//! sleeping disk or hangs on a dead share, is project_folder_mounts.rs; a terminal refused for a
//! missing folder has its project read at once (`recheck_project_folder`).
//!
//! CDXC:Projects 2026-11-20 DECISION: Opening a session of such a project says so in its pane, not
//! in a pop-up: the pass puts a card on the chat of each of its sessions ("This session's folder is
//! missing", pointing at the mark) and takes it off once the folder is back. It is a watchdog card,
//! so a send does not retire it (session_chat_notice/watchdog_store.rs).

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};

use crate::domain::{
    project_path_state, repository::session_marks::session_marks, DomainRepository,
    ProjectPathState,
};
use crate::project_folder_mounts::WatchRead;
use crate::server::AppState;
use crate::session_chat_notice::{
    SessionChatTerminalNotice, SessionChatTerminalNoticeSeverity, SessionChatTerminalNoticeSource,
};
use crate::storage::open_gxserver_database;
use ghostex_paths::missing_folder::{diagnose_missing_folder, MissingFolderDiagnosis};

/// The kind of the card a session of such a project shows in its chat.
pub(crate) const NOTICE_KIND: &str = "projectFolderMissing";
/// The card's Retry button (`answerSessionChatPrompt`'s `restartAgent` lane, told apart by id).
pub(crate) const ACTION_RETRY: &str = "retryProjectFolder";
const CHECK_EVERY: Duration = Duration::from_secs(15);
/// How long a diagnosis is reused by publishing; the watch refreshes it every pass.
const DIAGNOSIS_TTL: Duration = Duration::from_secs(15);

fn diagnoses() -> &'static Mutex<HashMap<String, (Instant, Option<Value>)>> {
    static CACHE: OnceLock<Mutex<HashMap<String, (Instant, Option<Value>)>>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

/// What a project published last: its path state and problem, by project id.
fn published() -> &'static Mutex<HashMap<String, Value>> {
    static PUBLISHED: OnceLock<Mutex<HashMap<String, Value>>> = OnceLock::new();
    PUBLISHED.get_or_init(Default::default)
}

fn diagnosis_value(diagnosis: &MissingFolderDiagnosis) -> Value {
    let mut out = Map::new();
    out.insert("cause".into(), json!(diagnosis.cause.as_str()));
    for (key, value) in [
        ("found", &diagnosis.found),
        ("missing", &diagnosis.missing),
        ("renamedTo", &diagnosis.renamed_to),
        ("link", &diagnosis.link),
        ("linkTarget", &diagnosis.link_target),
        ("drive", &diagnosis.drive),
    ] {
        if let Some(value) = value {
            out.insert(key.into(), json!(value));
        }
    }
    Value::Object(out)
}

fn project_path(project: &Value) -> Option<&str> {
    project
        .get("path")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|path| !path.is_empty())
}

/// The diagnosis of `path`, from the disk when `fresh` or the cached one is old.
fn path_problem_for(path: &str, fresh: bool) -> Option<Value> {
    if !fresh {
        if let Ok(cache) = diagnoses().lock() {
            if let Some((at, value)) = cache.get(path) {
                if at.elapsed() < DIAGNOSIS_TTL {
                    return value.clone();
                }
            }
        }
    }
    let value = diagnose_missing_folder(path).map(|diagnosis| diagnosis_value(&diagnosis));
    if let Ok(mut cache) = diagnoses().lock() {
        cache.retain(|_, (at, _)| at.elapsed() < DIAGNOSIS_TTL * 4);
        cache.insert(path.to_string(), (Instant::now(), value.clone()));
    }
    value
}

/// The project's `pathState` and `pathProblem` as published to clients.
///
/// CDXC:Projects 2026-11-20 DECISION: Security review follow-up, approved: building the project
/// list reads a project's folder under the same mount-table rule as the folder watch
/// (project_folder_mounts.rs), so a dead network share can't slow it and a sleeping disk isn't
/// woken by every client that connects. A folder on the startup disk is read; one on another
/// local disk is read only while it is marked missing; one on a network share never. A folder that
/// isn't read is published as the watch last saw it, and as there (`available`) before the watch
/// has seen it; a terminal or a new session refused for a missing folder has it read at once
/// (`recheck_project_folder`), so its mark still comes.
pub(crate) fn published_path_state(
    project: &Value,
    mounts: Option<&[crate::project_folder_mounts::Mount]>,
) -> (ProjectPathState, Option<Value>) {
    let Some(path) = project_path(project) else {
        return (ProjectPathState::Unavailable, None);
    };
    let last = project
        .get("projectId")
        .and_then(Value::as_str)
        .and_then(|project_id| {
            published()
                .lock()
                .ok()
                .and_then(|published| published.get(project_id).cloned())
        });
    let last_state = last
        .as_ref()
        .and_then(|last| last["state"].as_str())
        .map(path_state_from_str);
    let was_missing = last_state.is_some_and(|state| state != ProjectPathState::Available);
    let (how, mount) = crate::project_folder_mounts::watch_read(path, mounts);
    let read = match how {
        WatchRead::Read => true,
        WatchRead::WhileMissing => was_missing,
        // Never read here, even once: a folder marked missing that now sits on a newly mounted
        // share is handed to the watch, which reads it once on its next pass (GitHub #1130).
        WatchRead::Never => {
            if was_missing && moved_mount(last.as_ref(), mount.as_deref()) {
                if let Some(project_id) = project.get("projectId").and_then(Value::as_str) {
                    recheck_project_folder(project_id);
                }
            }
            false
        }
    };
    if !read {
        return match (last_state, last) {
            (Some(state), Some(last)) => (
                state,
                last.get("problem")
                    .filter(|problem| !problem.is_null())
                    .cloned(),
            ),
            _ => (ProjectPathState::Available, None),
        };
    }
    let state = project_path_state(project);
    let problem = match state {
        ProjectPathState::Missing | ProjectPathState::NotDirectory => path_problem_for(path, false),
        _ => None,
    };
    (state, problem)
}

/// The project's extra folders (domain/project_folders.rs) that are gone, under the same rules as
/// its main folder: one on the startup disk is read every pass, one on another local disk only
/// while it is marked missing, one on a network share never (it keeps what was last published).
/// A missing extra folder never blocks the project; its row shows it and offers Remove from
/// Project.
fn missing_extra_folders(
    project: &Value,
    mounts: Option<&[crate::project_folder_mounts::Mount]>,
    was: Option<&Value>,
) -> Vec<String> {
    let was_missing: Vec<&str> = was
        .and_then(|was| was.get("missingExtras"))
        .and_then(Value::as_array)
        .map(|missing| missing.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    crate::domain::project_folders::extra_folders(project)
        .into_iter()
        .filter(|folder| {
            let missing_before = was_missing.contains(&folder.as_str());
            let read = match crate::project_folder_mounts::watch_read(folder, mounts).0 {
                WatchRead::Read => true,
                WatchRead::WhileMissing => missing_before,
                WatchRead::Never => false,
            };
            if read {
                !std::path::Path::new(folder).is_dir()
            } else {
                missing_before
            }
        })
        .collect()
}

/// The extra folders the folder watch last found missing, for presentation (no disk read).
pub(crate) fn published_missing_extra_folders(project: &Value) -> Vec<String> {
    let Some(project_id) = project.get("projectId").and_then(Value::as_str) else {
        return Vec::new();
    };
    let extras = crate::domain::project_folders::extra_folders(project);
    let Some(missing) = published()
        .lock()
        .ok()
        .and_then(|published| published.get(project_id).cloned())
    else {
        return Vec::new();
    };
    missing
        .get("missingExtras")
        .and_then(Value::as_array)
        .map(|missing| {
            missing
                .iter()
                .filter_map(Value::as_str)
                .filter(|folder| extras.iter().any(|extra| extra == folder))
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// Whether the folder now sits on another mount than when it was last read: a share or a disk
/// was mounted (or unmounted) under it since, so one read now tells whether it is back.
fn moved_mount(last: Option<&Value>, mount: Option<&str>) -> bool {
    mount.is_some() && last.is_some_and(|last| last.get("mount").and_then(Value::as_str) != mount)
}

fn path_state_from_str(state: &str) -> ProjectPathState {
    match state {
        "available" => ProjectPathState::Available,
        "missing" => ProjectPathState::Missing,
        "notDirectory" => ProjectPathState::NotDirectory,
        _ => ProjectPathState::Unavailable,
    }
}

/// The projects a refused terminal asked the watch to read on its next pass, whatever disk their
/// folder is on (the user just asked for it, so a read is expected), and the bell that runs that
/// pass now.
fn rechecks() -> &'static Mutex<HashSet<String>> {
    static RECHECKS: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    RECHECKS.get_or_init(Default::default)
}

fn recheck_bell() -> &'static tokio::sync::Notify {
    static BELL: OnceLock<tokio::sync::Notify> = OnceLock::new();
    BELL.get_or_init(tokio::sync::Notify::new)
}

/// A terminal of `project_id` could not start because its folder is gone (`restoreBlocked` in
/// zmx/endpoint.rs): read the project's folder now, so its header gets the mark even on a disk the
/// watch otherwise leaves alone.
pub(crate) fn recheck_project_folder(project_id: &str) {
    if let Ok(mut asked) = rechecks().lock() {
        asked.insert(project_id.to_string());
    }
    recheck_bell().notify_one();
}

/// Starts the watch that republishes projects whose folder changed state or cause.
pub(crate) fn start_project_folder_watch(state: Arc<AppState>) {
    let mut shutdown = state.shutdown_tx.subscribe();
    tokio::spawn(async move {
        let mut clock = crate::ticks::steady_interval(CHECK_EVERY);
        loop {
            tokio::select! {
                _ = shutdown.recv() => break,
                _ = clock.tick() => {}
                _ = recheck_bell().notified() => {}
            }
            let checking = state.clone();
            let _ = tokio::task::spawn_blocking(move || check(&checking)).await;
        }
    });
}

/// One pass: reads every listed project's folder and publishes the ones that changed. BLOCKING.
fn check(state: &AppState) {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return;
    };
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let mut seen = HashMap::new();
    let mut missing: HashMap<String, String> = HashMap::new();
    let mut back: HashSet<String> = HashSet::new();
    // What may be read without waking a sleeping disk or hanging on a dead share
    // (project_folder_mounts.rs), what was published last, and the projects a refused terminal
    // asked to be read now.
    let mounts = crate::project_folder_mounts::mounts();
    let last = published()
        .lock()
        .map(|last| last.clone())
        .unwrap_or_default();
    let Ok(()) = repository.with_project_metadata(|projects| {
        // Drain explicit recheck requests only after project loading succeeds so a transient DB
        // error cannot discard queued rechecks for WatchRead::Never network projects.
        let asked: HashSet<String> = rechecks()
            .lock()
            .map(|mut asked| std::mem::take(&mut *asked))
            .unwrap_or_default();
        for project in projects {
            if !crate::presentation::should_include_presentation_project(project) {
                continue;
            }
            let Some(project_id) = project.get("projectId").and_then(Value::as_str) else {
                continue;
            };
            let title = project
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let was = last.get(project_id);
            let was_missing = was.is_some_and(|was| was["state"] != json!("available"));
            let (how, mount) = match project_path(project) {
                None => (WatchRead::Read, None),
                Some(path) => crate::project_folder_mounts::watch_read(path, mounts.as_deref()),
            };
            let read = asked.contains(project_id)
                || match how {
                    WatchRead::Read => true,
                    WatchRead::WhileMissing => was_missing,
                    // A network share is never read, except once when the folder marked missing now
                    // sits on another mount: the share was mounted since (GitHub #1130).
                    WatchRead::Never => was_missing && moved_mount(was, mount.as_deref()),
                };
            let missing_extras = missing_extra_folders(project, mounts.as_deref(), was);
            if !read {
                // Left as last published; a client reading the project reads its folder itself.
                if let Some(was) = was {
                    let mut was = was.clone();
                    was["missingExtras"] = json!(missing_extras);
                    seen.insert(project_id.to_string(), was);
                    if was_missing {
                        missing.insert(project_id.to_string(), title);
                    }
                }
                continue;
            }
            let path_state = project_path_state(project);
            if was_missing && path_state == ProjectPathState::Available {
                back.insert(project_id.to_string());
            }
            let problem = match path_state {
                ProjectPathState::Missing | ProjectPathState::NotDirectory => {
                    project_path(project).and_then(|path| path_problem_for(path, true))
                }
                _ => None,
            };
            if matches!(
                path_state,
                ProjectPathState::Missing | ProjectPathState::NotDirectory
            ) {
                missing.insert(project_id.to_string(), title);
            }
            seen.insert(
                project_id.to_string(),
                json!({
                    "state": path_state.as_str(),
                    "problem": problem,
                    "mount": mount,
                    "missingExtras": missing_extras,
                }),
            );
        }
    }) else {
        return;
    };
    let changed: Vec<String> = {
        let Ok(mut last) = published().lock() else {
            return;
        };
        // The first pass after a start only learns what clients were just sent.
        let first = last.is_empty();
        let changed = seen
            .iter()
            .filter(|(project_id, now)| {
                last.get(*project_id).map_or(
                    (!first && now["state"] != json!("available"))
                        || now["missingExtras"]
                            .as_array()
                            .is_some_and(|m| !m.is_empty()),
                    |was| {
                        was["state"] != now["state"]
                            || was["problem"] != now["problem"]
                            || was.get("missingExtras").unwrap_or(&json!([]))
                                != now.get("missingExtras").unwrap_or(&json!([]))
                    },
                )
            })
            .map(|(project_id, _)| project_id.clone())
            .collect();
        *last = seen;
        changed
    };
    for project_id in changed {
        let _ = crate::server::presentation_delta::schedule_presentation_project_delta(
            state,
            &db,
            &repository,
            &project_id,
            "projectUpdated",
        );
    }
    mark_sessions(state, &repository, &missing);
    send_messages_of_folders_back(state, &db, mounts.as_deref(), &back);
}

/// Sends the messages that failed because their chat's folder was away, once it is back. `back` are
/// the projects this pass saw come back.
///
/// CDXC:Projects 2026-12-31 DECISION: User: "i get error when i tried to prompt a session on a
/// folder that isn't available cuz my hdd isn't connected pls fix". The message stays in the chat
/// under a card that names the folder, and goes out by itself when the folder is back. Nothing
/// reached the agent before, so it can't arrive twice. The limits of a chat that wakes again hold
/// here too (session_chat_wake_recovery.rs): a message older than a day waits for Retry, and a
/// closed chat stays closed.
pub(crate) fn send_messages_of_folders_back(
    state: &AppState,
    db: &rusqlite::Connection,
    mounts: Option<&[crate::project_folder_mounts::Mount]>,
    back: &HashSet<String>,
) {
    let since = (chrono::Utc::now()
        - chrono::Duration::hours(crate::session_chat_send_wake::STARTUP_SEND_WAKE_MAX_AGE_HOURS))
    .to_rfc3339();
    let waiting = db
        .prepare(
            "SELECT DISTINCT q.projectId, q.sessionId, COALESCE(NULLIF(s.cwd, ''), p.path)
             FROM session_chat_queued_prompts q
             JOIN sessions s ON s.projectId = q.projectId AND s.sessionId = q.sessionId
             JOIN projects p ON p.projectId = q.projectId
             WHERE q.state = 'failed' AND q.errorMessage LIKE ?1 AND q.createdAt >= ?2
               AND s.lifecycleState != 'stopped'",
        )
        .and_then(|mut query| {
            query
                .query_map(
                    [crate::session_chat_send_wake::FOLDER_AWAY_ERRORS, &since],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )?
                .collect::<rusqlite::Result<Vec<(String, String, String)>>>()
        })
        .unwrap_or_default();
    let mut sent = false;
    for (project_id, session_id, folder) in waiting {
        // The watch's own rule: a network share is read only when it was just mounted.
        let may_read = back.contains(&project_id)
            || crate::project_folder_mounts::watch_read(&folder, mounts).0 != WatchRead::Never;
        if may_read && std::path::Path::new(&folder).is_dir() {
            sent |= crate::session_chat_wake_recovery::recover_wake_failed_prompts_on_session_ready_with_db(
                state, db, &project_id, &session_id,
            )
            .changed();
        }
    }
    if sent {
        crate::session_chat_queue_runtime::kick_session_chat_queue();
    }
}

/// The card on the chat of every session of a project whose folder is missing: the session can't
/// start, and the project's header has the fix. Taken off once the folder is back.
fn session_notice(project_title: &str) -> SessionChatTerminalNotice {
    let detail = if project_title.trim().is_empty() {
        "This session can't start until its project has its folder back. Click the slashed computer next to the project's name to fix it.".to_string()
    } else {
        format!(
            "This session can't start until {} has its folder back. Click the slashed computer next to {}'s name to fix it.",
            project_title.trim(),
            project_title.trim()
        )
    };
    SessionChatTerminalNotice::new(
        NOTICE_KIND,
        SessionChatTerminalNoticeSeverity::Warning,
        SessionChatTerminalNoticeSource::Watchdog,
        "This session's folder is missing",
    )
    .with_detail(&detail)
    .with_input_blocking(false)
    .with_actions(vec![
        crate::session_chat_notice::SessionChatTerminalNoticeAction {
            id: ACTION_RETRY.to_string(),
            label: "Retry".to_string(),
            kind: crate::session_chat_notice::SessionChatTerminalNoticeActionKind::RestartAgent,
            send: None,
        },
    ])
}

/// Retry on the card: reads the project's folder again; when it is back, the pass takes the card
/// off every session of the project and this session starts as opening it would (`wakeSession`);
/// while it is still missing the card stays and the answer says so.
///
/// CDXC:Projects 2026-12-09 WHY: the card rides the `restartAgent` action kind every client
/// already draws and answers, so phones and desktops released before Retry show the button and
/// send it with no client change.
pub(crate) async fn answer_retry(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<(), crate::domain::DomainStateError> {
    let state = state.clone();
    let params = params.clone();
    tokio::task::spawn_blocking(move || {
        let invalid = |message: String| crate::domain::DomainStateError {
            code: "invalidState",
            message,
        };
        let target = crate::session_chat_send::resolve_session_chat_send_target(
            &state,
            &params,
            "retryProjectFolder",
        )?;
        let db =
            open_gxserver_database(&state.paths).map_err(|error| invalid(error.to_string()))?;
        let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
        let project = repository
            .get_project(&target.project_id)?
            .ok_or_else(|| invalid("This project no longer exists.".to_string()))?;
        let title = project
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .unwrap_or("This project")
            .to_string();
        if matches!(
            project_path_state(&project),
            ProjectPathState::Missing | ProjectPathState::NotDirectory
        ) {
            return Err(invalid(format!("{title}'s folder is still missing.")));
        }
        if let Ok(mut asked) = rechecks().lock() {
            asked.insert(target.project_id.clone());
        }
        check(&state);
        let session = repository
            .get_session(&target.project_id, &target.session_id)?
            .ok_or_else(|| invalid("This session no longer exists.".to_string()))?;
        crate::accounts::endpoint::cycle(&state, &repository, &session, "/api/wakeSession")
    })
    .await
    .map_err(|error| crate::domain::DomainStateError {
        code: "invalidState",
        message: error.to_string(),
    })?
}

/// The sessions this gxserver put the card on, as (project, session).
fn carded() -> &'static Mutex<HashSet<(String, String)>> {
    static CARDED: OnceLock<Mutex<HashSet<(String, String)>>> = OnceLock::new();
    CARDED.get_or_init(Default::default)
}

/// Puts the card on the sessions of `missing` projects (id to name) and takes it off the others.
fn mark_sessions(
    state: &AppState,
    repository: &DomainRepository<'_>,
    missing: &HashMap<String, String>,
) {
    let sessions = if missing.is_empty() {
        Arc::default()
    } else if let Ok(sessions) = session_marks(repository.db) {
        sessions
    } else {
        // Unreadable now: the cards stay as they are until the next pass.
        return;
    };
    let mut now = HashSet::new();
    let mut changed = Vec::new();
    for session in sessions.iter() {
        let (project_id, session_id) = (&session.project_id, &session.session_id);
        let Some(title) = missing.get(project_id) else {
            continue;
        };
        let showing =
            crate::session_chat_notice::session_chat_watchdog_notice(project_id, session_id)
                .is_some_and(|notice| notice.kind == NOTICE_KIND);
        if !showing {
            crate::session_chat_notice::set_session_chat_watchdog_notice(
                project_id,
                session_id,
                session_notice(title),
            );
            changed.push((project_id.clone(), session_id.clone()));
        }
        now.insert((project_id.clone(), session_id.clone()));
    }
    let Ok(mut carded) = carded().lock() else {
        return;
    };
    for (project_id, session_id) in carded.difference(&now) {
        if crate::session_chat_notice::session_chat_watchdog_notice(project_id, session_id)
            .is_some_and(|notice| notice.kind == NOTICE_KIND)
        {
            crate::session_chat_notice::clear_session_chat_watchdog_notice(project_id, session_id);
            changed.push((project_id.clone(), session_id.clone()));
        }
    }
    *carded = now;
    drop(carded);
    for (project_id, session_id) in changed {
        crate::session_chat_options::session_chat_terminal_notice_publisher(
            state,
            &project_id,
            &session_id,
        )();
    }
}
