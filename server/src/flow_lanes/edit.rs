//! Reading and changing the lanes: `/api/readFlowLanes` and `/api/updateFlowLanes`.

use std::collections::BTreeMap;

use ghostex_gx_core::flow_lanes::{
    flow_chat_ref, FlowApplied, FlowDocument, FlowEdit, FlowEditContext, FlowEditor, FlowNames,
    FlowSpaceRef,
};
use rusqlite::Connection;
use serde::Deserialize;
use serde_json::{json, Map, Value};

use crate::constants::GXSERVER_PROTOCOL_VERSION;
use crate::domain::{DomainRepository, DomainStateError};
use crate::flow_agent::{note_taken_out, refused_edit};
use crate::security::Principal;
use crate::server::{lock_presentation_event_sequence, AppState};

use super::feature::{flow_off_message, flow_on};
use super::new_lane::NewLane;
use super::store::{read_flow_document, write_flow_document};

/// Changes one request can hold.
const MAX_EDITS_PER_REQUEST: usize = 500;

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct UpdateParams {
    edits: Vec<FlowEdit>,
    /// What the client calls the lanes, projects and chats it names.
    names: FlowNames,
    /// `true` takes back the last change, an id that one, instead of making `edits`.
    undo: Option<Value>,
    /// What the user said to Flow's merge suggestions, instead of `edits`.
    suggestions: Option<Answers>,
    /// Chats of this computer with nothing in them yet, by the lane the user took them to: a place
    /// is saved once something is typed (gx_store/flow_new_chats.rs in the app).
    made_in: BTreeMap<String, String>,
}

/// Ids of suggestions: `yes` are merged as one change, `no` are never suggested again, `later` are
/// put off for some days.
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Answers {
    yes: Vec<String>,
    no: Vec<String>,
    later: Vec<String>,
}

/// For what is Ghostex Flow's alone.
pub(crate) fn refuse_while_off(state: &AppState) -> Result<(), DomainStateError> {
    match flow_on(&state.paths) {
        true => Ok(()),
        false => Err(DomainStateError::bad_request(flow_off_message())),
    }
}

/// The lanes, and with `space` (`{"id","name"}`) what that Space holds too (`holds.rs`).
pub(crate) fn read(
    state: &AppState,
    db: &Connection,
    params: &Map<String, Value>,
    caller: &Principal,
) -> Result<Value, DomainStateError> {
    if flow_on(&state.paths) {
        crate::flow_agent::notice_lanes_read(state);
    }
    let document = read_flow_document(db)?;
    let mut answer = json!({
        "flowLanes": document.to_wire(),
        "signIns": super::space::browser_sign_ins(db),
    });
    // The lane the asking chat opened: the document has it once that computer has synced.
    if let Principal::Session {
        project_id,
        session_id,
        ..
    } = caller
    {
        let repository = DomainRepository::new(db, &state.metadata.server_id);
        let session = repository.get_session(project_id, session_id)?;
        let opened = session.and_then(|session| super::new_lane::new_lane_of(&session));
        if let Some(NewLane { id, space, .. }) = opened {
            answer["newLane"] = json!({ "id": id, "space": space });
        }
    }
    if params.get("mainComputer").and_then(Value::as_bool) == Some(true) {
        let main = crate::settings_sync::group_view(state)?.primary;
        answer["mainComputer"] = json!(main.map(|main| json!({
            "serverId": main.server_id,
            "name": main.name,
        })));
    }
    if let Some(space) = params.get("space") {
        let space = serde_json::from_value(space.clone()).map_err(|error| {
            DomainStateError::bad_request(format!("That is not a Space: {error}."))
        })?;
        answer["holds"] = super::holds::of_space(db, &document, space, caller)?;
    }
    Ok(answer)
}

/// Makes the request's edits as one change and answers with the document, the sentence saying what
/// changed, and the change's id (none when everything already was as asked).
///
/// CDXC:Islands 2026-12-24 DECISION: User (Q27), asked whether agents may move a chat into a Space that has other accounts or apps, and change which ones a Space uses: "Let agents do it". So an agent's edits are the user's here, and what a Space holds only keeps things tidy; it is no wall between an agent and the rest.
pub(crate) fn update(
    state: &AppState,
    repository: &DomainRepository<'_>,
    db: &Connection,
    params: &Map<String, Value>,
    caller: &Principal,
) -> Result<Value, DomainStateError> {
    let UpdateParams {
        mut edits,
        names,
        undo,
        suggestions,
        made_in,
    } = serde_json::from_value(Value::Object(params.clone())).map_err(|error| {
        DomainStateError::bad_request(format!("That is not a change to the lanes: {error}."))
    })?;
    if edits.len() > MAX_EDITS_PER_REQUEST {
        return Err(DomainStateError::bad_request(format!(
            "One request can change at most {MAX_EDITS_PER_REQUEST} things."
        )));
    }
    if !made_in.is_empty() && !matches!(caller, Principal::Session { .. }) {
        for (chat, lane) in &made_in {
            super::space::note_made_in(repository, &state.metadata.server_id, chat, Some(lane))?;
        }
        if edits.is_empty() && undo.is_none() && suggestions.is_none() {
            return Ok(json!({}));
        }
    }
    let spaces = super::space::local_spaces(db)?;
    fill_in(db, &spaces, &mut edits)?;
    let by = editor(state, repository, caller)?;
    if let Some(refusal) = by.flow.then(|| refused_edit(&edits)).flatten() {
        return Err(DomainStateError::bad_request(refusal));
    }
    let token = uuid::Uuid::new_v4().simple().to_string();
    let context = FlowEditContext {
        server_id: &state.metadata.server_id,
        by,
        at_ms: chrono::Utc::now().timestamp_millis().max(0) as u64,
        token: &token,
        spaces: &spaces,
    };
    let applied = {
        let _event_sequence = lock_presentation_event_sequence(state)?;
        let document = read_flow_document(db)?;
        let undo = undo.filter(|undo| !matches!(undo, Value::Null | Value::Bool(false)));
        let applied = match (&undo, &suggestions) {
            (Some(id), _) => document.undo(id.as_str(), &context),
            (_, Some(Answers { yes, no, later })) => document
                .answer_flow_suggestions(yes, no, &names, &context)
                .map(|mut applied| {
                    let put_off = &mut applied.document;
                    put_off.put_off_flow_suggestions(later, context.at_ms);
                    applied
                }),
            _ => document.apply(&edits, &names, &context),
        }
        .map_err(DomainStateError::bad_request)?;
        // A "no" to a suggestion changes the document without a line in the history.
        if applied.document != document {
            let server_id = &state.metadata.server_id;
            write_flow_document(db, &applied.document)?;
            note_taken_out(db, server_id, &document, &applied.document)?;
            if let Some(record) = &applied.record {
                let keys = record.changes.iter().map(|change| change.key.as_str());
                super::space::forget_made_in(repository, server_id, keys)?;
            }
            tell_clients(state);
            tell_agents(&document, &applied.document);
            crate::settings_sync::nudge_settings_sync();
        }
        applied
    };
    let FlowApplied {
        document,
        record,
        text,
    } = applied;
    Ok(json!({
        "flowLanes": document.to_wire(),
        "signIns": super::space::browser_sign_ins(db),
        "text": text,
        "edit": record.map(|record| record.id),
    }))
}

/// Tells every client to read the lanes again. No presentation revision: the notice changes nothing
/// the sidebar's snapshot holds.
pub(crate) fn tell_clients(state: &AppState) {
    state.event_hub.broadcast(json!({
        "protocolVersion": GXSERVER_PROTOCOL_VERSION,
        "serverId": state.metadata.server_id.clone(),
        "type": "flowLanesChanged",
    }));
}

/// Has every agent's connector tools read again when a Space may leave out other apps now.
pub(crate) fn tell_agents(before: &FlowDocument, after: &FlowDocument) {
    if before.any_space_keeps_apps() || after.any_space_keeps_apps() {
        crate::connectors::bump_tools_revision();
    }
}

/// The agent whose session token made the request, or the user.
fn editor(
    state: &AppState,
    repository: &DomainRepository<'_>,
    caller: &Principal,
) -> Result<FlowEditor, DomainStateError> {
    let mut by = FlowEditor {
        computer: crate::connected_computers::this_computer_name(),
        ..FlowEditor::default()
    };
    if let Principal::Session {
        project_id,
        session_id,
        ..
    } = caller
    {
        by.chat = Some(flow_chat_ref(
            &state.metadata.server_id,
            project_id,
            session_id,
        ));
        let session = repository.get_session(project_id, session_id)?;
        let session = session.as_ref();
        by.title = session.and_then(|session| Some(session.get("title")?.as_str()?.to_string()));
        by.flow = session.is_some_and(crate::flow_agent::is_flow_chat);
    }
    Ok(by)
}

/// A Space is saved with its name too, so a computer that gave it another id finds it, and a login
/// with what identifies it elsewhere.
fn fill_in(
    db: &Connection,
    spaces: &[FlowSpaceRef],
    edits: &mut [FlowEdit],
) -> Result<(), DomainStateError> {
    for edit in edits {
        if let Some(space) = edit.space_mut().filter(|space| space.name.is_empty()) {
            if space.is_home() {
                *space = FlowSpaceRef::home();
            }
            if let Some(known) = spaces.iter().find(|known| known.id == space.id) {
                space.name.clone_from(&known.name);
            }
        }
        if let FlowEdit::SpaceAccount { account, .. } = edit {
            crate::accounts::describe_for_space(db, account)?;
        }
    }
    Ok(())
}
