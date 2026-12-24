//! What one computer remembers of its own chats. It stays on that computer: nobody else files them.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use serde::{Deserialize, Serialize};

use super::super::document::FlowDocument;
use super::super::keys::{flow_chat_ref, CHAT, EDITS};
use super::filing::FlowFiling;

/// How often a chat is looked at while it keeps getting a new title.
pub const FLOW_LOOKS: u32 = 3;
/// Chats remembered of each kind; the oldest are forgotten first. More than twice what the caller
/// counts as new (gxserver's `NEWEST`), or a forgotten one would be asked about again.
const MOST: usize = 500;
/// Corrections a question tells the model about, the newest.
const MOST_CORRECTIONS: usize = 6;

/// Saved in one metadata row, and only once Flow has organized something here.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FlowMemory {
    /// When Flow started to organize this computer's chats. Older ones are not new: filing hundreds
    /// of them at once is something the user asks for, in Flow's chat or with a new lane.
    pub since_ms: u64,
    filed: BTreeMap<String, Filed>,
    looked: BTreeMap<String, Looked>,
    /// Chats the user took out of a lane, or put back where they were.
    taken_out: BTreeMap<String, u64>,
    pub(super) merges: MergeLook,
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
pub(super) struct MergeLook {
    pub(super) at_ms: u64,
    pub(super) projects: BTreeSet<String>,
}

/// A chat Flow filed that the user put somewhere else.
pub(super) struct Correction {
    pub(super) title: String,
    /// The lane Flow chose.
    pub(super) from: String,
    /// Where it is now; `None` for in no lane.
    pub(super) to: Option<String>,
}

impl FlowMemory {
    /// Whether a chat may be asked about: never one Flow filed before (it learns from where the
    /// user moved it, it doesn't move it again), nor one the user took out, nor the same title
    /// twice.
    pub(super) fn may_look(&self, chat: &str, title: &str) -> bool {
        !self.filed.contains_key(chat)
            && !self.taken_out.contains_key(chat)
            && self
                .looked
                .get(chat)
                .is_none_or(|looked| looked.title != title && looked.times < FLOW_LOOKS)
    }

    /// Whether anything about `chat` under `title` is still open, for a caller that only wants to
    /// know whether to look at all.
    pub fn is_settled(&self, chat: &str, title: &str) -> bool {
        !self.may_look(chat, title)
    }

    /// Remembers what a question came to.
    pub fn looked_at(&mut self, filings: &[FlowFiling], at_ms: u64) {
        for filing in filings {
            let times = self.looked.get(&filing.chat).map_or(0, |known| known.times);
            self.looked.insert(
                filing.chat.clone(),
                Looked {
                    title: filing.title.clone(),
                    times: times + 1,
                    at_ms,
                },
            );
        }
        trim(&mut self.looked, |looked| looked.at_ms);
    }

    /// Remembers the chats that really went to a lane.
    pub fn filed(&mut self, filing: &FlowFiling, at_ms: u64) {
        let Some(lane) = &filing.lane else {
            return;
        };
        self.looked.remove(&filing.chat);
        self.filed.insert(
            filing.chat.clone(),
            Filed {
                lane: lane.clone(),
                title: filing.title.clone(),
                at_ms,
            },
        );
        trim(&mut self.filed, |filed| filed.at_ms);
    }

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

    /// The last filings the user corrected.
    pub(super) fn corrections(&self, document: &FlowDocument) -> Vec<Correction> {
        let mut corrected: Vec<(u64, Correction)> = self
            .filed
            .iter()
            .filter_map(|(chat, filed)| {
                let from = document.resolve(&filed.lane).to_string();
                let to = document
                    .text(CHAT, chat)
                    .filter(|lane| document.can_exist(lane))
                    .map(|lane| document.resolve(lane).to_string());
                (to.as_ref() != Some(&from)).then(|| {
                    let title = filed.title.clone();
                    (filed.at_ms, Correction { title, from, to })
                })
            })
            .collect();
        corrected.sort_by_key(|(at_ms, _)| std::cmp::Reverse(*at_ms));
        corrected.truncate(MOST_CORRECTIONS);
        corrected
            .into_iter()
            .map(|(_, correction)| correction)
            .collect()
    }
}

impl FlowDocument {
    /// Every chat a listed edit moved, on any computer and by anyone.
    pub(super) fn chats_moved(&self) -> HashSet<String> {
        let mut moved = HashSet::new();
        for (_, edits) in self.of_kind(EDITS) {
            for edit in edits.as_array().into_iter().flatten() {
                let changes = edit.get("changes").and_then(|changes| changes.as_array());
                for change in changes.into_iter().flatten() {
                    let key = change.get("key").and_then(|key| key.as_str());
                    let chat = key.and_then(|key| key.strip_prefix(CHAT)?.strip_prefix('/'));
                    moved.extend(chat.map(str::to_string));
                }
            }
        }
        moved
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
