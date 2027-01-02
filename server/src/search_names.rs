//! `/api/readSearchNames`: the names the one search (Cmd+K) looks through that its client does not
//! hold yet: closed chats, Live pages, automations, GBots, work items and answered questions. Clients
//! keep them and filter on their own, so a key press asks no computer for a name; the words said in
//! chats come from chat_search/, the words on Live pages from page_search/.
//!
//! Every list carries a `revision`. A client sends the revisions it holds (`known`), and a list
//! that is the same comes back without its rows, so opening the search again costs a few bytes
//! however long the history is.
//!
//! SEE-ALSO: packages/gx-core/src/quick_access/names.rs (reads the rows by position),
//! apps/mobile/app/src/search/names.ts (the phone's copy).

use std::collections::HashSet;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use rusqlite::Connection;
use serde_json::{json, Map, Value};

use crate::domain::{sql_error, DomainStateError};
use crate::server::AppState;

pub(crate) const SEARCH_NAMES_ENDPOINT: &str = "/api/readSearchNames";

/// Answers `{ known?: { chats, pages, automations, bots, work, answered }, work?: true }` with the
/// same names, each `{ revision, rows? }`. `work` and `answered` come only to a client that asks for
/// them with `work: true`; phones from before 15.1 would load them each time and show nothing. Rows
/// are arrays, newest first:
/// - chats: projectId, sessionId, title, closedAt, agentIcon, projectName, from outside Ghostex (0
///   no, 1 yes, 2 yes and its folder or transcript is gone, so it cannot be opened), tag
/// - pages: id, title, createdAt, the chat's global session ref
/// - automations: projectId, automationId, name, enabled (0 or 1)
/// - bots: botId, name, title, projectId, color (empty while GBots are off)
/// - work: the coordinator's projectId and sessionId, item number, title, status (`later`, `moving`,
///   `waiting`, `finished`), finishedAt or createdAt, projectName, and the projectId and sessionId of
///   the chat that opens: the last one that worked on it and still exists, or the coordinator
/// - answered: projectId and sessionId of the chat that opens, question tag, question, answer,
///   answered at, projectName
///
/// Blocking.
pub(crate) fn read(
    state: &AppState,
    db: &Connection,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let known = params.get("known");
    let mut answer = json!({
        "chats": closed_chats(state, db, known)?,
        "pages": listed("pages", crate::visual_pages::page_names(&state.paths.root_dir), known),
        "automations": listed("automations", automations(db)?, known),
        "bots": listed("bots", bots(state, db)?, known),
        "visualBase": format!("http://127.0.0.1:{}/visual/", state.metadata.port),
    });
    if params.get("work") == Some(&Value::Bool(true)) {
        let (work, answered) = work_items(db)?;
        answer["work"] = listed("work", work, known);
        answer["answered"] = listed("answered", answered, known);
    }
    Ok(answer)
}

/// The work items of every coordinator, the finished ones it put away too, and the questions of
/// theirs that the user answered. An item none of whose chats exist any more is left out: there is
/// nothing to open.
fn work_items(db: &Connection) -> Result<(Vec<Value>, Vec<Value>), DomainStateError> {
    let mut chats: HashSet<(String, String)> = HashSet::new();
    let mut statement = db
        .prepare_cached("SELECT projectId, sessionId FROM sessions")
        .map_err(sql_error)?;
    let rows = statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .map_err(sql_error)?;
    for chat in rows {
        chats.insert(chat.map_err(sql_error)?);
    }
    let mut statement = db
        .prepare_cached(
            "SELECT item.coordinatorProjectId, item.coordinatorSessionId, item.itemNumber,
                    item.title, item.status, IFNULL(item.finishedAt, item.createdAt) AS at,
                    item.threadsJson, item.asksJson, IFNULL(project.name, '')
             FROM coordinator_work_items item
             LEFT JOIN projects project ON project.projectId = item.coordinatorProjectId
             WHERE item.droppedAt IS NULL
             UNION ALL
             SELECT item.coordinatorProjectId, item.coordinatorSessionId, item.itemNumber,
                    item.title, 'finished', item.finishedAt, '[]', '[]', IFNULL(project.name, '')
             FROM coordinator_work_archive item
             LEFT JOIN projects project ON project.projectId = item.coordinatorProjectId
             ORDER BY at DESC",
        )
        .map_err(sql_error)?;
    let mut rows = statement.query([]).map_err(sql_error)?;
    let (mut work, mut answered) = (Vec::new(), Vec::new());
    while let Some(row) = rows.next().map_err(sql_error)? {
        let text = |at: usize| row.get::<_, String>(at).map_err(sql_error);
        let json_list = |at: usize| -> Result<Vec<Value>, DomainStateError> {
            Ok(serde_json::from_str(&text(at)?).unwrap_or_default())
        };
        let coordinator = (text(0)?, text(1)?);
        let worked = json_list(6)?
            .iter()
            .rev()
            .filter(|thread| thread["serverId"].as_str().unwrap_or_default().is_empty())
            .filter_map(|thread| {
                Some((
                    thread["projectId"].as_str()?.to_string(),
                    thread["sessionId"].as_str()?.to_string(),
                ))
            })
            .find(|chat| chats.contains(chat));
        let Some(opens) =
            worked.or_else(|| chats.contains(&coordinator).then(|| coordinator.clone()))
        else {
            continue;
        };
        let (title, project) = (text(3)?, text(8)?);
        if !title.trim().is_empty() {
            let number: i64 = row.get(2).map_err(sql_error)?;
            work.push(json!([
                coordinator.0,
                coordinator.1,
                number,
                title.trim(),
                text(4)?,
                text(5)?,
                project,
                opens.0,
                opens.1,
            ]));
        }
        for ask in json_list(7)? {
            let part = |key: &str| ask[key].as_str().unwrap_or_default().trim().to_string();
            if part("answered").is_empty() || part("text").is_empty() {
                continue;
            }
            answered.push(json!([
                opens.0,
                opens.1,
                part("tag"),
                part("text"),
                part("answered")
                    .chars()
                    .take(ANSWER_CHARS)
                    .collect::<String>(),
                part("settledAt"),
                project,
            ]));
        }
    }
    answered.sort_by(|a, b| b[5].as_str().cmp(&a[5].as_str()));
    Ok((work, answered))
}

/// An answer is a line under its question, not a text to read.
const ANSWER_CHARS: usize = 240;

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
