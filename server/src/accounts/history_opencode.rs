//! OpenCode's token counts for the Usage window (usage_summary.rs): read from the SQLite database
//! OpenCode 2 keeps on the computer, read only, never from a provider.
//!
//! CDXC:AgentProviders 2026-12-05 WHY:
//! OpenCode 2 keeps every conversation in `$XDG_DATA_HOME/opencode/opencode.db` (else
//! `~/.local/share/opencode/opencode.db`, on Windows too). Each model answer is a `session_message`
//! row of type `assistant` (a compaction's summary is a `compaction` row, also billed) whose JSON
//! `data` has `tokens` (`input` is the uncached prompt; `cache.read`, `cache.write`, `output`,
//! `reasoning`), `model` (`id`, `providerID`), `time.created` (milliseconds) and the dollars
//! OpenCode worked out from models.dev (`cost`, 0 for its free models and for a model models.dev
//! has no price for, so a 0 counts as no price). Seen on Windows with
//! OpenCode 2 (2026-12-05). The database changes as a whole, so it is read again whenever it or
//! its write-ahead log changes, only rows of the window's days.
//! SEE-ALSO: session_chat_status_line.rs (`side_file`, `immutable_uri`: opening another program's
//! database without writing next to it).

use std::{
    collections::BTreeMap,
    fs, io,
    path::PathBuf,
    time::{Duration, SystemTime},
};

use chrono::{Local, TimeZone, Utc};
use rusqlite::{Connection, OpenFlags};
use serde_json::Value;

use super::history_parser::{Entry, Parts};
use crate::session_chat_status_line::{immutable_uri, side_file};

/// OpenCode's database on this computer.
fn database() -> PathBuf {
    std::env::var("XDG_DATA_HOME")
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .unwrap_or_else(|| {
            crate::resume_lookup::home_dir()
                .join(".local")
                .join("share")
        })
        .join("opencode")
        .join("opencode.db")
}

/// The database, when it exists (one file: its rows are filtered by conversation as they are
/// read, see usage_summary.rs).
pub(super) fn database_files() -> (BTreeMap<PathBuf, fs::Metadata>, bool) {
    let path = database();
    match fs::metadata(&path) {
        Ok(metadata) if metadata.is_file() => (BTreeMap::from([(path, metadata)]), false),
        Ok(_) => (BTreeMap::new(), false),
        Err(error) => (BTreeMap::new(), error.kind() != io::ErrorKind::NotFound),
    }
}

/// What tells the database changed: its size and time with its write-ahead log's, since OpenCode
/// writes new rows to the log first and the database file only at a checkpoint.
pub(super) fn stamp(path: &std::path::Path, metadata: &fs::Metadata) -> (u64, Option<SystemTime>) {
    let wal = fs::metadata(side_file(path, "-wal")).ok();
    let size = metadata.len() + wal.as_ref().map_or(0, fs::Metadata::len);
    let modified = [
        metadata.modified().ok(),
        wal.and_then(|wal| wal.modified().ok()),
    ]
    .into_iter()
    .flatten()
    .max();
    (size, modified)
}

fn number(value: &Value, key: &str) -> u64 {
    value[key].as_u64().unwrap_or(0)
}

/// Another agent's SQLite database, opened read only (OpenCode's, ZCode's, Hermes').
pub(super) fn open_read_only(path: &std::path::Path) -> io::Result<Connection> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    // As session_chat_antigravity_turn_error.rs does: a log without its shared-memory file would
    // make SQLite write one next to the agent's database, so that read is left for later.
    let open = || -> rusqlite::Result<Connection> {
        if side_file(path, "-shm").exists() {
            Connection::open_with_flags(path, flags)
        } else if side_file(path, "-wal").exists() {
            Err(rusqlite::Error::InvalidQuery)
        } else {
            let uri = immutable_uri(path).ok_or(rusqlite::Error::InvalidQuery)?;
            Connection::open_with_flags(uri, flags | OpenFlags::SQLITE_OPEN_URI)
        }
    };
    let connection = open().map_err(failed)?;
    let _ = connection.busy_timeout(Duration::from_millis(500));
    Ok(connection)
}

pub(super) fn failed(error: rusqlite::Error) -> io::Error {
    io::Error::other(error.to_string())
}

/// Whether a query failed only because the store has no such table (an agent version from
/// before it), which reads as no usage rather than an unreadable store.
pub(super) fn missing_table(error: &rusqlite::Error) -> bool {
    error.to_string().contains("no such table")
}

/// Every answer (and compaction) written since `oldest` (Unix seconds).
pub(super) fn read(path: &std::path::Path, oldest: i64) -> io::Result<Vec<Entry>> {
    let connection = open_read_only(path)?;
    let mut statement = connection
        .prepare(
            "SELECT id, session_id, time_created, data FROM session_message \
             WHERE type IN ('assistant', 'compaction') AND time_created >= ?1",
        )
        .map_err(failed)?;
    let rows = statement
        .query_map([oldest.saturating_mul(1000)], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, String>(3)?,
            ))
        })
        .map_err(failed)?;
    let mut entries = Vec::new();
    for row in rows {
        let (id, session, created, data) = row.map_err(failed)?;
        if let Some(entry) = entry(&id, session, created, &data) {
            entries.push(entry);
        }
    }
    Ok(entries)
}

fn entry(id: &str, session: String, created: i64, data: &str) -> Option<Entry> {
    let record: Value = serde_json::from_str(data).ok()?;
    let tokens = &record["tokens"];
    // Reasoning is billed as output.
    let parts = Parts {
        input: number(tokens, "input"),
        cache_read: number(&tokens["cache"], "read"),
        cache_write: number(&tokens["cache"], "write"),
        output: number(tokens, "output").saturating_add(number(tokens, "reasoning")),
    };
    let total = parts
        .input
        .saturating_add(parts.cache_read)
        .saturating_add(parts.cache_write)
        .saturating_add(parts.output);
    if total == 0 {
        return None;
    }
    let millis = record["time"]["created"].as_i64().unwrap_or(created);
    let at = Utc.timestamp_millis_opt(millis).single()?;
    Some(Entry {
        key: format!("opencode:{id}"),
        day: at.with_timezone(&Local).date_naive(),
        tokens: total,
        sidechain: false,
        at: at.timestamp(),
        model: record["model"]["id"]
            .as_str()
            .unwrap_or_default()
            .to_owned(),
        session,
        parts,
        // OpenCode writes 0 both for its free models and for a model models.dev has no price
        // for, so a 0 is left as no price.
        own_cost: record["cost"].as_f64().filter(|cost| *cost > 0.0),
    })
}
