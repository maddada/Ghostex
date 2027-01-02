//! Looks after the kept commands while there are any: takes each result to its chat once, ends what
//! has lost its chat, and finds what a crash or a reboot cut off.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use rusqlite::Connection;
use serde_json::Value;
use tokio::sync::Notify;

use super::message::{ended_at_ms, output_for, read_ending, text_for, Ending};
use super::store::{self, Kept, Process, StopBy};
use super::{all_folders, folder, now_ms};
use crate::domain::{DomainRepository, DomainStateError};
use crate::paths::GxserverPaths;
use crate::server::AppState;
use crate::storage::open_gxserver_database;

type Key = (String, String);

const EVERY: Duration = Duration::from_secs(2);
/// With nothing kept, only old folders are looked for.
const WITHOUT_ANY: Duration = Duration::from_secs(6 * 3600);
/// How long `ghostex wait` may take between its two calls before its command counts as given up.
const STARTING_MS: i64 = 60_000;
/// How long a runner gets to end its command; it gives the command 5 seconds itself.
const ENDING_MS: i64 = 20_000;

static LOOK: LazyLock<Notify> = LazyLock::new(Notify::new);

/// Looks at the kept commands now and not at the next round.
pub(super) fn look_again() {
    LOOK.notify_one();
}

/// Ghostex is being quit with its background service, so this gxserver has no more rounds.
static QUITTING: AtomicBool = AtomicBool::new(false);

/// Leaves what ends from now on to the next start: a message put in line while every chat is being
/// ended would start its agent again, and that one would outlive Ghostex.
pub(super) fn leave_to_next_start() {
    QUITTING.store(true, Ordering::Release);
}

pub(super) fn is_quitting() -> bool {
    QUITTING.load(Ordering::Acquire)
}

/// Asks a runner to end its command. It writes down how that went.
pub(super) fn ask_to_end(runner: &Process) {
    #[cfg(unix)]
    if let (true, Ok(pid)) = (runner.is_there(), libc::pid_t::try_from(runner.pid)) {
        if pid > 1 {
            // SAFETY: the pid is still the runner's, by its start time.
            unsafe {
                libc::kill(pid, libc::SIGTERM);
            }
        }
    }
    #[cfg(not(unix))]
    let _ = runner;
}

/// Ends a command its runner can't end, with everything it started. The runner had a session of
/// its own, so the number of that session names them, also when the runner is gone: no other
/// process gets a number as long as anything is left in the session it names.
fn end_without_runner(runner: &Process) {
    #[cfg(unix)]
    {
        let is_there = runner.is_there();
        let of_another = !is_there && Process::of(runner.pid).is_some();
        if of_another || !crate::platform::process_start::is_of_this_boot(&runner.birth) {
            return;
        }
        crate::session_details::end_kept_processes(
            crate::session_details::KeptEnd::Lost {
                pid: runner.pid,
                birth: &runner.birth,
            },
            Duration::from_secs(2),
        );
    }
    #[cfg(not(unix))]
    let _ = runner;
}

/// Starts looking, with what an earlier gxserver left known before anything else asks for it.
pub(crate) fn start(state: Arc<AppState>) {
    if let Ok(db) = open_gxserver_database(&state.paths) {
        let _ = store::load(&db);
    }
    tokio::spawn(async move {
        let mut shown: HashMap<Key, Vec<String>> = HashMap::new();
        let mut cleaned: Option<Instant> = None;
        let mut reports = HashMap::new();
        while !is_quitting() {
            let clean = cleaned.is_none_or(|at| at.elapsed() >= WITHOUT_ANY);
            if clean {
                cleaned = Some(Instant::now());
            }
            let worker = state.clone();
            let (told, seen) = tokio::task::spawn_blocking(move || {
                let Ok(db) = open_gxserver_database(&worker.paths) else {
                    return (Vec::new(), reports);
                };
                if clean {
                    clean_up(&db, &worker.paths);
                }
                let told = look(
                    &db,
                    &worker.paths,
                    worker.metadata.server_id.as_str(),
                    &mut reports,
                );
                (told, reports)
            })
            .await
            .unwrap_or_default();
            reports = seen;
            if is_quitting() {
                break;
            }
            for (project_id, session_id) in &told {
                crate::session_chat_queue_runtime::broadcast_session_chat_queue_state(
                    &state, project_id, session_id,
                );
            }
            // Every open view of a chat whose list changed, by whoever.
            let mut now: HashMap<Key, Vec<String>> = HashMap::new();
            for kept in store::active() {
                if kept.runner.is_some() && kept.stop.is_none() {
                    now.entry((kept.project_id, kept.session_id))
                        .or_default()
                        .push(kept.id);
                }
            }
            let changed: HashSet<&Key> = shown
                .keys()
                .chain(now.keys())
                .filter(|key| shown.get(*key) != now.get(*key))
                .collect();
            for (project_id, session_id) in changed {
                crate::server::republish_session_chat(&state, project_id, session_id);
            }
            shown = now;
            let wait = if store::active().is_empty() {
                WITHOUT_ANY
            } else {
                EVERY
            };
            let _ = tokio::time::timeout(wait, LOOK.notified()).await;
        }
    });
}

/// One round over every kept command; the chats that got a message.
pub(super) fn look(
    db: &Connection,
    paths: &GxserverPaths,
    server_id: &str,
    reports: &mut HashMap<String, Instant>,
) -> Vec<Key> {
    let repository = DomainRepository::new(db, server_id);
    let mut told = Vec::new();
    let Ok(active) = store::load(db) else {
        return told;
    };
    reports.retain(|id, _| active.iter().any(|kept| kept.id == *id));
    for kept in active {
        if is_quitting() {
            break;
        }
        // One that could not be settled now (the queue is full, the database busy) is tried again.
        if let Ok(Some(chat)) = look_at(db, &repository, paths, &kept, reports) {
            told.push(chat);
        }
    }
    told
}

/// The chat that got the result, if any.
pub(super) fn look_at(
    db: &Connection,
    repository: &DomainRepository<'_>,
    paths: &GxserverPaths,
    kept: &Kept,
    reports: &mut HashMap<String, Instant>,
) -> Result<Option<Key>, DomainStateError> {
    let folder = folder(paths, &kept.id);
    let now = now_ms();
    let Some(runner) = &kept.runner else {
        // Nothing has run: whoever wanted it gave up, or is told so by `ghostex wait` itself.
        if (kept.stop.is_some() || now - kept.started_at_ms > STARTING_MS)
            && store::forget(db, &kept.id)?
        {
            let _ = std::fs::remove_dir_all(&folder);
        }
        return Ok(None);
    };
    if !runner.is_there() {
        let ending = read_ending(&folder);
        if ending.is_none() || reports.contains_key(&kept.id) {
            end_without_runner(runner);
        }
        let ended_at = ended_at_ms(&folder).map_or(now, |at| at.min(now));
        return settle(db, kept, ending.as_ref(), repository, &folder, ended_at);
    }
    // A runner normally exits just after writing. Measure from the first sight
    // of the file, independent of its timestamp or any subsequent rewrites.
    if folder.join(super::RESULT_FILE).symlink_metadata().is_ok() {
        reports.entry(kept.id.clone()).or_insert_with(Instant::now);
    }
    let session = repository.get_session(&kept.project_id, &kept.session_id)?;
    match &session {
        None => {
            store::stop(db, &kept.id, StopBy::Gone)?;
        }
        Some(session) if is_closed(session) => {
            store::stop(db, &kept.id, StopBy::Closed)?;
        }
        Some(_) => {}
    }
    if kept.stop.is_some_and(|(_, at)| now - at > ENDING_MS)
        || reports
            .get(&kept.id)
            .is_some_and(|at| at.elapsed() >= Duration::from_millis(ENDING_MS as u64))
    {
        end_without_runner(runner);
    }
    Ok(None)
}

fn is_closed(session: &Value) -> bool {
    crate::presentation::effective_lifecycle_state(session) == "stopped"
}

/// Ends the row and puts the message in line for the chat, in one write: after a crash in between
/// either both are there or neither, and then the next round does it.
fn settle(
    db: &Connection,
    kept: &Kept,
    ending: Option<&Ending>,
    repository: &DomainRepository<'_>,
    folder: &Path,
    ended_at_ms: i64,
) -> Result<Option<Key>, DomainStateError> {
    let output = output_for(folder);
    let delivered = store::end(db, &kept.id, |db, kept| {
        let Some(text) = text_for(kept, ending, &output, ended_at_ms) else {
            return Ok(None);
        };
        let (project_id, session_id) = (&kept.project_id, &kept.session_id);
        // Read inside the write transaction so a close or deletion cannot slip in
        // between this check and the enqueue.
        let Some(session) = repository.get_session(project_id, session_id)? else {
            return Ok(None);
        };
        // A closed chat's message comes back paused even if the chat is already
        // restored (CDXC:SessionChat 2026-12-26 in session_chat_queue_stranded.rs).
        let closed = is_closed(&session) || matches!(kept.stop, Some((StopBy::Closed, _)));
        let message = crate::session_chat_queue::enqueue_session_chat_prompt(
            db, project_id, session_id, &text, false,
        )?;
        if closed {
            crate::session_chat_queue::set_prompt_paused(
                db,
                project_id,
                session_id,
                &message.id,
                true,
            )?;
        }
        Ok(Some((project_id.clone(), session_id.clone())))
    })?;
    Ok(delivered.flatten())
}

/// Removes what ended a week ago, and folders no row names any more.
fn clean_up(db: &Connection, paths: &GxserverPaths) {
    if !std::fs::symlink_metadata(all_folders(paths)).is_ok_and(|meta| meta.is_dir()) {
        return;
    }
    for id in store::take_old(db).unwrap_or_default() {
        let _ = std::fs::remove_dir_all(folder(paths, &id));
    }
    // A command registers its row before making its folder. List the folders
    // first so a command starting during cleanup never loses its output.
    let entries: Vec<_> = std::fs::read_dir(all_folders(paths))
        .into_iter()
        .flatten()
        .flatten()
        .collect();
    let Ok(known) = store::all_ids(db) else {
        return;
    };
    for entry in entries {
        let name = entry.file_name();
        if !known.iter().any(|id| name == id.as_str()) {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

fn move_pending() -> DomainStateError {
    DomainStateError::bad_request(
        "A background result is still pending. Try moving the chat again shortly.".to_string(),
    )
}

/// Without consent, refuse a move that could leave a result behind. With consent,
/// stop the commands and wait for their results before packing the queue.
pub(crate) async fn stop_for_move(
    state: &Arc<AppState>,
    project_id: &str,
    session_id: &str,
    may_stop: bool,
) -> Result<(), DomainStateError> {
    if !store::owes_result(project_id, session_id) {
        return Ok(());
    }
    if !may_stop {
        return Err(move_pending());
    }
    let (worker, project, session) = (
        state.clone(),
        project_id.to_string(),
        session_id.to_string(),
    );
    tokio::task::spawn_blocking(move || {
        let db = open_gxserver_database(&worker.paths).map_err(|_| move_pending())?;
        store::stop_all(&db, &project, &session, StopBy::Moved)
    })
    .await
    .map_err(|_| move_pending())??;
    let until = Instant::now() + Duration::from_millis(ENDING_MS as u64 + 10_000);
    while store::owes_result(project_id, session_id) {
        if Instant::now() >= until {
            return Err(move_pending());
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    Ok(())
}
