//! The computer a coordinator goes to: it takes it in, and opens it once the other one let go.

use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use rusqlite::{Connection, Transaction, TransactionBehavior};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::ledger::{self, Incoming, Lineage, Move, Place, State, With};
use super::parcel::{self, Contents, Parcel};
use super::records::Records;
use super::workers::{self, Worker};
use super::{afterwards, crew, crew_arriving, durable, internal, refuse, Key, Result};
use crate::acp::AcpApprovalLevel;
use crate::agents::{self, object_field};
use crate::coordinators::{self, Allowed};
use crate::domain::{DomainRepository, DomainStateError};
use crate::joined_chat::computer::{self, Pack};
use crate::joined_chat::handed_over;
use crate::joined_chat::moved_away::{self, Elsewhere};
use crate::joined_chat::record::{JoinedChat, LeadIn};
use crate::joined_chat::role::{NewAgent, Role};
use crate::joined_chat::{history, lead_in, leave, switch};
use crate::server::{read_session_text, AppState};

/// What came in, as it is on this computer: kept in the move's file until the coordinator opens.
/// That file is written last, so when it is there, everything is.
#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Arrived {
    contents: Contents,
    joined: JoinedChat,
    /// The conversation so far, for its agent.
    said: String,
    /// The workers that follow it.
    crew: Option<crew::Crew>,
}

/// One step of one move at a time: a second "take it in" must not write into the folder of a chat
/// that opens meanwhile.
pub(super) fn one_at_a_time() -> MutexGuard<'static, ()> {
    static ONE: Mutex<()> = Mutex::new(());
    ONE.lock().unwrap_or_else(|error| error.into_inner())
}

/// The move as this computer's, to which the coordinator goes.
pub(super) fn coming(db: &Connection, move_id: &str) -> Result<Move> {
    let row = ledger::known(db, move_id)?;
    match row.side.as_str() {
        "new" => Ok(row),
        _ => Err(refuse(format!(
            "The {} doesn't come to this computer.",
            row.called()
        ))),
    }
}

pub(super) fn answer(state: &AppState, row: &Move) -> Value {
    json!({
        "moveId": row.id,
        "state": row.state.name(),
        "serverId": state.metadata.server_id,
        "projectId": row.key.0,
        "sessionId": row.key.1,
        "seal": row.seal,
        "counts": row.counts,
    })
}

/// How the agent of what comes starts here.
pub(super) struct Plan {
    pub(super) project: Value,
    /// What was asked for, and what the row is made of.
    pub(super) asked: Map<String, Value>,
    pub(super) params: Map<String, Value>,
    pub(super) family: String,
}

/// What comes besides its chat.
#[derive(Default)]
pub(super) struct As {
    /// What the user calls it.
    pub(super) called: &'static str,
    pub(super) runtime: Map<String, Value>,
    pub(super) asked: Map<String, Value>,
    /// Another agent or model isn't taken in its place.
    pub(super) exactly: bool,
}

fn a_coordinator(questions: &Map<String, Value>) -> As {
    let mut runtime = questions.clone();
    runtime.insert(
        coordinators::COORDINATOR_ROLE_SETTING.to_string(),
        json!(coordinators::COORDINATOR_ROLE_SKILL),
    );
    let mut asked = Map::new();
    // Some agents take a model at their start only as a coordinator's.
    asked.insert("coordinator".into(), json!({}));
    As {
        called: "coordinator",
        runtime,
        asked,
        exactly: false,
    }
}

/// The agent as this computer starts it: with its model when it is here, and never allowed more
/// without asking than `allowed`, what it was where it comes from.
pub(super) fn plan(
    db: &Connection,
    server_id: &str,
    project_id: &str,
    chat: &Pack,
    comes_as: &As,
    allowed: Allowed,
) -> Result<Plan> {
    let project = DomainRepository::new(db, server_id)
        .get_project(project_id)?
        .ok_or_else(|| DomainStateError::not_found("That project isn't on this computer."))?;
    crate::project_folder_move::refuse_if_moving(project_id, None)?;
    let mut runtime = chat.runtime();
    runtime.extend(comes_as.runtime.clone());
    let mut failed = None;
    let ways = if comes_as.exactly { 1 } else { usize::MAX };
    for (agent, model, effort) in chat.launches().into_iter().take(ways) {
        let mut asked = comes_as.asked.clone();
        for (name, value) in [
            ("projectId", json!(project_id)),
            ("agentId", json!(agent)),
            ("title", json!(chat.title)),
            ("draft", json!(false)),
            ("requireLaunchCommand", json!(true)),
            ("runtimeSettings", json!(runtime)),
        ] {
            asked.insert(name.to_string(), value);
        }
        if let Some(model) = model {
            asked.insert("agentModel".into(), json!(model));
            if let Some(effort) = effort {
                asked.insert("agentEffort".into(), json!(effort));
            }
        }
        let family =
            agents::requested_agent_family_id(db, &project, &asked).unwrap_or_else(|| agent.into());
        let grows = |params: &Map<String, Value>| !allowed.lets_start(db, &project, params);
        let planned = agents::retired::refuse_new_session(Some(&family)).and_then(|()| {
            let params = agents::create_agent_session_params_for_project(db, &project, &asked)?;
            if !grows(&params) {
                return Ok(params);
            }
            let mode = match allowed.chat {
                AcpApprovalLevel::Auto => "auto",
                _ => "disabled",
            };
            asked.insert("launchSettings".into(), json!({ "acceptAllMode": mode }));
            agents::create_agent_session_params_for_project(db, &project, &asked)
        });
        match planned {
            // A switch in the agent's own command, which Ghostex can't take off. The user takes it
            // out: another agent in its place isn't what they moved.
            Ok(params) if grows(&params) => {
                return Err(refuse(format!(
                    "On {} the command of {} in Settings > Agents asks less than this {} does. Take that option out of the command there.",
                    chat.to_name, chat.agent_name, comes_as.called
                )));
            }
            Ok(params) => {
                return Ok(Plan {
                    project,
                    asked,
                    params,
                    family,
                })
            }
            Err(error) => failed = Some(error),
        }
    }
    if let Some(error) = failed {
        eprintln!(
            "A {} can't start on this computer: {}",
            comes_as.called, error.message
        );
    }
    Err(chat.cannot_start())
}

/// Before anything stops: whether the agent of `chat` can start in that project here, and what it
/// would do without asking.
pub(super) fn can_start(
    state: &AppState,
    db: &Connection,
    project_id: &str,
    chat: &Pack,
    allowed: Allowed,
) -> Result<Allowed> {
    let server_id = state.metadata.server_id.as_str();
    let comes_as = a_coordinator(&Map::new());
    let plan = plan(db, server_id, project_id, chat, &comes_as, allowed)?;
    // Its folder is looked for too.
    DomainRepository::new(db, server_id).kept_session_row(&plan.project, &plan.params, "G0000")?;
    Ok(Allowed::at_start(db, &plan.project, &plan.params))
}

/// The code of a message whose coordinator can't take it now: it isn't open, or on its way again.
/// The message stays where it is and is brought later.
pub(super) const NOT_OPEN_CODE: &str = "coordinatorNotOpen";

/// Where the coordinator of a move is now, as far as this computer knows.
enum Whereabouts {
    Here(Key),
    On(Place),
}

/// Finds the coordinator that came with the move `move_id`, or with a later one of the same
/// coordinator, which has the first in its line.
fn whereabouts(db: &Connection, server_id: &str, move_id: &str) -> Result<Whereabouts> {
    let came = ledger::find(db, move_id)?.filter(|row| row.side == "new");
    let mut chats: Vec<Key> = came.map(|row| row.key).into_iter().collect();
    for key in ledger::copies(db)? {
        let line = Lineage::here(db, server_id, &key)?.line;
        if line.iter().any(|id| id == move_id) && !chats.contains(&key) {
            chats.push(key);
        }
    }
    let mut left = None;
    for key in chats {
        if let Some(row) = ledger::not_here(db, &key)? {
            left = Some(row);
            continue;
        }
        // The user may have deleted it since.
        let repository = DomainRepository::new(db, server_id);
        let Some(session) = repository.get_session(&key.0, &key.1)? else {
            continue;
        };
        let closed = crate::presentation::effective_lifecycle_state(&session) == "stopped";
        return match closed || ledger::open_move(db, &key)?.is_some() {
            true => Err(not_open()),
            false => Ok(Whereabouts::Here(key)),
        };
    }
    match left {
        Some(row) if matches!(row.state, State::Closed | State::Overruled) => {
            Ok(Whereabouts::On(row.other))
        }
        _ => Err(not_open()),
    }
}

fn not_open() -> DomainStateError {
    DomainStateError {
        code: NOT_OPEN_CODE,
        message: "The coordinator isn't open there now, so its message waits.".to_string(),
    }
}

/// A message that came to the old computer after the coordinator was packed. Each goes into its
/// queue once, however often it is brought. A coordinator that went on to another computer
/// meanwhile answers with that one (`movedOn`), and the message is brought there.
pub(super) fn deliver(
    state: &AppState,
    db: &Connection,
    move_id: &str,
    message: &Value,
) -> Result<Value> {
    let (Some(id), Some(text)) = (message["id"].as_str(), message["text"].as_str()) else {
        return Err(DomainStateError::bad_request("That message is not whole."));
    };
    let got = format!("coordinatorMoveMail:{move_id}");
    // The queue keeps copies of its pictures, so these go when the message is in.
    let folder = tempfile::tempdir().map_err(internal)?;
    let mut images = Vec::new();
    for image in message["images"].as_array().into_iter().flatten() {
        let name = image["name"]
            .as_str()
            .and_then(|name| Path::new(name).file_name());
        let bytes = BASE64.decode(image["base64"].as_str().unwrap_or_default());
        let (Some(name), Ok(bytes)) = (name, bytes) else {
            return Err(DomainStateError::bad_request("That message is not whole."));
        };
        let path = folder
            .path()
            .join(format!("{}-{}", images.len(), name.to_string_lossy()));
        std::fs::write(&path, bytes).map_err(internal)?;
        images.push(path.to_string_lossy().into_owned());
    }
    let went_on = durable::write(db, |step| {
        let mut had = coordinators::read_metadata(step, &got)?;
        if had.get(id).is_some() {
            return Ok(None);
        }
        let key = match whereabouts(step, &state.metadata.server_id, move_id)? {
            Whereabouts::Here(key) => key,
            Whereabouts::On(place) => return Ok(Some(place)),
        };
        if message["typed"] == true {
            let before = had["typed"].as_str().or(message["insteadOf"].as_str());
            type_on(step, &key, text, before)?;
            had["typed"] = json!(text);
            if from_the_old_one(step, move_id, &key)? {
                afterwards::note_came(step, move_id, &[], Some(text))?;
            }
        } else if !text.is_empty() || !images.is_empty() {
            let waits = Waits {
                paused: message["paused"] == true,
                comes_back: message["comesBack"] == true,
                unsure: message["unsure"] == true,
            };
            let paths = Some(&state.paths);
            let put = put_in_queue(paths, step, &key, text, &images, waits)?;
            if from_the_old_one(step, move_id, &key)? {
                afterwards::note_came(step, move_id, &[(put, text.to_string())], None)?;
            }
        }
        if let Some(workers) = message.get("workers") {
            let workers: Vec<Worker> = serde_json::from_value(workers.clone()).map_err(internal)?;
            workers::link_here(step, &state.metadata.server_id, &key, &workers)?;
        }
        had[id] = json!(true);
        coordinators::write_metadata(step, &got, &had)?;
        Ok(None)
    })?;
    if let Some(place) = went_on {
        return Ok(json!({ "movedOn": place.to_value() }));
    }
    crate::session_chat_queue_runtime::kick_session_chat_queue();
    Ok(json!({ "delivered": id }))
}

/// Whether what comes with `move_id` is from the computer the coordinator `key` came from with that
/// very move, which keeps it until its row is closed. Not what a copy that lost brings.
fn from_the_old_one(db: &Connection, move_id: &str, key: &Key) -> Result<bool> {
    let row = ledger::find(db, move_id)?;
    Ok(row.is_some_and(|row| row.side == "new" && row.key == *key))
}

/// Why a message that came along isn't sent by itself.
struct Waits {
    paused: bool,
    /// What the user was writing when a tapped answer took its place in the chat box.
    comes_back: bool,
    /// Nobody knows whether the agent took it (joined_chat/handed_over.rs).
    unsure: bool,
}

/// Puts one message at the end of the coordinator's queue here and answers its id there. One the
/// user paused stays so, in the same transaction: an agent with nothing to do would be sent it
/// otherwise.
fn put_in_queue(
    paths: Option<&crate::paths::GxserverPaths>,
    db: &Connection,
    key: &Key,
    text: &str,
    images: &[String],
    waits: Waits,
) -> Result<String> {
    let (project_id, session_id) = (&key.0, &key.1);
    if waits.unsure {
        return handed_over::put(paths, db, key, text, images);
    }
    let prompt = crate::session_chat_queue::append_prompt(
        paths, db, project_id, session_id, text, false, images, None, None,
    )?;
    if waits.paused || waits.comes_back {
        crate::session_chat_queue::set_prompt_paused(db, project_id, session_id, &prompt.id, true)?;
    }
    if waits.comes_back {
        crate::session_chat_queue::set_prompt_comes_back(db, &prompt.id)?;
    }
    Ok(prompt.id)
}

/// Puts what was typed into the old box into the box here, for what came of it before (`before`).
/// What the user typed here meanwhile stays, above it.
pub(super) fn type_on(db: &Connection, key: &Key, text: &str, before: Option<&str>) -> Result<()> {
    let here = crate::session_chat_queue::read_session_chat_draft_content(db, &key.0, &key.1)?;
    let whole = match here {
        // Whole lines: "ok" isn't in "look".
        Some(here) if format!("\n{here}\n").contains(&format!("\n{text}\n")) => return Ok(()),
        Some(here) if Some(here.as_str()) != before => format!("{here}\n\n{text}"),
        _ => text.to_string(),
    };
    crate::session_chat_queue::put_moved_draft(db, &key.0, &key.1, &whole)
}

/// Step 2. Takes everything in without opening it. The same move again answers what it has.
/// `chat` is the session it was given here before, when this computer lost all of it since: the old
/// one gave its key for that chat, so it can be no other.
pub(super) fn receive(
    state: &AppState,
    pack: Value,
    project_id: &str,
    chat: Option<&str>,
    followers: Vec<crew::Follower>,
) -> Result<Value> {
    let parcel = Parcel::of(pack)?;
    if parcel.is_worker() {
        return crew_arriving::receive(state, parcel, project_id, chat);
    }
    let server_id = state.metadata.server_id.as_str();
    let from = Place::of(&parcel.from);
    if from.server_id == server_id {
        return Err(refuse("This coordinator is on that computer already."));
    }
    let _one = one_at_a_time();
    let db = switch::open(state)?;
    let path = parcel::file(state, &parcel.move_id)?;
    let is_new = ledger::find(&db, &parcel.move_id)?.is_none();
    let contents: Contents = parcel.open()?;
    if is_new {
        // Before it claims anything here.
        plan(
            &db,
            server_id,
            project_id,
            &contents.chat,
            &a_coordinator(&contents.questions),
            contents.approval,
        )?;
    }
    let incoming = Incoming {
        id: &parcel.move_id,
        secret_hash: &parcel.key_hash,
        seal: &parcel.seal,
        counts: &parcel.counts,
        line: &parcel.line,
        from: &from,
    };
    let row = durable::write(&db, |step| {
        ledger::receive(step, &incoming, |db| {
            let id = DomainRepository::new(db, server_id).keep_session_id(project_id, chat)?;
            Ok((project_id.to_string(), id))
        })
    })?;
    if row.state == State::Received && !path.is_file() {
        let crew = crew::Crew::new(&from.server_id, &from.computer, followers);
        take_in(state, &db, &row, contents, crew, &path)?;
    }
    Ok(answer(state, &row))
}

fn take_in(
    state: &AppState,
    db: &Connection,
    row: &Move,
    mut contents: Contents,
    crew: crew::Crew,
    path: &Path,
) -> Result<()> {
    let server_id = state.metadata.server_id.as_str();
    let data_dir = &state.paths.app_data_dir;
    let folder = history::folder(data_dir, &row.key.0, &row.key.1);
    // An earlier try that didn't get to its end.
    if folder.exists() {
        std::fs::remove_dir_all(&folder).map_err(internal)?;
    }
    let mut landed = computer::land(state, &row.key.0, &row.key.1, &mut contents.chat)?;
    contents.chat.has_landed();
    contents.records.each_text(&|text| landed.here(text));
    contents
        .records
        .name_computers(&row.other.server_id, server_id);
    let there: Key = (row.other.project_id.clone(), row.other.session_id.clone());
    contents.records.name_chat(&there, &row.key);

    let plan = plan(
        db,
        server_id,
        &row.key.0,
        &contents.chat,
        &a_coordinator(&contents.questions),
        contents.approval,
    )?;
    let session = DomainRepository::new(db, server_id).kept_session_row(
        &plan.project,
        &plan.params,
        &row.key.1,
    )?;
    let project_path = read_session_text(&session, "cwd").map(std::path::PathBuf::from);
    let handover = leave::write_handover(
        data_dir,
        &session,
        &mut landed.joined,
        project_path.as_deref(),
        None,
    )?;
    let said = handover.map(|handover| {
        lead_in::for_moved_chat(
            &contents.chat.title,
            &format!("the computer {}", row.other.computer),
            &handover.recent,
            handover.whole.as_deref(),
        )
    });
    // His words: only turn the agent's bias away from the old computer, no rules.
    let line = format!(
        "You run on {} now. Start new workers here, unless the user says otherwise.",
        contents.chat.to_name
    );
    contents.chat.asks.check_pages(state)?;
    let line = match crew.line() {
        Some(coming) => format!("{line} {coming}"),
        None => line,
    };
    let arrived = Arrived {
        said: lead_in::with_line(said, &line),
        crew: (!crew.workers.is_empty()).then_some(crew),
        joined: landed.joined,
        contents,
    };
    {
        // Once for a try, taken back again: what can't be put in is found while the other
        // computer still has it.
        let _writes = Writes::begin();
        let trial =
            Transaction::new_unchecked(db, TransactionBehavior::Immediate).map_err(internal)?;
        put_in(state, &trial, row, &arrived, false)?;
    }
    crate::storage::release_fair_busy_turn();
    sync_all(&folder)?;
    parcel::save(path, &arrived)
}

/// Waits until the disk has every file in `folder` and its name.
pub(super) fn sync_all(folder: &Path) -> Result<()> {
    for entry in std::fs::read_dir(folder).map_err(internal)? {
        let entry = entry.map_err(internal)?;
        match entry.file_type().map_err(internal)?.is_dir() {
            true => sync_all(&entry.path())?,
            false => durable::sync_file(&entry.path())?,
        }
    }
    durable::sync_folder(folder)?;
    folder.parent().map_or(Ok(()), durable::sync_folder)
}

/// Keeps what other parts remember of these tables from being read before the write is through.
pub(super) struct Writes {
    _sessions: crate::domain::SessionsWriteGuard,
    _threads: coordinators::CoordinatorThreadsWriteGuard,
    _remote_threads: coordinators::RemoteThreadsWriteGuard,
}

impl Writes {
    pub(super) fn begin() -> Self {
        Self {
            _sessions: crate::domain::SessionsWriteGuard::new(),
            _threads: coordinators::CoordinatorThreadsWriteGuard::new(),
            _remote_threads: coordinators::RemoteThreadsWriteGuard::new(),
        }
    }
}

impl Drop for Writes {
    fn drop(&mut self) {
        coordinators::note_work_items_written();
        coordinators::mark_coordinator_panels_dirty();
    }
}

/// Makes the coordinator in its chat `row.key`, in the caller's transaction, and compares it with
/// what was packed: either all of it is here, or nothing is written.
fn put_in(
    state: &AppState,
    db: &Connection,
    row: &Move,
    arrived: &Arrived,
    for_good: bool,
) -> Result<()> {
    let server_id = state.metadata.server_id.as_str();
    let repository = DomainRepository::new(db, server_id);
    let (project_id, session_id) = (&row.key.0, &row.key.1);
    let Contents {
        chat,
        questions,
        records,
        workers: led,
        approval,
    } = &arrived.contents;
    let comes_as = a_coordinator(questions);
    let plan = plan(db, server_id, project_id, chat, &comes_as, *approval)?;
    let session = repository.kept_session_row(&plan.project, &plan.params, session_id)?;
    repository.insert_kept_session(&session)?;
    let session = agents::apply_created_session_identity(&repository, &session, &plan.params)?;
    records.write(db, &row.key)?;
    let workers = workers::link_here(db, server_id, &row.key, led)?;

    let to = NewAgent {
        family: &plan.family,
        session: &session,
        returning: false,
    };
    let role =
        Role::of(db, &session).told(state, db, &plan.project, &session, &to, &arrived.joined)?;
    let said = lead_in::with_role(role, Some(arrived.said.clone()));
    let mut counts = put_chat_in(
        state,
        db,
        row,
        chat,
        &session,
        &arrived.joined,
        said,
        for_good,
    )?;
    // One that has this name here already keeps it.
    let _ =
        coordinators::ensure_default_coordinator_role_address(db, server_id, &row.key, &chat.title);
    if for_good {
        if let Some(crew) = &arrived.crew {
            crew::begin(db, &row.key, crew)?;
        }
    }

    if let Value::Object(records) = Records::read(db, &row.key)?.counts() {
        counts.extend(records);
    }
    counts.insert("workers".into(), json!(workers));
    nothing_is_missing(&row.counts, &counts)
}

/// Gives the row `session` its conversation, its queue, its unsent text and what waits for the user in
/// it, in the caller's transaction. Answers how many there are now.
#[allow(clippy::too_many_arguments)]
pub(super) fn put_chat_in(
    state: &AppState,
    db: &Connection,
    row: &Move,
    chat: &Pack,
    session: &Value,
    joined: &JoinedChat,
    said: Option<String>,
    for_good: bool,
) -> Result<Map<String, Value>> {
    let server_id = state.metadata.server_id.as_str();
    let repository = DomainRepository::new(db, server_id);
    let (project_id, session_id) = (&row.key.0, &row.key.1);
    let mut joined = joined.clone();
    joined.lead_in = said.map(|text| LeadIn {
        text,
        sent_at: None,
    });
    let mut runtime = object_field(session, "runtimeSettings");
    joined.write_to(&mut runtime);
    chat.asks.write_to(&mut runtime);
    let mut update = chat.columns();
    update.insert("projectId".into(), json!(project_id));
    update.insert("sessionId".into(), json!(session_id));
    update.insert("runtimeSettings".into(), Value::Object(runtime));
    repository.update_session(&update)?;

    let mut came = Vec::new();
    for message in &chat.queue {
        let pictures: Vec<String> = (message.images.iter())
            .filter(|path| for_good && Path::new(path).is_file())
            .cloned()
            .collect();
        let paths = for_good.then_some(&state.paths);
        let waits = Waits {
            paused: message.paused,
            comes_back: message.comes_back,
            unsure: message.unsure,
        };
        let put = put_in_queue(paths, db, &row.key, &message.text, &pictures, waits)?;
        came.push((put, message.text.clone()));
    }
    afterwards::note_came(db, &row.id, &came, chat.draft.as_deref())?;
    if let Some(draft) = &chat.draft {
        crate::session_chat_queue::put_moved_draft(db, project_id, session_id, draft)?;
    }
    let pages = chat.asks.page_ids();
    chat.asks.note(state, db, &repository, &row.key, &pages)?;
    crate::no_project::moved_refs::record_from_elsewhere(db, &chat.refs, project_id, session_id)
        .map_err(internal)?;
    let here = Elsewhere {
        server_id: server_id.to_string(),
        project_id: project_id.clone(),
        session_id: session_id.clone(),
        computer: "this computer".to_string(),
    };
    moved_away::came_back(&repository, &chat.refs, &here)?;

    let queue = crate::session_chat_queue::read_snapshot(db, project_id, session_id)?.queue;
    let reminders = crate::automations::pending_reminders(db, project_id, session_id)?;
    let mut counts = Map::new();
    counts.insert("messages".into(), json!(queue.len()));
    counts.insert("pages".into(), json!(pages.len()));
    counts.insert("reminders".into(), json!(reminders.len()));
    Ok(counts)
}

/// Compares what was packed with what is here now.
pub(super) fn nothing_is_missing(packed: &Value, counts: &Map<String, Value>) -> Result<()> {
    let packed = packed.as_object();
    let missing = packed.into_iter().flatten().find(|(what, count)| {
        // A newer Ghostex here may count more kinds than were packed.
        counts.get(what.as_str()) != Some(*count)
    });
    match missing {
        Some((what, count)) => Err(internal(format!(
            "{count} of {what} left, {} came",
            counts.get(what.as_str()).unwrap_or(&Value::Null)
        ))),
        None => Ok(()),
    }
}

/// Step 4: the old computer let go and gave its key (`secret`), or the user said it won't come
/// back. Once it is open, asking again answers the same.
pub(super) async fn open(
    state: &Arc<AppState>,
    move_id: String,
    secret: Option<String>,
) -> Result<Value> {
    let worker = state.clone();
    let (row, plan) =
        switch::blocking(move || open_here(&worker, &move_id, secret.as_deref())).await?;
    if let Some(plan) = plan {
        // From here on nothing can be lost: a start that fails says so in the chat.
        let (project_id, session_id) = (&row.key.0, &row.key.1);
        let _ = crate::server::pick_start_model(
            state,
            project_id,
            session_id,
            &plan.family,
            &plan.asked,
        );
        let _ = switch::lifecycle(state, "/api/startSessionProvider", project_id, session_id).await;
        crate::session_chat_queue_runtime::kick_session_chat_queue();
    }
    Ok(answer(state, &row))
}

/// Opens it here, its agent not started yet. Answers how that starts, when this was what opened it.
pub(super) fn open_here(
    state: &AppState,
    move_id: &str,
    secret: Option<&str>,
) -> Result<(Move, Option<Plan>)> {
    let _one = one_at_a_time();
    let db = switch::open(state)?;
    let row = coming(&db, move_id)?;
    if row.is_worker() {
        return crew_arriving::open_here(state, &db, row, secret);
    }
    let path = parcel::file(state, move_id)?;
    let mut arrived = Arrived::default();
    if row.state == State::Received {
        arrived = parcel::load(&path)?.ok_or_else(|| DomainStateError {
            // It is sent again, as if it never came.
            code: ledger::NOT_KNOWN_CODE,
            message: "The coordinator didn't come whole.".to_string(),
        })?;
    }
    let with = secret.map_or(With::TheUsersWord, With::Secret);
    let opened = {
        let _writes = Writes::begin();
        durable::write(&db, |step| {
            let row = coming(step, move_id)?;
            let opened = ledger::open(step, &row, &with, &row.counts)?;
            if opened {
                put_in(state, step, &row, &arrived, true)?;
                // Last, so a page is only here when the rest is.
                arrived.contents.chat.asks.place_pages(state, &row.key)?;
            }
            Ok(opened)
        })?
    };
    let row = coming(&db, move_id)?;
    if !opened {
        return Ok((row, None));
    }
    let contents = &arrived.contents;
    let plan = plan(
        &db,
        &state.metadata.server_id,
        &row.key.0,
        &contents.chat,
        &a_coordinator(&contents.questions),
        contents.approval,
    );
    show(state, &db, &row.key);
    let _ = std::fs::remove_file(&path);
    Ok((row, plan.ok()))
}

/// Tells everyone here of the new row.
pub(super) fn show(state: &AppState, db: &Connection, key: &Key) {
    let repository = DomainRepository::new(db, &state.metadata.server_id);
    crate::session_chat_resources::invalidate_session(&key.0, &key.1);
    let _ = crate::server::restore_parked_project_for_new_session(state, db, &repository, &key.0);
    let _ =
        crate::server::schedule_presentation_session_delta(state, db, &repository, &key.0, &key.1);
    // As at the end of a turn: a page no message of the new agent shows is listed at once.
    crate::session_chat_open_questions::refresh(state, &key.0, &key.1, Some(true));
}

/// This computer never opens the move: it was cancelled, or the user drops it. Answers whether
/// that holds, which it doesn't when it is open already.
pub(super) fn drop_it(state: &AppState, db: &Connection, move_id: &str) -> Result<Value> {
    let path = parcel::file(state, move_id)?;
    let _one = one_at_a_time();
    let came =
        ledger::find(db, move_id)?.filter(|row| row.side == "new" && row.state == State::Received);
    let refused = durable::write(db, |step| ledger::refuse_for_good(step, move_id))?;
    if refused {
        let _ = std::fs::remove_file(&path);
        if let Some(row) = came {
            if row.is_worker() {
                crew_arriving::undo(db, &row.id);
            }
            let folder = history::folder(&state.paths.app_data_dir, &row.key.0, &row.key.1);
            let _ = std::fs::remove_dir_all(folder);
        }
    }
    let row = ledger::known(db, move_id)?;
    Ok(json!({ "refused": refused, "state": row.state.name() }))
}
