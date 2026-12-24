//! Which computer works out the merge suggestions.
//!
//! CDXC:Islands 2026-12-23 WHY:
//! Every computer has all the lanes, so each could ask the model, and the user would pay for the same question once per computer. Settings > Sync's main computer does it when it has Flow on, but there often is no main computer, or it is a server where Flow (macOS only) can't run. So the one that does it says so in the document, for a few days at a time; the main computer comes first, and another takes over once that note has run out.

use serde::{Deserialize, Serialize};
use serde_json::json;

use super::super::document::FlowDocument;
use super::super::keys::{key, SUGGESTER};

const DAY_MS: u64 = 24 * 60 * 60 * 1000;
/// How long a computer that said it does it counts, without hearing from it again.
const HOLDS_MS: u64 = 3 * DAY_MS;
/// How long a main computer that never said so is waited for.
const MAIN_FIRST_MS: u64 = DAY_MS;
const ID: &str = "merges";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Note {
    server_id: String,
    at_ms: u64,
}

/// Who asks whether it is its turn.
#[derive(Clone, Copy, Debug)]
pub struct FlowSuggester<'a> {
    pub server_id: &'a str,
    /// The main computer picked in Settings > Sync.
    pub main: Option<&'a str>,
    /// When Flow started to organize on the asking computer.
    pub since_ms: u64,
}

impl FlowDocument {
    /// Whether `who` works out the merge suggestions now.
    pub fn flow_suggests_here(&self, who: FlowSuggester<'_>, now_ms: u64) -> bool {
        let note: Note = self
            .get(SUGGESTER, ID)
            .and_then(|note| serde_json::from_value(note.clone()).ok())
            .unwrap_or_default();
        let holds = !note.server_id.is_empty() && now_ms < note.at_ms.saturating_add(HOLDS_MS);
        match who.main {
            Some(main) if main == who.server_id => true,
            _ if holds => note.server_id == who.server_id,
            Some(_) => now_ms >= who.since_ms.max(note.at_ms).saturating_add(MAIN_FIRST_MS),
            None => true,
        }
    }

    /// Says that `server_id` does it, once a day at most. Returns whether that changed anything.
    pub fn note_flow_suggester(&mut self, server_id: &str, now_ms: u64) -> bool {
        let known: Option<Note> = self
            .get(SUGGESTER, ID)
            .and_then(|note| serde_json::from_value(note.clone()).ok());
        let fresh = known.is_some_and(|note| {
            note.server_id == server_id && now_ms < note.at_ms.saturating_add(DAY_MS)
        });
        if !fresh {
            let note = Note {
                server_id: server_id.to_string(),
                at_ms: now_ms,
            };
            self.set(&key(SUGGESTER, ID), Some(json!(note)));
        }
        !fresh
    }
}
