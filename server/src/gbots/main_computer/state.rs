//! What the main computer's cards remember on this computer, in `<app data>/gbots/main-computer.json`:
//! a "Not now" on the pick or a move card, the move this computer runs as the main computer, and
//! the GBots leaving this computer (their routines paused until they land).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::paths::GxserverPaths;

static LOCK: Mutex<()> = Mutex::new(());

/// A GBot's place in a move.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BotProgress {
    pub(crate) bot_id: String,
    pub(crate) name: String,
    /// `waiting`, `finishing` (its chat is still replying), `moving`, `moved`, `failed`.
    pub(crate) state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) note: Option<String>,
}

/// A move the main computer runs: every GBot (or the chosen ones) from one computer to here.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MoveJob {
    pub(crate) from: String,
    pub(crate) from_name: String,
    /// The chosen GBots' ids; `None` moves all of them.
    #[serde(default)]
    pub(crate) bots: Option<Vec<String>>,
    pub(crate) started_at_ms: u64,
    /// When the other computer paused the GBots' routines and began waiting for their replies.
    #[serde(default)]
    pub(crate) began_at_ms: Option<u64>,
    /// `waiting` (the other computer is off), `moving`, `failed`.
    pub(crate) state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) message: Option<String>,
    #[serde(default)]
    pub(crate) progress: Vec<BotProgress>,
}

/// A GBot leaving this computer: the routines this computer paused for the move.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Leaving {
    pub(crate) paused_routines: Vec<String>,
    pub(crate) since_ms: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MainState {
    /// "Not now" on the Pick your main computer card.
    #[serde(default)]
    pub(crate) pick_later: bool,
    /// "Not now" on a move card: the computer the GBots live on, and the main computer then, so
    /// the card comes back when the main computer changes.
    #[serde(default)]
    pub(crate) move_later: BTreeMap<String, String>,
    #[serde(default)]
    pub(crate) job: Option<MoveJob>,
    /// The last finished move, shown once ("Your GBots moved to …") until the user closes it.
    #[serde(default)]
    pub(crate) done: Option<MoveJob>,
    #[serde(default)]
    pub(crate) leaving: BTreeMap<String, Leaving>,
    /// Computers a cancelled move could not reach: their GBots' routines are still paused, and
    /// they are told to run them again once they answer.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub(crate) still_paused: BTreeSet<String>,
}

fn file(paths: &GxserverPaths) -> std::path::PathBuf {
    super::super::folder::gbots_dir(paths).join("main-computer.json")
}

pub(crate) fn read(paths: &GxserverPaths) -> MainState {
    let _guard = LOCK.lock().unwrap_or_else(|poison| poison.into_inner());
    read_unlocked(paths)
}

fn read_unlocked(paths: &GxserverPaths) -> MainState {
    std::fs::read_to_string(file(paths))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

/// Changes the state under the lock and writes it back.
pub(crate) fn update<T>(paths: &GxserverPaths, change: impl FnOnce(&mut MainState) -> T) -> T {
    let _guard = LOCK.lock().unwrap_or_else(|poison| poison.into_inner());
    let mut state = read_unlocked(paths);
    let result = change(&mut state);
    if let Ok(text) = serde_json::to_string_pretty(&state) {
        let _ = super::super::folder::write_atomic(&file(paths), &text);
    }
    result
}

pub(crate) fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or_default()
}
