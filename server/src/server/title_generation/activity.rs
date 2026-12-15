//! Daily activity counter for the Background model: how many runs happened today and the most
//! recent error (if any), persisted under `background-model-activity.json` in gxserver's root
//! state directory so it survives restarts within the same day and resets automatically on a new
//! local date.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::paths::GxserverPaths;

const ACTIVITY_FILE: &str = "background-model-activity.json";
const MAX_ERROR_CHARS: usize = 200;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BackgroundModelActivity {
    pub(crate) date: String,
    pub(crate) runs_today: u64,
    pub(crate) errors_today: u64,
    #[serde(default)]
    pub(crate) last_job: Option<String>,
    #[serde(default)]
    pub(crate) last_agent: Option<String>,
    #[serde(default)]
    pub(crate) last_run_at: Option<String>,
    #[serde(default)]
    pub(crate) last_error: Option<String>,
    #[serde(default)]
    pub(crate) last_error_job: Option<String>,
    #[serde(default)]
    pub(crate) last_error_at: Option<String>,
}

static CACHE: LazyLock<Mutex<HashMap<PathBuf, BackgroundModelActivity>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn today_key() -> String {
    chrono::Local::now().format("%Y-%m-%d").to_string()
}

fn activity_path(paths: &GxserverPaths) -> PathBuf {
    paths.root_dir.join(ACTIVITY_FILE)
}

fn load_or_reset(path: &PathBuf) -> BackgroundModelActivity {
    let today = today_key();
    let loaded = std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str::<BackgroundModelActivity>(&text).ok());
    match loaded {
        Some(activity) if activity.date == today => activity,
        _ => BackgroundModelActivity {
            date: today,
            ..BackgroundModelActivity::default()
        },
    }
}

fn save_activity(path: &PathBuf, activity: &BackgroundModelActivity) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(text) = serde_json::to_string_pretty(activity) {
        let _ = std::fs::write(path, format!("{text}\n"));
    }
}

fn clamp_error(error: &str) -> String {
    let one_line = error
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if one_line.chars().count() > MAX_ERROR_CHARS {
        let cut: String = one_line.chars().take(MAX_ERROR_CHARS - 1).collect();
        format!("{}…", cut.trim_end())
    } else {
        one_line
    }
}

fn with_activity<R>(
    paths: &GxserverPaths,
    persist: bool,
    mutate: impl FnOnce(&mut BackgroundModelActivity) -> R,
) -> R {
    let path = activity_path(paths);
    let today = today_key();
    let mut cache = CACHE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let entry = cache
        .entry(path.clone())
        .or_insert_with(|| load_or_reset(&path));
    if entry.date != today {
        *entry = BackgroundModelActivity {
            date: today,
            ..BackgroundModelActivity::default()
        };
    }
    let result = mutate(entry);
    if persist {
        save_activity(&path, entry);
    }
    result
}

/// Records a completed Background model job (clears `last_error` so resolved errors don't linger).
pub(crate) fn record_background_model_success(paths: &GxserverPaths, job: &str, agent: &str) {
    let now = chrono::Utc::now().to_rfc3339();
    with_activity(paths, true, |activity| {
        activity.runs_today = activity.runs_today.saturating_add(1);
        activity.last_job = Some(job.to_string());
        activity.last_agent = Some(agent.to_string());
        activity.last_run_at = Some(now);
        activity.last_error = None;
        activity.last_error_job = None;
        activity.last_error_at = None;
    });
}

/// Records a failed Background model job.
pub(crate) fn record_background_model_error(
    paths: &GxserverPaths,
    job: &str,
    agent: &str,
    error: &str,
) {
    let now = chrono::Utc::now().to_rfc3339();
    let message = clamp_error(error);
    with_activity(paths, true, |activity| {
        activity.runs_today = activity.runs_today.saturating_add(1);
        activity.errors_today = activity.errors_today.saturating_add(1);
        activity.last_job = Some(job.to_string());
        activity.last_agent = Some(agent.to_string());
        activity.last_run_at = Some(now.clone());
        activity.last_error = Some(message);
        activity.last_error_job = Some(job.to_string());
        activity.last_error_at = Some(now);
    });
}

/// Clears the displayed last error after a manual Test succeeds.
pub(crate) fn clear_background_model_last_error(paths: &GxserverPaths) {
    with_activity(paths, true, |activity| {
        activity.last_error = None;
        activity.last_error_job = None;
        activity.last_error_at = None;
    });
}

/// Snapshot of today's activity as JSON for `/api/titleAgentMenu` (`status` / `label`).
pub(crate) fn read_background_model_activity(paths: &GxserverPaths) -> Value {
    with_activity(paths, false, |activity| {
        json!({
            "date": activity.date,
            "runsToday": activity.runs_today,
            "errorsToday": activity.errors_today,
            "lastJob": activity.last_job,
            "lastAgent": activity.last_agent,
            "lastRunAt": activity.last_run_at,
            "lastError": activity.last_error,
            "lastErrorJob": activity.last_error_job,
            "lastErrorAt": activity.last_error_at,
        })
    })
}
