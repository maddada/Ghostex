//! This computer's new chats go to the lanes they clearly belong to.

use std::collections::HashSet;

use ghostex_gx_core::flow_lanes::{
    FlowChatMove, FlowEdit, FlowEditContext, FlowEditor, FlowFiling, FlowFilingAsk, FlowNames,
};

use crate::domain::{DomainRepository, DomainStateError};
use crate::flow_lanes::{read_flow_document, tell_agents, tell_clients, write_flow_document};
use crate::server::{lock_presentation_event_sequence, AppState};
use crate::storage::open_gxserver_database;

use super::facts::{first_message, newcomers};
use super::lists::{read_lanes, Lanes};
use super::model::{ask, room, FILING_CHARS};
use super::organizer::{blocking, now_ms};
use super::store::{read_memory, write_memory};

struct Asked {
    ask: FlowFilingAsk,
    lanes: Lanes,
    /// More chats wait than one question holds.
    more: bool,
}

/// Asks about the chats that wait and files the ones that clearly belong somewhere. Answers
/// whether more wait. On a computer where Flow has not looked before, new is what came after
/// `from_ms`.
pub(super) async fn file_new_chats(state: &AppState, from_ms: u64) -> Result<bool, String> {
    let Some(Asked {
        ask: question,
        lanes,
        more,
    }) = blocking(state, move |state| prepare(state, from_ms)).await?
    else {
        return Ok(false);
    };
    let answer = ask(state, &question.prompt, "Flow: new chats").await?;
    blocking(state, move |state| file(state, &question, &lanes, &answer)).await?;
    Ok(more)
}

/// `None` when nothing waits. Nothing but this computer's own database is read to find that out.
fn prepare(state: &AppState, from_ms: u64) -> Result<Option<Asked>, DomainStateError> {
    let db = open(state)?;
    let mut memory = read_memory(&db)?;
    if memory.since_ms == 0 {
        let _event_sequence = lock_presentation_event_sequence(state)?;
        memory.since_ms = from_ms;
        write_memory(&db, &memory)?;
    }
    let server_id = &state.metadata.server_id;
    let repository = DomainRepository::new(&db, server_id);
    let facts = newcomers(&db, &repository, server_id, &memory)?;
    if facts.is_empty() {
        return Ok(None);
    }
    let lanes = read_lanes(state, &db)?;
    let waiting = lanes
        .list
        .flow_newcomers(&lanes.document, &memory, |chat| facts.get(chat).cloned());
    let chars = room(state, FILING_CHARS).map_err(DomainStateError::bad_request)?;
    let ask = FlowFilingAsk::new(
        &lanes.list,
        &lanes.document,
        &memory,
        &waiting,
        |chat| first_message(&repository, server_id, chat),
        chars,
    );
    Ok(ask.map(|ask| Asked {
        more: waiting.len() > ask.chats().len(),
        ask,
        lanes,
    }))
}

/// Every chat is a change of its own, so each can be undone by itself.
fn file(
    state: &AppState,
    question: &FlowFilingAsk,
    asked: &Lanes,
    answer: &str,
) -> Result<(), DomainStateError> {
    let filings = question.read(answer);
    let db = open(state)?;
    let filed = {
        let _event_sequence = lock_presentation_event_sequence(state)?;
        let before = read_flow_document(&db)?;
        let mut document = before.clone();
        let mut memory = read_memory(&db)?;
        // The user may have moved one, or merged its lane, while the model was thinking.
        let known: Vec<_> = question.chats().to_vec();
        let waits: HashSet<String> = asked
            .list
            .flow_newcomers(&document, &memory, |chat| {
                known.iter().find(|known| known.chat == chat).cloned()
            })
            .into_iter()
            .map(|chat| chat.chat)
            .collect();
        memory.looked_at(&filings, now_ms());
        let mut filed = 0;
        for filing in filings.iter().filter(|filing| waits.contains(&filing.chat)) {
            let Some(lane) = filing
                .lane
                .as_deref()
                .map(|lane| document.resolve(lane))
                .and_then(|lane| asked.list.lane(lane))
            else {
                continue;
            };
            let token = uuid::Uuid::new_v4().simple().to_string();
            let context = FlowEditContext {
                server_id: &state.metadata.server_id,
                by: flow_alone(),
                at_ms: now_ms(),
                token: &token,
                // Filing names no Space.
                spaces: &[],
            };
            let names = FlowNames::from([
                (lane.id.clone(), lane.name.clone()),
                (filing.chat.clone(), filing.title.clone()),
            ]);
            // A lane deleted meanwhile takes nothing.
            let Ok(applied) = document.apply(&[into(filing, &lane.id)], &names, &context) else {
                continue;
            };
            document = applied.document;
            memory.filed(filing, now_ms());
            filed += 1;
        }
        if filed > 0 {
            write_flow_document(&db, &document)?;
            tell_clients(state);
            tell_agents(&before, &document);
        }
        write_memory(&db, &memory)?;
        filed
    };
    if filed > 0 {
        crate::settings_sync::nudge_settings_sync();
    }
    Ok(())
}

fn into(filing: &FlowFiling, lane: &str) -> FlowEdit {
    FlowEdit::PutChats {
        lane: Some(lane.to_string()),
        chats: vec![FlowChatMove {
            chat: filing.chat.clone(),
            home: None,
        }],
    }
}

fn flow_alone() -> FlowEditor {
    FlowEditor {
        computer: crate::connected_computers::this_computer_name(),
        flow: true,
        ..FlowEditor::default()
    }
}

pub(super) fn open(state: &AppState) -> Result<crate::storage::GxserverDatabase, DomainStateError> {
    open_gxserver_database(&state.paths)
        .map_err(|error| DomainStateError::corrupt_state(error.to_string()))
}
