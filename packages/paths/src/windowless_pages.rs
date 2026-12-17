//! The file a closed app's Windowless web views choice waits in until the app next starts.
//!
//! CDXC:CefRuntime 2026-12-17 SEE-ALSO: `ghostex settings set windowlessWebViews` writes it while
//! the desktop app is closed (server/src/ghostex_cli/settings.rs); the app saves it into its
//! settings and removes it at start, before it decides how to draw pages
//! (apps/desktop/src/cef/windowless_pages.rs). Both read the path from here.

use std::path::{Path, PathBuf};

/// `{"windowlessWebViews": <bool>}` under the app's state folder.
pub fn pending_choice_file(state_dir: &Path) -> PathBuf {
    state_dir.join("windowless-web-views-pending.json")
}
