//! A chat goes to another computer, as the same chat. The computers never talk to each other: the
//! app that is connected to both carries it, in three steps.
//!
//! 1. `/api/packChatMove { projectId, sessionId, fromName, toName, stopWorking? }`, where the chat
//!    is: the agent stops, and the answer is everything the chat is made of (`pack`). Until the
//!    next step the chat takes no messages here.
//! 2. `/api/unpackChatMove { projectId, pack }`, where it goes: makes the chat in that project,
//!    with its whole history above the line, and answers its ids. The same pack twice makes one.
//! 3. `/api/finishChatMove { projectId, sessionId, moveId, to }`, where it was: the row closes and
//!    leaves every list. `/api/cancelChatMove` instead when step 2 failed: the chat goes on here.
//!
//! CDXC:SessionChat 2026-12-23 DECISION:
//! User (Q2395 `move the row`): "keep in mind the default is merging the same project on different
//! computers into 1 thing in the sidebar so row wouldn't move for most peeps". The chat leaves the
//! old computer's list and has its row on the new one, with its title, pin, tag, place, draft,
//! queue and links. Supersedes the kept copy (2026-10-25, Q548) and the transcript-only handoff
//! (Q546). The code and changes that were not pushed stay.
//!
//! CDXC:SessionChat 2026-12-23 WHY:
//! The history goes along as Ghostex's saved rows, not as the agent's own transcript: an agent's
//! file names folders, ids and logins of the old computer. So the agent starts a new conversation
//! there and reads the chat from the handover. The old computer keeps its files and the closed row
//! (`movedTo`), so nothing is lost when the new one is.

use std::collections::{HashMap, HashSet};
use std::io::{Read as _, Write as _};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use axum::http::StatusCode;
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::handed_over::{self, Before};
use super::leave::{self, Change};
use super::moved_away::{self, Elsewhere};
use super::open_asks::{self, OpenAsks, PACK_VERSION_WITH_ASKS};
use super::record::{JoinedChat, LeadIn};
use super::switch::{self, blocking, open, refuse};
use super::{history, lead_in, place};
use crate::agents::object_field;
use crate::domain::{read_domain_rpc_params, DomainRepository, DomainStateError};
use crate::protocol::rpc_success;
use crate::server::{
    domain_error_response, internal_rpc, read_runtime_text, read_session_text, routed_json,
    AppState, RoutedResponse,
};
use crate::session_chat::{SessionChatBlock, SessionChatMessage};

/// `runtimeSettings` of a chat that went to another computer: `{ moveId, serverId, projectId,
/// sessionId, computer, movedAt }`.
pub(crate) const MOVED_TO_KEY: &str = "movedTo";

/// [`MOVED_TO_KEY`]'s value for a chat that is at `to` since now.
pub(crate) fn moved_to(move_id: &str, to: &Elsewhere) -> Value {
    json!({
        "serverId": to.server_id,
        "projectId": to.project_id,
        "sessionId": to.session_id,
        "computer": to.computer,
        "moveId": move_id,
        "movedAt": crate::coordinators::now_iso(),
    })
}

/// `runtimeSettings` of a chat that came from one: `{ moveId, computer }`.
const MOVED_IN_KEY: &str = "movedIn";
const PACK_VERSION: u64 = 1;
/// A pack with a message that is maybe not received: a computer from before would just send it.
/// 3 is a coordinator's (coordinator_move/parcel.rs).
const PACK_VERSION_WITH_UNSURE: u64 = 4;
const WHY_UPDATE_UNSURE: &str =
    "A message in this chat was maybe not received, and the older version there would send it by itself.";
pub(crate) const UNPACK_ENDPOINT: &str = "/api/unpackChatMove";
/// The most a pack may be as JSON: 32 MiB of carried files as base64, and the zipped history.
pub(crate) const PACK_MAX_BYTES: usize = 96 * 1024 * 1024;
/// The most text a pack's history may unzip to.
const HISTORY_MAX_BYTES: u64 = 1024 * 1024 * 1024;
/// How long a packed chat waits for the app to finish or cancel before it goes on here.
const HOLD: Duration = Duration::from_secs(5 * 60);
/// Runtime settings about the chat that mean the same on every computer.
const CARRIED_RUNTIME_KEYS: [&str; 6] = [
    "titleSource",
    "restoreTitleSource",
    "sessionLinks",
    "firstUserMessage",
    "autoTitleFromFirstPrompt",
    "markedHandovers",
];
/// The row's own columns that go along.
const CARRIED_COLUMNS: [&str; 5] = [
    "isPinned",
    "isParked",
    "isFavorite",
    "sessionTag",
    "sidebarOrder",
];

#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct Pack {
    pub(crate) version: u64,
    pub(crate) move_id: String,
    /// The chat's ref on the computer it leaves, and the ones it had before.
    pub(crate) refs: Vec<String>,
    pub(crate) from_name: String,
    pub(crate) to_name: String,
    pub(crate) agent_id: String,
    pub(crate) agent_family: String,
    pub(crate) agent_name: String,
    pub(crate) model: Option<String>,
    pub(crate) effort: Option<String>,
    pub(crate) title: String,
    pub(crate) row: Map<String, Value>,
    pub(crate) runtime_settings: Map<String, Value>,
    pub(crate) draft: Option<String>,
    pub(crate) queue: Vec<QueuedMessage>,
    /// The saved rows, line included: gzip, then base64.
    history: String,
    /// The sounds of those rows, which are not in `history`.
    sounds: Vec<PackedSounds>,
    since: i64,
    divider: String,
    files: Vec<PackedFile>,
    /// What waits for the user in it. Only a pack of [`PACK_VERSION_WITH_ASKS`] has any open.
    pub(crate) asks: OpenAsks,
    /// The `host:port` Live page links in the chat point at.
    pages_at: String,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct QueuedMessage {
    pub(crate) text: String,
    pub(crate) images: Vec<String>,
    /// The user paused it: it waits there too.
    pub(crate) paused: bool,
    /// What the user was writing when a tapped answer took its place in the chat box.
    pub(crate) comes_back: bool,
    /// Nobody knows whether the agent took it (handed_over.rs): it isn't sent by itself.
    pub(crate) unsure: bool,
}

/// What waits in the queue of `key`, to travel with the chat.
pub(crate) fn waiting_messages(
    db: &rusqlite::Connection,
    key: &Key,
) -> Result<Vec<QueuedMessage>, DomainStateError> {
    let queue = crate::session_chat_queue::read_snapshot(db, &key.0, &key.1)?;
    let queued = queue
        .queue
        .iter()
        .map(|prompt| QueuedMessage {
            text: lead_in::without_lead_in(&prompt.text).unwrap_or_else(|| prompt.text.clone()),
            images: prompt.image_paths.clone(),
            // A computer that doesn't know `comesBack` or `unsure` still keeps it paused.
            paused: prompt.paused || prompt.comes_back || handed_over::is_marked(prompt),
            comes_back: prompt.comes_back,
            unsure: handed_over::is_marked(prompt),
        })
        .collect();
    Ok(queued)
}

#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct PackedFile {
    /// Where the rows say it is.
    path: String,
    base64_data: String,
}

/// The sounds of one row, or a row that holds nothing else.
///
/// CDXC:SessionChat 2026-12-29 WHY: a gxserver from before 15.0.0 has no sound block and refuses a
/// whole pack for one row it can't read. It ignores this field, so there the chat arrives without
/// its sounds instead of not at all.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PackedSounds {
    /// The row's place among all rows.
    at: usize,
    blocks: Vec<SessionChatBlock>,
    /// The row itself, without its blocks, when `history` leaves it out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    row: Option<SessionChatMessage>,
}

fn take_sounds(rows: &mut Vec<SessionChatMessage>) -> Vec<PackedSounds> {
    let mut taken = Vec::new();
    let mut at = 0;
    rows.retain_mut(|row| {
        let (blocks, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut row.blocks)
            .into_iter()
            .partition(|block| matches!(block, SessionChatBlock::SoundRef { .. }));
        row.blocks = rest;
        let only_sounds = !blocks.is_empty() && row.blocks.is_empty();
        if !blocks.is_empty() {
            taken.push(PackedSounds {
                at,
                blocks,
                row: only_sounds.then(|| row.clone()),
            });
        }
        at += 1;
        !only_sounds
    });
    taken
}

fn put_sounds_back(rows: &mut Vec<SessionChatMessage>, sounds: Vec<PackedSounds>) {
    for PackedSounds { at, blocks, row } in sounds {
        if let Some(row) = row {
            rows.insert(at.min(rows.len()), row);
        }
        if let Some(row) = rows.get_mut(at) {
            row.blocks.extend(blocks);
        }
    }
}

fn internal(error: impl std::fmt::Display) -> DomainStateError {
    DomainStateError::corrupt_state(format!("This chat could not be moved: {error}"))
}

fn required(params: &Map<String, Value>, key: &str) -> Result<String, DomainStateError> {
    place::text_of(params, key)
        .ok_or_else(|| DomainStateError::bad_request(format!("Moving a chat needs {key}.")))
}

pub(crate) fn is_endpoint(path: &str) -> bool {
    matches!(
        path,
        "/api/packChatMove" | "/api/unpackChatMove" | "/api/finishChatMove" | "/api/cancelChatMove"
    )
}

pub(crate) async fn handle(
    state: Arc<AppState>,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let params = match read_domain_rpc_params(body) {
        Ok(params) => params,
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
    };
    let path = endpoint_path.clone();
    // Its own task, so an app that goes away half way never leaves a step half done.
    let done = tokio::spawn(async move {
        match path.as_str() {
            "/api/packChatMove" => pack(&state, params).await,
            "/api/unpackChatMove" => unpack(&state, params).await,
            "/api/finishChatMove" => finish(&state, params).await,
            _ => cancel(&state, params).await,
        }
    })
    .await
    .unwrap_or_else(|error| Err(internal(error)));
    match done {
        Ok(result) => routed_json(
            Some(endpoint_path),
            StatusCode::OK,
            rpc_success(request_id, result),
        ),
        Err(error) => domain_error_response(endpoint_path, request_id, error),
    }
}

/// A packed chat: its sends wait and its agent stays stopped until the move ends.
struct Held {
    move_id: String,
    still: Still,
}

/// A chat whose sends wait and whose agent isn't switched, until this is dropped.
pub(crate) struct Quiet {
    _sends_wait: tokio::sync::OwnedMutexGuard<()>,
    _guard: crate::agents::DraftAgentSwitch,
}

/// A quiet chat whose agent is stopped and whose Live pages take no answers.
pub(crate) struct Still {
    was_running: bool,
    _moving: Moving,
    _quiet: Quiet,
}

/// Waits for the send under way in the chat, and holds the next ones back.
pub(crate) async fn quiet(key: &Key) -> Result<Quiet, DomainStateError> {
    let sends_wait = crate::acp::channel::session_switch_lock(&key.0, &key.1)
        .lock_owned()
        .await;
    crate::session_chat_send_wake::wake_is_over(&key.0, &key.1).await?;
    Ok(Quiet {
        _guard: crate::agents::DraftAgentSwitch::begin(&key.0, &key.1)?,
        _sends_wait: sends_wait,
    })
}

/// How long an agent gets to take in what it was just sent, before a move stops it.
const TAKES_IN: Duration = Duration::from_secs(5);

fn last_sends() -> &'static Mutex<HashMap<Key, tokio::time::Instant>> {
    static LAST: OnceLock<Mutex<HashMap<Key, tokio::time::Instant>>> = OnceLock::new();
    LAST.get_or_init(Default::default)
}

/// A message on its way to the agent of a chat. Its end is noted however it went: an agent may
/// have the words of a send that failed late. Begun after the chat's switch lock is taken, so it
/// ends before a [`quiet`] that waits for that lock goes on.
pub(crate) struct Sending(Key);

impl Sending {
    pub(crate) fn begin(project_id: &str, session_id: &str) -> Self {
        Self((project_id.to_string(), session_id.to_string()))
    }
}

impl Drop for Sending {
    fn drop(&mut self) {
        let mut last = last_sends()
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        last.retain(|_, at| at.elapsed() < TAKES_IN);
        last.insert(self.0.clone(), tokio::time::Instant::now());
    }
}

/// Waits until the agent of the chat `key` had a moment for its last message. `_quiet`: nothing
/// more is sent to it meanwhile, so this ends.
///
/// CDXC:SessionChat 2026-12-30 WHY: an agent stopped 0.3 s after a worker's message had written it
/// down nowhere, so a move left it behind (W1503). Only some agents can be asked afterwards
/// (session_chat_native_watch.rs `put_back`).
pub(crate) async fn settled(key: &Key, _quiet: &Quiet) {
    let sent = last_sends()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .get(key)
        .copied();
    if let Some(sent) = sent {
        tokio::time::sleep_until(sent + TAKES_IN).await;
    }
}

/// CDXC:SessionChat 2026-12-30 WHY:
/// A "go back" that fails late pauses what waits in the chat. A move that stopped the agent in the
/// middle of one took those messages along unpaused, and they went out at the new place.
pub(crate) fn not_going_back(key: &Key) -> Result<(), DomainStateError> {
    match crate::session_chat_rewind::rewind_in_flight(&key.0, &key.1) {
        true => Err(refuse(
            "This chat is going back to an earlier message. Try again in a moment.",
        )),
        false => Ok(()),
    }
}

/// Stops the agent of the chat `session`, whose turn is over or may end (`switch::stop_for_move`).
pub(crate) async fn stand_still(
    state: &Arc<AppState>,
    key: &Key,
    session: &Value,
    quiet: Quiet,
) -> Result<Still, DomainStateError> {
    let moving = Moving::begin(key);
    not_going_back(key)?;
    let was_running = crate::presentation::effective_lifecycle_state(session) == "running";
    if was_running {
        switch::lifecycle(state, "/api/sleepSession", &key.0, &key.1)
            .await
            .map_err(|error| refuse(format!("The agent could not be stopped: {error}")))?;
    }
    Ok(Still {
        was_running,
        _moving: moving,
        _quiet: quiet,
    })
}

impl Still {
    /// Holds a chat again that stood still when gxserver stopped.
    pub(crate) async fn again(key: &Key) -> Result<Self, DomainStateError> {
        Ok(Self {
            was_running: false,
            _moving: Moving::begin(key),
            _quiet: quiet(key).await?,
        })
    }

    pub(crate) fn was_running(&self) -> bool {
        self.was_running
    }
}

/// Lets a chat that stood still go on here.
pub(crate) async fn go_on(state: &Arc<AppState>, key: &Key, still: Still) {
    let was_running = still.was_running;
    drop(still);
    give_back(state, key, was_running).await;
}

type Key = (String, String);

fn held() -> &'static Mutex<HashMap<Key, Held>> {
    static HELD: OnceLock<Mutex<HashMap<Key, Held>>> = OnceLock::new();
    HELD.get_or_init(Default::default)
}

/// A chat between its first and last step here, whose Live pages take no answers meanwhile: one
/// given now could miss the copy that is on its way.
struct Moving(Key);

fn moving() -> std::sync::MutexGuard<'static, HashSet<Key>> {
    static MOVING: OnceLock<Mutex<HashSet<Key>>> = OnceLock::new();
    MOVING
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|error| error.into_inner())
}

impl Moving {
    fn begin(key: &Key) -> Self {
        moving().insert(key.clone());
        Self(key.clone())
    }
}

impl Drop for Moving {
    fn drop(&mut self) {
        moving().remove(&self.0);
    }
}

pub(crate) fn is_moving(project_id: &str, session_id: &str) -> bool {
    moving().contains(&(project_id.to_string(), session_id.to_string()))
}

fn release(key: &Key, move_id: &str) -> Option<Held> {
    let mut held = held().lock().unwrap_or_else(|error| error.into_inner());
    if held.get(key).is_none_or(|held| held.move_id != move_id) {
        return None;
    }
    held.remove(key)
}

/// Lets the chat go on here, running again when it was running.
pub(crate) async fn give_back(state: &Arc<AppState>, key: &Key, was_running: bool) {
    if was_running {
        let _ = switch::lifecycle(state, "/api/wakeSession", &key.0, &key.1).await;
    }
    crate::session_chat_queue_runtime::kick_session_chat_queue();
}

async fn pack(
    state: &Arc<AppState>,
    params: Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let key = (
        required(&params, "projectId")?,
        required(&params, "sessionId")?,
    );
    let quiet = quiet(&key).await?;
    settled(&key, &quiet).await;
    let (worker, wanted) = (state.clone(), key.clone());
    let session = blocking(move || {
        let db = open(&worker)?;
        let session = DomainRepository::new(&db, &worker.metadata.server_id)
            .get_session(&wanted.0, &wanted.1)?
            .ok_or_else(|| DomainStateError::not_found("That chat no longer exists."))?;
        if let Some(reason) = switch::kept_apart(&db, &session) {
            return Err(refuse(reason));
        }
        crate::accounts::apart::leaving::refuse(&db, &session)?;
        not_going_back(&wanted)?;
        match open_asks::refusal(&worker, &db, &wanted) {
            Some(refusal) => Err(refusal),
            None => Ok(session),
        }
    })
    .await?;
    let may_stop = params.get("stopWorking").and_then(Value::as_bool) == Some(true);
    let before = Before::of(&session).await;
    switch::stop_for_move(state, &session, may_stop).await?;
    let still = stand_still(state, &key, &session, quiet).await?;
    let (worker, wanted) = (state.clone(), key.clone());
    let packed = blocking(move || {
        bring_back(&worker, &*open(&worker)?, &wanted, before)?;
        make_pack(&worker, &wanted, &params)
    })
    .await;
    let (move_id, pack) = match packed {
        Ok(packed) => packed,
        Err(error) => {
            go_on(state, &key, still).await;
            return Err(error);
        }
    };
    held()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .insert(
            key.clone(),
            Held {
                move_id: move_id.clone(),
                still,
            },
        );
    let (worker, wanted, id) = (state.clone(), key, move_id.clone());
    tokio::spawn(async move {
        tokio::time::sleep(HOLD).await;
        if let Some(held) = release(&wanted, &id) {
            go_on(&worker, &wanted, held.still).await;
        }
    });
    let mut answer = json!({ "moveId": move_id, "pack": pack });
    if answer["pack"]["version"] == json!(PACK_VERSION_WITH_ASKS) {
        answer["whyUpdate"] = json!(open_asks::WHY_UPDATE);
    }
    if answer["pack"]["version"] == json!(PACK_VERSION_WITH_UNSURE) {
        answer["whyUpdate"] = json!(WHY_UPDATE_UNSURE);
    }
    Ok(answer)
}

/// Before the chat `key` is packed, whose agent was stopped: see handed_over.rs.
pub(crate) fn bring_back(
    state: &AppState,
    db: &rusqlite::Connection,
    key: &Key,
    before: Before,
) -> Result<(), DomainStateError> {
    let session = DomainRepository::new(db, &state.metadata.server_id)
        .get_session(&key.0, &key.1)?
        .ok_or_else(|| DomainStateError::not_found("That chat no longer exists."))?;
    let zmx = crate::zmx::provider_zmx_session_name(&session)?;
    let gone = || crate::zmx::proven_stopped(&zmx);
    handed_over::bring_back(state, db, &session, before, |_| false, gone)
}

/// Puts a message of the pack into the queue of the chat that is being made here. One that must
/// not go out by itself is put there in one step, so the agent that starts isn't sent it.
pub(crate) fn put_in_queue(
    state: &AppState,
    key: &Key,
    message: &QueuedMessage,
) -> Result<(), DomainStateError> {
    use crate::session_chat_queue as queue;
    let (db, paths) = (open(state)?, Some(&state.paths));
    let put = |text: &str, images: &[String]| -> Result<(), DomainStateError> {
        if message.unsure {
            return handed_over::put(paths, &db, key, text, images).map(|_| ());
        }
        queue::with_write_tx(&db, |db| {
            let row =
                queue::append_prompt(paths, db, &key.0, &key.1, text, false, images, None, None)?;
            if message.paused || message.comes_back {
                queue::set_prompt_paused(db, &key.0, &key.1, &row.id, true)?;
            }
            if message.comes_back {
                queue::set_prompt_comes_back(db, &row.id)?;
            }
            Ok(())
        })
    };
    let (text, images) =
        crate::session_chat_native_watch::with_what_is_left(&message.text, &message.images);
    let failed = match put(&text, &images) {
        Ok(()) => return Ok(()),
        Err(error) => error,
    };
    // The old chat closes after this, so the words come first: once more without the pictures.
    crate::session_chat_send_diagnostics::record_send_recovery(
        state,
        "chatMoveMessageNotKept",
        &key.0,
        &key.1,
        &failed.message,
        &[],
    );
    match images.is_empty() {
        true => Err(failed),
        false => put(&format!("{text}\n\n(Its pictures didn't come along.)"), &[]),
    }
}

fn make_pack(
    state: &AppState,
    key: &Key,
    params: &Map<String, Value>,
) -> Result<(String, Value), DomainStateError> {
    let (from_name, to_name) = (required(params, "fromName")?, required(params, "toName")?);
    let db = open(state)?;
    let move_id = uuid::Uuid::new_v4().simple().to_string();
    let pack = pack_of(state, &db, key, from_name, to_name, move_id.clone())?;
    if pack.bytes() > PACK_MAX_BYTES - 1024 * 1024 {
        return Err(too_big());
    }
    serde_json::to_value(pack)
        .map(|pack| (move_id, pack))
        .map_err(internal)
}

pub(crate) fn too_big() -> DomainStateError {
    refuse("This chat is too big to move to another computer.")
}

/// The chat `key` as it is now, with its line about the move, for the computer `to_name`.
pub(crate) fn pack_of(
    state: &AppState,
    db: &rusqlite::Connection,
    key: &Key,
    from_name: String,
    to_name: String,
    move_id: String,
) -> Result<Pack, DomainStateError> {
    let repository = DomainRepository::new(db, &state.metadata.server_id);
    let project = repository
        .get_project(&key.0)?
        .ok_or_else(|| DomainStateError::not_found("That chat's project no longer exists."))?;
    let session = repository
        .get_session(&key.0, &key.1)?
        .ok_or_else(|| DomainStateError::not_found("That chat no longer exists."))?;
    let agent_id = read_session_text(&session, "agentId")
        .or_else(|| read_runtime_text(&session, "launchAgentId"))
        .ok_or_else(|| refuse("This chat has no agent yet."))?;
    if super::current_transcript(&session).is_none() && JoinedChat::of_session(&session).is_none() {
        return Err(refuse("Nothing was said in this chat yet."));
    }
    let joined = leave::save(
        state,
        &session,
        &agent_id,
        Change::Place {
            from: &from_name,
            to: &to_name,
            folder: false,
            undo: false,
        },
    )?;
    let mut rows = history::read_all(&PathBuf::from(&joined.history), joined.history_bytes)
        .map_err(internal)?;
    let mut queued = waiting_messages(db, key)?;
    let mut draft = crate::session_chat_queue::read_session_chat_draft_content(db, &key.0, &key.1)?;
    let files = {
        let mut texts: Vec<&mut String> = Vec::new();
        for row in &mut rows {
            collect_texts(row, &mut texts);
        }
        for message in &mut queued {
            texts.push(&mut message.text);
            texts.extend(message.images.iter_mut());
        }
        texts.extend(draft.as_mut());
        let folder = history::folder(&state.paths.app_data_dir, &key.0, &key.1).join("files");
        let project_path = read_session_text(&project, "path").map(PathBuf::from);
        crate::session_transcript_export::carry_files_of_texts(
            texts,
            &state.paths.app_data_dir,
            project_path.as_deref(),
            &super::current_transcript(&session)
                .map(|(_, path)| path)
                .unwrap_or_else(|| PathBuf::from(&joined.history)),
            &folder,
        )
    };
    let sounds = take_sounds(&mut rows);
    let mut lines = Vec::new();
    for row in &rows {
        serde_json::to_writer(&mut lines, row).map_err(internal)?;
        lines.push(b'\n');
    }
    let mut zip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    zip.write_all(&lines).map_err(internal)?;
    let mut runtime = object_field(&session, "runtimeSettings");
    let title = read_session_text(&session, "title").unwrap_or_default();
    // A new row whose name is only a placeholder gets the agent's default one back, and a fork's
    // "Fork: …" counts as a placeholder too.
    if runtime.get("titleSource").and_then(Value::as_str) == Some("placeholder")
        && title != crate::agents::project_agent_session_default_title(&project, &session)
    {
        runtime.insert("titleSource".into(), json!("generated"));
    }
    let mut refs = vec![format!("{}:{}:{}", state.metadata.server_id, key.0, key.1)];
    refs.extend(
        runtime
            .get(crate::no_project::moved_refs::MOVED_FROM_REFS_KEY)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_string),
    );
    let (model, effort) = place::model_of(db, &project, &session)?;
    let asks = OpenAsks::of(state, db, key, &session)?;
    Ok(Pack {
        version: if queued.iter().any(|message| message.unsure) {
            PACK_VERSION_WITH_UNSURE
        } else if asks.any_open() {
            PACK_VERSION_WITH_ASKS
        } else {
            PACK_VERSION
        },
        move_id,
        refs,
        from_name,
        to_name,
        agent_name: switch::agent_name(&project, &agent_id),
        agent_family: crate::agents::session_agent_family_id(&project, &session)
            .unwrap_or_else(|| agent_id.clone()),
        agent_id,
        model,
        effort,
        title,
        row: CARRIED_COLUMNS
            .iter()
            .filter_map(|column| Some((column.to_string(), session.get(*column)?.clone())))
            .filter(|(_, value)| !value.is_null())
            .collect(),
        runtime_settings: runtime
            .into_iter()
            .filter(|(key, _)| CARRIED_RUNTIME_KEYS.contains(&key.as_str()))
            .collect(),
        draft,
        queue: queued,
        history: BASE64.encode(zip.finish().map_err(internal)?),
        sounds,
        since: joined.since,
        divider: joined.divider,
        files: files
            .into_iter()
            .filter_map(|path| {
                Some(PackedFile {
                    base64_data: BASE64.encode(std::fs::read(&path).ok()?),
                    path: path.to_string_lossy().into_owned(),
                })
            })
            .collect(),
        pages_at: format!("127.0.0.1:{}", state.config.listeners.local.port),
        asks,
    })
}

impl Pack {
    /// Who answers in the chat and what it is called, for a look before anything moves.
    pub(crate) fn about(
        db: &rusqlite::Connection,
        project: &Value,
        session: &Value,
    ) -> Result<Self, DomainStateError> {
        let agent_id = read_session_text(session, "agentId")
            .or_else(|| read_runtime_text(session, "launchAgentId"))
            .ok_or_else(|| refuse("This chat has no agent yet."))?;
        let (model, effort) = place::model_of(db, project, session)?;
        Ok(Self {
            agent_name: switch::agent_name(project, &agent_id),
            agent_family: crate::agents::session_agent_family_id(project, session)
                .unwrap_or_else(|| agent_id.clone()),
            agent_id,
            model,
            effort,
            title: read_session_text(session, "title").unwrap_or_default(),
            ..Self::default()
        })
    }

    /// Its rows and files are on this computer's disk now, so it is kept without them.
    pub(crate) fn has_landed(&mut self) {
        self.history.clear();
        self.sounds.clear();
        self.files.clear();
    }

    /// What the chat's new row gets of the old one's columns.
    pub(crate) fn columns(&self) -> Map<String, Value> {
        let kept = CARRIED_COLUMNS
            .iter()
            .filter_map(|column| Some((column.to_string(), self.row.get(*column)?.clone())));
        kept.collect()
    }

    /// The new row's own settings: the chat's, where it came from, and every ref it had.
    pub(crate) fn runtime(&self) -> Map<String, Value> {
        let mut runtime = self.runtime_settings.clone();
        runtime.retain(|key, _| CARRIED_RUNTIME_KEYS.contains(&key.as_str()));
        runtime.insert(
            MOVED_IN_KEY.into(),
            json!({ "moveId": self.move_id, "computer": self.from_name }),
        );
        runtime.insert(
            crate::no_project::moved_refs::MOVED_FROM_REFS_KEY.into(),
            json!(self.refs),
        );
        runtime
    }

    /// The agent and model to try here, best first. A custom agent this computer doesn't know
    /// becomes the agent it is based on.
    pub(crate) fn launches(&self) -> Vec<(&str, Option<&str>, Option<&str>)> {
        let mut agents = vec![self.agent_id.as_str()];
        if !self.agent_family.eq_ignore_ascii_case(&self.agent_id) {
            agents.push(&self.agent_family);
        }
        let model = self.model.as_deref();
        agents
            .into_iter()
            .flat_map(|agent| [(agent, model, self.effort.as_deref()), (agent, None, None)])
            .collect()
    }

    pub(crate) fn cannot_start(&self) -> DomainStateError {
        refuse(format!(
            "{} could not start on {}. Check that it is installed there.",
            self.agent_name, self.to_name
        ))
    }

    /// About how long it is as JSON.
    pub(crate) fn bytes(&self) -> usize {
        let files = self.files.iter().map(|file| file.base64_data.len());
        let queue = self.queue.iter().map(|message| message.text.len());
        self.history.len()
            + self.asks.bytes()
            + files.sum::<usize>()
            + queue.sum::<usize>()
            + self.draft.as_ref().map_or(0, String::len)
    }
}

/// The texts of a row a file can be named in: what was said, and its pictures.
fn collect_texts<'a>(row: &'a mut SessionChatMessage, texts: &mut Vec<&'a mut String>) {
    for block in &mut row.blocks {
        match block {
            SessionChatBlock::Text { text } => texts.push(text),
            SessionChatBlock::ImageRef {
                path: Some(path), ..
            }
            | SessionChatBlock::SoundRef {
                path: Some(path), ..
            } => texts.push(path),
            _ => {}
        }
    }
}

async fn unpack(
    state: &Arc<AppState>,
    params: Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let project_id = required(&params, "projectId")?;
    let pack: Pack = params
        .get("pack")
        .cloned()
        .and_then(|pack| serde_json::from_value(pack).ok())
        .filter(|pack: &Pack| !pack.move_id.is_empty() && !pack.history.is_empty())
        .ok_or_else(|| DomainStateError::bad_request("Moving a chat needs its pack."))?;
    if !matches!(
        pack.version,
        PACK_VERSION | PACK_VERSION_WITH_ASKS | PACK_VERSION_WITH_UNSURE
    ) {
        return Err(refuse(format!(
            "Update Ghostex on {} first.",
            if pack.to_name.is_empty() {
                "this computer"
            } else {
                &pack.to_name
            }
        )));
    }
    let worker = state.clone();
    let (pack, project_id, made) = blocking(move || {
        let db = open(&worker)?;
        let repository = DomainRepository::new(&db, &worker.metadata.server_id);
        let made = repository
            .list_sessions(Some(&project_id))?
            .into_iter()
            .find(|session| {
                session
                    .pointer(&format!("/runtimeSettings/{MOVED_IN_KEY}/moveId"))
                    .and_then(Value::as_str)
                    == Some(pack.move_id.as_str())
            });
        Ok((pack, project_id, made))
    })
    .await?;
    let answer = |session_id: &str| {
        json!({
            "projectId": project_id,
            "sessionId": session_id,
            "serverId": state.metadata.server_id,
        })
    };
    if let Some(session_id) = made.and_then(|row| read_session_text(&row, "sessionId")) {
        return Ok(answer(&session_id));
    }

    let created = create(state, &project_id, &pack).await?;
    let session = created.get("session").cloned().unwrap_or(created);
    let session_id = read_session_text(&session, "sessionId")
        .ok_or_else(|| internal("the new row has no id"))?;
    let (worker, project, id) = (state.clone(), project_id.clone(), session_id.clone());
    let refs = pack.refs.clone();
    let filled = blocking(move || {
        let (draft, queue, asks) = fill(&worker, &project, &id, pack)?;
        let db = open(&worker)?;
        let repository = DomainRepository::new(&db, &worker.metadata.server_id);
        asks.place(&worker, &db, &repository, &(project.clone(), id.clone()))?;
        crate::no_project::moved_refs::record_from_elsewhere(&db, &refs, &project, &id)
            .map_err(crate::domain::sql_error)?;
        moved_away::came_back(
            &repository,
            &refs,
            &Elsewhere {
                server_id: worker.metadata.server_id.to_string(),
                project_id: project.clone(),
                session_id: id.clone(),
                computer: "this computer".to_string(),
            },
        )?;
        // As at the end of a turn: a page no message of the new agent shows is listed at once.
        crate::session_chat_open_questions::refresh(&worker, &project, &id, Some(true));
        Ok((draft, queue))
    })
    .await;
    let (draft, queue) = match filled {
        Ok(filled) => filled,
        Err(error) => {
            // Half a chat is worse than none: the whole one is still where it was, its queue too.
            if let Ok(db) = open(state) {
                let _ = crate::session_chat_queue::forget_session_chat_queue(
                    &db,
                    &project_id,
                    Some(&session_id),
                );
            }
            let _ = switch::lifecycle(state, "/api/removeSession", &project_id, &session_id).await;
            return Err(error);
        }
    };
    if let Some(draft) = draft {
        let _ = internal_rpc(
            state,
            "/api/setSessionChatDraft",
            json!({
                "projectId": project_id,
                "sessionId": session_id,
                "content": draft,
                "clientId": crate::session_chat_draft_versions::MOVED_DRAFT_CLIENT_ID,
                "draftVersion": { "draftId": uuid::Uuid::new_v4().to_string(), "revision": 1 },
            }),
        )
        .await;
    }
    for message in queue {
        let (worker, key) = (state.clone(), (project_id.clone(), session_id.clone()));
        let _ = blocking(move || put_in_queue(&worker, &key, &message)).await;
    }
    // Its agent starts at once, so what was queued goes out without anyone opening the chat. One
    // that can't start says so in the chat, which is here either way.
    let _ = switch::lifecycle(state, "/api/startSessionProvider", &project_id, &session_id).await;
    crate::session_chat_queue_runtime::kick_session_chat_queue();
    Ok(answer(&session_id))
}

/// Makes the row with the chat's own agent, on its model when this computer has it.
async fn create(
    state: &Arc<AppState>,
    project_id: &str,
    pack: &Pack,
) -> Result<Value, DomainStateError> {
    let mut last_error = String::new();
    let runtime = pack.runtime();
    for (agent, model, effort) in pack.launches() {
        let mut params = json!({
            "projectId": project_id,
            "agentId": agent,
            "title": pack.title,
            "draft": false,
            "requireLaunchCommand": true,
            "runtimeSettings": runtime,
        });
        if let Some(model) = model {
            params["agentModel"] = json!(model);
            if let Some(effort) = effort {
                params["agentEffort"] = json!(effort);
            }
        }
        match internal_rpc(state, "/api/createAgentSession", params).await {
            Ok(created) => return Ok(created),
            Err(error) => last_error = error,
        }
    }
    let _ = state.logger.log(crate::logging::GxserverLogInput {
        level: crate::logging::LogLevel::Warn,
        event: "chatMoveCreateFailed".to_string(),
        server_id: Some(state.metadata.server_id.clone()),
        request_id: None,
        client: None,
        duration_ms: None,
        error: Some(last_error),
        details: Some(json!({ "agent": pack.agent_id })),
    });
    Err(pack.cannot_start())
}

/// What of the chat is on this computer now: where each file and page of it is here.
pub(crate) struct Landed {
    pub(crate) joined: JoinedChat,
    copies: Vec<(String, String)>,
}

impl Landed {
    /// Names the chat's files and pages in `text` as they are called here.
    pub(crate) fn here(&self, text: &mut String) {
        for (there, copy) in &self.copies {
            if text.contains(there.as_str()) {
                *text = text.replace(there.as_str(), copy);
            }
        }
    }
}

/// Writes the chat's files and history into the folder of the chat `project_id` + `session_id`,
/// which needs no row yet, and names them as they are here in its draft and queue.
pub(crate) fn land(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    pack: &mut Pack,
) -> Result<Landed, DomainStateError> {
    let folder = history::folder(&state.paths.app_data_dir, project_id, session_id);
    let files = folder.join("files");
    let mut copies: Vec<(String, String)> = Vec::new();
    for file in &pack.files {
        let Ok(bytes) = BASE64.decode(&file.base64_data) else {
            continue;
        };
        let name = file
            .path
            .rsplit(['/', '\\'])
            .next()
            .map(|name| {
                name.replace(
                    |character: char| {
                        !(character.is_ascii_alphanumeric() || matches!(character, '.' | '_' | '-'))
                    },
                    "-",
                )
            })
            .map(|name| name.trim_start_matches('.').to_string())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| "file".to_string());
        let path = files.join(name);
        std::fs::create_dir_all(&files).map_err(internal)?;
        std::fs::write(&path, bytes).map_err(internal)?;
        copies.push((file.path.clone(), path.to_string_lossy().into_owned()));
    }
    for page in &pack.asks.pages {
        let at = |place: &str| format!("{place}/visual/{}", page.id);
        copies.push((
            at(&pack.pages_at),
            at(&format!("127.0.0.1:{}", state.config.listeners.local.port)),
        ));
    }
    // Longest first, so a path that begins another one never rewrites part of it.
    copies.sort_by_key(|(path, _)| std::cmp::Reverse(path.len()));
    let mut landed = Landed {
        joined: JoinedChat::default(),
        copies,
    };
    let mut lines = String::new();
    flate2::read::GzDecoder::new(BASE64.decode(&pack.history).map_err(internal)?.as_slice())
        .take(HISTORY_MAX_BYTES)
        .read_to_string(&mut lines)
        .map_err(internal)?;
    let mut rows = lines
        .lines()
        .map(serde_json::from_str::<SessionChatMessage>)
        .collect::<Result<Vec<_>, _>>()
        .map_err(internal)?;
    put_sounds_back(&mut rows, std::mem::take(&mut pack.sounds));
    for row in &mut rows {
        let mut texts = Vec::new();
        collect_texts(row, &mut texts);
        texts.into_iter().for_each(|text| landed.here(text));
    }
    if let Some(draft) = pack.draft.as_mut() {
        landed.here(draft);
    }
    for message in &mut pack.queue {
        landed.here(&mut message.text);
        message
            .images
            .iter_mut()
            .for_each(|image| landed.here(image));
    }
    let written = history::append(&folder, None, &rows).map_err(internal)?;
    landed.joined = JoinedChat {
        history: written.path.to_string_lossy().into_owned(),
        history_bytes: written.bytes,
        last_agent_id: pack.agent_id.clone(),
        divider: pack.divider.clone(),
        since: pack.since,
        ..JoinedChat::default()
    };
    Ok(landed)
}

/// Puts the chat's history, files and settings onto its new row, and answers what is still to be
/// sent through the chat box: its draft and its queue.
fn fill(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    mut pack: Pack,
) -> Result<(Option<String>, Vec<QueuedMessage>, OpenAsks), DomainStateError> {
    let mut joined = land(state, project_id, session_id, &mut pack)?.joined;
    let db = open(state)?;
    let repository = DomainRepository::new(&db, &state.metadata.server_id);
    let session = repository
        .get_session(project_id, session_id)?
        .ok_or_else(|| internal("the new row is gone"))?;
    let project_path = read_session_text(&session, "cwd").map(PathBuf::from);
    let handover = leave::write_handover(
        &state.paths.app_data_dir,
        &session,
        &mut joined,
        project_path.as_deref(),
        None,
    )?;
    joined.lead_in = handover.map(|handover| LeadIn {
        text: lead_in::for_moved_chat(
            &pack.title,
            &format!("the computer {}", pack.from_name),
            &handover.recent,
            handover.whole.as_deref(),
        ),
        sent_at: None,
    });
    let mut runtime = object_field(&session, "runtimeSettings");
    joined.write_to(&mut runtime);
    pack.asks.write_to(&mut runtime);
    let mut update = pack.columns();
    update.insert("projectId".into(), json!(project_id));
    update.insert("sessionId".into(), json!(session_id));
    update.insert("runtimeSettings".into(), Value::Object(runtime));
    repository.update_session(&update)?;
    crate::server::schedule_presentation_session_delta(
        state,
        &db,
        &repository,
        project_id,
        session_id,
    )?;
    Ok((pack.draft, pack.queue, pack.asks))
}

async fn finish(
    state: &Arc<AppState>,
    params: Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let key = (
        required(&params, "projectId")?,
        required(&params, "sessionId")?,
    );
    let move_id = required(&params, "moveId")?;
    let to = params
        .get("to")
        .and_then(Value::as_object)
        .cloned()
        .ok_or_else(|| DomainStateError::bad_request("Moving a chat needs to."))?;
    // Still held or not: the chat is on the other computer now, so it closes here either way.
    let held = release(&key, &move_id);
    let there = |field: &str| place::text_of(&to, field).unwrap_or_default();
    let to = Elsewhere {
        server_id: there("serverId"),
        project_id: there("projectId"),
        session_id: there("sessionId"),
        computer: place::text_of(&to, "computer").unwrap_or_else(|| "another computer".to_string()),
    };
    let (worker, wanted) = (state.clone(), key.clone());
    blocking(move || {
        let db = open(&worker)?;
        leave_row(&worker, &db, &wanted, &move_id, &to)
    })
    .await?;
    let closed = switch::lifecycle(state, "/api/killSession", &key.0, &key.1).await;
    drop(held);
    closed.map_err(|error| refuse(format!("The chat moved, but its old row stayed: {error}")))?;
    Ok(json!({ "moved": true }))
}

/// The chat `key` is at `to`: nothing of it waits, is pinned or goes out here any more. Its row is
/// still to be closed. Twice is the same as once.
pub(crate) fn leave_row(
    state: &AppState,
    db: &rusqlite::Connection,
    key: &Key,
    move_id: &str,
    to: &Elsewhere,
) -> Result<(), DomainStateError> {
    let repository = DomainRepository::new(db, &state.metadata.server_id);
    let session = repository
        .get_session(&key.0, &key.1)?
        .ok_or_else(|| DomainStateError::not_found("That chat no longer exists."))?;
    let mut runtime = object_field(&session, "runtimeSettings");
    runtime.insert(MOVED_TO_KEY.into(), moved_to(move_id, to));
    runtime.remove(crate::session_needs_you::RUNTIME_KEY);
    let mut update = Map::new();
    update.insert("projectId".into(), json!(key.0));
    update.insert("sessionId".into(), json!(key.1));
    update.insert("runtimeSettings".into(), Value::Object(runtime));
    for column in ["isPinned", "isParked", "isFavorite"] {
        update.insert(column.into(), json!(false));
    }
    repository.update_session(&update)?;
    // The chat moved either way; without its lane it is in its project's.
    let _ = crate::flow_lanes::follow_chat_to_computer(
        state,
        db,
        [&key.0, &key.1],
        [&to.server_id, &to.project_id, &to.session_id],
    );
    open_asks::let_go(state, db, key, to);
    // They went along; nothing here may still send them.
    crate::session_chat_queue::forget_session_chat_queue(db, &key.0, Some(&key.1))?;
    Ok(())
}

async fn cancel(
    state: &Arc<AppState>,
    params: Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let key = (
        required(&params, "projectId")?,
        required(&params, "sessionId")?,
    );
    match release(&key, &required(&params, "moveId")?) {
        Some(held) => go_on(state, &key, held.still).await,
        None => give_back(state, &key, false).await,
    }
    Ok(json!({ "cancelled": true }))
}

/// Where a chat of this computer went, when it left for another one.
pub(crate) fn moved_away(session: &Value) -> bool {
    moved_away::elsewhere(session).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn an_agent_gets_a_moment_for_its_last_message() {
        let key = |id: &str| ("Pmoment".to_string(), id.to_string());
        let soon = Duration::from_millis(200);
        // The move starts while the message is still under way.
        let lock = crate::acp::channel::session_switch_lock("Pmoment", "G1");
        let sends = lock.lock_owned().await;
        let sending = Sending::begin("Pmoment", "G1");
        let moves = tokio::spawn(async move {
            let quiet = quiet(&key("G1")).await.expect("quiet");
            settled(&key("G1"), &quiet).await;
        });
        tokio::time::sleep(soon).await;
        drop(sending);
        drop(sends);
        let waits = tokio::time::timeout(soon, moves).await;
        assert!(waits.is_err(), "it was sent just now");
        let other = quiet(&key("G2")).await.expect("quiet");
        let goes_on = tokio::time::timeout(soon, settled(&key("G2"), &other)).await;
        assert!(goes_on.is_ok(), "nothing was sent to it");
    }

    /// A computer from before sounds reads the history without them, and a newer one gets every
    /// row back in its place.
    #[test]
    fn sounds_leave_a_packed_history_and_come_back() {
        let sound = json!({ "type": "sound-ref", "path": "/s/rain.wav" });
        let text = |words: &str| json!({ "type": "text", "text": words });
        let whole: Vec<SessionChatMessage> = [
            ("u", "user", json!([text("Rain, please.")])),
            ("c", "assistant", json!([sound])),
            ("t", "tool", json!([text("ok"), sound])),
            ("c2", "assistant", json!([sound])),
            ("a", "assistant", json!([text("Here.")])),
        ]
        .into_iter()
        .map(|(id, role, blocks)| {
            serde_json::from_value(json!({
                "id": id, "role": role, "blocks": blocks, "timestamp": 1, "source": "transcript",
            }))
            .expect("a row")
        })
        .collect();
        let mut rows = whole.clone();
        let sounds = take_sounds(&mut rows);
        assert_eq!(rows.len(), 3);
        assert!(!json!(rows).to_string().contains("sound-ref"));
        put_sounds_back(&mut rows, sounds);
        assert_eq!(rows, whole);
    }
}
