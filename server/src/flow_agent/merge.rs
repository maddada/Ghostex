//! Which lanes belong together, asked once and then only when a project turned up. Only one of the
//! user's computers asks; the list it saves is on all of them.

use ghostex_gx_core::flow_lanes::{FlowMergeAsk, FlowSuggester};

use crate::domain::DomainStateError;
use crate::flow_lanes::{read_flow_document, tell_clients, write_flow_document};
use crate::server::{lock_presentation_event_sequence, AppState};

use super::file::open;
use super::lists::{read_lanes, Lanes};
use super::model::{ask, room, ALL_LANES_CHARS};
use super::organizer::{blocking, now_ms};
use super::store::{read_memory, write_memory};

pub(super) async fn look_for_merges(state: &AppState) -> Result<(), String> {
    let Some((question, lanes)) = blocking(state, prepare).await? else {
        return Ok(());
    };
    let answer = ask(state, &question.prompt, "Flow: lanes that belong together").await?;
    blocking(state, move |state| save(state, &question, &lanes, &answer)).await
}

fn prepare(state: &AppState) -> Result<Option<(FlowMergeAsk, Lanes)>, DomainStateError> {
    let db = open(state)?;
    let memory = read_memory(&db)?;
    let main = crate::settings_sync::group_view(state)?
        .primary
        .map(|main| main.server_id);
    let server_id = &state.metadata.server_id;
    let who = FlowSuggester {
        server_id,
        main: main.as_deref(),
        since_ms: memory.since_ms,
    };
    if !read_flow_document(&db)?.flow_suggests_here(who, now_ms()) {
        return Ok(None);
    }
    let lanes = read_lanes(state, &db)?;
    let chars = room(state, ALL_LANES_CHARS).map_err(DomainStateError::bad_request)?;
    let question = FlowMergeAsk::new(&lanes.list, &lanes.document, &memory, now_ms(), chars);
    let told = {
        let _event_sequence = lock_presentation_event_sequence(state)?;
        let mut document = read_flow_document(&db)?;
        // Said even when there is nothing to ask, so that no other computer starts to.
        let told = document.note_flow_suggester(server_id, now_ms());
        if told {
            write_flow_document(&db, &document)?;
        }
        told
    };
    if told {
        crate::settings_sync::nudge_settings_sync();
    }
    Ok(question.map(|question| (question, lanes)))
}

fn save(
    state: &AppState,
    question: &FlowMergeAsk,
    lanes: &Lanes,
    answer: &str,
) -> Result<(), DomainStateError> {
    let db = open(state)?;
    let before = lanes.document.clone();
    let found = {
        let _event_sequence = lock_presentation_event_sequence(state)?;
        let mut document = read_flow_document(&db)?;
        let mut memory = read_memory(&db)?;
        let found = question.read(answer, &lanes.list, &mut document, &mut memory, now_ms());
        write_memory(&db, &memory)?;
        if document != before {
            write_flow_document(&db, &document)?;
            tell_clients(state);
        }
        found
    };
    if found > 0 {
        crate::settings_sync::nudge_settings_sync();
    }
    Ok(())
}
