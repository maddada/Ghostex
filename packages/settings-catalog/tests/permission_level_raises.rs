//! Which writes of a project's own permission level count as letting agents do more, so an agent's
//! or a phone's `settings set` is refused.
use ghostex_settings_catalog::permission_level::{
    api_write_raises_level, PERMISSION_LEVEL_PROJECTS_SETTING,
};
use serde_json::{json, Value};

fn raises(computer: &str, now: Value, next: Value) -> bool {
    let settings = json!({
        "agentPermissionLevel": computer,
        "agentPermissionLevelConfirmedAt": "2026-12-25T09:00:00.000Z",
        "agentPermissionLevelProjects": now,
    });
    api_write_raises_level(
        PERMISSION_LEVEL_PROJECTS_SETTING,
        &next,
        settings.as_object().unwrap(),
    )
}

#[test]
fn leaving_out_a_projects_stricter_level_raises_it() {
    let asks = json!({ "P1": "ask-everything" });
    assert!(raises("skip-permissions", asks.clone(), json!({})));
    assert!(raises("skip-permissions", asks.clone(), Value::Null));
    assert!(!raises("skip-permissions", asks.clone(), asks.clone()));
    // The computer lets its agents do no more than the project did.
    assert!(!raises("ask-everything", asks.clone(), json!({})));
    assert!(!raises(
        "ask-everything",
        json!({ "P1": "skip-permissions" }),
        json!({})
    ));
}
