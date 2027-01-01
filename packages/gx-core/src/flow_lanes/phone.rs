//! The lanes of one computer for the phone's list, which has no core of its own for the sidebar and
//! only matches ids: the lanes in the order Flow lists them, and the lane each chat is in.
//!
//! CDXC:Islands 2026-12-24 DECISION:
//! User, of a phone list that mixed the two layouts: "we need separate flow and classic here also (classic still puts stuff in folders while if i toggle on flow in settings then we stick to flow layout in the phone app's sessions view (which mirrors the sidebar of the desktop app basically exactly)". So Flow's rules stay here, and Classic on the phone lists every chat in its own project's folder (Q76), also one the user put elsewhere on the computer.
//!
//! SEE-ALSO: server/src/ghostex_cli/sessions/flow_lanes.rs (what sends it),
//! apps/mobile/app/src/contract/flowLanes.ts (what draws it).

use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde_json::{json, Value};

use super::document::FlowDocument;
use super::keys::{CHAT, FLOW_UNGROUPED, PLACE, PROJECT};
use super::list::{FlowChat, FlowLane, FlowList};

/// Where the chats with Flow itself are, which the phone does not list.
const FLOW_ITSELF: &str = "flow";

/// The lanes of one computer, as the phone takes them.
pub struct FlowPhoneLanes {
    /// Its lanes from top to bottom, with the Space each is in.
    pub lanes: Vec<Value>,
    /// The lane of each of its chats by [`super::flow_chat_ref`], [`FLOW_UNGROUPED`] for one
    /// without. Ghostex AI is in none.
    pub chats: HashMap<String, String>,
    /// The chats without a lane that run or wait for the user.
    pub recent: BTreeSet<String>,
    /// The lane of every chat of another computer and of every project that someone placed, by the
    /// chat's ref and the project's key. A phone that lists several computers goes by the first
    /// one's, as the desktop goes by the one it runs on.
    pub placed: BTreeMap<String, String>,
    pub placed_projects: BTreeMap<String, String>,
}

impl FlowList {
    /// What the phone lists of this computer's lanes. The list was built from `server_id` alone.
    pub fn for_phone(&self, document: &FlowDocument, server_id: &str) -> FlowPhoneLanes {
        let mut chats = HashMap::new();
        let mut lanes = Vec::new();
        for space in &self.spaces {
            for lane in &space.lanes {
                // The phone lists a GBot by its project, and has no lane for it.
                if lane.is_gbots() && !lane.own {
                    for chat in lane.coordinator.iter().chain(&lane.chats) {
                        put(chat, FLOW_UNGROUPED, &mut chats);
                    }
                    continue;
                }
                for chat in lane.coordinator.iter().chain(&lane.chats) {
                    put(chat, &lane.id, &mut chats);
                }
                let mut row = lane_json(lane);
                if let Some(place) = document.get(PLACE, &lane.id).and_then(Value::as_f64) {
                    row["place"] = json!(place);
                }
                if !space.space.id.is_empty() {
                    row["space"] = json!(space.space);
                }
                lanes.push(row);
            }
        }
        for chat in self.recent.iter().chain(&self.more) {
            put(chat, FLOW_UNGROUPED, &mut chats);
        }
        for chat in self.flow.iter().chain(&self.flow_earlier) {
            put(chat, FLOW_ITSELF, &mut chats);
        }
        let placed = |kind| {
            document.of_kind(kind).filter_map(|(id, lane)| {
                let lane = match lane.as_str()? {
                    FLOW_UNGROUPED => FLOW_UNGROUPED,
                    lane => document.resolve(lane),
                };
                Some((id.to_string(), lane.to_string()))
            })
        };
        let elsewhere = |chat: &str| chat.split_once(':').is_some_and(|(at, _)| at != server_id);
        FlowPhoneLanes {
            lanes,
            chats,
            recent: self.recent.iter().map(|chat| chat.id.clone()).collect(),
            placed: placed(CHAT).filter(|(chat, _)| elsewhere(chat)).collect(),
            placed_projects: placed(PROJECT).collect(),
        }
    }
}

/// Puts a chat and the threads that are with it in `lane`.
fn put(chat: &FlowChat, lane: &str, chats: &mut HashMap<String, String>) {
    chats.insert(chat.id.clone(), lane.to_string());
    for thread in &chat.threads {
        put(thread, lane, chats);
    }
}

fn lane_json(lane: &FlowLane) -> Value {
    let projects: Vec<Value> = lane
        .projects
        .iter()
        .map(|project| {
            let ids: Vec<&str> = project
                .copies
                .iter()
                .map(|copy| copy.project_id.as_str())
                .collect();
            json!({ "key": project.key, "label": project.label, "ids": ids })
        })
        .collect();
    let mut row = json!({ "id": lane.id, "name": lane.name, "projects": projects });
    if let Some(lead) = &lane.coordinator {
        row["lead"] = json!(lead.id);
    }
    for (mark, is) in [
        ("leadPicked", lane.coordinator_picked),
        ("own", lane.own),
        ("made", lane.made),
        ("hidden", lane.hidden),
    ] {
        if is {
            row[mark] = json!(true);
        }
    }
    row
}
