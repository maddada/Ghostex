//! Who changed the lanes, when, and taking it back.
//!
//! Each computer lists the edits made on it under its own key (`edits/<serverId>`), so the lists of
//! two computers never overwrite each other and every computer can undo any of them. An undo is an
//! edit too: it says which one it undoes, and undoing the undo brings the change back.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::document::{FlowDocument, FlowSpaceRef};
use super::edits::{FlowEdit, FlowNames};
use super::keys::{key, CHAT, EDITS};
use super::plan::Plan;

/// Edits kept per computer, newest first. They travel with every sync that has news.
const MAX_EDITS: usize = 20;
/// The same for what Flow does by itself, one per chat it files.
const MAX_OWN_EDITS: usize = 40;
/// How the key of that list starts, before the computer's.
const OWN_EDITS: &str = "flow:";
const MAX_EDITS_BYTES: usize = 64 * 1024;
const MAX_TEXT_CHARS: usize = 300;

/// Who made an edit.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FlowEditor {
    /// The agent's chat, when an agent's session made it; empty for the user.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chat: Option<String>,
    /// That chat's title when it made the edit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The computer it was made on.
    pub computer: String,
    /// Flow made it: by itself, or in its own chat when `chat` is that.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub flow: bool,
}

impl FlowEditor {
    pub fn is_agent(&self) -> bool {
        self.chat.is_some()
    }

    /// Flow did it by itself, with nobody asking.
    pub fn is_flow_alone(&self) -> bool {
        self.flow && self.chat.is_none()
    }
}

/// One key an edit changed: what it wrote and what was there, `None` for nothing.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FlowChange {
    pub key: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<Value>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FlowEditRecord {
    pub id: String,
    pub at_ms: u64,
    pub by: FlowEditor,
    /// What changed, in one sentence without its full stop.
    pub text: String,
    pub changes: Vec<FlowChange>,
    /// The edit this one took back.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub undoes: Option<String>,
}

/// What a request came to. `record` is empty when everything already was as asked.
#[derive(Clone, Debug, PartialEq)]
pub struct FlowApplied {
    pub document: FlowDocument,
    pub record: Option<FlowEditRecord>,
    pub text: String,
}

/// Where and when an edit is made, and a random token for the ids it needs.
#[derive(Clone, Debug, Default)]
pub struct FlowEditContext<'a> {
    pub server_id: &'a str,
    pub by: FlowEditor,
    pub at_ms: u64,
    pub token: &'a str,
    /// The Spaces of that computer.
    pub spaces: &'a [FlowSpaceRef],
}

impl FlowDocument {
    /// Makes `edits` as one change, or says why it can't be made (a sentence for the user).
    pub fn apply(
        &self,
        edits: &[FlowEdit],
        names: &FlowNames,
        context: &FlowEditContext<'_>,
    ) -> Result<FlowApplied, String> {
        if edits.is_empty() {
            return Err("There is nothing to change.".to_string());
        }
        let mut plan = Plan::new(self, names, context.spaces, context.token);
        for edit in edits {
            plan.apply(edit)?;
        }
        let changes: Vec<FlowChange> = plan
            .touched
            .iter()
            .filter_map(|key| {
                let (from, to) = (self.values().get(key), plan.document.values().get(key));
                (from != to).then(|| FlowChange {
                    key: key.clone(),
                    to: to.cloned(),
                    from: from.cloned(),
                })
            })
            .collect();
        let text = match changes.is_empty() {
            true => "Nothing changed, it was like that already".to_string(),
            false => plan.said.join(". "),
        };
        Ok(plan.document.record(changes, text, None, context))
    }

    /// Takes back the edit `id`, or the last one still standing. Parts changed again since stay as
    /// they are now.
    pub fn undo(
        &self,
        id: Option<&str>,
        context: &FlowEditContext<'_>,
    ) -> Result<FlowApplied, String> {
        let history = self.history();
        let edit = match id {
            Some(id) => history
                .iter()
                .find(|(edit, _)| edit.id == id)
                .ok_or("That change is not in the list any more.")
                .and_then(|(edit, undone)| match undone {
                    true => Err("That change was undone already."),
                    false => Ok(edit),
                }),
            None => history
                .iter()
                .find(|(edit, undone)| !undone && edit.undoes.is_none())
                .map(|(edit, _)| edit)
                .ok_or("There is no change to undo."),
        }?;
        let mut document = self.clone();
        let mut changes = Vec::new();
        for change in &edit.changes {
            if document.values().get(&change.key) != change.to.as_ref() {
                continue;
            }
            document.set(&change.key, change.from.clone());
            changes.push(FlowChange {
                key: change.key.clone(),
                to: change.from.clone(),
                from: change.to.clone(),
            });
        }
        if changes.is_empty() {
            return Err(format!(
                "Everything in \"{}\" was changed again since, so there is nothing left to undo.",
                edit.text
            ));
        }
        let kept = edit.changes.len() - changes.len();
        let text = match (&edit.undoes, kept) {
            (Some(_), 0) => edit.text.replacen("Undid: ", "Did again: ", 1),
            (None, 0) => format!("Undid: {}", edit.text),
            (_, kept) => format!(
                "Undid: {} ({kept} of {} parts were changed again since and stay)",
                edit.text,
                edit.changes.len()
            ),
        };
        let undoes = Some(edit.id.clone());
        Ok(document.record(changes, text, undoes, context))
    }

    /// Every computer's listed edits, newest first, and whether each was undone since.
    pub fn history(&self) -> Vec<(FlowEditRecord, bool)> {
        let mut edits: Vec<FlowEditRecord> = self
            .of_kind(EDITS)
            .flat_map(|(_, list)| records(list))
            .collect();
        edits.sort_by(|left, right| (right.at_ms, &right.id).cmp(&(left.at_ms, &left.id)));
        // Newest first, so an undo that was itself undone no longer counts.
        let mut undone: Vec<String> = Vec::new();
        edits
            .into_iter()
            .map(|edit| {
                let gone = undone.contains(&edit.id);
                if let Some(undoes) = edit.undoes.as_ref().filter(|_| !gone) {
                    undone.push(undoes.clone());
                }
                (edit, gone)
            })
            .collect()
    }

    /// The edit that put each chat where the document has it, by the chat's ref. A chat put there
    /// longer ago than the lists go back is not in it.
    ///
    /// Undoing a move puts the chat back where someone else had put it, so that edit is the one: what
    /// is asked here is whose place it is, and an undo picks none.
    pub fn chats_put_by(&self) -> HashMap<String, FlowEditRecord> {
        // An edit older than what a full list still has may have been followed by one that list no
        // longer has, so nothing says whose place it is: Flow would take the user's for its own.
        let known_since = self
            .of_kind(EDITS)
            .map(|(list, edits)| (list, records(edits)))
            .filter(|(list, edits)| edits.len() >= most_edits(list))
            .filter_map(|(_, edits)| edits.iter().map(|edit| edit.at_ms).min())
            .max()
            .unwrap_or(0);
        let history = self.history().into_iter().map(|(edit, _)| edit);
        let history: Vec<FlowEditRecord> =
            history.filter(|edit| edit.at_ms >= known_since).collect();
        self.of_kind(CHAT)
            .filter_map(|(chat, place)| {
                let edit = put_by(&history, &key(CHAT, chat), place)?;
                Some((chat.to_string(), edit.clone()))
            })
            .collect()
    }

    fn record(
        mut self,
        changes: Vec<FlowChange>,
        text: String,
        undoes: Option<String>,
        context: &FlowEditContext<'_>,
    ) -> FlowApplied {
        let text: String = text.chars().take(MAX_TEXT_CHARS).collect();
        if changes.is_empty() {
            return FlowApplied {
                document: self,
                record: None,
                text,
            };
        }
        // Newest on any computer, so undo takes this one back first even on a slow clock.
        let newest = self.history().first().map_or(0, |(edit, _)| edit.at_ms);
        let record = FlowEditRecord {
            id: context.token.chars().take(8).collect(),
            at_ms: context.at_ms.max(newest + 1),
            by: context.by.clone(),
            text: text.clone(),
            changes,
            undoes,
        };
        // Flow's own have a list of their own, so a busy day of filing never pushes out what the
        // user did.
        let listed_under = match context.by.is_flow_alone() {
            true => format!("{OWN_EDITS}{}", context.server_id),
            false => context.server_id.to_string(),
        };
        let mut list = vec![record.clone()];
        if let Some(kept) = self.get(EDITS, &listed_under) {
            list.extend(records(kept));
        }
        list.truncate(most_edits(&listed_under));
        while list.len() > 1 && json!(list).to_string().len() > MAX_EDITS_BYTES {
            list.pop();
        }
        self.set(&key(EDITS, &listed_under), Some(json!(list)));
        FlowApplied {
            document: self,
            record: Some(record),
            text,
        }
    }
}

/// How many edits a list keeps.
fn most_edits(list: &str) -> usize {
    match list.starts_with(OWN_EDITS) {
        true => MAX_OWN_EDITS,
        false => MAX_EDITS,
    }
}

/// The edit in `history` (newest first) that gave `key` the `value` it has.
fn put_by<'a>(
    history: &'a [FlowEditRecord],
    key: &str,
    value: &Value,
) -> Option<&'a FlowEditRecord> {
    let mut edits = history.iter();
    loop {
        let edit = edits.find(|edit| edit.changes.iter().any(|change| change.key == key))?;
        let mut changes = edit.changes.iter().filter(|change| change.key == key);
        // One that is no longer listed changed it since.
        if !changes.any(|change| change.to.as_ref() == Some(value)) {
            return None;
        }
        let Some(undone) = &edit.undoes else {
            return Some(edit);
        };
        // It is what it was before that one.
        edits.find(|edit| edit.id == *undone)?;
    }
}

fn records(list: &Value) -> Vec<FlowEditRecord> {
    list.as_array()
        .into_iter()
        .flatten()
        .filter_map(|edit| serde_json::from_value(edit.clone()).ok())
        .collect()
}
