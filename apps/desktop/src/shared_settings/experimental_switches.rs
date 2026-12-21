//! Enable Experimental Features (`showBetaFeatures`) is gone; this saves its replacement once.

use super::*;
use serde_json::Value;

/// Replaces Enable Experimental Features in the settings file with the switches it opened, each in
/// the state it had (`migrate_experimental_features_switch` in the settings catalog), and saves
/// the file. A file without the old key is left alone, so this runs once per settings file.
///
/// CDXC:Extensions 2026-11-09 DECISION: User (Q2043): "remove the 'Experimental features' toggle
/// itself and move toggling each of those individually here instead". Saved before anything reads
/// the settings file, so the app never writes the old key back and every later choice is the
/// person's own. Every snapshot also applies it on read (snapshot.rs), so nothing sees the old key
/// if this save fails; the next start tries again. gxserver applies it to its own reads.
pub fn migrate_experimental_features_switch_once() {
    let settings_file = shared_sidebar_settings_path();
    let mut object = match ghostex_paths::settings_file::read(&settings_file) {
        Ok(read) => match read.object {
            Some(object) => object,
            None => return,
        },
        Err(error) => {
            eprintln!(
                "Ghostex could not read its settings to replace Enable Experimental Features: {error}"
            );
            return;
        }
    };
    let experimental = ghostex_settings_catalog::migrate_experimental_features_switch(&mut object);
    // Agent work and Tool call cards are retired the same way (CDXC:SessionChat 2026-11-13 in the
    // settings catalog `migrate_retired_chat_looks`).
    let retired = ghostex_settings_catalog::migrate_retired_chat_looks(&mut object);
    // Marked handovers becomes Off, Coordinators only or Every session (CDXC:MarkedHandovers
    // 2026-11-13 in the settings catalog `migrate_marked_handovers`).
    let marked = ghostex_settings_catalog::migrate_marked_handovers(&mut object);
    // Whoever is on a removed named preset moves to Default (CDXC:Theming 2026-11-28 in the
    // settings catalog `migrate_removed_theme_presets`).
    let presets = ghostex_settings_catalog::migrate_removed_theme_presets(&mut object);
    // The permission level is named from Agent approvals once (CDXC:Permissions 2026-12-06 in
    // the settings catalog `permission_level`).
    let level = ghostex_settings_catalog::permission_level::migrate_permission_level(&mut object);
    // Faster rendering is gone and switched off for whoever had it on (CDXC:Settings 2026-12-11
    // in the settings catalog `drop_retired_faster_rendering`).
    let faster_rendering = ghostex_settings_catalog::drop_retired_faster_rendering(&mut object);
    if !experimental && !retired && !marked && !presets && !level && !faster_rendering {
        return;
    }
    let saved = serde_json::to_vec_pretty(&Value::Object(object))
        .map_err(std::io::Error::other)
        .and_then(|bytes| ghostex_paths::settings_file::save(&settings_file, &bytes));
    match saved {
        Ok(problems) => {
            for problem in problems {
                log::error!("Settings file: {problem}");
            }
        }
        Err(error) => {
            eprintln!("Ghostex could not save the experimental switches: {error}");
        }
    }
}
