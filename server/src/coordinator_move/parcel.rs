//! What travels when a coordinator moves: its chat, as any chat's (joined_chat/computer.rs), its
//! records, and which workers it has. And the seal: what the old computer compares, right before it
//! lets go, with what it packed.

use std::collections::HashMap;
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use sha2::Digest as _;

use super::ledger::Place;
use super::records::Records;
use super::workers::{self, Shown, Worker};
use super::{internal, refuse, Key, Result};
use crate::agents::object_field;
use crate::coordinators::Allowed;
use crate::domain::{DomainRepository, DomainStateError};
use crate::joined_chat::computer::{self, Pack};
use crate::joined_chat::record::JoinedChat;
use crate::server::AppState;
use crate::session_chat_open_questions::KEPT_WITH_THE_CHAT;

/// After the two versions of an ordinary chat's pack, which a computer that knows no coordinator
/// moves refuses.
const VERSION: u64 = 3;
/// A coordinator's worker with its code (crew_leaving.rs).
const WORKER_VERSION: u64 = 5;
/// The most a parcel's contents may unzip to.
const CONTENTS_MAX_BYTES: u64 = 512 * 1024 * 1024;
const FOLDER: &str = "coordinator-moves";

#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct Contents {
    pub(super) chat: Pack,
    /// What the chat's row keeps about its questions and pages.
    pub(super) questions: Map<String, Value>,
    pub(super) records: Records,
    pub(super) workers: Vec<Worker>,
    /// What its agent may do without asking.
    pub(super) approval: Allowed,
}

/// How a move goes over the wire. The app that carries it reads only this.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct Parcel {
    pub(super) version: u64,
    pub(super) move_id: String,
    pub(super) key_hash: String,
    pub(super) seal: String,
    pub(super) counts: Value,
    pub(super) line: Vec<String>,
    pub(super) from: Value,
    pub(super) to_name: String,
    /// [`Contents`], zipped, in one string with its hash: whatever a computer on the way does with
    /// JSON, it comes as it was sent or not at all.
    pub(super) contents: String,
    pub(super) contents_hash: String,
    /// The messages of its queue that are in it. One that comes later is sent after it
    /// (leaving.rs `late_messages`).
    pub(super) queued: Vec<String>,
    /// The unsent text of its box that is in it.
    pub(super) typed: Option<String>,
}

pub(super) fn hash(bytes: &[u8]) -> String {
    hex::encode(sha2::Sha256::digest(bytes))
}

impl Parcel {
    pub(super) fn is_worker(&self) -> bool {
        self.version == WORKER_VERSION
    }

    pub(super) fn fill(&mut self, contents: &Contents) -> Result<()> {
        self.fill_as(VERSION, contents)
    }

    pub(super) fn fill_worker(&mut self, load: &impl Serialize) -> Result<()> {
        self.fill_as(WORKER_VERSION, load)
    }

    fn fill_as(&mut self, version: u64, contents: &impl Serialize) -> Result<()> {
        let mut zip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        serde_json::to_writer(&mut zip, contents).map_err(internal)?;
        zip.flush().map_err(internal)?;
        self.version = version;
        self.contents = BASE64.encode(zip.finish().map_err(internal)?);
        self.contents_hash = hash(self.contents.as_bytes());
        if self.contents.len() > computer::PACK_MAX_BYTES - 1024 * 1024 {
            return Err(computer::too_big());
        }
        Ok(())
    }

    /// The parcel in a request, whole.
    pub(super) fn of(value: Value) -> Result<Self> {
        let version = value["version"].as_u64();
        if version.is_some_and(|version| version > WORKER_VERSION) {
            return Err(refuse("Update Ghostex on this computer first."));
        }
        let parcel: Self = serde_json::from_value(value).map_err(internal)?;
        let whole = matches!(parcel.version, VERSION | WORKER_VERSION)
            && is_move_id(&parcel.move_id)
            && parcel.contents_hash == hash(parcel.contents.as_bytes());
        if !whole {
            return Err(internal("it didn't come whole"));
        }
        Ok(parcel)
    }

    pub(super) fn open<T: serde::de::DeserializeOwned>(&self) -> Result<T> {
        let zipped = BASE64.decode(&self.contents).map_err(internal)?;
        let unzipped = flate2::read::GzDecoder::new(zipped.as_slice()).take(CONTENTS_MAX_BYTES);
        serde_json::from_reader(std::io::BufReader::new(unzipped)).map_err(internal)
    }
}

/// A move's id names its file.
pub(super) fn is_move_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Where a computer keeps what it packed or got until the move is over.
pub(super) fn file(state: &AppState, move_id: &str) -> Result<PathBuf> {
    if !is_move_id(move_id) {
        return Err(internal("a move without an id"));
    }
    let folder = state.paths.app_data_dir.join(FOLDER);
    Ok(folder.join(format!("{move_id}.json")))
}

pub(super) fn save(path: &Path, value: &impl Serialize) -> Result<()> {
    let folder = path.parent().ok_or_else(|| internal("no folder"))?;
    std::fs::create_dir_all(folder).map_err(internal)?;
    // Under its own name only once it is whole.
    let unfinished = path.with_extension("part");
    super::durable::write_file(&unfinished, &serde_json::to_vec(value).map_err(internal)?)?;
    std::fs::rename(&unfinished, path).map_err(internal)?;
    super::durable::sync_folder(folder)
}

pub(super) fn load<T: serde::de::DeserializeOwned>(path: &Path) -> Result<Option<T>> {
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map(Some).map_err(internal),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(internal(error)),
    }
}

/// The chat's project and row.
pub(super) fn row(db: &Connection, server_id: &str, key: &Key) -> Result<(Value, Value)> {
    let repository = DomainRepository::new(db, server_id);
    let gone = || DomainStateError::not_found("That coordinator no longer exists.");
    Ok((
        repository.get_project(&key.0)?.ok_or_else(gone)?,
        repository.get_session(&key.0, &key.1)?.ok_or_else(gone)?,
    ))
}

pub(super) struct Packed {
    pub(super) contents: Contents,
    pub(super) seal: String,
    pub(super) counts: Value,
    pub(super) queued: Vec<String>,
    pub(super) typed: Option<String>,
}

/// Everything of the coordinator in the chat `key`, all of one moment.
pub(super) fn pack(
    state: &AppState,
    db: &Connection,
    key: &Key,
    names: (String, String),
    move_id: &str,
    shown: &HashMap<Key, Shown>,
) -> Result<Packed> {
    let moment = db.unchecked_transaction().map_err(internal)?;
    let server_id = state.metadata.server_id.as_str();
    let (project, session) = row(&moment, server_id, key)?;
    let mut questions = object_field(&session, "runtimeSettings");
    questions.retain(|name, _| KEPT_WITH_THE_CHAT.contains(&name.as_str()));
    let workers = workers::read(&moment, server_id, key, shown)?;
    let mut chat = computer::pack_of(state, &moment, key, names.0, names.1, move_id.to_string())?;
    let queued = (crate::session_chat_queue::read_snapshot(&moment, &key.0, &key.1)?.queue)
        .into_iter()
        .map(|prompt| prompt.id)
        .collect();
    // Reports that were kept for a worker's next one count as reported, so nothing there would
    // read them again. They go along as messages.
    for (worker, held) in held(&moment, server_id, &workers) {
        let from = format!(
            "{}:{}:{}",
            worker.server_id, worker.project_id, worker.session_id
        );
        let title = &worker.title;
        chat.queue.push(computer::QueuedMessage {
            text: crate::coordinators::append_held_reports(
                format!(
                    "From your worker \"{title}\" ({from}), before you moved to this computer."
                ),
                &held,
            ),
            images: Vec::new(),
            paused: false,
            comes_back: false,
            unsure: false,
        });
    }
    let typed =
        crate::session_chat_queue::read_session_chat_draft_content(&moment, &key.0, &key.1)?;
    let mut records = Records::read(&moment, key)?;
    records.take_along_shared(&moment, key)?;
    let contents = Contents {
        chat,
        questions,
        records,
        workers,
        approval: Allowed::of_chat(&moment, &project, &session)?,
    };
    let seal = seal(state, &moment, key, None)?;
    let counts = contents.counts();
    Ok(Packed {
        contents,
        seal,
        counts,
        queued,
        typed,
    })
}

type Held = Vec<crate::coordinators::HeldThreadReport>;

/// The reports of its workers here that wait for their next one (coordinators/held_reports.rs).
fn held<'a>(db: &Connection, server_id: &str, workers: &'a [Worker]) -> Vec<(&'a Worker, Held)> {
    let mut all = crate::coordinators::held_reports_in(db);
    let here = workers
        .iter()
        .filter(|worker| worker.server_id == server_id);
    here.filter_map(|worker| {
        let key = (worker.project_id.clone(), worker.session_id.clone());
        Some((worker, all.remove(&key)?))
    })
    .collect()
}

impl Contents {
    /// What the new computer has to have before the old one lets its own go.
    pub(super) fn counts(&self) -> Value {
        let mut counts = self.records.counts();
        counts["workers"] = json!(self.workers.len());
        counts["messages"] = json!(self.chat.queue.len());
        counts["pages"] = json!(self.chat.asks.pages.len());
        counts["reminders"] = json!(self.chat.asks.reminders());
        counts
    }
}

/// One hash over everything of the coordinator that has to be the same when the key leaves, read
/// now. The chat's transcript counts by its size and time: only its agent writes there.
///
/// CDXC:Coordinators 2026-12-29 WHY:
/// While a coordinator is packed every way to change it waits or is refused, but there are many
/// ways and more will come. So the hand-over looks once more: one that was forgotten costs a second
/// try, not a lost note.
///
/// Messages that came after it was packed, and what was typed into its box, don't count: they are
/// taken along later. `queued` are the ones that were packed; `None` is all there are.
pub(super) fn seal(
    state: &AppState,
    db: &Connection,
    key: &Key,
    queued: Option<&[String]>,
) -> Result<String> {
    let server_id = state.metadata.server_id.as_str();
    let (_, session) = row(db, server_id, key)?;
    let mut seal = sha2::Sha256::new();
    Records::read(db, key)?.seal(&mut seal);
    let workers = workers::read(db, server_id, key, &HashMap::new())?;
    workers::seal(&workers, &mut seal);
    let held: Vec<Held> = held(db, server_id, &workers)
        .into_iter()
        .map(|(_, held)| held)
        .collect();
    let runtime = object_field(&session, "runtimeSettings");
    let mut queue = crate::session_chat_queue::read_snapshot(db, &key.0, &key.1)?.queue;
    if let Some(queued) = queued {
        queue.retain(|prompt| queued.contains(&prompt.id));
    }
    let transcript = crate::joined_chat::current_transcript(&session).map(|(_, path)| {
        let about = std::fs::metadata(&path).ok();
        json!([
            path.to_string_lossy(),
            about.as_ref().map(std::fs::Metadata::len),
            about
                .and_then(|about| about.modified().ok())
                .and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|since| since.as_millis().to_string()),
        ])
    });
    let history = JoinedChat::of_session(&session);
    let chat = json!({
        "title": session.get("title"),
        "agent": session.get("agentId"),
        "questions": KEPT_WITH_THE_CHAT.map(|name| runtime.get(name)),
        "needsYou": runtime.get(crate::session_needs_you::RUNTIME_KEY),
        "held": held,
        "queue": queue
            .iter()
            .map(|prompt| (&prompt.text, &prompt.image_paths, prompt.paused))
            .collect::<Vec<_>>(),
        "reminders": crate::automations::pending_reminders(db, &key.0, &key.1)?,
        "pages": crate::joined_chat::open_asks::open_page_ids(state, db, key),
        "transcript": transcript,
        "history": history.map(|history| (history.history, history.history_bytes)),
    });
    seal.update(chat.to_string().as_bytes());
    Ok(hex::encode(seal.finalize()))
}

/// The other computer as `moved_away` names it.
pub(super) fn elsewhere(place: &Place) -> crate::joined_chat::moved_away::Elsewhere {
    crate::joined_chat::moved_away::Elsewhere {
        server_id: place.server_id.clone(),
        project_id: place.project_id.clone(),
        session_id: place.session_id.clone(),
        computer: match place.computer.as_str() {
            "" => "another computer".to_string(),
            name => name.to_string(),
        },
    }
}
