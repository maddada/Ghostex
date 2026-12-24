//! The document's place in gxserver's database: one metadata row, like Spaces and project groups,
//! so it needs no migration and an older gxserver leaves it alone.

use ghostex_gx_core::flow_lanes::{flow_chat_ref, FlowDocument};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value;

use crate::domain::{sql_error, DomainStateError};

const METADATA_KEY: &str = "flowLanes";

pub(crate) fn read_flow_document(db: &Connection) -> Result<FlowDocument, DomainStateError> {
    read_stored(db).map_err(sql_error)
}

fn read_stored(db: &Connection) -> rusqlite::Result<FlowDocument> {
    let text: Option<String> = db
        .query_row(
            "SELECT value FROM metadata WHERE key = ?1",
            [METADATA_KEY],
            |row| row.get(0),
        )
        .optional()?;
    Ok(text
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .map(|wire| FlowDocument::from_wire(&wire))
        .unwrap_or_default())
}

/// The caller holds the presentation event sequence from its read of the document to here, so two
/// writers never overwrite each other.
pub(crate) fn write_flow_document(
    db: &Connection,
    document: &FlowDocument,
) -> Result<(), DomainStateError> {
    write_stored(db, document).map_err(sql_error)
}

fn write_stored(db: &Connection, document: &FlowDocument) -> rusqlite::Result<()> {
    db.execute(
        "INSERT INTO metadata (key, value, updatedAt) VALUES (?1, ?2, ?3) \
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updatedAt = excluded.updatedAt",
        params![
            METADATA_KEY,
            document.to_wire().to_string(),
            crate::coordinators::now_iso()
        ],
    )?;
    super::space::forget();
    Ok(())
}

/// Chats that moved to another project (`(old session id, new session id)`) stay in the lane they
/// were put in by hand. Part of the move's own transaction.
pub(crate) fn follow_moved_chats(
    db: &Connection,
    server_id: &str,
    from: &str,
    to: &str,
    moves: &[(String, String)],
) -> rusqlite::Result<()> {
    let mut document = read_stored(db)?;
    let mut changed = false;
    for (old, new) in moves {
        changed |= document.move_chat(
            &flow_chat_ref(server_id, from, old),
            &flow_chat_ref(server_id, to, new),
        );
    }
    match changed {
        true => write_stored(db, &document),
        false => Ok(()),
    }
}
