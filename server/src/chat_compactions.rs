//! Who asked for each compaction in a chat, so its row can say why it happened.
//!
//! CDXC:SessionChat 2026-12-23 WHY:
//! A `/compact` Ghostex sends and one the user typed are the same row in the agent's transcript, and
//! guessing from how long the chat had been idle would blame Ghostex for the user's own. So whoever
//! sends one says why: [`with_cause`] runs the send, and the one place every message passes
//! (`session_chat_queue_runtime/send.rs`) writes the request down just before it is typed
//! ([`record_request`]). A send nobody gave a cause is the user's. When the chat's rows are read, the
//! first compaction after a request is that request's ([`resolve`]), and only when the rows prove it
//! is the first: they reach back past the request, or they are the ones the agent is writing right
//! now. The row's id is then kept with its cause, so it stays true after a restart, in a fork and on
//! every client. What nothing recorded is called `unknown`, never guessed.
//! SEE-ALSO: packages/gx-chat-core/src/transcript/compaction.rs (the user's decision and the words).

use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::sync::OnceLock;

use ghostex_gx_chat_core::transcript::compaction::{
    self as rows, compaction_row, CompactionRow, UNKNOWN,
};
use ghostex_gx_chat_core::transcript::message_numbers::is_own_prompt;
use ghostex_gx_protocol::{ChatMessage, ChatRole};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Map, Value};

use crate::paths::GxserverPaths;
use crate::storage::open_gxserver_database;

/// The `metadata` key holding when this gxserver started writing requests down (epoch ms).
const SINCE_KEY: &str = "chatCompactionsSince";
/// The send param (and queue column) naming why Ghostex sends a `/compact`.
pub(crate) const CAUSE_PARAM: &str = "compactReason";
/// `/api/setAutomaticCompaction`: a row's ⋯ menu turns its setting off or on.
pub(crate) const SET_ENDPOINT: &str = "/api/setAutomaticCompaction";
/// How long after a request its compaction can still start: a big chat takes minutes, a chat that
/// refused to compact never does.
const REQUEST_LIFE_MS: i64 = 30 * 60_000;
/// Rows longer than this are prose that mentions compacting, not one of the rows here.
const LONGEST_ROW: usize = 4_000;

/// The user's own.
const USER: &str = "user";
const FULL: &str = "full";
pub(crate) const QUICK: &str = "quick";
pub(crate) const IDLE_CLAUDE: &str = "idle:claude";
pub(crate) const COORDINATOR: &str = "coordinator";
pub(crate) const WORKER: &str = "worker";
pub(crate) const RESTART: &str = "restart";
pub(crate) const LIMIT: &str = "limit";
pub(crate) const AUTOPILOT: &str = "autopilot";
/// The agent refused to go on with a full chat (accounts/refused_request.rs).
pub(crate) const FULL_CHAT: &str = "fullChat";

/// Every cause a send may name.
const CAUSES: [&str; 11] = [
    IDLE_CLAUDE,
    "idle:antigravity",
    "idle:opencode",
    "idle:grok",
    COORDINATOR,
    WORKER,
    RESTART,
    LIMIT,
    AUTOPILOT,
    FULL_CHAT,
    rows::BEFORE_SENDING,
];

fn known_cause(cause: &str) -> Option<&'static str> {
    CAUSES.into_iter().find(|known| *known == cause)
}

/// The cause for `agent`'s idle compaction.
pub(crate) fn idle_cause(agent: &str) -> &'static str {
    known_cause(&format!("idle:{agent}")).unwrap_or(IDLE_CLAUDE)
}

/// A cause as the chat reads it: the reason, and the setting that turns it off.
fn reason_and_setting(cause: &str) -> (&str, Option<&'static str>) {
    match cause {
        IDLE_CLAUDE => ("idle", Some(rows::CLAUDE_IDLE)),
        "idle:antigravity" => ("idle", Some(rows::ANTIGRAVITY_IDLE)),
        "idle:opencode" => ("idle", Some(rows::OPENCODE_IDLE)),
        "idle:grok" => ("idle", Some(rows::GROK_IDLE)),
        COORDINATOR => (COORDINATOR, Some(rows::CLAUDE_IDLE)),
        WORKER => (WORKER, Some(rows::WORKERS)),
        QUICK => (QUICK, Some(rows::QUICK)),
        rows::BEFORE_SENDING => (rows::BEFORE_SENDING, Some(rows::OFFER)),
        other => (other, None),
    }
}

tokio::task_local! {
    static CAUSE: &'static str;
}

/// Runs a send whose `/compact`, if it is one, Ghostex decided on for `cause`; an unknown or
/// missing cause leaves it the user's.
pub(crate) async fn with_cause<F: Future>(cause: Option<&str>, send: F) -> F::Output {
    match cause.and_then(known_cause) {
        Some(cause) => CAUSE.scope(cause, send).await,
        None => send.await,
    }
}

/// The current task-local compaction cause, if any, for propagation into an off-worker thread.
pub(crate) fn current_cause() -> Option<&'static str> {
    CAUSE.try_with(|cause| *cause).ok()
}

/// Runs synchronous `work` with a propagated compaction cause from [`current_cause`].
pub(crate) fn within_cause_sync<T>(cause: Option<&'static str>, work: impl FnOnce() -> T) -> T {
    match cause {
        Some(cause) => CAUSE.sync_scope(cause, work),
        None => work(),
    }
}

/// The cause named in a send's params.
pub(crate) fn cause_param(params: &Map<String, Value>) -> Option<&'static str> {
    params
        .get(CAUSE_PARAM)
        .and_then(Value::as_str)
        .and_then(known_cause)
}

/// The cause a queued message was queued with.
pub(crate) fn queued_cause(paths: &GxserverPaths, prompt_id: &str) -> Option<String> {
    open_gxserver_database(paths)
        .ok()?
        .query_row(
            "SELECT compactReason FROM session_chat_queued_prompts WHERE promptId = ?1",
            [prompt_id],
            |row| row.get::<_, Option<String>>(0),
        )
        .optional()
        .ok()
        .flatten()
        .flatten()
}

fn is_compact_command(text: &str) -> bool {
    let mut words = text.split_whitespace();
    words
        .next()
        .is_some_and(|word| word.eq_ignore_ascii_case("/compact"))
}

/// Writes down that `text` is about to be typed, when it is a `/compact`. Answers what
/// [`withdraw_request`] takes back when the send fails.
///
/// CDXC:SessionChat 2026-12-23 WHY: requests are never dropped for being old, only once their rows
/// were seen or the session is removed: a chat compacted overnight may be opened days later, and
/// without its request that compaction would read as the user's own.
pub(crate) fn record_request(
    paths: &GxserverPaths,
    project_id: &str,
    session_id: &str,
    text: &str,
) -> Option<i64> {
    if !is_compact_command(text) {
        return None;
    }
    let cause = CAUSE.try_with(|cause| *cause).unwrap_or(USER);
    let db = open_gxserver_database(paths).ok()?;
    let now = chrono::Utc::now().timestamp_millis();
    since_ms(&db);
    db.execute(
        "INSERT INTO chat_compaction_requests (projectId, sessionId, cause, atMs) \
         VALUES (?1, ?2, ?3, ?4)",
        params![project_id, session_id, cause, now],
    )
    .ok()?;
    Some(db.last_insert_rowid())
}

pub(crate) fn withdraw_request(paths: &GxserverPaths, request: Option<i64>) {
    let Some(request) = request else {
        return;
    };
    if let Ok(db) = open_gxserver_database(paths) {
        let _ = db.execute(
            "DELETE FROM chat_compaction_requests WHERE requestId = ?1",
            [request],
        );
    }
}

/// From an agent's host process: these compaction records came with Quick Compact's prepared
/// summary. `asked`: a `/compact` brought it in, so they are whoever sent that one's.
pub(crate) fn record_quick(project_id: &str, session_id: &str, row_ids: &[String], asked: bool) {
    let paths = crate::paths::get_gxserver_paths(None);
    let Ok(db) = open_gxserver_database(&paths) else {
        return;
    };
    let now = chrono::Utc::now().timestamp_millis();
    let request: Option<(i64, String)> = asked
        .then(|| {
            db.query_row(
                "SELECT requestId, cause FROM chat_compaction_requests \
                 WHERE projectId = ?1 AND sessionId = ?2 AND atMs >= ?3 \
                 ORDER BY atMs DESC LIMIT 1",
                params![project_id, session_id, now - REQUEST_LIFE_MS],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .ok()
            .flatten()
        })
        .flatten();
    let cause = match &request {
        Some((_, cause)) => cause.as_str(),
        None if asked => USER,
        None => QUICK,
    };
    for id in row_ids {
        keep_row(&db, project_id, session_id, id, cause);
    }
    if let Some((id, _)) = request {
        let _ = db.execute(
            "DELETE FROM chat_compaction_requests WHERE requestId = ?1",
            [id],
        );
    }
}

fn keep_row(db: &Connection, project_id: &str, session_id: &str, row_id: &str, cause: &str) {
    let _ = db.execute(
        "INSERT OR IGNORE INTO chat_compaction_rows (projectId, sessionId, rowId, cause, atMs) \
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            project_id,
            session_id,
            row_id,
            cause,
            chrono::Utc::now().timestamp_millis()
        ],
    );
}

/// Forgets a removed session's compactions, or a removed project's (`None`).
pub(crate) fn forget(db: &Connection, project_id: &str, session_id: Option<&str>) {
    for table in ["chat_compaction_requests", "chat_compaction_rows"] {
        let _ = db.execute(
            &format!("DELETE FROM {table} WHERE projectId = ?1 AND (?2 IS NULL OR sessionId = ?2)"),
            params![project_id, session_id],
        );
    }
}

/// When this gxserver started writing requests down, stamped the first time it is asked: an
/// unrecorded compaction before it could be anyone's.
fn since_ms(db: &Connection) -> i64 {
    static SINCE: OnceLock<i64> = OnceLock::new();
    if let Some(since) = SINCE.get() {
        return *since;
    }
    let now = chrono::Utc::now();
    let _ = db.execute(
        "INSERT INTO metadata (key, value, updatedAt) VALUES (?1, ?2, ?3) \
         ON CONFLICT(key) DO NOTHING",
        params![
            SINCE_KEY,
            now.timestamp_millis().to_string(),
            now.to_rfc3339()
        ],
    );
    let stored = db
        .query_row(
            "SELECT value FROM metadata WHERE key = ?1",
            [SINCE_KEY],
            |row| row.get::<_, String>(0),
        )
        .ok()
        .and_then(|value| value.parse().ok());
    match stored {
        Some(since) => *SINCE.get_or_init(|| since),
        // Unreadable now: nothing is certain until it can be read.
        None => i64::MAX,
    }
}

struct Installed {
    paths: GxserverPaths,
    server_id: String,
}

static INSTALLED: OnceLock<Installed> = OnceLock::new();

/// Lets the frame builders, which have no `AppState`, reach the database, and stamps when
/// recording began. Called once when gxserver starts.
pub(crate) fn install(paths: &GxserverPaths, server_id: &str) {
    let _ = INSTALLED.set(Installed {
        paths: paths.clone(),
        server_id: server_id.to_string(),
    });
    if let Ok(db) = open_gxserver_database(paths) {
        since_ms(&db);
    }
}

/// One of a chat's rows, as far as this needs it.
#[derive(Clone, Debug)]
struct Row {
    index: usize,
    id: String,
    at: Option<i64>,
    kind: Option<CompactionRow>,
    trigger: Option<String>,
    /// A message of the user's, which ends what came before it.
    prompt: bool,
}

#[derive(Clone, Debug)]
struct Request {
    id: i64,
    cause: String,
    at: i64,
}

/// What [`resolve`] found.
#[derive(Default)]
struct Resolved {
    /// Row id to cause.
    causes: HashMap<String, String>,
    /// The ones to keep for good.
    keep: Vec<(String, String)>,
    /// Requests whose compaction was found.
    settled: Vec<i64>,
}

/// Names the cause of every compaction in `rows` (in transcript order). `live`: the agent is
/// writing these rows now, so nothing came between a request and them.
fn resolve(
    rows: &[Row],
    known: &HashMap<String, String>,
    requests: &[Request],
    since: i64,
    native: bool,
    live: bool,
) -> Resolved {
    let mut found = Resolved {
        causes: known.clone(),
        ..Resolved::default()
    };
    // A request these rows cannot place leaves every later compaction open.
    let mut open_from = i64::MAX;
    for (at, request) in requests.iter().enumerate() {
        let before = rows
            .iter()
            .rposition(|row| row.at.is_some_and(|row_at| row_at < request.at));
        if before.is_none() && !live {
            open_from = open_from.min(request.at);
            continue;
        }
        let until = requests
            .get(at + 1)
            .map_or(i64::MAX, |next| next.at)
            .min(request.at.saturating_add(REQUEST_LIFE_MS));
        let (mut command, mut record) = (false, false);
        for row in rows {
            let Some(row_at) = row.at.filter(|row_at| *row_at >= request.at) else {
                continue;
            };
            if row_at >= until || row.prompt {
                break;
            }
            let new = !found.causes.contains_key(&row.id);
            let taken = match row.kind {
                Some(CompactionRow::Command) if new && !command => {
                    command = true;
                    true
                }
                Some(CompactionRow::Record)
                    if new && !record && row.trigger.as_deref() != Some("auto") =>
                {
                    record = true;
                    true
                }
                _ => false,
            };
            if taken {
                found.causes.insert(row.id.clone(), request.cause.clone());
                found.keep.push((row.id.clone(), request.cause.clone()));
            }
        }
        if record {
            found.settled.push(request.id);
        }
    }
    let mut above: Option<String> = None;
    for row in rows {
        let Some(kind) = row.kind else {
            above = None;
            continue;
        };
        let cause = found.causes.get(&row.id).cloned().unwrap_or_else(|| {
            let recorded = row.at.is_some_and(|at| at >= since && at < open_from);
            let (cause, keep) = match (kind, row.trigger.as_deref()) {
                (CompactionRow::IdleNotice, _) => (IDLE_CLAUDE.to_string(), false),
                (_, Some("auto")) => (FULL.to_string(), false),
                // Typed in the agent's own terminal: Ghostex's would have been written down.
                (CompactionRow::Command, _) | (_, Some("manual")) if recorded => {
                    (USER.to_string(), false)
                }
                (CompactionRow::Record, None) if above.is_some() => {
                    (above.clone().unwrap_or_default(), false)
                }
                // This agent's records don't say. A Native chat has no terminal to type in, so
                // one nobody sent is the agent's own; kept, because the chat can move to a
                // terminal later.
                (CompactionRow::Record, None) if recorded && native => (FULL.to_string(), true),
                (CompactionRow::Record, None) if recorded => (UNKNOWN.to_string(), true),
                _ => (UNKNOWN.to_string(), false),
            };
            if keep {
                found.keep.push((row.id.clone(), cause.clone()));
            }
            cause
        });
        above = (kind == CompactionRow::Command).then(|| cause.clone());
        found.causes.insert(row.id.clone(), cause);
    }
    found
}

/// Whether `message` could be one of a compaction's rows, without reading it as a chat row.
fn may_be_compaction(message: &Map<String, Value>) -> bool {
    if !matches!(
        message.get("role").and_then(Value::as_str),
        Some("user" | "system")
    ) {
        return false;
    }
    if message.get("compaction").is_some_and(Value::is_object) {
        return true;
    }
    message
        .get("blocks")
        .and_then(Value::as_array)
        .and_then(|blocks| blocks.first())
        .and_then(|block| block.get("text"))
        .and_then(Value::as_str)
        .is_some_and(|text| {
            text.len() <= LONGEST_ROW && text.to_ascii_lowercase().contains("compact")
        })
}

fn read_requests(db: &Connection, project_id: &str, session_id: &str) -> Vec<Request> {
    let read = || -> rusqlite::Result<Vec<Request>> {
        db.prepare_cached(
            "SELECT requestId, cause, atMs FROM chat_compaction_requests \
             WHERE projectId = ?1 AND sessionId = ?2 ORDER BY atMs, requestId",
        )?
        .query_map(params![project_id, session_id], |row| {
            Ok(Request {
                id: row.get(0)?,
                cause: row.get(1)?,
                at: row.get(2)?,
            })
        })?
        .collect()
    };
    read().unwrap_or_default()
}

/// What this chat's row is kept as, or, for an id no two rows share (a uuid), what another chat's
/// is: a fork and a restored session carry the rows on.
fn read_cause(db: &Connection, project_id: &str, session_id: &str, row_id: &str) -> Option<String> {
    let anywhere = uuid::Uuid::parse_str(row_id).is_ok();
    db.prepare_cached(
        "SELECT cause FROM chat_compaction_rows \
         WHERE rowId = ?1 AND (?4 OR (projectId = ?2 AND sessionId = ?3)) \
         ORDER BY (projectId = ?2 AND sessionId = ?3) DESC LIMIT 1",
    )
    .ok()?
    .query_row(params![row_id, project_id, session_id, anywhere], |row| {
        row.get(0)
    })
    .optional()
    .ok()
    .flatten()
}

fn is_native(db: &Connection, server_id: &str, project_id: &str, session_id: &str) -> bool {
    crate::domain::DomainRepository::new(db, server_id)
        .get_session(project_id, session_id)
        .ok()
        .flatten()
        .is_some_and(|session| crate::acp::session_is_non_cli(&session))
}

/// Puts the reason on each compaction the user did not ask for. `live`: rows the agent is writing
/// now (an appended frame), as against a page of its transcript.
pub(crate) fn annotate_messages(
    messages: &mut [Value],
    project_id: &str,
    session_id: &str,
    live: bool,
) {
    let Some(installed) = INSTALLED.get() else {
        return;
    };
    if !messages
        .iter()
        .filter_map(Value::as_object)
        .any(may_be_compaction)
    {
        return;
    }
    let read = |index: usize, message: &Value| -> Option<Row> {
        let object = message.as_object()?;
        let user = object.get("role").and_then(Value::as_str) == Some("user");
        let parsed = (user || may_be_compaction(object))
            .then(|| serde_json::from_value::<ChatMessage>(message.clone()).ok())
            .flatten();
        let kind = parsed.as_ref().and_then(compaction_row);
        Some(Row {
            index,
            id: object.get("id")?.as_str()?.to_string(),
            at: object.get("timestamp").and_then(Value::as_i64),
            kind,
            trigger: parsed
                .as_ref()
                .and_then(|message| message.compaction.as_ref()?.trigger.clone()),
            prompt: kind.is_none()
                && parsed.as_ref().is_some_and(|message| {
                    message.role == ChatRole::User && is_own_prompt(message)
                }),
        })
    };
    let rows: Vec<Row> = messages
        .iter()
        .enumerate()
        .filter_map(|(index, message)| read(index, message))
        .collect();
    if !rows.iter().any(|row| row.kind.is_some()) {
        return;
    }
    let resolved = crate::chat_message_numbers::off_worker(|| {
        let db = open_gxserver_database(&installed.paths).ok()?;
        let known = rows
            .iter()
            .filter(|row| row.kind.is_some())
            .filter_map(|row| {
                Some((
                    row.id.clone(),
                    read_cause(&db, project_id, session_id, &row.id)?,
                ))
            })
            .collect();
        let resolved = resolve(
            &rows,
            &known,
            &read_requests(&db, project_id, session_id),
            since_ms(&db),
            is_native(&db, &installed.server_id, project_id, session_id),
            live,
        );
        for (row_id, cause) in &resolved.keep {
            keep_row(&db, project_id, session_id, row_id, cause);
        }
        for request in &resolved.settled {
            let _ = db.execute(
                "DELETE FROM chat_compaction_requests WHERE requestId = ?1",
                [request],
            );
        }
        Some(resolved)
    });
    let Some(resolved) = resolved else {
        return;
    };
    for row in rows.iter().filter(|row| row.kind.is_some()) {
        let Some(cause) = resolved
            .causes
            .get(&row.id)
            .filter(|cause| cause.as_str() != USER)
        else {
            continue;
        };
        let (reason, setting) = reason_and_setting(cause);
        if let Some(info) = messages[row.index].as_object_mut().and_then(|message| {
            message
                .entry("compaction")
                .or_insert_with(|| json!({}))
                .as_object_mut()
        }) {
            info.insert("reason".to_string(), json!(reason));
            if let Some(setting) = setting {
                info.insert("setting".to_string(), json!(setting));
            }
        }
    }
}

/// [`annotate_messages`] on a read answer's `messages`.
pub(crate) fn annotate_result(result: &mut Map<String, Value>, project_id: &str, session_id: &str) {
    if let Some(messages) = result.get_mut("messages").and_then(Value::as_array_mut) {
        annotate_messages(messages, project_id, session_id, false);
    }
}

/// Which automatic compactions are on, for every read (`automaticCompactions`).
pub(crate) fn switches(settings: Option<&Value>) -> BTreeMap<&'static str, bool> {
    rows::SWITCHES
        .into_iter()
        .map(|setting| {
            let on = if setting == rows::QUICK {
                ghostex_settings_catalog::built_in_extensions::enabled_in_value(
                    settings,
                    "backgroundCompaction",
                )
            } else {
                settings
                    .and_then(|settings| settings.get(setting))
                    .and_then(Value::as_bool)
                    .unwrap_or_else(|| {
                        !matches!(
                            ghostex_settings_catalog::default_value(setting),
                            Some(ghostex_settings_catalog::J::Bool(false))
                        )
                    })
            };
            (setting, on)
        })
        .collect()
}

/// `/api/setAutomaticCompaction {projectId, sessionId, setting, on}`: saves the setting on this
/// computer as Settings would. `appliesHere: false` says this chat's running agent keeps the old
/// choice: a Terminal-based Claude compacts by itself, by what it was started with
/// (agents/claude_idle_compaction.rs).
pub(crate) async fn handle_set_http(
    state: &crate::server::AppState,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> crate::server::RoutedResponse {
    use crate::protocol::rpc_error;
    use crate::server::{domain_error_response, routed_json};
    let text = |key: &str| {
        body.pointer(&format!("/params/{key}"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    let (project_id, session_id, setting) = (text("projectId"), text("sessionId"), text("setting"));
    let on = body.pointer("/params/on").and_then(Value::as_bool);
    let (Some(on), true) = (on, rows::SWITCHES.contains(&setting.as_str())) else {
        return domain_error_response(
            endpoint_path,
            request_id,
            crate::domain::DomainStateError::bad_request(
                "setAutomaticCompaction needs a compaction setting and on.",
            ),
        );
    };
    let mut patch = Map::new();
    patch.insert(setting.clone(), json!(on));
    let mut payload = Map::new();
    payload.insert("patch".to_string(), Value::Object(patch));
    payload.insert("source".to_string(), json!("chat:compaction"));
    if let Err(error) =
        crate::server::zmx_http::save_settings_patch(state, payload, SAVE_TIMEOUT_MS).await
    {
        return routed_json(
            Some(endpoint_path),
            error.status,
            rpc_error(error.code, error.message, Some(request_id)),
        );
    }
    let native = {
        let (paths, server_id) = (state.paths.clone(), state.metadata.server_id.clone());
        tokio::task::spawn_blocking(move || {
            open_gxserver_database(&paths)
                .is_ok_and(|db| is_native(&db, &server_id, &project_id, &session_id))
        })
        .await
        .unwrap_or(false)
    };
    routed_json(
        Some(endpoint_path),
        axum::http::StatusCode::OK,
        crate::protocol::rpc_success(
            request_id,
            json!({
                "setting": setting,
                "on": on,
                "appliesHere": setting != rows::CLAUDE_IDLE || native,
            }),
        ),
    )
}

const SAVE_TIMEOUT_MS: u64 = 10_000;
