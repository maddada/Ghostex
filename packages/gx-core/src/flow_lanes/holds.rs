//! What a Space holds for its chats: the saved accounts they use, the connected apps they get, and
//! whose browser sign-ins its pages open with. A Space without a choice changes nothing.
//!
//! | Key | Value |
//! | --- | --- |
//! | `accounts/<space>` | `{"space","held"}`: the accounts ticked for it, by what identifies the login |
//! | `connectors/<space>` | `{"space","held"}`: the only apps its chats get, also when empty |
//! | `connected/<app>` | `{"id","name"}` of the Space an app was connected from: off in the others |
//! | `browser/<space>` | `{"space","own"}` or `{"space","profile"}` |
//!
//! `space` is the Space's name, which finds the choice on a computer where that Space has another id.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::document::{FlowDocument, FlowSpaceRef, MAX_NAME_CHARS};
use super::keys::{is_id, ACCOUNTS, BROWSER, CONNECTED, CONNECTORS, HOLDS};

/// More than anyone has of accounts or apps.
const MAX_HELD: usize = 200;

/// An account, an app or a browser profile, by its id and what to call it where it isn't there.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FlowHeld {
    pub id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// The id the same Codex login has on a computer that can't tell a workspace's members apart.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub also: Option<String>,
}

impl FlowHeld {
    /// Whether both are one login, also when one of them was read where a workspace's members
    /// can't be told apart.
    pub fn is(&self, other: &Self) -> bool {
        self.id == other.id
            || self.also.as_ref() == Some(&other.id)
            || other.also.as_ref() == Some(&self.id)
    }
}

/// Whose sign-ins the pages of a Space open with.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum FlowBrowser {
    /// The ones every page opens with.
    #[default]
    Shared,
    /// The Space's, under the id it was saved with, which stays when the Space gets another one.
    Own(String),
    /// A browser profile the app has.
    Profile(FlowHeld),
}

/// What the chats of one Space get.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FlowHolds {
    /// Empty when none is ticked, so nothing limits the accounts.
    pub accounts: Vec<FlowHeld>,
    /// The only apps they get; `None` for all but the ones in `elsewhere`.
    pub connectors: Option<Vec<FlowHeld>>,
    /// The apps connected from another Space.
    pub elsewhere: Vec<String>,
    pub browser: FlowBrowser,
}

impl FlowHolds {
    /// Whether the Space's chats get the app `id`.
    pub fn has_connector(&self, id: &str) -> bool {
        match &self.connectors {
            Some(held) => held.iter().any(|app| app.id == id),
            None => !self.elsewhere.iter().any(|app| app == id),
        }
    }
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Saved {
    held: Vec<FlowHeld>,
    own: bool,
    profile: Option<FlowHeld>,
}

/// The value of a choice of `space`, with `what` in it.
pub(super) fn choice(space: &FlowSpaceRef, field: &str, what: Value) -> Value {
    json!({ "space": space.name, field: what })
}

impl FlowDocument {
    /// What `space` holds. `spaces` are the ones this computer has: a choice saved under another id
    /// is this Space's when it has its name and no Space here has that id.
    pub fn space_holds(&self, space: &FlowSpaceRef, spaces: &[FlowSpaceRef]) -> FlowHolds {
        let saved = |kind| -> Option<Saved> {
            serde_json::from_value(self.choice_of(kind, space, spaces)?.clone()).ok()
        };
        let browser = saved(BROWSER).map_or(FlowBrowser::Shared, |saved| match saved.profile {
            _ if saved.own => FlowBrowser::Own(self.choice_id(BROWSER, space, spaces)),
            Some(profile) => FlowBrowser::Profile(profile),
            None => FlowBrowser::Shared,
        });
        FlowHolds {
            accounts: saved(ACCOUNTS).unwrap_or_default().held,
            connectors: saved(CONNECTORS).map(|saved| saved.held),
            elsewhere: self
                .of_kind(CONNECTED)
                .filter(|(_, from)| {
                    serde_json::from_value::<FlowSpaceRef>((*from).clone())
                        .is_ok_and(|from| !same_space(&from, space, spaces))
                })
                .map(|(app, _)| app.to_string())
                .collect(),
            browser,
        }
    }

    /// Whether any Space has a choice, so nobody has to work out a chat's Space while none has.
    pub fn any_space_holds(&self) -> bool {
        HOLDS
            .into_iter()
            .any(|kind| self.of_kind(kind).next().is_some())
    }

    /// Whether any Space leaves out an app.
    pub fn any_space_keeps_apps(&self) -> bool {
        [CONNECTORS, CONNECTED]
            .into_iter()
            .any(|kind| self.of_kind(kind).next().is_some())
    }

    /// The id a choice of `space` is saved under now, or the one it gets.
    pub(super) fn choice_id(
        &self,
        kind: &'static str,
        space: &FlowSpaceRef,
        spaces: &[FlowSpaceRef],
    ) -> String {
        let named = |(id, value): &(&str, &Value)| {
            let from = FlowSpaceRef {
                id: id.to_string(),
                name: value["space"].as_str().unwrap_or_default().to_string(),
            };
            same_space(&from, space, spaces)
        };
        match self.get(kind, &space.id) {
            Some(_) => space.id.clone(),
            None => self
                .of_kind(kind)
                .find(named)
                .map_or_else(|| space.id.clone(), |(id, _)| id.to_string()),
        }
    }

    pub(super) fn choice_of(
        &self,
        kind: &'static str,
        space: &FlowSpaceRef,
        spaces: &[FlowSpaceRef],
    ) -> Option<&Value> {
        self.get(kind, &self.choice_id(kind, space, spaces))
    }
}

/// Whether the saved `from` is `space`: by id, else by name when no Space here has that id.
fn same_space(from: &FlowSpaceRef, space: &FlowSpaceRef, spaces: &[FlowSpaceRef]) -> bool {
    let name = from.name.trim();
    // A Space the user called Home is another one.
    let own_name = !from.is_home() && !space.is_home();
    from.id == space.id
        || own_name
            && !name.is_empty()
            && name.eq_ignore_ascii_case(space.name.trim())
            && !spaces.iter().any(|known| known.id == from.id)
}

/// Whether `value` is one a key of `kind` can have (`document.rs`).
pub(super) fn fits(kind: &str, id: &str, value: &Value) -> bool {
    let held = |held: &Value| {
        held["id"].as_str().is_some_and(is_id)
            && serde_json::from_value::<FlowHeld>(held.clone())
                .is_ok_and(|held| held.name.chars().count() <= MAX_NAME_CHARS)
    };
    let list = || {
        value["held"]
            .as_array()
            .is_some_and(|list| list.len() <= MAX_HELD && list.iter().all(held))
    };
    is_id(id)
        && match kind {
            ACCOUNTS | CONNECTORS => value["space"].is_string() && list(),
            CONNECTED => value["id"].is_string() && value["name"].is_string(),
            BROWSER => {
                value["space"].is_string() && (value["own"] == true || held(&value["profile"]))
            }
            _ => false,
        }
}
