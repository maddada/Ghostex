//! Preview fixtures for Settings > Browser > Browser Profiles: the app's `browserProfiles` answers from a
//! scripted list (Default, a renamed "Work" with an icon used by two projects, an unnamed
//! Profile 3 used by nothing), which rename, icon and delete change like the app does.
//!
//! States: `browser-profiles` (the page), `browser-profiles-edit` (Work's name and icon open),
//! `browser-profiles-icon-menu` (its icon menu open too), `browser-profiles-delete` (Delete Work?
//! asking).
use serde_json::{Value, json};
use std::cell::RefCell;

thread_local! {
    static PROFILES: RefCell<Vec<Value>> = RefCell::new(vec![
        json!({ "id": 1, "label": "Profile 1", "defaultLabel": "Profile 1", "name": null, "icon": null, "isDefault": true, "usedBy": ["Ghostex", "Website"] }),
        json!({ "id": 2, "label": "Work", "defaultLabel": "Profile 2", "name": "Work", "icon": "lock", "isDefault": false, "usedBy": ["Acme API", "Your links"] }),
        json!({ "id": 3, "label": "Profile 3", "defaultLabel": "Profile 3", "name": null, "icon": null, "isDefault": false, "usedBy": [] }),
    ]);
}

pub(super) fn owns(state: &str) -> bool {
    state.starts_with("browser-profiles")
}

pub(super) fn open_message(state: &str) -> Option<Value> {
    owns(state).then(|| json!({ "initialTab": "browserProfiles" }))
}

/// The app's answer to a `browserProfiles` post; the other states have the Default profile alone.
pub(super) fn answers(state: &str, message: &Value) -> Vec<Value> {
    if message["type"] != "browserProfiles" {
        return Vec::new();
    }
    if !owns(state) {
        PROFILES.with(|profiles| profiles.borrow_mut().truncate(1));
    }
    let id = message["profileId"].as_u64();
    PROFILES.with(|profiles| {
        let mut profiles = profiles.borrow_mut();
        match message["op"].as_str() {
            Some("rename") => {
                let name = message["name"]
                    .as_str()
                    .unwrap_or_default()
                    .trim()
                    .to_string();
                for profile in profiles.iter_mut().filter(|row| row["id"].as_u64() == id) {
                    profile["label"] = if name.is_empty() {
                        profile["defaultLabel"].clone()
                    } else {
                        json!(name)
                    };
                    profile["name"] = if name.is_empty() {
                        Value::Null
                    } else {
                        json!(name)
                    };
                }
            }
            Some("setIcon") => {
                let icon = message["icon"].as_str().filter(|icon| !icon.is_empty());
                for profile in profiles.iter_mut().filter(|row| row["id"].as_u64() == id) {
                    profile["icon"] = json!(icon);
                }
            }
            Some("delete") => {
                profiles.retain(|row| row["id"].as_u64() != id || row["isDefault"] == true)
            }
            _ => {}
        }
        vec![json!({ "type": "browserProfiles", "profiles": *profiles })]
    })
}
