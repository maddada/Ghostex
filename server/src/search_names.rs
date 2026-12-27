//! `/api/readSearchNames`: the names the one search (Cmd+K) looks through that its client does not
//! hold yet: closed chats, Live pages, automations and GBots. Clients keep them and filter on their own,
//! so a key press asks no computer for a name; the words said in chats come from chat_search/.
//!
//! Every list carries a `revision`. A client sends the revisions it holds (`known`), and a list
//! that is the same comes back without its rows, so opening the search again costs a few bytes
//! however long the history is.
//!
//! SEE-ALSO: packages/gx-core/src/quick_access/names.rs (reads the rows by position),
//! apps/mobile/app/src/search/names.ts (the phone's copy).

use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use rusqlite::Connection;
use serde_json::{json, Map, Value};

use crate::domain::{sql_error, DomainStateError};
use crate::server::AppState;

pub(crate) const SEARCH_NAMES_ENDPOINT: &str = "/api/readSearchNames";

/// Answers `{ known?: { chats, pages, automations, bots } }` with the same names, each
/// `{ revision, rows? }`. Rows are arrays, newest first:
/// - chats: projectId, sessionId, title, closedAt, agentIcon, projectName, from outside Ghostex (0
///   no, 1 yes, 2 yes and its folder or transcript is gone, so it cannot be opened), tag
/// - pages: id, title, createdAt, the chat's global session ref
/// - automations: projectId, automationId, name, enabled (0 or 1)
/// - bots: botId, name, title, projectId, color (empty while GBots are off)
///
/// Blocking.
pub(crate) fn read(
    state: &AppState,
    db: &Connection,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let known = params.get("known");
    Ok(json!({
        "chats": closed_chats(state, db, known)?,
        "pages": listed("pages", crate::visual_pages::page_names(&state.paths.root_dir), known),
        "automations": listed("automations", automations(db)?, known),
        "bots": listed("bots", bots(state, db)?, known),
        "visualBase": format!("http://127.0.0.1:{}/visual/", state.metadata.port),
    }))
}

/// What the closed chats were read from, and what that read came to.
struct ClosedChatsRead {
    server_id: String,
    outside_chats: bool,
    /// How many chats and closed chats there are, and the newest change to a closed one and to a
    /// project.
    stamp: (i64, i64, Option<String>, Option<String>),
    revision: String,
    at: Instant,
}

static CLOSED_CHATS_READ: Mutex<Option<ClosedChatsRead>> = Mutex::new(None);

/// A folder or transcript deleted on disk changes no stamp, so the list is read again after this.
const CLOSED_CHATS_READ_FOR: Duration = Duration::from_secs(600);

/// The closed chats. Reading them costs some 60 µs each, because which ones Previous Sessions lists
/// takes every chat's whole row, so a client that holds the list of an unchanged stamp is answered
/// without reading them.
fn closed_chats(
    state: &AppState,
    db: &Connection,
    known: Option<&Value>,
) -> Result<Value, DomainStateError> {
    let server_id = state.metadata.server_id.as_str();
    let outside_chats = crate::agent_data_access::outside_chats_allowed(&state.paths);
    let stamp = db
        .prepare_cached(
            "SELECT COUNT(*),
                    IFNULL(SUM(lifecycleState NOT IN ('running', 'sleeping')), 0),
                    MAX(CASE WHEN lifecycleState NOT IN ('running', 'sleeping') THEN updatedAt END),
                    (SELECT MAX(updatedAt) FROM projects)
             FROM sessions",
        )
        .and_then(|mut statement| {
            statement.query_row([], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
            })
        })
        .map_err(sql_error)?;
    let held = || {
        CLOSED_CHATS_READ
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    };
    let known_revision = known.and_then(|known| known["chats"].as_str());
    if held().as_ref().is_some_and(|read| {
        read.stamp == stamp
            && read.server_id == server_id
            && read.outside_chats == outside_chats
            && read.at.elapsed() < CLOSED_CHATS_READ_FOR
            && known_revision == Some(read.revision.as_str())
    }) {
        return Ok(json!({ "revision": known_revision }));
    }
    let at = Instant::now();
    let rows = crate::presentation::closed_chat_names(db, server_id, outside_chats)?;
    let answer = listed("chats", rows, known);
    *held() = Some(ClosedChatsRead {
        server_id: server_id.to_string(),
        outside_chats,
        stamp,
        revision: answer["revision"].as_str().unwrap_or_default().to_string(),
        at,
    });
    Ok(answer)
}

/// For a change to which chats are listed that no stamp shows.
pub(crate) fn read_closed_chats_again() {
    *CLOSED_CHATS_READ
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = None;
}

fn listed(name: &str, rows: Vec<Value>, known: Option<&Value>) -> Value {
    let mut hasher = DefaultHasher::new();
    for row in &rows {
        row.hash(&mut hasher);
    }
    let revision = format!("{:016x}", hasher.finish());
    if known.and_then(|known| known[name].as_str()) == Some(revision.as_str()) {
        return json!({ "revision": revision });
    }
    json!({ "revision": revision, "rows": rows })
}

fn bots(state: &AppState, db: &Connection) -> Result<Vec<Value>, DomainStateError> {
    if !crate::gbots::gbots_on(&state.paths) {
        return Ok(Vec::new());
    }
    let bots = crate::gbots::all_gbots(db)?;
    Ok(bots
        .into_iter()
        .map(|bot| {
            let color = crate::gbots::gbot_color_hex(&bot.color);
            json!([bot.bot_id, bot.name, bot.title, bot.project_id, color])
        })
        .collect())
}

fn automations(db: &Connection) -> Result<Vec<Value>, DomainStateError> {
    let mut statement = db
        .prepare_cached(
            "SELECT projectId, automationId, name, enabled FROM automations
             ORDER BY updatedAt DESC, automationId",
        )
        .map_err(sql_error)?;
    let rows = statement
        .query_map([], |row| {
            Ok(json!([
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, i64>(3)?,
            ]))
        })
        .map_err(sql_error)?;
    rows.collect::<Result<_, _>>().map_err(sql_error)
}
