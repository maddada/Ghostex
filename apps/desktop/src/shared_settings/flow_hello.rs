//! Who sees "Say hello to Ghostex Flow" (app/flow_hello.rs): whoever used Ghostex on this computer
//! before the version that brought it, once.
//!
//! CDXC:Islands 2026-12-27 WHY:
//! The answer is a file of its own in the state folder and not a setting: Settings Sync carries settings between computers, so one computer's "still to be shown" could come back over another's "shown". It is written at the first start with this version, before the setup can finish, so someone who installs today never turns into someone who updates.

use std::fs;
use std::path::Path;

use ghostex_settings_catalog::Platform;
use ghostex_settings_catalog::built_in_extensions::{ISLANDS, available_on};

use super::*;

const PENDING: &str = "pending";
/// Still to be told, by the version that brings Flow to this system.
const NO_FLOW: &str = "no Flow on this system";

pub fn queue_for_existing_install_once() {
    let paths = ghostex_storage_paths();
    let new_install = super::dark_look_default::setup_in_progress(
        &paths.state_dir,
        &paths.gxserver_state_dir().join("state.db"),
    );
    queue_once(&paths.flow_hello_marker_file(), has_flow(), new_install);
}

fn queue_once(marker: &Path, has_flow: bool, new_install: bool) {
    // What can't be read counts as shown: once too few is better than every start.
    if !matches!(marker.try_exists(), Ok(false)) {
        return;
    }
    let answer = match (has_flow, new_install) {
        (false, _) => NO_FLOW,
        (true, true) => "new install",
        (true, false) => PENDING,
    };
    write(marker, answer);
}

/// Whether this computer's user is still to be told.
pub(crate) fn pending() -> bool {
    is_pending(
        &ghostex_storage_paths().flow_hello_marker_file(),
        has_flow(),
    )
}

fn has_flow() -> bool {
    available_on(ISLANDS, Platform::current())
}

fn is_pending(marker: &Path, has_flow: bool) -> bool {
    has_flow
        && fs::read_to_string(marker)
            .is_ok_and(|answer| [PENDING, NO_FLOW].contains(&answer.trim()))
}

/// It was shown, or Flow is on already. Returns whether that is saved: what can't be saved would
/// come back at every start.
pub(crate) fn mark_seen() -> bool {
    write(&ghostex_storage_paths().flow_hello_marker_file(), "seen")
}

fn write(marker: &Path, answer: &str) -> bool {
    if let Some(folder) = marker.parent() {
        let _ = fs::create_dir_all(folder);
    }
    match fs::write(marker, format!("{answer}\n")) {
        Ok(()) => true,
        Err(error) => {
            log::error!("Flow hello: could not save \"{answer}\": {error}");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn marker(name: &str) -> std::path::PathBuf {
        let file =
            std::env::temp_dir().join(format!("ghostex-flow-hello-{name}-{}", std::process::id()));
        let _ = fs::remove_file(&file);
        file
    }

    #[test]
    fn who_updates_is_told_once() {
        let marker = marker("updates");
        queue_once(&marker, true, false);
        assert!(is_pending(&marker, true));
        assert!(write(&marker, "seen"));
        assert!(!is_pending(&marker, true));
        // The next version's start asks again.
        queue_once(&marker, true, false);
        assert!(!is_pending(&marker, true));
        let _ = fs::remove_file(&marker);
        // A system that gets Flow in a later version.
        queue_once(&marker, false, true);
        assert!(!is_pending(&marker, false));
        assert!(is_pending(&marker, true));
        let _ = fs::remove_file(&marker);
    }

    #[test]
    fn a_new_user_is_never_told() {
        let marker = marker("new");
        queue_once(&marker, true, true);
        assert!(!is_pending(&marker, true));
        // Set up by now, so the next start takes it for an install that was there before.
        queue_once(&marker, true, false);
        assert!(!is_pending(&marker, true));
        let _ = fs::remove_file(&marker);
    }
}
