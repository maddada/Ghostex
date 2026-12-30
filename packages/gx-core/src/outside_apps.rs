//! What an app outside Ghostex may do at each level, in the words the user reads before approving it
//! (the desktop's connect window and Settings > Devices > Apps).
//!
//! CDXC:OutsideApps 2026-12-30 DECISION: the PM for the user: it says in plain words that an app that may send messages can ask chats to do things, also to read files and tell it what is in them. The security review added that a chat can reach other projects.
//! SEE-ALSO: server/src/outside_apps/store.rs (`Level`).

use serde_json::Value;

/// `level` as gxserver names it: `look`, `send` or `start`.
pub fn what_it_may(level: &str) -> &'static str {
    match level {
        "send" => "Also send messages to your chats and answer their questions. It can ask your chats to do things, also to read files and tell it what is in them. A chat can also reach other projects. Chats that skip permissions, or that Autopilot answers for, take a message only after your yes; chats on Auto take it right away.",
        "start" => "Also send messages to your chats, answer their questions and start new chats, which ask you before they do something. It can ask your chats to do things, also to read files and tell it what is in them. A chat can also reach other projects. Chats that skip permissions, or that Autopilot answers for, take a message only after your yes; chats on Auto take it right away.",
        _ => "See your projects and chats, read their latest messages and your Inbox. What it reads leaves this computer.",
    }
}

/// Whether `params`, a change from Settings > Devices > Apps, lets an app do more than `state`
/// (gxserver's `read`) says: that is a yes like the one when it was connected. Also `true` when
/// `state` doesn't say.
///
/// CDXC:OutsideApps 2026-12-30 SEE-ALSO: `set_app` in server/src/outside_apps/http.rs decides the same for who may ask.
pub fn gives_more(state: &Value, params: &Value) -> bool {
    match params["op"].as_str() {
        Some("switchOn") => return true,
        Some("setApp") => {}
        _ => return false,
    }
    let mut apps = state["apps"].as_array().into_iter().flatten();
    let Some(app) = apps.find(|app| app["id"] == params["appId"]) else {
        return true;
    };
    let rank = |level: &Value| match level.as_str() {
        Some("look") => Some(0),
        Some("send") => Some(1),
        Some("start") => Some(2),
        _ => None,
    };
    let higher = match (rank(&params["level"]), rank(&app["level"])) {
        _ if params["level"].is_null() => false,
        (Some(new), Some(had)) => new > had,
        _ => true,
    };
    let ids = |projects: &Value| projects.as_array().cloned();
    let more_projects = match (&params["projects"], &app["projects"]) {
        (Value::Null, _) => false,
        (_, had) if had == "all" => false,
        (new, had) => match (ids(new), ids(had)) {
            (Some(new), Some(had)) => new.iter().any(|id| !had.contains(id)),
            _ => true,
        },
    };
    let on_again = params["enabled"] == true && app["enabled"] != true;
    higher || more_projects || on_again
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_more_is_a_yes() {
        let state = json!({ "apps": [
            { "id": "a", "level": "send", "projects": ["shop", "docs"], "enabled": true },
            { "id": "b", "level": "look", "projects": "all", "enabled": false },
        ] });
        let more = |mut params: Value| {
            params["op"] = json!("setApp");
            gives_more(&state, &params)
        };
        assert!(more(json!({ "appId": "a", "level": "start" })));
        assert!(more(
            json!({ "appId": "a", "level": "look", "projects": "all" })
        ));
        assert!(more(
            json!({ "appId": "a", "projects": ["shop", "website"] })
        ));
        assert!(more(json!({ "appId": "b", "enabled": true })));
        assert!(more(json!({ "appId": "gone", "level": "look" })));
        assert!(more(json!({ "appId": "a", "level": "everything" })));

        assert!(!more(
            json!({ "appId": "a", "level": "send", "projects": ["docs"] })
        ));
        assert!(!more(json!({ "appId": "a", "level": "look" })));
        assert!(!more(json!({ "appId": "a", "enabled": false })));
        assert!(!more(
            json!({ "appId": "b", "level": "look", "projects": ["shop"] })
        ));

        assert!(gives_more(&state, &json!({ "op": "switchOn" })));
        for op in ["off", "remove", "signOut", "read", "newAddress"] {
            assert!(
                !gives_more(&state, &json!({ "op": op, "appId": "a" })),
                "{op}"
            );
        }
        assert!(gives_more(
            &Value::Null,
            &json!({ "op": "setApp", "appId": "a" })
        ));
    }
}
