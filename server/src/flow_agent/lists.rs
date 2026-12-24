//! The lanes as they are now, with the chats of this computer and of the connected ones.

use ghostex_gx_core::flow_lanes::{FlowDocument, FlowList};
use ghostex_gx_core::protocol::PresentationSnapshot;
use rusqlite::Connection;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::connected_computers::ConnectedComputer;
use crate::domain::DomainStateError;
use crate::flow_lanes::{list_from_sidebars, read_flow_document, ComputerSidebar};
use crate::server::{read_cached_full_presentation_snapshot_in_sequence, AppState};
use crate::shared_settings_file::read_shared_settings;

pub(super) struct Lanes {
    pub(super) document: FlowDocument,
    pub(super) list: FlowList,
}

/// Reads every connected computer's chats, so only for a question that is about to be asked. A
/// computer that doesn't answer is left out: its lanes are then no choice this time.
pub(super) fn read_lanes(state: &AppState, db: &Connection) -> Result<Lanes, DomainStateError> {
    let document = read_flow_document(db)?;
    let server_id = &state.metadata.server_id;
    let own = read_cached_full_presentation_snapshot_in_sequence(state, db, server_id)?
        .http_icon_refs_snapshot();
    let mut sidebars = vec![ComputerSidebar {
        server_id: server_id.clone(),
        snapshot: PresentationSnapshot::deserialize(own.as_ref())
            .map_err(|error| DomainStateError::corrupt_state(error.to_string()))?,
    }];
    let computers: Vec<ConnectedComputer> = crate::connected_computers::list()
        .into_iter()
        .filter(|computer| computer.agent_access && computer.waiting.is_none())
        .collect();
    std::thread::scope(|scope| {
        let asked: Vec<_> = computers
            .iter()
            .map(|computer| scope.spawn(move || read_computer(computer)))
            .collect();
        for answer in asked {
            sidebars.extend(answer.join().ok().flatten());
        }
    });
    let list = list_from_sidebars(
        &document,
        sidebars,
        &read_shared_settings(&state.paths).unwrap_or_default(),
        &state.paths.app_state_dir.join("client-storage.sqlite3"),
        super::organizer::now_ms(),
    );
    Ok(Lanes { document, list })
}

fn read_computer(computer: &ConnectedComputer) -> Option<ComputerSidebar> {
    let mut answer = crate::gbots::call_computer(
        computer,
        "/api/readPresentationSnapshot",
        json!({ "iconRefs": true }),
    )
    .ok()?;
    let snapshot = answer.get_mut("snapshot").map(Value::take)?;
    Some(ComputerSidebar {
        server_id: computer.server_id.clone(),
        snapshot: serde_json::from_value(snapshot).ok()?,
    })
}
