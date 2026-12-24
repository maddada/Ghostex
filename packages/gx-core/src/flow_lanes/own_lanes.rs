//! Lanes that are one chat's own: the chat is the lane, with its threads and what was put with it.
//!
//! CDXC:Islands 2026-12-24 DECISION:
//! User: "please allow me to split a coordinator that i had in the ghostex lane to be on another lane. like the idea is things should be fluid and i can drag sessions to other lanes. for example i would 100% drag ghostex flow session to be it's own lane since it's a bit far from what i'm doing with ghostex main coordinator". They picked (Q67) that the coordinator is the lane, one row and no heading above it. Such a lane is there while its chat is: closed, the lane is gone and what was put in it is back where it came from; opened again, it is back.
//!
//! It is saved as a lane made by hand with that chat picked as its coordinator, which is what an
//! older version draws, and two facts such a version keeps without reading them: `own/<lane>`, the
//! chat, and `beside/<lane>`, the lane it stands under. A lane that was never moved has no `beside`
//! and stands under the lane its chat came from, in the Space of that one.
//!
//! New lane makes one too: its coordinator's, first in the Space, until it knows which project it
//! is for ([`super::FlowList::open_project`]).

use serde::{Deserialize, Serialize};
use serde_json::json;

use super::document::FlowDocument;
use super::edits::{FlowEdit, FlowNames};
use super::keys::{BESIDE, CHAT, OWN, WORKS_ON};
use super::list::FlowNewChats;
use super::plan::Plan;

/// Where a chat's own lane stands. Named by the lane above it and not by a number of its own
/// (`place/`): lanes with a number come before all others, so placing one would have pinned every
/// lane above it, which otherwise follow Ghostex Classic's order.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct Beside {
    /// The lane above, never a chat's own; empty for the top of the Space.
    pub(crate) under: String,
    /// Its order among the lanes under the same one, lowest first.
    pub(crate) at: f64,
}

impl FlowDocument {
    /// The chat a lane is the own one of.
    pub fn chat_of_lane(&self, lane: &str) -> Option<&str> {
        self.text(OWN, lane)
    }

    /// The lane that is `chat`'s own, while the chat is in it.
    pub fn own_lane_of(&self, chat: &str) -> Option<&str> {
        let lane = self.text(CHAT, chat)?;
        (self.chat_of_lane(lane) == Some(chat)).then_some(lane)
    }

    /// Whether `chat` still leads the lane `lane` that it opened, and no project was put in it or
    /// opened from it yet. Also before this computer has heard of that lane.
    pub fn waits_for_project(&self, chat: &str, lane: &str) -> bool {
        let is_there = self.text(CHAT, chat).is_none_or(|now| now == lane);
        is_there && self.text(WORKS_ON, lane).is_none() && self.members_of(lane).1.is_empty()
    }

    /// Every chat's own lane, and the chat.
    pub fn own_lanes(&self) -> impl Iterator<Item = (&str, &str)> {
        self.of_kind(OWN)
            .filter_map(|(lane, chat)| Some((lane, chat.as_str()?)))
            .filter(|(lane, chat)| self.own_lane_of(chat) == Some(*lane))
    }

    pub(super) fn beside(&self, lane: &str) -> Option<Beside> {
        serde_json::from_value(self.get(BESIDE, lane)?.clone()).ok()
    }

    /// Above every lane, also those that stand on top now.
    pub(super) fn on_top(&self) -> Beside {
        let tops = self.of_kind(BESIDE).filter_map(|(lane, _)| {
            let beside = self.beside(lane)?;
            beside.under.is_empty().then_some(beside.at)
        });
        Beside {
            under: String::new(),
            at: tops.fold(1.0, f64::min) - 1.0,
        }
    }

    /// The document with the lanes that chats have just opened and nothing was sent in yet.
    pub(super) fn with_opened(&self, new_chats: &FlowNewChats) -> Option<Self> {
        let is_new = |chat: &str| self.own_lane_of(chat).is_none();
        let mut opening: Vec<FlowEdit> = new_chats
            .iter()
            .filter(|(chat, _)| is_new(chat))
            .filter_map(|(chat, new)| new.opening(chat))
            .collect();
        if opening.is_empty() {
            return None;
        }
        opening.sort_by(|left, right| left.lanes().cmp(&right.lanes()));
        let names = FlowNames::new();
        let mut plan = Plan::new(self, &names, &[], "");
        for edit in &opening {
            // One that can't be made is not shown.
            let _ = plan.apply(edit);
        }
        Some(plan.document)
    }

    pub(super) fn set_beside(&mut self, lane: &str, beside: Option<&Beside>) -> String {
        let key = super::keys::key(BESIDE, lane);
        self.set(&key, beside.map(|beside| json!(beside)));
        key
    }
}

/// Puts the chats' own lanes among the others of a Space: each under the lane it was dropped below,
/// or else under the one it came from (`home`), or else last.
pub(crate) fn place_own_lanes<T>(
    lanes: Vec<T>,
    mut own: Vec<(T, Option<Beside>, Option<String>)>,
    id: impl Fn(&T) -> &str,
    resolve: impl Fn(&str) -> String,
) -> Vec<T> {
    if own.is_empty() {
        return lanes;
    }
    let index_of = |lane: &str| lanes.iter().position(|known| id(known) == lane);
    // One past the lane it stands under; 0 is the top.
    let mut spots: Vec<(usize, f64, String, usize)> = own
        .iter()
        .enumerate()
        .map(|(index, (lane, beside, home))| {
            let dropped = beside.as_ref().and_then(|beside| {
                let under = match beside.under.is_empty() {
                    true => 0,
                    false => index_of(&resolve(&beside.under))? + 1,
                };
                Some((under, beside.at))
            });
            let (under, at) = dropped.unwrap_or_else(|| {
                let home = home.as_deref().and_then(index_of);
                (home.map_or(lanes.len(), |home| home + 1), 0.0)
            });
            (under, at, id(lane).to_string(), index)
        })
        .collect();
    spots.sort_by(|left, right| {
        (left.0.cmp(&right.0))
            .then_with(|| left.1.total_cmp(&right.1))
            .then_with(|| left.2.cmp(&right.2))
    });
    let mut waiting: Vec<Option<T>> = own.drain(..).map(|(lane, ..)| Some(lane)).collect();
    let mut spots = spots.into_iter().peekable();
    let mut out = Vec::with_capacity(lanes.len() + waiting.len());
    let mut take = |upto: usize, out: &mut Vec<T>| {
        while let Some((_, _, _, index)) = spots.next_if(|(under, ..)| *under <= upto) {
            out.extend(waiting[index].take());
        }
    };
    take(0, &mut out);
    for (index, lane) in lanes.into_iter().enumerate() {
        out.push(lane);
        take(index + 1, &mut out);
    }
    out
}
