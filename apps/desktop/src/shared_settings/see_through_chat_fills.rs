//! The built-in themes' Your messages and Chat box fills became see-through on 2026-12-05. A theme
//! applied before then saved its old solid fills into `themeRoles`; this moves those exact values
//! to the new ones once, so the theme the user has applied gets the new look too.

use std::fs;

use super::*;
use serde_json::Value;

/// Moves the old solid built-in fills in an existing settings file to the see-through ones, once
/// (`migrate_see_through_chat_fills` in packages/settings-catalog/src/theme_roles.rs has the why).
/// A file that cannot be read or saved writes no marker, so the next start tries again.
pub fn migrate_see_through_chat_fills_once() {
    let paths = ghostex_storage_paths();
    let marker = paths.see_through_chat_fills_marker_file();
    if marker.exists() {
        return;
    }
    let settings_file = shared_sidebar_settings_path();
    let outcome = match ghostex_paths::settings_file::read(&settings_file) {
        Ok(read) => match read.object.map(|mut object| {
            let moved =
                ghostex_settings_catalog::theme_roles::migrate_see_through_chat_fills(&mut object);
            (object, moved)
        }) {
            Some((object, true)) => {
                let saved = serde_json::to_vec_pretty(&Value::Object(object))
                    .map_err(std::io::Error::other)
                    .and_then(|bytes| ghostex_paths::settings_file::save(&settings_file, &bytes));
                match saved {
                    Ok(problems) => {
                        for problem in problems {
                            log::error!("Settings file: {problem}");
                        }
                        "old solid chat fills moved to see-through ones"
                    }
                    Err(error) => {
                        eprintln!("Ghostex could not save the see-through chat fills: {error}");
                        return;
                    }
                }
            }
            Some((_, false)) => "settings do not hold the old solid chat fills",
            None => "no settings file, new see-through chat fills",
        },
        Err(error) => {
            eprintln!(
                "Ghostex could not read its settings to move the chat fills to see-through: {error}"
            );
            return;
        }
    };
    if let Some(parent) = marker.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::write(&marker, format!("{outcome}\n"));
}
