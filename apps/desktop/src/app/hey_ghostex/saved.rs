//! What Hey Ghostex remembers on this computer, in `hey-ghostex.json` in the state folder: where the
//! tab sits, whether listening is paused, how the user's voice scored, and a message whose ten
//! seconds to undo were not over when Ghostex quit.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::app::helpers::ghostex_state_root;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct Saved {
    /// Paused by a click on the tab; it stays so until the next click.
    pub(super) paused: bool,
    /// The tab's middle, as a share of its screen's height.
    pub(super) tab_at: Option<f32>,
    /// The screen the tab is on, and whether it is on the left edge.
    pub(super) tab_screen: Option<String>,
    pub(super) tab_left: bool,
    /// How sure the listener has to be, measured by setup.
    pub(super) threshold: Option<f32>,
    /// How Hex writes the name when this user says it, where that isn't near "Hey Ghostex".
    pub(super) like: Vec<String>,
    /// The last thing said, for "bring back the last one".
    pub(super) last: Option<super::state::Last>,
    pub(super) waiting: Option<super::state::Outgoing>,
    /// What was said when the user had to pick another chat than the one Hey Ghostex had, the newest
    /// first.
    pub(super) learned: Vec<Learned>,
}

/// CDXC:HeyGhostex 2026-12-26 DECISION: User: "we need to make the detection of which agent to send to flawless please". A correction is the best sign there is of what the user means by such words, so the next pick is told of the last ones. They stay on this computer, and go to the user's own Quick tasks model with the request.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct Learned {
    pub(super) said: String,
    /// The chat's sidebar session id.
    pub(super) chat: String,
}

const MOST_LEARNED: usize = 12;
const LEARNED_CHARS: usize = 240;

fn path() -> PathBuf {
    ghostex_state_root().join("hey-ghostex.json")
}

impl Saved {
    pub(super) fn learn(&mut self, said: &str, chat: &str) {
        let said: String = said.chars().take(LEARNED_CHARS).collect();
        if said.trim().is_empty() {
            return;
        }
        self.learned.retain(|learned| learned.said != said);
        let chat = chat.to_string();
        self.learned.insert(0, Learned { said, chat });
        self.learned.truncate(MOST_LEARNED);
        self.save();
    }

    pub(super) fn load() -> Self {
        std::fs::read(path())
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    pub(super) fn save(&self) {
        let path = path();
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let Ok(bytes) = serde_json::to_vec_pretty(self) else {
            return;
        };
        let temporary = path.with_extension("json.tmp");
        if std::fs::write(&temporary, bytes).is_ok() {
            let _ = std::fs::rename(&temporary, &path);
        }
    }
}
