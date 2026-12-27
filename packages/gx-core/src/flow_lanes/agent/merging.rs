//! Lanes that belong together: the list of suggestions the user ticks, and what they said. Flow never
//! merges by itself, and since 14.2.0 it suggests nothing new.
//!
//! CDXC:Islands 2026-12-23 WHY:
//! Suggestions and answers are facts of the document, so every computer shows the same list and a "no" given on one counts on all. A question is remembered by the lanes that were in it, for a yes as well: whoever undoes or splits a merge they accepted has said it was wrong, and is not asked again.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use serde_json::json;

use super::super::document::FlowDocument;
use super::super::edits::{FlowEdit, FlowNames};
use super::super::history::{FlowApplied, FlowEditContext};
use super::super::keys::{key, ASKED, SUGGESTED};
use super::super::list::{FlowLane, FlowList};

const DAY_MS: u64 = 24 * 60 * 60 * 1000;
/// Days a list stays away after each "Not now", the last one over and over.
const PUT_OFF_DAYS: [u64; 3] = [1, 3, 7];

/// A lane of a suggestion.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FlowSuggestedLane {
    pub id: String,
    pub name: String,
    /// Its chats, for the row that offers it.
    pub chats: usize,
}

/// Lanes Flow thinks belong together: one row of the list, with a tick.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FlowSuggestion {
    pub id: String,
    /// The lane the others go into, which keeps its name.
    pub into: FlowSuggestedLane,
    pub lanes: Vec<FlowSuggestedLane>,
    /// Why, in a few words.
    pub why: String,
    /// The user said "Not now": not to be asked about before this moment.
    pub not_before_ms: u64,
}

/// What is saved of one, and of an answer to it (`said`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Together {
    /// The one that keeps its name first.
    lanes: Vec<String>,
    why: String,
    at_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    said: Option<String>,
    /// How often the user said "Not now", and until when that holds.
    #[serde(skip_serializing_if = "is_zero")]
    put_off: u64,
    #[serde(skip_serializing_if = "is_zero")]
    not_before_ms: u64,
}

fn is_zero(number: &u64) -> bool {
    *number == 0
}

impl FlowSuggestion {
    /// What its lanes are called, for the sentence that says what was merged.
    pub fn names(&self) -> FlowNames {
        std::iter::once(&self.into)
            .chain(&self.lanes)
            .map(|lane| (lane.id.clone(), lane.name.clone()))
            .collect()
    }
}

impl FlowDocument {
    /// The merges that wait for the user's answer; empty when there is nothing to ask. What was
    /// merged, deleted or hidden meanwhile is not among them.
    pub fn flow_suggestions(&self, list: &FlowList) -> Vec<FlowSuggestion> {
        let mut open: Vec<(u64, FlowSuggestion)> = self
            .of_kind(SUGGESTED)
            .filter_map(|(id, value)| {
                let saved: Together = serde_json::from_value(value.clone()).ok()?;
                let lanes = self.standing(&saved.lanes, list);
                let [into, lanes @ ..] = lanes.as_slice() else {
                    return None;
                };
                if lanes.is_empty() || self.was_asked(&saved.lanes) {
                    return None;
                }
                let suggestion = FlowSuggestion {
                    id: id.to_string(),
                    into: suggested(into),
                    lanes: lanes.iter().map(|lane| suggested(lane)).collect(),
                    why: saved.why,
                    not_before_ms: saved.not_before_ms,
                };
                Some((saved.at_ms, suggestion))
            })
            .collect();
        open.sort_by(|left, right| (left.0, &left.1.id).cmp(&(right.0, &right.1.id)));
        // Two computers can have suggested one lane in two ways; ask about it once.
        let mut taken: BTreeSet<String> = BTreeSet::new();
        open.into_iter()
            .map(|(_, suggestion)| suggestion)
            .filter(|suggestion| {
                let ids = || {
                    std::iter::once(&suggestion.into)
                        .chain(&suggestion.lanes)
                        .map(|lane| lane.id.clone())
                };
                let free = ids().all(|id| !taken.contains(&id));
                if free {
                    taken.extend(ids());
                }
                free
            })
            .collect()
    }

    /// "Not now": the list closes and comes back another day. It is no answer.
    pub fn put_off_flow_suggestions(&mut self, ids: &[String], now_ms: u64) {
        for id in ids {
            let saved = self.get(SUGGESTED, id).cloned();
            let Some(mut together) =
                saved.and_then(|saved| serde_json::from_value::<Together>(saved).ok())
            else {
                continue;
            };
            let days = PUT_OFF_DAYS[(together.put_off as usize).min(PUT_OFF_DAYS.len() - 1)];
            together.put_off += 1;
            together.not_before_ms = now_ms + days * DAY_MS;
            self.set(&key(SUGGESTED, id), Some(json!(together)));
        }
    }

    /// The user's answer to the list: `yes` are merged as one change, `no` are never suggested
    /// again. Nothing is recorded in the history for a "no".
    pub fn answer_flow_suggestions(
        &self,
        yes: &[String],
        no: &[String],
        names: &FlowNames,
        context: &FlowEditContext<'_>,
    ) -> Result<FlowApplied, String> {
        let saved = |id: &String| -> Option<Together> {
            serde_json::from_value(self.get(SUGGESTED, id)?.clone()).ok()
        };
        let edits: Vec<FlowEdit> = yes
            .iter()
            .filter_map(saved)
            .flat_map(|together| {
                let mut lanes = together.lanes.into_iter();
                let into = lanes.next().unwrap_or_default();
                lanes
                    .filter(|lane| self.resolve(lane) != self.resolve(&into))
                    .map(|lane| FlowEdit::Merge {
                        lane,
                        into: into.clone(),
                    })
                    .collect::<Vec<_>>()
            })
            .collect();
        let mut applied = match edits.is_empty() {
            true => FlowApplied {
                document: self.clone(),
                record: None,
                text: "Nothing was merged".to_string(),
            },
            false => self.apply(&edits, names, context)?,
        };
        for (ids, said) in [(yes, "yes"), (no, "no")] {
            for id in ids {
                let Some(mut together) = saved(id) else {
                    continue;
                };
                together.at_ms = context.at_ms;
                together.said = Some(said.to_string());
                (together.put_off, together.not_before_ms) = (0, 0);
                let document = &mut applied.document;
                document.set(&key(ASKED, id), Some(json!(together)));
                document.set(&key(SUGGESTED, id), None);
            }
        }
        Ok(applied)
    }

    /// The lanes the saved ids mean now, each once and only the ones the list shows.
    fn standing<'a>(&self, lanes: &[String], list: &'a FlowList) -> Vec<&'a FlowLane> {
        let mut standing: Vec<&FlowLane> = Vec::new();
        for lane in lanes {
            let now = self.resolve(lane);
            if let Some(lane) = list.lane(now).filter(|lane| !lane.hidden) {
                if standing.iter().all(|known| known.id != lane.id) {
                    standing.push(lane);
                }
            }
        }
        standing
    }

    /// Whether the user was asked about two of these lanes together before, also when one of them
    /// has gone into another lane since.
    fn was_asked(&self, lanes: &[String]) -> bool {
        self.of_kind(ASKED).any(|(_, value)| {
            let asked: Together = serde_json::from_value(value.clone()).unwrap_or_default();
            let asked: BTreeSet<&str> = asked
                .lanes
                .iter()
                .flat_map(|lane| [lane.as_str(), self.resolve(lane)])
                .collect();
            lanes
                .iter()
                .filter(|lane| asked.contains(lane.as_str()))
                .count()
                > 1
        })
    }
}

fn suggested(lane: &FlowLane) -> FlowSuggestedLane {
    FlowSuggestedLane {
        id: lane.id.clone(),
        name: lane.name.clone(),
        chats: lane.chat_count(),
    }
}
