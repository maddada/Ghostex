//! The Storage page's switches, read from the shared settings file with the catalog's defaults
//! (the rows and defaults live in packages/settings-catalog).

use serde_json::Value;

use crate::server::AppState;

/// Auto clean worktrees: merged ones, and unmerged ones idle past [`WORKTREE_IDLE_DAYS`] with their
/// unsaved work kept first. The coordinator's merged-threads pass reads the same key.
pub(super) const AUTO_CLEAN_WORKTREES: &str = "cleanUpMergedThreads";
pub(super) const WORKTREE_IDLE_DAYS: &str = "storageWorktreeIdleDays";
pub(super) const CLEAR_BUILD_OUTPUT: &str = "storageClearBuildOutput";
pub(super) const BUILD_OUTPUT_IDLE_DAYS: &str = "storageBuildOutputIdleDays";
pub(super) const REMOVE_TEST_COPIES: &str = "storageRemoveTestCopies";
pub(super) const CLEAR_AGENT_TEMP: &str = "storageClearAgentTemp";
pub(super) const LOW_SPACE_WARNING: &str = "storageLowSpaceWarning";

/// The default a key has when neither the settings file nor the catalog names one (a catalog that
/// predates the Storage rows).
fn fallback(key: &str) -> Value {
    match key {
        WORKTREE_IDLE_DAYS => Value::from(30),
        BUILD_OUTPUT_IDLE_DAYS => Value::from(14),
        LOW_SPACE_WARNING => Value::Bool(true),
        _ => Value::Bool(false),
    }
}

fn catalog_default(key: &str) -> Value {
    use ghostex_settings_catalog::J;
    match ghostex_settings_catalog::default_value(key) {
        Some(J::Bool(value)) => Value::Bool(*value),
        Some(J::Num(value)) => serde_json::Number::from_f64(*value)
            .map(Value::Number)
            .unwrap_or_else(|| fallback(key)),
        _ => fallback(key),
    }
}

fn read(state: &AppState, key: &str) -> Value {
    crate::shared_settings_file::read_shared_settings(&state.paths)
        .and_then(|settings| settings.get(key).cloned())
        .filter(|value| !value.is_null())
        .unwrap_or_else(|| catalog_default(key))
}

pub(super) fn switch(state: &AppState, key: &str) -> bool {
    read(state, key)
        .as_bool()
        .unwrap_or_else(|| fallback(key).as_bool().unwrap_or(false))
}

/// A day count, at least one day.
pub(super) fn days(state: &AppState, key: &str) -> u64 {
    let value = read(state, key);
    value
        .as_f64()
        .or_else(|| value.as_str().and_then(|text| text.trim().parse().ok()))
        .filter(|days| days.is_finite() && *days >= 1.0)
        .map(|days| days.round() as u64)
        .unwrap_or_else(|| fallback(key).as_u64().unwrap_or(30))
}
