//! A session whose turn ended with only background work left (`backgroundOnlySince`) publishes
//! idle with the grey background-work dot, the way its chat already reads it, never the yellow
//! working dot (CDXC:SessionStatus 2026-12-14 in presentation/session_projection.rs).

use serde_json::{json, Value};

use super::*;

fn running_agent_session(agent_activity: Value) -> Value {
    let mut row = session("P100", "G9j3q", "Coordinators v2", "running", 1.0);
    row["kind"] = json!("agent");
    row["agentId"] = json!("antigravity");
    row["providerState"] = json!({ "lifecycleState": "exists", "provider": "zmx" });
    row["runtimeSettings"] = json!({ "agentActivity": agent_activity });
    row
}

fn present(row: &Value) -> Value {
    let now = chrono::Utc::now();
    let generated_at = now.to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    project_presentation_session(
        &project("P100", "ghostex", false, false),
        "P100:active",
        row,
        &generated_at,
    )
}

fn minutes_ago(minutes: i64) -> String {
    (chrono::Utc::now() - chrono::Duration::minutes(minutes))
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

#[test]
fn background_only_working_publishes_idle_with_the_background_dot() {
    let started = minutes_ago(30);
    let turn_ended = minutes_ago(4);
    let waiting = running_agent_session(json!({
        "activity": "working",
        "agentName": "antigravity",
        "lastChangedAt": turn_ended,
        "workingStartedAt": started,
        "backgroundOnlySince": turn_ended,
    }));
    let presented = present(&waiting);
    assert_eq!(presented["activity"], json!("idle"));
    assert_eq!(presented["backgroundWorkDetectedAt"], json!(turn_ended));
    assert!(presented.get("workingStartedAt").is_none());
    assert_eq!(presented["actions"]["acknowledgeAttention"], json!(false));

    // The agent picks the work up again (its task ended and agy ran the model): working, no dot.
    let resumed = running_agent_session(json!({
        "activity": "working",
        "agentName": "antigravity",
        "lastChangedAt": minutes_ago(0),
        "workingStartedAt": started,
    }));
    let presented = present(&resumed);
    assert_eq!(presented["activity"], json!("working"));
    assert!(presented.get("backgroundWorkDetectedAt").is_none());
    assert_eq!(presented["workingStartedAt"], json!(started));
}
