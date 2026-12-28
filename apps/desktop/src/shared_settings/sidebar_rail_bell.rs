//! With the rail on, the notifications bell sits in the sidebar's top bar (app/native_sidebar/
//! navigation.rs). 11.12.0 pinned it on the rail by default and saved it with the pins, so this
//! takes it off the saved pins once. Since 2026-11-21 the side panel views and Notifications are
//! not rail items at all, and a second step takes them off the saved pins once. Since 2026-11-25 a
//! third step pins the Settings gear on saved pins once.

use std::fs;

use super::*;
use serde_json::Value;

/// Removes Notifications from `sidebarRailPins` in an existing settings file, once.
///
/// CDXC:Sidebar 2026-11-20 WHY:
/// The same shape as `keep_old_dark_look_once` (dark_look_default.rs), with its own marker: the marker file records that this has run, so a bell pinned again from ⋯ is never taken off. The marker and the settings file are this computer's (the state folder is in no sync category, and neither is `sidebarRailPins`), so each computer runs it once over its own pins. A file that cannot be read or saved is left as it is and no marker is written, so the next start tries again. This runs before anything reads the settings file.
/// SEE-ALSO: `unpin_bell_from_saved_rail_pins` in packages/settings-catalog/src/lib.rs.
pub fn migrate_sidebar_rail_bell_once() {
    edit_settings_once(
        ghostex_storage_paths().sidebar_rail_bell_marker_file(),
        ghostex_settings_catalog::unpin_bell_from_saved_rail_pins,
        (
            "saved rail pins, notifications unpinned",
            "no saved rail pins with notifications",
        ),
        "unpin the bell from the rail",
    );
}

/// Removes the side panel views and Notifications from `sidebarRailPins` in an existing settings
/// file, once, when they left the rail (CDXC:Sidebar 2026-11-21 DECISION on
/// `drop_retired_rail_pins` in packages/settings-catalog/src/lib.rs). The same shape as the bell's
/// step, with its own marker, `sidebar-rail-views-unpinned`.
pub fn migrate_sidebar_rail_views_once() {
    edit_settings_once(
        ghostex_storage_paths().sidebar_rail_views_marker_file(),
        ghostex_settings_catalog::drop_retired_rail_pins,
        (
            "saved rail pins, views unpinned",
            "no saved rail pins with views",
        ),
        "unpin the views from the rail",
    );
}

/// Pins Settings (the gear at the rail's very bottom) on `sidebarRailPins` in an existing settings
/// file, once, when the gear arrived (CDXC:Sidebar 2026-11-25 DECISION on
/// `pin_settings_on_saved_rail_pins` in packages/settings-catalog/src/lib.rs). The same shape as
/// the bell's step, with its own marker, `sidebar-rail-settings-pinned`.
pub fn migrate_sidebar_rail_settings_once() {
    edit_settings_once(
        ghostex_storage_paths().sidebar_rail_settings_marker_file(),
        ghostex_settings_catalog::pin_settings_on_saved_rail_pins,
        (
            "saved rail pins, settings pinned",
            "no saved rail pins without settings",
        ),
        "pin Settings on the rail",
    );
}

/// Pins Usage (the line chart) on `sidebarRailPins` in an existing settings
/// file, once, when the Usage window arrived (CDXC:Sidebar 2026-12-03 DECISION on
/// `pin_usage_on_saved_rail_pins` in packages/settings-catalog/src/lib.rs). The same shape as the
/// gear's step, with its own marker, `sidebar-rail-usage-pinned`.
pub fn migrate_sidebar_rail_usage_once() {
    edit_settings_once(
        ghostex_storage_paths().sidebar_rail_usage_marker_file(),
        ghostex_settings_catalog::pin_usage_on_saved_rail_pins,
        (
            "saved rail pins, usage pinned",
            "no saved rail pins without usage",
        ),
        "pin Usage on the rail",
    );
}

/// Pins Autopilot on `sidebarRailPins` in an existing settings file, once, when its rows left the
/// Ghostex AI entry for the rail (CDXC:Autopilot 2026-12-05 DECISION on
/// `pin_autopilot_on_saved_rail_pins` in packages/settings-catalog/src/lib.rs). Its own marker,
/// `sidebar-rail-autopilot-pinned`.
pub fn migrate_sidebar_rail_autopilot_once() {
    edit_settings_once(
        ghostex_storage_paths().sidebar_rail_autopilot_marker_file(),
        ghostex_settings_catalog::pin_autopilot_on_saved_rail_pins,
        (
            "saved rail pins, autopilot pinned",
            "no saved rail pins without autopilot",
        ),
        "pin Autopilot on the rail",
    );
}

/// Pins GBots on `sidebarRailPins` in an existing settings file, once, when the bots left the
/// Ghostex AI entry for their own space (CDXC:GBots 2026-12-10 DECISION on
/// `pin_gbots_on_saved_rail_pins` in packages/settings-catalog/src/lib.rs). Its own marker,
/// `sidebar-rail-gbots-pinned`.
pub fn migrate_sidebar_rail_gbots_once() {
    edit_settings_once(
        ghostex_storage_paths().sidebar_rail_gbots_marker_file(),
        ghostex_settings_catalog::pin_gbots_on_saved_rail_pins,
        (
            "saved rail pins, gbots pinned",
            "no saved rail pins without gbots",
        ),
        "pin GBots on the rail",
    );
}

/// Takes Devices off the saved rail pins once, when it moved into Settings (CDXC:RemoteMachines
/// 2026-12-14 DECISION on `unpin_remote_on_saved_rail_pins` in packages/settings-catalog/src/lib.rs).
/// Its own marker, `sidebar-rail-devices-unpinned`, so it also reaches a file the 2026-12-13 pin
/// step already changed; pinning it again afterwards sticks.
pub fn migrate_sidebar_rail_devices_once() {
    edit_settings_once(
        ghostex_storage_paths().sidebar_rail_devices_marker_file(),
        ghostex_settings_catalog::unpin_remote_on_saved_rail_pins,
        (
            "saved rail pins, Devices unpinned",
            "no saved rail pins with Devices",
        ),
        "take Devices off the rail",
    );
}

/// Pins Remote screen on `sidebarRailPins` in an existing settings file, once, when the button
/// arrived (CDXC:RemoteScreen 2026-12-14 in gx-core `sidebar_rail.rs`). Its own marker,
/// `sidebar-rail-remote-screen-pinned`.
pub fn migrate_sidebar_rail_remote_screen_once() {
    edit_settings_once(
        ghostex_storage_paths().sidebar_rail_remote_screen_marker_file(),
        ghostex_settings_catalog::pin_remote_screen_on_saved_rail_pins,
        (
            "saved rail pins, remote screen pinned",
            "no saved rail pins without remote screen",
        ),
        "pin Remote screen on the rail",
    );
}

/// Pins Freefall on `sidebarRailPins` in an existing settings file, once, when its button arrived
/// (CDXC:Freefall 2026-12-15 in gx-core `sidebar_rail.rs`); it is drawn only while Freefall is on.
/// Its own marker, `sidebar-rail-freefall-pinned`.
pub fn migrate_sidebar_rail_freefall_once() {
    edit_settings_once(
        ghostex_storage_paths().sidebar_rail_freefall_marker_file(),
        ghostex_settings_catalog::pin_freefall_on_saved_rail_pins,
        (
            "saved rail pins, freefall pinned",
            "no saved rail pins without freefall",
        ),
        "pin Freefall on the rail",
    );
}

/// Pins Storage on `sidebarRailPins` in an existing settings file, once, when its button arrived
/// (CDXC:Storage 2026-12-16 in gx-core `sidebar_rail.rs`); it is drawn only while the Storage
/// scanner is installed. Its own marker, `sidebar-rail-storage-pinned`, beside the other rail
/// markers in the state folder.
pub fn migrate_sidebar_rail_storage_once() {
    edit_settings_once(
        sidebar_rail_storage_marker_file(),
        ghostex_settings_catalog::pin_storage_on_saved_rail_pins,
        (
            "saved rail pins, storage pinned",
            "no saved rail pins without storage",
        ),
        "pin Storage on the rail",
    );
}

/// The marker of [`migrate_sidebar_rail_hey_ghostex_once`].
pub(super) fn sidebar_rail_hey_ghostex_marker_file() -> std::path::PathBuf {
    ghostex_storage_paths()
        .state_dir
        .join("sidebar-rail-hey-ghostex-pinned")
}

/// The marker of [`migrate_sidebar_rail_storage_once`].
pub(crate) fn sidebar_rail_storage_marker_file() -> std::path::PathBuf {
    ghostex_storage_paths()
        .state_dir
        .join("sidebar-rail-storage-pinned")
}

/// Pins Docs on `sidebarRailPins` in an existing settings file, once, when its button arrived
/// (CDXC:GhostexDocs 2026-12-18 in gx-core `sidebar_rail.rs`). Its own marker,
/// `sidebar-rail-docs-pinned`, beside the other rail markers in the state folder.
pub fn migrate_sidebar_rail_docs_once() {
    edit_settings_once(
        sidebar_rail_docs_marker_file(),
        ghostex_settings_catalog::pin_docs_on_saved_rail_pins,
        (
            "saved rail pins, docs pinned",
            "no saved rail pins without docs",
        ),
        "pin Docs on the rail",
    );
}

/// Moves Docs and Usage from the rail's foot to the end of its upper icons in an existing settings
/// file, once (CDXC:Sidebar 2026-12-27 on gx-core `RAIL_FOOT_ITEM`). After the steps that pin them.
pub fn migrate_sidebar_rail_docs_and_usage_up_once() {
    edit_settings_once(
        sidebar_rail_docs_and_usage_marker_file(),
        ghostex_settings_catalog::move_docs_and_usage_up_on_saved_rail_pins,
        (
            "saved rail pins, docs and usage moved up",
            "no saved rail pins with docs or usage to move",
        ),
        "move Docs and Usage up on the rail",
    );
}

/// The marker of [`migrate_sidebar_rail_docs_and_usage_up_once`].
pub(crate) fn sidebar_rail_docs_and_usage_marker_file() -> std::path::PathBuf {
    ghostex_storage_paths()
        .state_dir
        .join("sidebar-rail-docs-and-usage-up")
}

/// Pins Flow first on `sidebarRailPins` in an existing settings file, once, when its button became
/// an ordinary rail icon (`pin_flow_on_saved_rail_pins` in packages/settings-catalog/src/lib.rs).
pub fn migrate_sidebar_rail_flow_once() {
    edit_settings_once(
        sidebar_rail_flow_marker_file(),
        ghostex_settings_catalog::pin_flow_on_saved_rail_pins,
        (
            "saved rail pins, flow pinned",
            "no saved rail pins without flow",
        ),
        "pin Flow on the rail",
    );
}

/// The marker of [`migrate_sidebar_rail_flow_once`].
pub(crate) fn sidebar_rail_flow_marker_file() -> std::path::PathBuf {
    ghostex_storage_paths()
        .state_dir
        .join("sidebar-rail-flow-pinned")
}

/// Pins All panes right under Flow on `sidebarRailPins` in an existing settings file, once, when Flow's
/// overview got its button (`pin_all_panes_on_saved_rail_pins` in packages/settings-catalog/src/lib.rs).
pub fn migrate_sidebar_rail_all_panes_once() {
    // The marker of builds of 2026-12-28: whoever unpinned it since keeps it unpinned.
    let pinned_before = ghostex_storage_paths()
        .state_dir
        .join("sidebar-rail-all-panes-pinned")
        .exists();
    edit_settings_once(
        sidebar_rail_all_panes_marker_file(),
        if pinned_before {
            ghostex_settings_catalog::move_all_panes_under_flow_on_saved_rail_pins
        } else {
            ghostex_settings_catalog::pin_all_panes_on_saved_rail_pins
        },
        (
            "saved rail pins, all panes pinned",
            "no saved rail pins without all panes",
        ),
        "pin All panes on the rail",
    );
}

/// The marker of [`migrate_sidebar_rail_all_panes_once`].
pub(crate) fn sidebar_rail_all_panes_marker_file() -> std::path::PathBuf {
    ghostex_storage_paths()
        .state_dir
        .join("sidebar-rail-all-panes-under-flow")
}

/// Pins Live pages right under Search on `sidebarRailPins` in an existing settings file, once, when
/// it got its page (`pin_live_pages_on_saved_rail_pins` in packages/settings-catalog/src/lib.rs).
pub fn migrate_sidebar_rail_live_pages_once() {
    edit_settings_once(
        sidebar_rail_live_pages_marker_file(),
        ghostex_settings_catalog::pin_live_pages_on_saved_rail_pins,
        (
            "saved rail pins, livePages pinned",
            "no saved rail pins without livePages",
        ),
        "pin Live pages on the rail",
    );
}

/// The marker of [`migrate_sidebar_rail_live_pages_once`].
pub(crate) fn sidebar_rail_live_pages_marker_file() -> std::path::PathBuf {
    ghostex_storage_paths()
        .state_dir
        .join("sidebar-rail-live-pages-pinned")
}

/// Pins Media Gen on `sidebarRailPins` in an existing settings file, once.
pub fn migrate_sidebar_rail_media_gen_once() {
    edit_settings_once(
        sidebar_rail_media_gen_marker_file(),
        ghostex_settings_catalog::pin_media_gen_on_saved_rail_pins,
        (
            "saved rail pins, mediaGen pinned",
            "no saved rail pins without mediaGen",
        ),
        "pin Media Gen on the rail",
    );
}

fn sidebar_rail_media_gen_marker_file() -> std::path::PathBuf {
    ghostex_storage_paths()
        .state_dir
        .join("sidebar-rail-media-gen-pinned")
}

fn sidebar_rail_docs_marker_file() -> std::path::PathBuf {
    ghostex_storage_paths()
        .state_dir
        .join("sidebar-rail-docs-pinned")
}

/// Marks this file's steps as done where gxserver started first and saved the new user's rail
/// (packages/settings-catalog/src/new_rail.rs), which already is as they would leave it: they
/// would take Devices off it and keep Flow in view. A step added later is not listed here, so it
/// reaches these rails like any other.
pub fn skip_rail_steps_on_a_new_rail() {
    let read = ghostex_paths::settings_file::read(&shared_sidebar_settings_path());
    let Some(settings) = read.ok().and_then(|read| read.object) else {
        return;
    };
    if !ghostex_settings_catalog::new_rail::started_new(&settings) {
        return;
    }
    let paths = ghostex_storage_paths();
    for marker in [
        paths.sidebar_rail_bell_marker_file(),
        paths.sidebar_rail_views_marker_file(),
        paths.sidebar_rail_settings_marker_file(),
        paths.sidebar_rail_usage_marker_file(),
        paths.sidebar_rail_autopilot_marker_file(),
        paths.sidebar_rail_gbots_marker_file(),
        paths.sidebar_rail_devices_marker_file(),
        paths.sidebar_rail_remote_screen_marker_file(),
        paths.sidebar_rail_freefall_marker_file(),
        sidebar_rail_storage_marker_file(),
        sidebar_rail_media_gen_marker_file(),
        sidebar_rail_docs_marker_file(),
        sidebar_rail_docs_and_usage_marker_file(),
        sidebar_rail_flow_marker_file(),
    ] {
        if marker.exists() {
            continue;
        }
        if let Some(parent) = marker.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = fs::write(&marker, "started with the new user's rail\n");
    }
}

/// Pins Hey Ghostex on `sidebarRailPins` in an existing settings file, once, when its button arrived
/// (CDXC:HeyGhostex 2026-12-27 in app/hey_ghostex/rail.rs).
pub fn migrate_sidebar_rail_hey_ghostex_once() {
    edit_settings_once(
        sidebar_rail_hey_ghostex_marker_file(),
        ghostex_settings_catalog::pin_hey_ghostex_on_saved_rail_pins,
        (
            "saved rail pins, heyGhostex pinned",
            "no saved rail pins without heyGhostex",
        ),
        "pin Hey Ghostex on the rail",
    );
}

/// Runs `edit` over the settings file once, behind `marker`, writing the file when it changed
/// something; `notes` are the marker's text when it did and when it did not, `what` the error's.
pub(super) fn edit_settings_once(
    marker: std::path::PathBuf,
    edit: fn(&mut serde_json::Map<String, Value>) -> bool,
    notes: (&str, &str),
    what: &str,
) {
    if marker.exists() {
        return;
    }
    let settings_file = shared_sidebar_settings_path();
    let outcome = match ghostex_paths::settings_file::read(&settings_file) {
        Ok(read) => match read.object {
            Some(mut object) => {
                if edit(&mut object) {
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
                            notes.0
                        }
                        Err(error) => {
                            eprintln!("Ghostex could not {what}: {error}");
                            return;
                        }
                    }
                } else {
                    notes.1
                }
            }
            None => "no settings file",
        },
        Err(error) => {
            eprintln!("Ghostex could not read its settings to {what}: {error}");
            return;
        }
    };
    if let Some(parent) = marker.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::write(&marker, format!("{outcome}\n"));
}
