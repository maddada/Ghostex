//! The saved Experience level (`experienceLevel`) arrived with Power User Flags on 2026-11-27, when
//! a start-up step saved Advanced for everyone whose Experience matched it, which included everyone
//! who had never touched it. This puts those people back on Regular, once.

use std::fs;

use super::*;
use serde_json::Value;

/// What the 2026-11-27 step wrote in its marker file when it saved Advanced.
const ADVANCED_SAVED_OUTCOME: &str = "existing settings on Advanced, level saved";

/// Saves `experienceLevel` = `regular` in the settings file of someone the 2026-11-27 step set to
/// Advanced, when the level is still Advanced and no Experience area setting was changed since,
/// once and with no UI.
///
/// CDXC:Settings 2026-12-05 WHY:
/// Same shape as `keep_old_heavy_views_once` (heavy_views_default.rs): the marker file records
/// that this has run so it never runs twice, and it runs before anything reads the settings file.
/// Only a computer whose old marker says the old step saved Advanced is looked at, so a level the
/// person saved themselves before that step, or on a computer where it saved nothing, stays. The
/// user's decision is on `restore_untouched_level` in
/// packages/settings-catalog/src/power_user_flags.rs.
pub fn restore_untouched_level_once() {
    let paths = ghostex_storage_paths();
    let marker = paths.experience_level_restore_marker_file();
    if marker.exists() {
        return;
    }
    let old_step_saved_advanced = fs::read_to_string(paths.experience_level_marker_file())
        .is_ok_and(|outcome| outcome.trim() == ADVANCED_SAVED_OUTCOME);
    let settings_file = shared_sidebar_settings_path();
    let outcome = if !old_step_saved_advanced {
        "the 2026-11-27 step did not save Advanced here, level left alone"
    } else {
        match ghostex_paths::settings_file::read(&settings_file) {
            Ok(read) => match read.object {
                Some(mut object) => {
                    if ghostex_settings_catalog::power_user_flags::restore_untouched_level(
                        &mut object,
                    ) {
                        let saved = serde_json::to_vec_pretty(&Value::Object(object))
                            .map_err(std::io::Error::other)
                            .and_then(|bytes| {
                                ghostex_paths::settings_file::save(&settings_file, &bytes)
                            });
                        match saved {
                            Ok(problems) => {
                                for problem in problems {
                                    log::error!("Settings file: {problem}");
                                }
                                "untouched settings on Advanced, level back to Regular"
                            }
                            Err(error) => {
                                eprintln!(
                                    "Ghostex could not save the Regular Experience level: {error}"
                                );
                                return;
                            }
                        }
                    } else {
                        "level changed or Experience settings touched since, level left alone"
                    }
                }
                None => "no settings file, level left alone",
            },
            Err(error) => {
                eprintln!(
                    "Ghostex could not read its settings to check the Experience level: {error}"
                );
                return;
            }
        }
    };
    if let Some(parent) = marker.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Err(error) = fs::write(&marker, format!("{outcome}\n")) {
        log::error!(
            "Ghostex could not record that the Experience level step ran ({}): {error}",
            marker.display()
        );
    }
}
