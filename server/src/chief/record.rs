//! Which session is this computer's Chief: one row in the `metadata` table, written only by
//! gxserver when it created that session (`session.rs`). No route takes a session id to name as
//! Chief, so no caller can point the head role at a session of its own choosing.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::coordinators::{now_iso, SessionKey};
use crate::domain::DomainStateError;
use crate::paths::GxserverPaths;

const RECORD_KEY: &str = "chiefSession";

/// This computer's Chief session.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ChiefRecord {
    pub project_id: String,
    pub session_id: String,
    /// The launcher it runs on (the first-open pick, or Change Agent's).
    pub agent_id: String,
    pub created_at: String,
    /// Chief's earlier chats, newest first: New Chat and Change Agent put the old session to
    /// sleep and keep it here, so it stays under Chief's row, one click away and resumable
    /// (session.rs `replace_chief`). A record written before this has none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub earlier: Vec<EarlierChat>,
    /// The model and effort it started on (model.rs), and whether the user has since picked
    /// another by hand in its chat; a hand pick carries over to its next chats on the same agent.
    /// A record written before this has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<super::model::ChiefModel>,
}

/// One of Chief's earlier chats.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct EarlierChat {
    pub project_id: String,
    pub session_id: String,
}

impl ChiefRecord {
    pub fn key(&self) -> SessionKey {
        (self.project_id.clone(), self.session_id.clone())
    }

    /// Whether `key` is Chief's current chat or one of its earlier ones.
    pub fn owns(&self, key: &SessionKey) -> bool {
        self.key() == *key
            || self
                .earlier
                .iter()
                .any(|chat| chat.project_id == key.0 && chat.session_id == key.1)
    }
}

/// The saved record; `None` before the first open, or when it can't be read.
pub(crate) fn read_record(db: &Connection) -> Option<ChiefRecord> {
    db.query_row(
        "SELECT value FROM metadata WHERE key = ?1",
        [RECORD_KEY],
        |row| row.get::<_, String>(0),
    )
    .optional()
    .ok()
    .flatten()
    .and_then(|text| serde_json::from_str(&text).ok())
}

/// A model callback belongs to one pinned session. Never put the previous
/// Chief back in charge if its callback finishes after a handoff.
pub(super) fn write_record(
    db: &Connection,
    _paths: &GxserverPaths,
    record: &ChiefRecord,
) -> Result<(), DomainStateError> {
    let sql = |e: rusqlite::Error| DomainStateError::corrupt_state(e.to_string());
    let tx = rusqlite::Transaction::new_unchecked(db, rusqlite::TransactionBehavior::Immediate)
        .map_err(sql)?;
    if read_record(db).is_some_and(|current| current.key() == record.key()) {
        store_record(db, record)?;
    }
    tx.commit().map_err(sql)
}

pub(super) fn store_record(db: &Connection, record: &ChiefRecord) -> Result<(), DomainStateError> {
    let text = serde_json::to_string(record).map_err(|error| DomainStateError {
        code: "internalError",
        message: format!("Could not save Ghostex AI's record: {error}"),
    })?;
    db.execute(
        r#"
        INSERT INTO metadata (key, value, updatedAt)
        VALUES (?1, ?2, ?3)
        ON CONFLICT(key) DO UPDATE SET value = excluded.value, updatedAt = excluded.updatedAt
        "#,
        rusqlite::params![RECORD_KEY, text, now_iso()],
    )
    .map_err(|error| DomainStateError {
        code: "internalError",
        message: format!("SQLite Ghostex AI error: {error}"),
    })?;
    Ok(())
}

/// The Chief records read so far, per state database, so the auth gate's check on every session
/// request costs a map lookup. Only a committed change of pinned session updates this key.
fn cache() -> &'static Mutex<HashMap<PathBuf, Option<SessionKey>>> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, Option<SessionKey>>>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

pub(super) fn commit_pin(
    tx: rusqlite::Transaction<'_>,
    paths: &GxserverPaths,
    key: SessionKey,
) -> Result<(), DomainStateError> {
    let mut keys = cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    tx.commit()
        .map_err(|e| DomainStateError::corrupt_state(e.to_string()))?;
    keys.insert(paths.state_db_file.clone(), Some(key));
    Ok(())
}

/// This computer's Chief session, if it has one.
pub(crate) fn chief_key(paths: &GxserverPaths) -> Option<SessionKey> {
    if let Some(known) = cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&paths.state_db_file)
    {
        return known.clone();
    }
    let db = crate::storage::open_gxserver_database(paths).ok()?;
    let key = read_record(&db).map(|record| record.key());
    cache()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .entry(paths.state_db_file.clone())
        .or_insert(key)
        .clone()
}
