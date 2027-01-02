//! What Autopilot's supervisor last made of each session: what it waits on, when to look again and
//! what the look came to. One short record per session, replaced by the next look; the full
//! history is the decision log (log.rs). Also what the small checks cost, by day.
//!
//! SEE-ALSO: server/src/server/autopilot_small_check.rs (writes it), server/src/server/autopilot_checkup.rs (reads when to look again).

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

use serde::{Deserialize, Serialize};

use crate::paths::GxserverPaths;

const FILE: &str = "autopilot-watch.json";
const KEEP_MS: i64 = 30 * 24 * 60 * 60 * 1000;
const KEEP_DAYS: usize = 30;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Watched {
    pub at_ms: i64,
    /// What it is doing or waiting for, in a line.
    pub note: String,
    /// What the look came to, as the log says it.
    pub did: String,
    /// When to look again even if nothing changes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub look_again_ms: Option<i64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DayCost {
    pub checks: u64,
    /// Every token the checks used, cached ones included, where the agent said how many.
    pub tokens: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Watch {
    /// By `<projectId>:<sessionId>`.
    pub sessions: BTreeMap<String, Watched>,
    /// By local day, `2027-01-01`.
    pub days: BTreeMap<String, DayCost>,
}

impl Watch {
    pub fn session(&self, project_id: &str, session_id: &str) -> Option<&Watched> {
        self.sessions
            .get(&super::config::session_key(project_id, session_id))
    }
}

fn lock() -> &'static Mutex<()> {
    static LOCK: Mutex<()> = Mutex::new(());
    &LOCK
}

pub fn read_watch(paths: &GxserverPaths) -> Watch {
    std::fs::read_to_string(paths.app_state_dir.join(FILE))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn update(paths: &GxserverPaths, change: impl FnOnce(&mut Watch)) {
    let _guard = lock().lock().unwrap_or_else(PoisonError::into_inner);
    let mut watch = read_watch(paths);
    change(&mut watch);
    let cutoff = chrono::Utc::now().timestamp_millis() - KEEP_MS;
    watch.sessions.retain(|_, seen| seen.at_ms >= cutoff);
    while watch.days.len() > KEEP_DAYS {
        watch.days.pop_first();
    }
    let path = paths.app_state_dir.join(FILE);
    let temp = path.with_extension("json.tmp");
    let _ = std::fs::create_dir_all(&paths.app_state_dir);
    if serde_json::to_string(&watch).is_ok_and(|text| std::fs::write(&temp, text).is_ok()) {
        let _ = std::fs::rename(&temp, &path);
    }
}

pub fn note_look(paths: &GxserverPaths, project_id: &str, session_id: &str, seen: Watched) {
    let key = super::config::session_key(project_id, session_id);
    update(paths, |watch| {
        watch.sessions.insert(key, seen);
    });
}

pub fn note_check_cost(paths: &GxserverPaths, tokens: u64) {
    let day = chrono::Local::now().format("%Y-%m-%d").to_string();
    update(paths, |watch| {
        let cost = watch.days.entry(day).or_default();
        cost.checks += 1;
        cost.tokens += tokens;
    });
}
