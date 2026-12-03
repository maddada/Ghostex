//! Splits an existing settings file into the Dark and Light setups once (CDXC:Theming 2026-12-03
//! DECISION in packages/settings-catalog/src/setups.rs).

use std::fs;

use super::*;
use serde_json::Value;

/// Copies every look setting that was one value for both appearances into its Light setup twin,
/// and turns Same as dark into the light-mode values it stood for, in an existing settings file,
/// once (`ghostex_settings_catalog::setups::split_setups`).
///
/// CDXC:Theming 2026-12-03 WHY:
/// User (Q5959, "Nothing changes on screen"): whoever had Ghostex before the setups keeps the look they had in both modes. A twin never saved would show its default, not the value the user set for both, so the value is written once. The marker records that it ran, whatever it found, so a value the user later sets apart in one setup is never overwritten; a file that cannot be read or saved is left as it is and no marker is written, so the next start tries again. It runs after the keep-old-look steps (dark_look_default.rs), so the old defaults they write are split too.
pub fn split_setups_once() {
    let paths = ghostex_storage_paths();
    let marker = paths.theme_setups_split_marker_file();
    if marker.exists() {
        return;
    }
    let settings_file = shared_sidebar_settings_path();
    let outcome = match ghostex_paths::settings_file::read(&settings_file) {
        Ok(read) => match read.object {
            Some(mut object) => {
                if ghostex_settings_catalog::setups::split_setups(&mut object) {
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
                            "look settings split into the Dark and Light setups"
                        }
                        Err(error) => {
                            eprintln!("Ghostex could not save the Dark and Light setups: {error}");
                            return;
                        }
                    }
                } else {
                    "nothing to split"
                }
            }
            None => "no settings file",
        },
        Err(error) => {
            eprintln!("Ghostex could not read its settings to split the setups: {error}");
            return;
        }
    };
    if let Some(parent) = marker.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::write(&marker, format!("{outcome}\n"));
}
