//! Ghostex Flow's lanes in the phone's summary, for a phone whose list is set to Flow
//! (`--flow-lanes`): `flow` with this computer's lanes, and on each session the `flowLane` it is in.
//! gx-core works them out as it does for the desktop's sidebar (flow_lanes/sidebars.rs), so the
//! phone only matches ids. It reads the sidebar once more, so nobody else pays for it, and an older
//! phone never asks.

use ghostex_gx_core::flow_lanes::{flow_chat_ref, FlowDocument};
use ghostex_gx_core::protocol::PresentationSnapshot;
use serde_json::{json, Map, Value};

use crate::flow_lanes::{list_from_sidebars, ComputerSidebar};
use crate::ghostex_cli::args::Flags;
use crate::ghostex_cli::rpc::call_gxserver_rpc;

use super::now_ms;

/// Adds the lanes to `summary`. A gxserver that can't say them leaves it as it was, and the phone
/// lists Classic's projects.
pub(super) fn insert_flow_lanes_at(
    summary: &mut Map<String, Value>,
    settings: &Value,
    flags: &Flags,
    client_storage: &std::path::Path,
) {
    let Ok(answer) = call_gxserver_rpc("/api/readFlowLanes", &json!({}), flags) else {
        return;
    };
    // An older one names no server.
    let (Some(lanes), Some(server_id)) = (
        answer.get("flowLanes"),
        answer.get("serverId").and_then(Value::as_str),
    ) else {
        return;
    };
    let Some(snapshot) = sidebar(flags) else {
        return;
    };
    let document = FlowDocument::from_wire(lanes);
    apply_flow_lanes_from_snapshot(
        summary,
        &document,
        server_id,
        snapshot,
        settings,
        client_storage,
    );
}

/// Applies Ghostex Flow lanes onto `summary` from an already-loaded `FlowDocument` and
/// `PresentationSnapshot`, shared by the CLI and gxserver's in-process `sessionsList` stream.
pub(crate) fn apply_flow_lanes_from_snapshot(
    summary: &mut Map<String, Value>,
    document: &FlowDocument,
    server_id: &str,
    snapshot: PresentationSnapshot,
    settings: &Value,
    client_storage: &std::path::Path,
) {
    let list = list_from_sidebars(
        document,
        vec![ComputerSidebar {
            server_id: server_id.to_string(),
            snapshot,
        }],
        settings,
        client_storage,
        now_ms(),
    );
    let phone = list.for_phone(document, server_id);
    let sessions = summary.get_mut("sessions").and_then(Value::as_array_mut);
    for session in sessions.into_iter().flatten() {
        let id = |key: &str| session.get(key).and_then(Value::as_str);
        let (Some(project), Some(chat)) = (id("projectId"), id("sessionId")) else {
            continue;
        };
        let chat = flow_chat_ref(server_id, project, chat);
        let Some(lane) = phone.chats.get(&chat) else {
            continue;
        };
        session["flowLane"] = json!(lane);
        if phone.recent.contains(&chat) {
            session["flowRecent"] = json!(true);
        }
    }
    summary.insert(
        "flow".to_string(),
        json!({
            "lanes": phone.lanes,
            "placed": phone.placed,
            "placedProjects": phone.placed_projects,
        }),
    );
}

/// This computer's sidebar as the desktop reads it, without its icons.
fn sidebar(flags: &Flags) -> Option<PresentationSnapshot> {
    let mut answer = call_gxserver_rpc(
        "/api/readPresentationSnapshot",
        &json!({ "iconRefs": true }),
        flags,
    )
    .ok()?;
    serde_json::from_value(answer.get_mut("snapshot")?.take()).ok()
}
