//! What this computer remembers of its own chats: one metadata row, written only once Flow has
//! something to remember here. It never syncs; the lanes do.

use ghostex_gx_core::flow_lanes::{FlowDocument, FlowMemory};
use rusqlite::{params, Connection, OptionalExtension};

use crate::domain::{sql_error, DomainStateError};

const METADATA_KEY: &str = "flowAgent";

pub(super) fn read_memory(db: &Connection) -> Result<FlowMemory, DomainStateError> {
    let text: Option<String> = db
        .query_row(
            "SELECT value FROM metadata WHERE key = ?1",
            [METADATA_KEY],
            |row| row.get(0),
        )
        .optional()
        .map_err(sql_error)?;
    Ok(text
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default())
}

/// The caller holds the presentation event sequence from its read to here, as for the lanes.
pub(super) fn write_memory(db: &Connection, memory: &FlowMemory) -> Result<(), DomainStateError> {
    db.execute(
        "INSERT INTO metadata (key, value, updatedAt) VALUES (?1, ?2, ?3) \
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updatedAt = excluded.updatedAt",
        params![
            METADATA_KEY,
            serde_json::to_string(memory).unwrap_or_default(),
            crate::coordinators::now_iso()
        ],
    )
    .map_err(sql_error)?;
    Ok(())
}

/// Remembers the chats of this computer that `after` no longer has in a lane, whoever took them
/// out and on whichever computer. Part of the write that saves `after`.
pub(crate) fn note_taken_out(
    db: &Connection,
    server_id: &str,
    before: &FlowDocument,
    after: &FlowDocument,
) -> Result<(), DomainStateError> {
    let mut memory = read_memory(db)?;
    match memory.note_taken_out(server_id, before, after, super::organizer::now_ms()) {
        true => write_memory(db, &memory),
        false => Ok(()),
    }
}
