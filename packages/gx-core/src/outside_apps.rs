//! What an app outside Ghostex may do at each level, in the words the user reads before approving it
//! (the desktop's connect window and Settings > Devices > Apps).
//!
//! CDXC:OutsideApps 2026-12-30 DECISION: the PM for the user: it says in plain words that an app that may send messages can ask chats to do things, also to read files and tell it what is in them. The security review added that a chat can reach other projects.
//! SEE-ALSO: server/src/outside_apps/store.rs (`Level`).

use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

/// Beside every yes: what leaves by itself, without the app asking for it each time.
pub const ITS_NOTICES: &str = "The app can be told when a chat is done or waits for you, also at a web address it names. The chat's title goes there.";

/// What is picked on the user's other computers, by computer: `None` is all of its projects.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Elsewhere(BTreeMap<String, Option<BTreeSet<String>>>);

impl Elsewhere {
    /// `computers` of an app in gxserver's `read`.
    pub fn of(computers: &Value) -> Self {
        let listed = computers.as_array().into_iter().flatten();
        let picked = listed.filter_map(|one| {
            let ids = one["projects"].as_array().map(|ids| {
                let ids = ids.iter().filter_map(Value::as_str);
                ids.map(str::to_string).collect()
            });
            Some((one["id"].as_str()?.to_string(), ids))
        });
        Self(picked.collect())
    }

    pub fn is_all(&self, computer: &str) -> bool {
        matches!(self.0.get(computer), Some(None))
    }

    pub fn has(&self, computer: &str, project: &str) -> bool {
        let picked = self.0.get(computer).and_then(Option::as_ref);
        picked.is_some_and(|ids| ids.contains(project))
    }

    pub fn names(&self, computer: &str) -> bool {
        self.0.contains_key(computer)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn toggle_all(&mut self, computer: &str) {
        if self.is_all(computer) {
            self.0.remove(computer);
        } else {
            self.0.insert(computer.to_string(), None);
        }
    }

    pub fn toggle(&mut self, computer: &str, project: &str) {
        let picked = self.0.entry(computer.to_string()).or_default();
        let ids = picked.get_or_insert_with(BTreeSet::new);
        if !ids.remove(project) {
            ids.insert(project.to_string());
        }
        if ids.is_empty() {
            self.0.remove(computer);
        }
    }

    /// `computers` as gxserver takes it.
    pub fn params(&self) -> Value {
        let one = |(id, ids): (&String, &Option<BTreeSet<String>>)| {
            let projects = ids.as_ref().map_or(json!("all"), |ids| json!(ids));
            json!({ "id": id, "projects": projects })
        };
        self.0.iter().map(one).collect()
    }

    fn is_more_than(&self, had: &Self) -> bool {
        self.0.iter().any(|(id, new)| match (new, had.0.get(id)) {
            (_, Some(None)) => false,
            (Some(new), Some(Some(had))) => !new.is_subset(had),
            _ => true,
        })
    }
}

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
        Some("switchOn" | "letVisitor") => return true,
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
    let there = Elsewhere::of(&params["computers"]);
    let more_there = there.is_more_than(&Elsewhere::of(&app["computers"]));
    let on_again = params["enabled"] == true && app["enabled"] != true;
    higher || more_projects || more_there || on_again
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_more_is_a_yes() {
        let state = json!({ "apps": [
            { "id": "a", "level": "send", "projects": ["shop", "docs"], "enabled": true },
            { "id": "b", "level": "look", "projects": "all", "enabled": false,
              "computers": [{ "id": "S2", "name": "Mini", "projects": ["P1", "P2"] }] },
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
        let there = |projects: Value| json!({ "appId": "b", "computers": [{ "id": "S2", "projects": projects }] });
        assert!(more(there(json!("all"))));
        assert!(more(there(json!(["P1", "P3"]))));
        assert!(!more(there(json!(["P1"]))));
        assert!(!more(json!({ "appId": "b", "computers": [] })));
        assert!(more(
            json!({ "appId": "a", "computers": [{ "id": "S2", "projects": ["P1"] }] })
        ));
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
        assert!(gives_more(&state, &json!({ "op": "letVisitor" })));
        for op in [
            "off",
            "stopVisitor",
            "remove",
            "signOut",
            "read",
            "newAddress",
        ] {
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

    #[test]
    fn what_is_picked_elsewhere_goes_out_as_it_came() {
        let given = json!([
            { "id": "S2", "projects": ["P1"] },
            { "id": "S3", "projects": "all" },
        ]);
        let mut picked = Elsewhere::of(&given);
        assert_eq!(picked.params(), given);
        picked.toggle("S2", "P1");
        picked.toggle_all("S3");
        assert_eq!(picked, Elsewhere::default());
        picked.toggle_all("S2");
        // Out of "all" comes the one that was clicked.
        picked.toggle("S2", "P4");
        assert!(picked.has("S2", "P4") && !picked.is_all("S2"));
    }
}
