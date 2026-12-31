//! What an update of Ghostex ends on Windows is counted by what has a program running
//! (`started_local_session_count`): a new chat that nobody wrote in yet has none.

use ghostex_gx_core::{running_local_session_ids, started_local_session_count, Core, MachineId};
use serde_json::{json, Value};

fn session(id: &str, own: Value) -> Value {
    let mut row = json!({
        "sessionId": id,
        "projectId": "P1",
        "groupId": "P1:active",
        "kind": "agent",
        "surface": "workspace",
        "zmxName": format!("S1-{id}"),
        "sortKey": format!("000000000000:0:1:{id}"),
        "visibleInSidebarByDefault": true,
        "alias": id,
        "activity": "idle",
        "pendingQuestionCount": 0,
        "lifecycleState": "running",
        "createdAt": "2026-12-30T00:00:00.000Z",
        "updatedAt": "2026-12-30T00:00:00.000Z",
    });
    for (key, value) in own.as_object().expect("an object") {
        row[key] = value.clone();
    }
    row
}

fn core(sessions: Vec<Value>) -> Core {
    let ids: Vec<Value> = sessions
        .iter()
        .map(|row| row["sessionId"].clone())
        .collect();
    let frame = json!({
        "type": "presentationSnapshot",
        "protocolVersion": ghostex_gx_core::protocol::GXSERVER_PROTOCOL_VERSION,
        "serverId": "server",
        "revision": 1,
        "snapshot": {
            "revision": 1,
            "generatedAt": "2026-12-30T00:00:00.000Z",
            "projects": [{
                "projectId": "P1",
                "title": "Bakery",
                "path": "/home/me/Bakery",
                "pathState": "available",
                "groupIds": ["P1:active"],
                "sortKey": "1:P1",
                "createdAt": "2026-12-30T00:00:00.000Z",
                "updatedAt": "2026-12-30T00:00:00.000Z",
            }],
            "groups": [{
                "groupId": "P1:active",
                "projectId": "P1",
                "title": "Active",
                "sessionIds": ids,
                "sortKey": "1:P1:active",
            }],
            "sessions": sessions,
        },
    });
    let mut core = Core::new();
    core.handle_raw_frame(MachineId::Local, &frame.to_string(), 1_798_600_000_000)
        .expect("the frame parses");
    core
}

#[test]
fn a_draft_counts_once_its_agent_has_started() {
    let core = core(vec![
        session("TIMER", json!({ "providerSessionState": "exists" })),
        session("CAKES", json!({ "providerSessionState": "unknown" })),
        session("ASLEEP", json!({ "lifecycleState": "sleeping" })),
        session(
            "EMPTY",
            json!({ "isDraft": true, "providerSessionState": "unknown" }),
        ),
        session(
            "GONE",
            json!({ "isDraft": true, "providerSessionState": "missing" }),
        ),
        session(
            "STARTED",
            json!({ "isDraft": true, "providerSessionState": "exists" }),
        ),
    ]);
    assert_eq!(running_local_session_ids(&core).len(), 5);
    assert_eq!(started_local_session_count(&core), 3);
}

#[test]
fn nothing_runs_while_only_a_new_chat_is_open() {
    let core = core(vec![session("EMPTY", json!({ "isDraft": true }))]);
    assert_eq!(started_local_session_count(&core), 0);
}
