//! A click on a chat of a computer that is away opens it in the agent's own view, from the rows
//! that computer last sent, so its saved messages show (`sidebar_actions/remote_focus.rs`).

use ghostex_gx_core::{plan_remote_focus, Core, MachineId, PreferredInterfaceSettings, SessionKey};
use serde_json::json;

fn core_with_last_seen_rows() -> Core {
    let mut core = Core::new();
    let snapshot = json!({
        "revision": 1, "generatedAt": "2026-12-24T00:00:00.000Z",
        "projects": [{ "projectId": "P1", "title": "Site", "path": "/home/me/site",
            "pathState": "available", "groupIds": ["P1:active"], "sortKey": "1:site:P1" }],
        "groups": [{ "groupId": "P1:active", "projectId": "P1", "title": "Active",
            "sessionIds": ["G1"], "sortKey": "1:site:P1:active" }],
        "sessions": [{ "projectId": "P1", "sessionId": "G1", "groupId": "P1:active",
            "kind": "agent", "surface": "workspace", "sortKey": "1",
            "visibleInSidebarByDefault": true, "createdAt": "2026-12-24T00:00:00.000Z",
            "updatedAt": "2026-12-24T00:00:00.000Z", "lifecycleState": "running",
            "activity": "idle", "title": "Search box", "agentId": "claude" }],
    });
    let snapshot = serde_json::from_value(snapshot).expect("the snapshot parses");
    core.seed_last_seen_presentation(&MachineId::Remote("remote-pc".into()), snapshot);
    core
}

#[test]
fn a_chat_of_a_computer_that_is_away_opens_as_a_chat() {
    let core = core_with_last_seen_rows();
    let row = SessionKey::remote("remote-pc", "P1", "G1").to_sidebar_session_id();
    let click = json!({ "type": "focusSession", "sessionId": row });
    let plan = plan_remote_focus(&core, &click, &PreferredInterfaceSettings::default(), None)
        .expect("the click is answered");
    assert!(!plan.live);
    assert_eq!(plan.preferred_interface.as_deref(), Some("chat"));
}
