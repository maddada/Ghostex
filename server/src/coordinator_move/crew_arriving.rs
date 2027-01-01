//! The computer a worker goes to (crew.rs): its coordinator is here already. The worker's code comes
//! first, into a worktree of its own, then its chat; it opens once the other computer let go
//! (arriving.rs), and only then it counts as this computer's.

use std::path::{Path, PathBuf};

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use rusqlite::{Connection, Transaction, TransactionBehavior};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::arriving::{self, As, Plan, Writes};
use super::code::{self, Here, Was};
use super::crew::{self, Became, Folder, News};
use super::crew_leaving::{self, Code, Known, Load};
use super::ledger::{self, Incoming, Move, Place, State, With};
use super::parcel::{self, Parcel};
use super::{durable, internal, records, refuse, workers, Key, Result};
use crate::coordinators::{self, Allowed, RemoteThreadRecord};
use crate::domain::{DomainRepository, DomainStateError};
use crate::joined_chat::computer::{self, Pack};
use crate::joined_chat::record::JoinedChat;
use crate::joined_chat::role::{NewAgent, Role};
use crate::joined_chat::{history, lead_in, leave, switch};
use crate::server::{read_session_text, AppState};

/// The worker as it is on this computer until it opens, in the move's file.
#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Arrived {
    load: Load,
    joined: JoinedChat,
    /// The conversation so far, for its agent.
    said: Option<String>,
    /// Its folders here, in the order of `load.places`.
    folders: Vec<Here>,
}

/// Its folders here while the move goes on: a try that broke off is cleaned up by the next one.
fn made_key(move_id: &str) -> String {
    format!("coordinatorCrewMade:{move_id}")
}

/// A folder of a move under way.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Made {
    project: String,
    now: Here,
    /// How it was before: one its worker left here once and that went on.
    before: Option<Here>,
}

fn made(db: &Connection, move_id: &str) -> Result<Vec<Made>> {
    let kept = coordinators::read_metadata(db, &made_key(move_id))?;
    match kept.get("folders") {
        None => Ok(Vec::new()),
        Some(folders) => serde_json::from_value(folders.clone()).map_err(internal),
    }
}

fn no_longer_made(db: &Connection, move_id: &str) -> Result<()> {
    db.execute("DELETE FROM metadata WHERE key = ?1", [made_key(move_id)])
        .map(|_| ())
        .map_err(internal)
}

/// The worker doesn't come: its folders here go, and one that went on is as before again.
pub(super) fn undo(db: &Connection, move_id: &str) {
    for made in made(db, move_id).unwrap_or_default() {
        match &made.before {
            None => code::remove(Path::new(&made.project), &made.now),
            Some(before) => {
                let place = code::Place {
                    path: before.there.clone(),
                    branch: before.branch.clone(),
                    head: before.head.clone(),
                    kept: before.kept.clone(),
                    tree: before.tree.clone(),
                    ..code::Place::default()
                };
                let _ = code::bring_to(&made.now, &place);
            }
        }
    }
    let _ = no_longer_made(db, move_id);
}

fn project_folder(db: &Connection, server_id: &str, project_id: &str) -> Result<PathBuf> {
    let project = DomainRepository::new(db, server_id)
        .get_project(project_id)?
        .ok_or_else(|| DomainStateError::not_found("its project isn't there"))?;
    let path = project["path"].as_str().unwrap_or_default();
    match Path::new(path).join(".git").exists() {
        true => Ok(PathBuf::from(path)),
        false => Err(refuse("its project has no git repository there")),
    }
}

/// How it starts here: with its own agent and model, or it stays.
fn comes_as(load: &Load, folders: &[Here], coordinator: &Key) -> As {
    let mut runtime = load.questions.clone();
    runtime.extend(load.marks.clone());
    runtime.insert(
        coordinators::STARTED_BY_COORDINATOR_KEY.to_string(),
        json!({ "coordinatorProjectId": coordinator.0, "coordinatorSessionId": coordinator.1 }),
    );
    let mut asked = Map::new();
    let is_on = |name: &str| load.marks.get(name) == Some(&json!(true));
    for (mark, param) in [
        ("markedHandovers", "markedHandovers"),
        (
            coordinators::READ_ONLY_THREAD_KEY,
            coordinators::READ_ONLY_THREAD_PARAM,
        ),
        (
            crate::agents::codex_lean::COORDINATOR_THREAD_KEY,
            crate::agents::codex_lean::COORDINATOR_THREAD_KEY,
        ),
    ] {
        if is_on(mark) {
            asked.insert(param.to_string(), json!(true));
        }
    }
    if let Some(models) = load.marks.get(coordinators::THREAD_MODELS_KEY) {
        asked.insert(coordinators::THREAD_MODELS_KEY.to_string(), models.clone());
    }
    if let Some(account) = &load.account {
        asked.insert("account".into(), json!(account.id));
        asked.insert("accountUserNamed".into(), json!(true));
    }
    if !folders.is_empty() {
        let folders: Vec<&str> = folders.iter().map(|here| here.path.as_str()).collect();
        runtime.insert(crew::CAME_WITH_KEY.to_string(), json!(folders));
    }
    if let Some(here) = folders.iter().find(|here| here.there == load.works_in) {
        let below = Path::new(&here.path).join(&load.below);
        let cwd = Some(below).filter(|below| !load.below.is_empty() && below.is_dir());
        let cwd = cwd.unwrap_or_else(|| PathBuf::from(&here.path));
        asked.insert("cwd".into(), json!(cwd));
        if load.own_worktree {
            runtime.insert(
                crate::worktree_sessions::WORKTREE_SESSION_RUNTIME_KEY.to_string(),
                crate::worktree_sessions::worktree_session_marker_value(
                    &here.branch,
                    &here.path,
                    &load.chat.title,
                    &coordinators::now_iso(),
                ),
            );
        }
    }
    As {
        called: "worker",
        runtime,
        asked,
        exactly: true,
    }
}

/// While it still works on the other computer: why it can't come, and which of its commits are here
/// already.
pub(super) fn there(
    state: &AppState,
    db: &Connection,
    project_id: &str,
    called: &str,
    look: &Value,
) -> Result<Value> {
    let server_id = state.metadata.server_id.as_str();
    let refused = |why: String| Ok(json!({ "stays": why, "have": [] }));
    let folder = match project_folder(db, server_id, project_id) {
        Ok(folder) => folder,
        Err(error) => return refused(error.message),
    };
    let mut chat: Pack = serde_json::from_value(look["chat"].clone()).map_err(internal)?;
    chat.to_name = called.to_string();
    let code: Code = serde_json::from_value(look["code"].clone()).map_err(internal)?;
    let allowed: Allowed = serde_json::from_value(look["approval"].clone()).unwrap_or_default();
    let load = Load {
        chat,
        account: serde_json::from_value(look["account"].clone()).map_err(internal)?,
        ..Load::default()
    };
    if let Some(account) = load
        .account
        .as_ref()
        .filter(|account| !account.is_ready(db))
    {
        return refused(format!(
            "it is bound to the account {}, which isn't signed in on {called}",
            account.name
        ));
    }
    let as_it_is = comes_as(&load, &[], &Key::default());
    if let Err(error) = arriving::plan(db, server_id, project_id, &load.chat, &as_it_is, allowed) {
        return refused(error.message);
    }
    let known: Vec<String> = (code.places.iter())
        .flat_map(|place| place.known.iter().chain([&place.head]).cloned())
        .collect();
    let have = code::has(&folder, &known);
    // Without one commit both have, the other computer sends the project's whole history.
    let strange = (code.places.iter())
        .find(|place| !place.known.is_empty() && !place.known.iter().any(|it| have.contains(it)));
    if let Some(place) = strange {
        return refused(format!(
            "{called} doesn't have the commits {} is based on. Fetch there first",
            place.branch
        ));
    }
    Ok(json!({ "stays": null, "have": have }))
}

/// Its commits so far, while it still works there.
pub(super) fn ahead(
    state: &AppState,
    db: &Connection,
    project_id: &str,
    sent: &Value,
) -> Result<Value> {
    let folder = project_folder(db, &state.metadata.server_id, project_id)?;
    let places: Vec<code::Place> =
        serde_json::from_value(sent["places"].clone()).map_err(internal)?;
    let bundles: Vec<String> = serde_json::from_value(sent["bundles"].clone()).map_err(internal)?;
    unpack(&folder, &places, &bundles)?;
    let kept: Vec<String> = places.into_iter().map(|place| place.kept).collect();
    Ok(json!({ "have": code::has(&folder, &kept) }))
}

fn unpack(folder: &Path, places: &[code::Place], bundles: &[String]) -> Result<()> {
    if places.len() != bundles.len() {
        return Err(internal("its code didn't come whole"));
    }
    for (place, bundle) in places.iter().zip(bundles) {
        let bundle = BASE64.decode(bundle).map_err(internal)?;
        code::unpack(folder, place, &bundle).map_err(refuse)?;
    }
    Ok(())
}

/// Step 2. Takes everything in without opening it. The same move again answers what it has.
pub(super) fn receive(
    state: &AppState,
    parcel: Parcel,
    project_id: &str,
    chat: Option<&str>,
) -> Result<Value> {
    let server_id = state.metadata.server_id.as_str();
    let from = Place::of(&parcel.from);
    if from.server_id == server_id {
        return Err(refuse("This worker is on that computer already."));
    }
    let _one = arriving::one_at_a_time();
    let db = switch::open(state)?;
    let path = parcel::file(state, &parcel.move_id)?;
    let load: Load = parcel.open()?;
    if ledger::find(&db, &parcel.move_id)?.is_none() {
        // Before it claims anything here.
        let thread = led_here(&db, &from)?;
        let its = comes_as(&load, &[], &coordinator_of(&thread));
        arriving::plan(&db, server_id, project_id, &load.chat, &its, load.approval)?;
        project_folder(&db, server_id, project_id)?;
    }
    let incoming = Incoming {
        id: &parcel.move_id,
        secret_hash: &parcel.key_hash,
        seal: &parcel.seal,
        counts: &parcel.counts,
        line: &parcel.line,
        from: &from,
    };
    let worker = (from.project_id.clone(), from.session_id.clone());
    let row = durable::write(&db, |step| {
        if ledger::find(step, &parcel.move_id)?.is_none() {
            let coordinator = coordinator_of(&led_here(step, &from)?);
            // Its coordinator went on without it (crew.rs `give_up`).
            if !crew::follows(step, &coordinator, &from.server_id, &worker)? {
                return Err(refuse("its coordinator doesn't wait for it any more"));
            }
        }
        ledger::receive(step, &incoming, |db| {
            let id = DomainRepository::new(db, server_id).keep_session_id(project_id, chat)?;
            Ok((project_id.to_string(), id))
        })
    })?;
    if row.state == State::Received && !path.is_file() {
        // An earlier try that didn't get to its end.
        undo(&db, &row.id);
        if let Err(error) = take_in(state, &db, &row, load, &path) {
            undo(&db, &row.id);
            return Err(error);
        }
    }
    Ok(arriving::answer(state, &row))
}

/// The link of the worker at `from` to its coordinator here.
fn led_here(db: &Connection, from: &Place) -> Result<RemoteThreadRecord> {
    let its = |thread: &RemoteThreadRecord| {
        thread.server_id == from.server_id
            && thread.project_id == from.project_id
            && thread.session_id == from.session_id
    };
    (coordinators::list_remote_threads(db)?.into_iter())
        .find(its)
        .ok_or_else(|| refuse("its coordinator doesn't lead it any more"))
}

fn coordinator_of(thread: &RemoteThreadRecord) -> Key {
    (
        thread.coordinator_project_id.clone(),
        thread.coordinator_session_id.clone(),
    )
}

/// Makes the folders of the worker here. One it left here once, and that nobody touched since, goes
/// on; any other is left alone and it gets a new one beside it.
fn make_folders(state: &AppState, db: &Connection, row: &Move, load: &Load) -> Result<Vec<Here>> {
    let server_id = state.metadata.server_id.as_str();
    let project = project_folder(db, server_id, &row.key.0)?;
    let mut all: Vec<Made> = Vec::new();
    for place in &load.places {
        let earlier = (place.was.iter()).find(|was| was.server_id == server_id);
        let left = match earlier {
            Some(was) if Path::new(&was.path).is_dir() => crew_leaving::known(db, &was.path)?.left,
            _ => None,
        };
        let mut instead = String::new();
        let on = left.and_then(|left| match code::bring_to(&left, place) {
            Ok(now) => Some((now, left)),
            Err(why) => {
                instead = why;
                None
            }
        });
        let (now, before) = match on {
            Some((now, before)) => (now, Some(before)),
            None => {
                let beside = earlier.is_some();
                let now = code::make(&project, place, &row.other.computer, beside);
                (now.map_err(refuse)?, None)
            }
        };
        let now = Here {
            there: place.path.clone(),
            instead,
            ..now
        };
        all.push(Made {
            project: project.to_string_lossy().into_owned(),
            now,
            before,
        });
        // After each: a computer that goes off here finds what to clean up.
        coordinators::write_metadata(db, &made_key(&row.id), &json!({ "folders": all }))?;
    }
    Ok(all.into_iter().map(|made| made.now).collect())
}

fn take_in(
    state: &AppState,
    db: &Connection,
    row: &Move,
    mut load: Load,
    path: &Path,
) -> Result<()> {
    let server_id = state.metadata.server_id.as_str();
    let data_dir = &state.paths.app_data_dir;
    let project = project_folder(db, server_id, &row.key.0)?;
    unpack(&project, &load.places, &load.bundles)?;
    load.bundles.clear();
    let folders = make_folders(state, db, row, &load)?;

    let folder = history::folder(data_dir, &row.key.0, &row.key.1);
    if folder.exists() {
        std::fs::remove_dir_all(&folder).map_err(internal)?;
    }
    let mut landed = computer::land(state, &row.key.0, &row.key.1, &mut load.chat)?;
    load.chat.has_landed();
    let plan = its_plan(state, db, row, &load, &folders)?;
    let session = DomainRepository::new(db, server_id).kept_session_row(
        &plan.project,
        &plan.params,
        &row.key.1,
    )?;
    let works_in = read_session_text(&session, "cwd").map(PathBuf::from);
    let handover = leave::write_handover(
        data_dir,
        &session,
        &mut landed.joined,
        works_in.as_deref(),
        None,
    )?;
    let said = handover.map(|handover| {
        lead_in::for_moved_chat(
            &load.chat.title,
            &format!("the computer {}", row.other.computer),
            &handover.recent,
            handover.whole.as_deref(),
        )
    });
    load.chat.asks.check_pages(state)?;
    let arrived = Arrived {
        said,
        joined: landed.joined,
        folders,
        load,
    };
    {
        // Once for a try, as with a coordinator.
        let _writes = Writes::begin();
        let trial =
            Transaction::new_unchecked(db, TransactionBehavior::Immediate).map_err(internal)?;
        put_in(state, &trial, row, &arrived, false)?;
    }
    crate::storage::release_fair_busy_turn();
    arriving::sync_all(&folder)?;
    parcel::save(path, &arrived)
}

fn its_plan(
    state: &AppState,
    db: &Connection,
    row: &Move,
    load: &Load,
    folders: &[Here],
) -> Result<Plan> {
    let thread = led_here(db, &row.other)?;
    let its = comes_as(load, folders, &coordinator_of(&thread));
    let server_id = state.metadata.server_id.as_str();
    arriving::plan(db, server_id, &row.key.0, &load.chat, &its, load.approval)
}

fn news<'a>(load: &'a Load, folders: &'a [Here], works_in: &'a str) -> News<'a> {
    let folders = (load.places.iter().zip(folders)).map(|(place, here)| Folder {
        there: &place.path,
        here: &here.path,
        branch: &here.branch,
        branch_there: &place.branch,
        instead: &here.instead,
    });
    News {
        from: &load.chat.from_name,
        to: &load.chat.to_name,
        works_in,
        folders: folders.collect(),
        left: load.left.clone(),
        stopped: &load.stopped,
    }
}

/// Makes the worker in its chat `row.key`, in the caller's transaction: its row, its link to its
/// coordinator, everything of its chat and what it is told. All of it, or nothing.
fn put_in(
    state: &AppState,
    db: &Connection,
    row: &Move,
    arrived: &Arrived,
    for_good: bool,
) -> Result<()> {
    let server_id = state.metadata.server_id.as_str();
    let repository = DomainRepository::new(db, server_id);
    let load = &arrived.load;
    let thread = led_here(db, &row.other)?;
    let coordinator = coordinator_of(&thread);
    let plan = its_plan(state, db, row, load, &arrived.folders)?;
    let session = repository.kept_session_row(&plan.project, &plan.params, &row.key.1)?;
    repository.insert_kept_session(&session)?;
    let session =
        crate::agents::apply_created_session_identity(&repository, &session, &plan.params)?;

    let its = (
        row.other.server_id.clone(),
        row.other.project_id.clone(),
        row.other.session_id.clone(),
    );
    coordinators::unlink_remote_thread(db, &its)?;
    let unreported = workers::link_arrived(db, &row.key, &thread, load.reply.as_deref())?;
    if let Some(words) = unreported.filter(|_| !load.stopped.goes_on()) {
        let title = &load.chat.title;
        let text = format!("From your worker “{title}”, before it moved here:\n\n{words}");
        crew::put_last(db, &coordinator, &text)?;
    } else if load.stopped.goes_on() {
        // Started again below, so its next end is one to report.
        workers::is_at_work(db, &row.key)?;
    }
    records::name_worker(db, &coordinator, &its, &row.key)?;
    // The brief it starts with here (joined_chat/role.rs `thread_brief`) holds today's rules.
    coordinators::record_thread_rules(db, &row.key, &coordinator, true)?;
    let later = coordinators::words_follow(
        db,
        &coordinators::remote_words_key(&its),
        &row.key,
        &load.unsent,
    )?;
    for words in later {
        let title = &load.chat.title;
        let text = format!("From your worker “{title}”, before it moved here:\n\n{words}");
        crew::put_last(db, &coordinator, &text)?;
    }
    if let Some(role) = &load.standing_role {
        crate::agents::standing_role::write_standing_role(db, &row.key, role, None)?;
    }

    let to = NewAgent {
        family: &plan.family,
        session: &session,
        returning: false,
    };
    let role =
        Role::of(db, &session).told(state, db, &plan.project, &session, &to, &arrived.joined)?;
    let cwd = read_session_text(&session, "cwd")
        .or_else(|| plan.project["path"].as_str().map(str::to_string))
        .unwrap_or_default();
    let news = news(load, &arrived.folders, &cwd);
    let said = lead_in::with_line(arrived.said.clone(), &news.place());
    let said = lead_in::with_role(role, Some(said));
    let mut counts = arriving::put_chat_in(
        state,
        db,
        row,
        &load.chat,
        &session,
        &arrived.joined,
        said,
        for_good,
    )?;
    if let Some(message) = news.message() {
        crew::put_first(db, &row.key, &message)?;
    }
    for (place, here) in load.places.iter().zip(&arrived.folders) {
        let mut was = place.was.clone();
        was.retain(|was| was.server_id != row.other.server_id && was.server_id != server_id);
        was.push(Was {
            server_id: row.other.server_id.clone(),
            path: place.path.clone(),
        });
        crew_leaving::know(db, &here.path, &Known { left: None, was })?;
    }
    no_longer_made(db, &row.id)?;
    let chat = format!("{server_id}:{}:{}", row.key.0, row.key.1);
    let worker = (row.other.project_id.clone(), row.other.session_id.clone());
    let came = Became::Came(&chat);
    crew::settle(db, &coordinator, &row.other.server_id, &worker, came)?;

    counts.insert("folders".into(), json!(arrived.folders.len()));
    for name in [ledger::WORKER, "stopped"] {
        counts.insert(name.into(), row.counts[name].clone());
    }
    arriving::nothing_is_missing(&row.counts, &counts)
}

/// Step 4, for a worker (arriving.rs `open`).
pub(super) fn open_here(
    state: &AppState,
    db: &Connection,
    row: Move,
    secret: Option<&str>,
) -> Result<(Move, Option<Plan>)> {
    let path = parcel::file(state, &row.id)?;
    let mut arrived = Arrived::default();
    if row.state == State::Received {
        arrived = parcel::load(&path)?.ok_or_else(|| DomainStateError {
            code: ledger::NOT_KNOWN_CODE,
            message: "The worker didn't come whole.".to_string(),
        })?;
    }
    let with = secret.map_or(With::TheUsersWord, With::Secret);
    // Read before its link is made anew below.
    let plan = match row.state {
        State::Received => its_plan(state, db, &row, &arrived.load, &arrived.folders).ok(),
        _ => None,
    };
    let opened = {
        let _writes = Writes::begin();
        durable::write(db, |step| {
            let row = arriving::coming(step, &row.id)?;
            let opened = ledger::open(step, &row, &with, &row.counts)?;
            if opened {
                put_in(state, step, &row, &arrived, true)?;
                arrived.load.chat.asks.place_pages(state, &row.key)?;
            }
            Ok(opened)
        })?
    };
    let row = arriving::coming(db, &row.id)?;
    if !opened {
        return Ok((row, None));
    }
    arriving::show(state, db, &row.key);
    let _ = std::fs::remove_file(&path);
    crate::session_chat_queue_runtime::kick_session_chat_queue();
    Ok((row, plan))
}

#[cfg(test)]
pub(super) fn is_linked(db: &Connection, key: &Key) -> Result<bool> {
    db.query_row(
        "SELECT EXISTS (SELECT 1 FROM coordinator_threads WHERE projectId = ?1 AND sessionId = ?2)",
        [&key.0, &key.1],
        |row| row.get(0),
    )
    .map_err(internal)
}
