//! What Flow saves: one small fact per key, and nothing for a project or chat nobody touched.
//!
//! | Key | Value |
//! | --- | --- |
//! | `made/<lane>` | `true`: a lane made from nothing, there also while it is empty |
//! | `name/<lane>` | its name, when someone named it |
//! | `space/<lane>` | `{"id","name"}` of its Space, when someone moved it (`id` empty: no Space) |
//! | `place/<lane>` | a number; lanes with one come first in their Space, lowest first |
//! | `into/<lane>` | the lane it was merged into |
//! | `coordinator/<lane>` | the chat the user picked as its coordinator |
//! | `own/<lane>` | the chat it is the own lane of (`own_lanes.rs`) |
//! | `beside/<lane>` | `{"under","at"}`: where such a lane stands |
//! | `hidden/<lane>` | `true`: it is off the list until the user brings it back |
//! | `project/<project>` | the lane a project was put in |
//! | `chat/<chat>` | the lane a chat was put in by hand, or `ungrouped` |
//! | `edits/<serverId>` | the last edits made on that computer (`history.rs`), Flow's own under `flow:<serverId>` |
//! | `suggested/<lanes>` | a merge Flow suggests and nobody answered yet (`agent/merging.rs`) |
//! | `asked/<lanes>` | lanes the user was asked about together, and what they said |
//! | `suggester/merges` | the computer that works out those suggestions (`agent/suggester.rs`) |
//! | `flowChat/<serverId>` | the chat with Flow on that computer |
//!
//! `holds.rs` lists the ones for what a Space holds.
//!
//! A fact of a kind this version has never heard of is kept and synced as it is, so a computer that
//! gets a newer version later finds it. A kind therefore never changes what its value looks like: a
//! new one is made instead.
//!
//! CDXC:Islands 2026-12-23 WHY:
//! Merging lane B into A saves one fact, `into/B = A`, instead of rewriting every project and chat of B. Two computers can edit apart and sync key by key: a chat put in B on one computer while B is merged on the other still ends up in A, no sync can leave half a merge behind, and undoing it or splitting A puts B back exactly as it was, with the chats placed in it by hand.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::keys::{
    founder_of, is_id, is_made_lane_id, ASKED, BESIDE, CHAT, COORDINATOR, EDITS, FLOW_CHAT,
    FLOW_UNGROUPED, HIDDEN, HOLDS, INTO, MADE, NAME, OWN, PLACE, PROJECT, SPACE, SUGGESTED,
    SUGGESTER,
};
use super::project_groups::{is_group_lane_id, FlowGroups};
use crate::sidebar_view::{HOME_SPACE_ID, HOME_SPACE_LABEL};

/// Lane names are one line.
pub(super) const MAX_NAME_CHARS: usize = 80;

/// The most a fact of an unknown kind can hold.
const MAX_UNKNOWN_BYTES: usize = 64 * 1024;

/// A Space a lane was moved to. The name finds it on a computer where that Space has another id.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FlowSpaceRef {
    /// Empty for no Space.
    pub id: String,
    pub name: String,
}

impl FlowSpaceRef {
    /// Home, which no lane can be moved to (`sidebar_view/home_space.rs`).
    pub fn home() -> Self {
        Self {
            id: HOME_SPACE_ID.to_string(),
            name: HOME_SPACE_LABEL.to_string(),
        }
    }

    pub fn is_home(&self) -> bool {
        self.id == HOME_SPACE_ID
    }
}

/// The saved document of one computer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FlowDocument {
    values: BTreeMap<String, Value>,
}

impl FlowDocument {
    /// The stored or served form, leaving out every value that does not fit its key.
    pub fn from_wire(wire: &Value) -> Self {
        let mut document = Self::default();
        if let Some(values) = wire.get("values").and_then(Value::as_object) {
            for (key, value) in values {
                document.set(key, Some(value.clone()));
            }
        }
        document
    }

    pub fn to_wire(&self) -> Value {
        let values: Map<String, Value> = self
            .values
            .iter()
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        json!({ "version": 1, "values": values })
    }

    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }

    /// Every key and value, for settings sync.
    pub fn values(&self) -> &BTreeMap<String, Value> {
        &self.values
    }

    /// Saves one fact (`None` removes it). A value that doesn't fit its key is left out, so what
    /// another computer sends can never break the list.
    pub fn set(&mut self, key: &str, value: Option<Value>) {
        match value {
            None => {
                self.values.remove(key);
            }
            Some(value) if fits(key, &value) => {
                self.values.insert(key.to_string(), value);
            }
            Some(_) => {}
        }
    }

    pub(super) fn get(&self, kind: &str, id: &str) -> Option<&Value> {
        self.values.get(&format!("{kind}/{id}"))
    }

    pub(super) fn text(&self, kind: &str, id: &str) -> Option<&str> {
        self.get(kind, id).and_then(Value::as_str)
    }

    /// Every fact of one kind, by id.
    pub(super) fn of_kind<'a>(
        &'a self,
        kind: &'static str,
    ) -> impl Iterator<Item = (&'a str, &'a Value)> {
        self.values
            .range(format!("{kind}/")..)
            .map_while(move |(key, value)| {
                let id = key.strip_prefix(kind)?.strip_prefix('/')?;
                Some((id, value))
            })
    }

    /// The lane a saved lane id means now: itself, or the lane it was merged into, however many
    /// merges ago.
    ///
    /// CDXC:Islands 2026-12-23 WHY:
    /// Two computers that merge A into B and B into A apart end up, once synced, with a ring no lane leads out of. The lowest id of the ring then is the lane, so every computer draws the same one; the next merge into it removes the ring.
    ///
    /// Without the Groups of today's projects: [`FlowDocument::resolve_in`] knows those too.
    pub fn resolve<'a>(&'a self, lane: &'a str) -> &'a str {
        self.follow(lane, |_| None, |next| self.can_exist(next))
    }

    /// [`FlowDocument::resolve`], where a project in a Group is in the Group's lane, and a Group
    /// that is gone is no lane.
    pub fn resolve_in<'a>(&'a self, lane: &'a str, groups: &'a FlowGroups) -> &'a str {
        let group_of = |at: &str| {
            let project = founder_of(at)?;
            // A lane named after a project that was taken out of it stays with the ones left behind.
            let own = super::keys::project_lane_id(project);
            let in_it = self.text(PROJECT, project).unwrap_or(&own) == at;
            groups.lane_of(project).filter(|_| in_it)
        };
        let is_lane = |next: &str| match is_group_lane_id(next) {
            true => groups.has(next),
            false => self.can_exist(next),
        };
        self.follow(lane, group_of, is_lane)
    }

    fn follow<'a>(
        &'a self,
        lane: &'a str,
        group_of: impl Fn(&str) -> Option<&'a str>,
        is_lane: impl Fn(&str) -> bool,
    ) -> &'a str {
        let mut at = lane;
        let mut seen: Vec<&str> = Vec::new();
        // A lane merged into one deleted meanwhile on another computer stands on its own again.
        while let Some(next) =
            group_of(at).or_else(|| self.text(INTO, at).filter(|next| is_lane(next)))
        {
            if let Some(start) = seen.iter().position(|known| *known == at) {
                return seen[start..].iter().min().copied().unwrap_or(at);
            }
            seen.push(at);
            at = next;
        }
        at
    }

    /// The lane a project is in now.
    pub(super) fn lane_of_project(&self, project_key: &str) -> String {
        let own = super::keys::project_lane_id(project_key);
        let lane = self
            .text(PROJECT, project_key)
            .filter(|lane| self.can_exist(lane))
            .unwrap_or(&own);
        self.resolve(lane).to_string()
    }

    /// The same with the Groups of today's projects.
    pub(super) fn lane_of_project_in(&self, project_key: &str, groups: &FlowGroups) -> String {
        if let Some(group) = groups.lane_of(project_key) {
            return self.resolve_in(group, groups).to_string();
        }
        let own = super::keys::project_lane_id(project_key);
        let lane = self
            .text(PROJECT, project_key)
            .filter(|lane| match is_group_lane_id(lane) {
                true => groups.has(lane),
                false => self.can_exist(lane),
            })
            .unwrap_or(&own);
        self.resolve_in(lane, groups).to_string()
    }

    /// Whether a lane id names a lane at all: a project's, a Group's, or a made one not deleted
    /// since.
    pub(super) fn can_exist(&self, lane: &str) -> bool {
        founder_of(lane).is_some() || is_group_lane_id(lane) || self.get(MADE, lane).is_some()
    }

    /// Every project the document names.
    pub(super) fn project_keys(&self) -> impl Iterator<Item = &str> {
        let placed = self.of_kind(PROJECT).map(|(key, _)| key);
        let own = [NAME, SPACE, PLACE, INTO, COORDINATOR, HIDDEN]
            .into_iter()
            .flat_map(|kind| self.of_kind(kind))
            .filter_map(|(lane, _)| founder_of(lane));
        let target = [INTO, PROJECT, CHAT]
            .into_iter()
            .flat_map(|kind| self.of_kind(kind))
            .filter_map(|(_, value)| founder_of(value.as_str()?));
        placed.chain(own).chain(target)
    }

    /// A chat has another ref since it moved to another project: its place, and the lanes it
    /// coordinates or that are its own, keep it. Whether anything named it.
    pub fn move_chat(&mut self, from: &str, to: &str) -> bool {
        let coordinates: Vec<String> = [COORDINATOR, OWN]
            .into_iter()
            .flat_map(|kind| self.of_kind(kind).map(move |fact| (kind, fact)))
            .filter(|(_, (_, chat))| chat.as_str() == Some(from))
            .map(|(kind, (lane, _))| format!("{kind}/{lane}"))
            .collect();
        for key in &coordinates {
            self.set(key, Some(json!(to)));
        }
        let place = self.values.remove(&format!("{CHAT}/{from}"));
        let placed = place.is_some();
        if let Some(place) = place {
            self.set(&format!("{CHAT}/{to}"), Some(place));
        }
        placed || !coordinates.is_empty()
    }

    /// Drops the places of the chats of `server_id` that `exists` (by project and session) says are
    /// gone, and the lanes that were their own. Returns whether there were any.
    pub fn drop_gone_chats(
        &mut self,
        server_id: &str,
        exists: impl Fn(&str, &str) -> bool,
    ) -> bool {
        let is_gone = |chat: &str| {
            let rest = chat.strip_prefix(server_id)?.strip_prefix(':')?;
            let (project_id, session_id) = rest.split_once(':')?;
            Some(!exists(project_id, session_id))
        };
        let lanes: Vec<String> = self
            .of_kind(OWN)
            .filter(|(_, chat)| chat.as_str().and_then(is_gone) == Some(true))
            .map(|(lane, _)| lane.to_string())
            .collect();
        for lane in &lanes {
            self.forget_own_lane(lane);
        }
        let gone: Vec<String> = self
            .of_kind(CHAT)
            .filter(|(chat, _)| is_gone(chat) == Some(true))
            .map(|(chat, _)| format!("{CHAT}/{chat}"))
            .collect();
        for key in &gone {
            self.set(key, None);
        }
        !gone.is_empty() || !lanes.is_empty()
    }

    /// Takes away a chat's own lane, or only that it is one while projects or lanes were put in it.
    /// Returns the keys that changed.
    pub(super) fn forget_own_lane(&mut self, lane: &str) -> Vec<String> {
        let (lanes, projects) = self.members_of(lane);
        let mut keys = vec![
            format!("{OWN}/{lane}"),
            format!("{BESIDE}/{lane}"),
            format!("{COORDINATOR}/{lane}"),
        ];
        if lanes.is_empty() && projects.is_empty() {
            keys.extend(
                [MADE, NAME, SPACE, PLACE, INTO, HIDDEN]
                    .into_iter()
                    .map(|kind| format!("{kind}/{lane}")),
            );
            let put_in_it = self
                .of_kind(CHAT)
                .filter(|(_, place)| place.as_str() == Some(lane));
            keys.extend(put_in_it.map(|(chat, _)| format!("{CHAT}/{chat}")));
        }
        keys.retain(|key| self.values.contains_key(key));
        for key in &keys {
            self.set(key, None);
        }
        keys
    }

    /// The lanes merged into `lane`, and the projects put in it or in one of those.
    pub(super) fn members_of(&self, lane: &str) -> (BTreeSet<String>, BTreeSet<String>) {
        let lanes: BTreeSet<String> = self
            .of_kind(INTO)
            .map(|(id, _)| id)
            .filter(|id| *id != lane && self.resolve(id) == lane)
            .map(str::to_string)
            .collect();
        let projects = self
            .of_kind(PROJECT)
            .filter(|(_, value)| {
                value
                    .as_str()
                    .is_some_and(|target| self.resolve(target) == lane)
            })
            .map(|(id, _)| id.to_string())
            .collect();
        (lanes, projects)
    }
}

/// Whether `value` is one `key` can have.
fn fits(key: &str, value: &Value) -> bool {
    let Some((kind, id)) = key.split_once('/') else {
        return false;
    };
    let is_lane = |id: &str| is_id(id) && (founder_of(id).is_some() || is_made_lane_id(id));
    let lane_value = || value.as_str().is_some_and(is_lane);
    match kind {
        MADE => is_made_lane_id(id) && *value == Value::Bool(true),
        NAME => {
            is_lane(id)
                && value.as_str().is_some_and(|name| {
                    !name.trim().is_empty() && name.chars().count() <= MAX_NAME_CHARS
                })
        }
        SPACE => is_lane(id) && value.get("id").is_some_and(Value::is_string),
        PLACE => is_lane(id) && value.as_f64().is_some_and(f64::is_finite),
        INTO => is_lane(id) && lane_value() && value.as_str() != Some(id),
        COORDINATOR | OWN => is_lane(id) && value.as_str().is_some_and(is_id),
        BESIDE => {
            is_lane(id)
                && value
                    .get("at")
                    .and_then(Value::as_f64)
                    .is_some_and(f64::is_finite)
                && value
                    .get("under")
                    .and_then(Value::as_str)
                    .is_some_and(|under| under.is_empty() || is_lane(under))
        }
        PROJECT => is_id(id) && lane_value(),
        CHAT => is_id(id) && (value.as_str() == Some(FLOW_UNGROUPED) || lane_value()),
        HIDDEN => is_lane(id) && *value == Value::Bool(true),
        EDITS => is_id(id) && value.is_array(),
        kind if HOLDS.contains(&kind) => super::holds::fits(kind, id, value),
        SUGGESTED | ASKED | SUGGESTER => is_id(id) && value.is_object(),
        FLOW_CHAT => is_id(id) && value.as_str().is_some_and(is_id),
        _ => is_id(kind) && is_id(id) && value.to_string().len() <= MAX_UNKNOWN_BYTES,
    }
}
