//! Single-check startup gate for one-time settings migrations (`settingsSchemaVersion`).
//!
//! Instead of running 20+ sequential marker-file `stat()` probes and a redundant full settings
//! file read on every launch, steady-state launches verify `settingsSchemaVersion` during the
//! single initial settings read and skip all completed migrations at once.
//!
//! Whenever a new one-time startup migration is added to the migration block in `main.rs`, bump
//! [`CURRENT_SETTINGS_SCHEMA_VERSION`] so existing installs run the full migration pass once and
//! advance their stored version.

use std::fs;

use super::*;
use serde_json::Value;

/// Settings JSON key recording the latest startup migration schema applied on this machine.
/// Left out of Settings Sync (`settings_keys.rs`) so each computer migrates its own local state.
pub const SETTINGS_SCHEMA_VERSION_KEY: &str = "settingsSchemaVersion";

/// Current startup settings migration schema version. Bump this whenever a new one-time startup
/// migration is added in `main.rs`.
pub const CURRENT_SETTINGS_SCHEMA_VERSION: u64 = 11;

/// Runs `run_migrations` only when the settings file is absent or its `settingsSchemaVersion` is
/// older than [`CURRENT_SETTINGS_SCHEMA_VERSION`].
///
/// Safety guarantees:
/// - Steady-state launch (schema version already current): primes `SharedSidebarSettingsService`
///   from the single settings read and skips every marker probe and migration pass.
/// - First launch after update: runs all migrations in exact order, then stamps
///   `settingsSchemaVersion` only when every marker-backed migration succeeded and the settings
///   file exists and parses cleanly (so any transient I/O error retries on the next launch).
/// - Brand-new install (no settings file yet): runs all migrations without creating a settings
///   file prematurely; the first launch after setup creates the file stamps the schema version.
pub fn run_startup_migrations_if_needed(run_migrations: impl FnOnce()) {
    if startup_settings_schema_version_is_current(CURRENT_SETTINGS_SCHEMA_VERSION) {
        return;
    }

    run_migrations();

    if !all_startup_migration_markers_present() {
        return;
    }

    let settings_file = shared_sidebar_settings_path();
    let Ok(read) = ghostex_paths::settings_file::read(&settings_file) else {
        return;
    };
    let Some(mut object) = read.object else {
        // Brand-new install with no settings file yet: do not create one solely for the schema
        // version, or fresh-install detection and legacy macOS import could misclassify it.
        return;
    };
    if object
        .get(SETTINGS_SCHEMA_VERSION_KEY)
        .and_then(Value::as_u64)
        .is_some_and(|version| version >= CURRENT_SETTINGS_SCHEMA_VERSION)
    {
        return;
    }
    object.insert(
        SETTINGS_SCHEMA_VERSION_KEY.to_string(),
        Value::from(CURRENT_SETTINGS_SCHEMA_VERSION),
    );
    let saved = serde_json::to_vec_pretty(&Value::Object(object))
        .map_err(std::io::Error::other)
        .and_then(|bytes| ghostex_paths::settings_file::save(&settings_file, &bytes));
    match saved {
        Ok(problems) => {
            for problem in problems {
                log::error!("Settings file: {problem}");
            }
            // Drop any cached snapshot a migration (such as dictate_hotkey) may have populated so
            // the first post-migration read observes the stamped file.
            invalidate_shared_sidebar_settings_cache();
        }
        Err(error) => {
            eprintln!("Ghostex could not record the startup settings schema version: {error}");
        }
    }
}

/// Returns true only when every marker-backed startup migration has recorded completion on disk.
/// If any migration hit a transient read/write failure and skipped writing its marker, this
/// returns false so `settingsSchemaVersion` is not stamped and the next launch retries cleanly.
fn all_startup_migration_markers_present() -> bool {
    let paths = ghostex_storage_paths();
    let static_markers = [
        paths.terminal_ghostty_config_migration_marker_file(),
        paths.native_mode_intro_marker_file(),
        paths.flow_hello_marker_file(),
        paths.sidebar_rail_bell_marker_file(),
        paths.sidebar_rail_views_marker_file(),
        paths.sidebar_rail_settings_marker_file(),
        paths.sidebar_rail_usage_marker_file(),
        paths.sidebar_rail_autopilot_marker_file(),
        paths.sidebar_rail_gbots_marker_file(),
        paths.sidebar_rail_devices_marker_file(),
        paths.sidebar_rail_remote_screen_marker_file(),
        paths.sidebar_rail_freefall_marker_file(),
        super::sidebar_rail_bell::sidebar_rail_storage_marker_file(),
        super::sidebar_rail_bell::sidebar_rail_docs_and_usage_marker_file(),
        super::sidebar_rail_bell::sidebar_rail_hey_ghostex_marker_file(),
        super::sidebar_rail_bell::sidebar_rail_flow_marker_file(),
        super::sidebar_rail_bell::sidebar_rail_all_panes_marker_file(),
        super::working_line_default::one_working_line_marker_file(),
        super::connectors_when_used_default::connectors_when_used_default_marker_file(),
        paths.default_theme_accent_marker_file(),
        paths.see_through_chat_fills_marker_file(),
        paths.theme_setups_split_marker_file(),
        paths.light_palette_repair_marker_file(),
        paths.native_mode_fresh_default_marker_file(),
        paths.heavy_views_default_marker_file(),
        paths.agents_in_terminal_default_marker_file(),
        paths.cloud_boxes_default_marker_file(),
        paths.delayed_actions_default_marker_file(),
        paths.session_tags_default_marker_file(),
        paths.hub_secret_folders_marker_file(),
    ];
    if !static_markers
        .iter()
        .all(|marker| fs::metadata(marker).is_ok())
    {
        return false;
    }
    if !ghostex_settings_catalog::DARK_LOOK_STEPS
        .iter()
        .all(|(day, _)| fs::metadata(paths.dark_look_default_marker_file(day)).is_ok())
    {
        return false;
    }
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
    if fs::metadata(paths.state_dir.join("dictate-hotkey-moved")).is_err() {
        return false;
    }
    true
}
