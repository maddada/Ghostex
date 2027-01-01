//! The move the main computer runs: it pulls every GBot (or the chosen ones) from one of the user's
//! computers. That computer pauses their routines, each GBot finishes the reply it is giving (up to
//! ten minutes, then it moves anyway), its rows and files come over, it lands here, and the other
//! computer closes its chats and keeps its folder aside. While that computer is off the move waits
//! and goes on by itself once it is back.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use serde_json::{json, Value};

use crate::connected_computers::ConnectedComputer;
use crate::domain::{DomainRepository, DomainStateError};
use crate::server::AppState;
use crate::storage::open_gxserver_database;

use super::state::{self, BotProgress, MoveJob};

/// How long a GBot may go on replying before it moves anyway (user, Q1249: "Up to 10 minutes,
/// then it is stopped and moved").
const FINISH_WAIT_MS: u64 = 10 * 60 * 1000;
const RETRY: Duration = Duration::from_secs(15);

static RUNNING: AtomicBool = AtomicBool::new(false);
static SETTLING: AtomicBool = AtomicBool::new(false);

fn call(peer: &ConnectedComputer, op: &str, extra: Value) -> Result<Value, DomainStateError> {
    let mut main = json!({ "op": op });
    if let (Some(main), Some(extra)) = (main.as_object_mut(), extra.as_object()) {
        main.extend(extra.clone());
    }
    super::super::computer::call_computer(
        peer,
        super::super::GBOTS_REMOTE_ENDPOINT,
        json!({ "main": main }),
    )
}

/// Starts (or restarts) the move from `from`, here on the main computer.
pub(super) fn start(
    state: &AppState,
    from: &str,
    from_name: Option<&str>,
    bots: Option<Vec<String>>,
) -> Result<(), DomainStateError> {
    if from == state.metadata.server_id {
        return Err(DomainStateError::bad_request(
            "Those GBots already live on your main computer.",
        ));
    }
    let name = from_name
        .map(str::to_string)
        .or_else(|| {
            super::status::group(state)
                .computers
                .into_iter()
                .find(|computer| computer.server_id == from)
                .map(|computer| computer.name)
        })
        .unwrap_or_else(|| "your other computer".to_string());
    state::update(&state.paths, |main| {
        let same = main.job.as_ref().is_some_and(|job| job.from == from);
        if !same {
            main.job = Some(MoveJob {
                from: from.to_string(),
                from_name: name,
                bots,
                started_at_ms: state::now_ms(),
                began_at_ms: None,
                state: "moving".to_string(),
                message: None,
                progress: Vec::new(),
            });
        } else if let Some(job) = main.job.as_mut() {
            job.state = "moving".to_string();
            job.message = None;
        }
        main.move_later.remove(from);
        main.still_paused.remove(from);
    });
    resume(state);
    Ok(())
}

/// Stops the move; the other computer runs the paused routines again when it can be reached.
pub(super) fn cancel(state: &AppState) {
    let job = state::update(&state.paths, |main| main.job.take());
    if let Some(job) = job {
        // Without this the routines stayed paused for good when that computer was off, which is
        // when a waiting move gets cancelled.
        if !run_routines_again(&job.from) {
            state::update(&state.paths, |main| main.still_paused.insert(job.from));
            resume(state);
        }
    }
    super::status::refresh_soon();
}

/// Tells `server_id` its GBots stay there; `false` when it could not be told.
fn run_routines_again(server_id: &str) -> bool {
    reach(server_id).is_some_and(|peer| call(&peer, "moveAbort", json!({})).is_ok())
}

/// Tells the computers a cancelled move left with paused routines, as soon as each answers.
fn settle_cancelled(state: &Arc<AppState>) {
    loop {
        let waiting = state::read(&state.paths).still_paused;
        if waiting.is_empty() {
            return;
        }
        // Another main computer may be moving those GBots now, and it pauses them itself.
        if super::status::main_computer(state).is_some_and(|main| !main.this_computer) {
            state::update(&state.paths, |main| main.still_paused.clear());
            return;
        }
        for server_id in waiting {
            if run_routines_again(&server_id) {
                state::update(&state.paths, |main| main.still_paused.remove(&server_id));
            }
        }
        std::thread::sleep(RETRY);
    }
}

fn reach(server_id: &str) -> Option<ConnectedComputer> {
    crate::connected_computers::find(server_id).filter(|peer| peer.agent_access)
}

/// Runs the saved move, if there is one and nothing runs it yet (after a restart too).
pub(crate) fn resume(state: &AppState) {
    if !state::read(&state.paths).still_paused.is_empty() && !SETTLING.swap(true, Ordering::SeqCst)
    {
        match super::super::computer::app_state() {
            Some(state) => {
                std::thread::spawn(move || {
                    settle_cancelled(&state);
                    SETTLING.store(false, Ordering::SeqCst);
                });
            }
            None => SETTLING.store(false, Ordering::SeqCst),
        }
    }
    if state::read(&state.paths).job.is_none() || RUNNING.swap(true, Ordering::SeqCst) {
        return;
    }
    let Some(state) = super::super::computer::app_state() else {
        RUNNING.store(false, Ordering::SeqCst);
        return;
    };
    std::thread::spawn(move || {
        run(&state);
        RUNNING.store(false, Ordering::SeqCst);
    });
}

fn save(state: &AppState, change: impl FnOnce(&mut MoveJob)) {
    state::update(&state.paths, |main| {
        if let Some(job) = main.job.as_mut() {
            change(job);
        }
    });
}

fn set_bot(state: &AppState, bot_id: &str, bot_state: &str, note: Option<String>) {
    save(state, |job| {
        if let Some(bot) = job.progress.iter_mut().find(|bot| bot.bot_id == bot_id) {
            bot.state = bot_state.to_string();
            bot.note = note;
        }
    });
}

fn run(state: &Arc<AppState>) {
    loop {
        let Some(job) = state::read(&state.paths).job else {
            return;
        };
        if job.state == "failed" {
            return;
        }
        // The main computer changed meanwhile: this one no longer takes GBots.
        if !super::status::main_computer(state).is_some_and(|main| main.this_computer) {
            cancel(state);
            return;
        }
        let Some(peer) = reach(&job.from) else {
            save(state, |job| job.state = "waiting".to_string());
            std::thread::sleep(RETRY);
            continue;
        };
        match step(state, &peer, &job) {
            Ok(true) => {
                state::update(&state.paths, |main| {
                    main.done = main.job.take().filter(|job| !job.progress.is_empty());
                });
                super::status::refresh_soon();
                return;
            }
            Ok(false) => std::thread::sleep(Duration::from_secs(5)),
            Err(error) if error.code == "computerNotConnected" => {
                save(state, |job| job.state = "waiting".to_string());
                std::thread::sleep(RETRY);
            }
            Err(error) => {
                save(state, |job| {
                    job.state = "failed".to_string();
                    job.message = Some(card_line(&error));
                });
                return;
            }
        }
    }
}

/// What the card "GBots didn't move" says. Ghostex's own faults carry raw text, which goes to the
/// log; the other computer deletes a GBot only after it landed here, so nothing is lost.
fn card_line(error: &DomainStateError) -> String {
    if error.code != "internalError" {
        return error.message.clone();
    }
    eprintln!("[gbots] the move stopped: {}", error.message);
    "Nothing was lost. Press Try Again, or restart Ghostex if it keeps happening.".to_string()
}

/// One pass of the move; `true` once every GBot landed.
fn step(
    state: &AppState,
    peer: &ConnectedComputer,
    job: &MoveJob,
) -> Result<bool, DomainStateError> {
    save(state, |job| job.state = "moving".to_string());
    let began = match job.began_at_ms {
        Some(began) => began,
        None => {
            let listed = call(peer, "moveBegin", json!({ "bots": job.bots }))?;
            let progress: Vec<BotProgress> = listed["bots"]
                .as_array()
                .map(|bots| {
                    bots.iter()
                        .map(|bot| BotProgress {
                            bot_id: bot["botId"].as_str().unwrap_or_default().to_string(),
                            name: bot["name"].as_str().unwrap_or_default().to_string(),
                            state: "waiting".to_string(),
                            note: None,
                        })
                        .collect()
                })
                .unwrap_or_default();
            let now = state::now_ms();
            save(state, |job| {
                job.began_at_ms = Some(now);
                job.progress = progress;
            });
            now
        }
    };
    let progress = state::read(&state.paths)
        .job
        .map(|job| job.progress)
        .unwrap_or_default();
    let mut all_done = true;
    for bot in progress.iter().filter(|bot| bot.state != "moved") {
        let busy = call(peer, "moveBusy", json!({ "bot": bot.bot_id }))
            .map(|answer| answer["busy"] == true)
            .unwrap_or(false);
        if busy && state::now_ms().saturating_sub(began) < FINISH_WAIT_MS {
            set_bot(state, &bot.bot_id, "finishing", None);
            all_done = false;
            continue;
        }
        set_bot(state, &bot.bot_id, "moving", None);
        let note = move_one(state, peer, &bot.bot_id)?;
        set_bot(state, &bot.bot_id, "moved", note);
    }
    Ok(all_done)
}

/// Moves one GBot; answers a note for the card when something stayed behind or it was renamed.
fn move_one(
    state: &AppState,
    peer: &ConnectedComputer,
    bot_id: &str,
) -> Result<Option<String>, DomainStateError> {
    let bundle = call(peer, "moveExport", json!({ "bot": bot_id }))?;
    let mut files = BTreeMap::new();
    let mut left_behind = Vec::new();
    for file in bundle["files"].as_array().cloned().unwrap_or_default() {
        let root = file["root"].as_str().unwrap_or_default().to_string();
        let path = file["path"].as_str().unwrap_or_default().to_string();
        if file["size"].as_u64().unwrap_or_default() > super::bundle::FILE_MAX_BYTES {
            left_behind.push(path);
            continue;
        }
        let answer = call(
            peer,
            "moveFile",
            json!({ "bot": bot_id, "root": root, "path": path }),
        )?;
        let bytes = answer["data"]
            .as_str()
            .and_then(|data| base64::engine::general_purpose::STANDARD.decode(data).ok())
            .ok_or_else(|| DomainStateError {
                code: "unavailable",
                message: format!(
                    "Couldn't copy {path} from {}. Press Try Again to carry on.",
                    peer.name
                ),
            })?;
        files.insert((root, path), bytes);
    }
    let db = open_gxserver_database(&state.paths).map_err(|error| DomainStateError {
        code: "internalError",
        message: format!("SQLite gxserver state error: {error}"),
    })?;
    let repository = DomainRepository::new(&db, &state.metadata.server_id);
    let landed = super::bundle::land(state, &db, &repository, &bundle, &files, &peer.server_id)?;
    call(peer, "moveFinish", json!({ "bot": bot_id }))?;
    let mut notes = Vec::new();
    if landed.renamed {
        notes.push(format!("Now called {}", landed.name));
    }
    if !left_behind.is_empty() {
        notes.push(format!(
            "{} large file{} stayed on {}",
            left_behind.len(),
            if left_behind.len() == 1 { "" } else { "s" },
            peer.name
        ));
    }
    Ok((!notes.is_empty()).then(|| notes.join("; ")))
}
