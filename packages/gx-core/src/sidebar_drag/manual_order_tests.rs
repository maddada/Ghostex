//! A drag of an unpinned session under `projectSessionOrder: manual`
//! (CDXC:Sidebar 2026-12-03 WHY in sidebar_view/ordering.rs).

use serde_json::{json, Value};

use super::plan_session_move;
use crate::core::Core;
use crate::keys::{MachineId, ProjectKey, SessionKey};
use crate::sidebar_view::{SessionSortMode, SidebarInputs, SidebarSettings};

fn session(id: &str, pinned_order: Option<i64>, created: &str) -> Value {
    json!({
        "sessionId": id,
        "projectId": "p",
        "groupId": "p:active",
        "kind": "agent",
        "surface": "workspace",
        "zmxName": format!("S90-p-{id}"),
        "title": id,
        "activity": "idle",
        "lifecycleState": "running",
        "agentId": "claude",
        "agentSessionId": format!("conversation-{id}"),
        "sortKey": format!("1:{id}"),
        "sidebarOrder": pinned_order.unwrap_or(0),
        "isPinned": pinned_order.is_some(),
        "visibleInSidebarByDefault": true,
        "createdAt": created,
        "updatedAt": created,
    })
}

/// The real user's state: two pinned rows saved at 1000 and 2000, three unpinned rows at 0.
fn seeded() -> Core {
    let snapshot = json!({
        "type": "presentationSnapshot",
        "protocolVersion": crate::protocol::GXSERVER_PROTOCOL_VERSION,
        "serverId": "local",
        "revision": 1,
        "snapshot": {
            "revision": 1,
            "generatedAt": "2026-10-27T05:00:00.000Z",
            "projects": [{
                "projectId": "p",
                "title": "P",
                "path": "/Users/me/p",
                "pathState": "available",
                "groupIds": [],
                "sortKey": "1:p",
                "createdAt": "2026-10-27T01:00:00.000Z",
                "updatedAt": "2026-10-27T01:00:00.000Z",
            }],
            "groups": [],
            "sessions": [
                // Pinned with no saved order: the Pinned section shows it after the ordered ones.
                ({
                    let mut s = session("pin0", Some(0), "2026-10-27T00:00:00.000Z");
                    s.as_object_mut().expect("object").remove("sidebarOrder");
                    s
                }),
                session("pin1", Some(1000), "2026-10-27T01:00:00.000Z"),
                session("pin2", Some(2000), "2026-10-27T01:00:00.000Z"),
                session("u1", None, "2026-10-27T01:00:00.000Z"),
                session("u2", None, "2026-10-27T02:00:00.000Z"),
                session("u3", None, "2026-10-27T03:00:00.000Z"),
            ],
        }
    });
    let mut core = Core::new();
    core.handle_raw_frame(MachineId::Local, &snapshot.to_string(), 0)
        .expect("the frame parses");
    core
}

fn id(session: &str) -> String {
    SessionKey {
        machine: MachineId::Local,
        project_id: "p".to_string(),
        session_id: session.to_string(),
    }
    .to_sidebar_session_id()
}

/// Settings read the way the desktop reads them: `LastActivity` passed in, the setting decides.
fn inputs(order: &str) -> SidebarInputs {
    let mut inputs = SidebarInputs::default();
    inputs.settings = SidebarSettings::from_settings_json(
        &json!({ "projectSessionOrder": order }),
        SessionSortMode::LastActivity,
    );
    inputs
}

/// Drag u3 (displayed first) to just after u1 (displayed last).
fn drag_u3_after_u1() -> Value {
    json!({
        "type": "moveSession",
        "sessionId": id("u3"),
        "groupId": ProjectKey::local("p".to_string()).to_sidebar_group_id(),
        "targetSessionId": id("u1"),
        "position": "after",
    })
}

#[test]
fn manual_accepts_an_unpinned_drag_and_writes_the_displayed_order() {
    let plan =
        plan_session_move(&seeded(), &inputs("manual"), &drag_u3_after_u1()).expect("answered");
    assert_eq!(plan.refusal, None);
    assert_eq!(plan.messages.len(), 1);
    assert_eq!(plan.messages[0]["type"], "syncSessionOrder");
    // Pinned rows lead in the Pinned section's order (pin0 has no saved order, so it is last);
    // unpinned rows were shown newest first (u3 u2 u1), and u3 moved after u1.
    let expected: Vec<Value> = ["pin1", "pin2", "pin0", "u2", "u1", "u3"]
        .iter()
        .map(|session| json!(id(session)))
        .collect();
    assert_eq!(plan.messages[0]["sessionIds"], Value::Array(expected));
}

#[test]
fn the_default_order_still_refuses_the_same_drag() {
    let plan =
        plan_session_move(&seeded(), &inputs("recent"), &drag_u3_after_u1()).expect("answered");
    assert_eq!(plan.refusal, Some("sortModeNotManual"));
    assert!(plan.messages.is_empty());
}
