//! What one computer remembers of its own chats. It stays on that computer: nobody else files them.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::super::document::FlowDocument;
use super::super::keys::{flow_chat_ref, CHAT};

/// Chats remembered of each kind; the oldest are forgotten first.
const MOST: usize = 500;

/// Saved in one metadata row, and only once Flow has organized something here. Only `taken_out` is
/// still written; 14.2.0 and older read all of it when somebody goes back to them, so the rest is
/// kept as it was saved.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FlowMemory {
    /// When Flow started to organize this computer's chats. Older ones are not new: filing hundreds
    /// of them at once is something the user asks for, in Flow's chat or with a new lane.
    since_ms: u64,
    filed: BTreeMap<String, Filed>,
    looked: BTreeMap<String, Looked>,
    /// Chats the user took out of a lane, or put back where they were.
    taken_out: BTreeMap<String, u64>,
    merges: MergeLook,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Filed {
    lane: String,
    title: String,
    at_ms: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Looked {
    title: String,
    times: u32,
    at_ms: u64,
}

/// The last time this computer looked for lanes to merge, and the projects there were.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct MergeLook {
    at_ms: u64,
    projects: BTreeSet<String>,
}

impl FlowMemory {
    /// Remembers the chats of `server_id` that had a place in `before` and have none in `after`.
    /// Returns whether there were any.
    pub fn note_taken_out(
        &mut self,
        server_id: &str,
        before: &FlowDocument,
        after: &FlowDocument,
        at_ms: u64,
    ) -> bool {
        let here = flow_chat_ref(server_id, "", "");
        let here = here.trim_end_matches(':');
        let gone: Vec<&str> = before
            .of_kind(CHAT)
            .map(|(chat, _)| chat)
            .filter(|chat| {
                let of_here = chat
                    .strip_prefix(here)
                    .is_some_and(|rest| rest.starts_with(':'));
                of_here && after.text(CHAT, chat).is_none()
            })
            .collect();
        for chat in &gone {
            self.taken_out.insert(chat.to_string(), at_ms);
        }
        trim(&mut self.taken_out, |at_ms| *at_ms);
        !gone.is_empty()
    }
}

fn trim<T>(map: &mut BTreeMap<String, T>, at_ms: impl Fn(&T) -> u64) {
    while map.len() > MOST {
        let oldest = map
            .iter()
            .min_by_key(|(_, value)| at_ms(value))
            .map(|(key, _)| key.clone());
        match oldest {
            Some(oldest) => map.remove(&oldest),
            None => return,
        };
    }
}
