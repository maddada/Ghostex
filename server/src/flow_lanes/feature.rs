//! Whether Ghostex Flow is on here (`islandsEnabled`, Settings > Flow). The lanes are read,
//! edited and synced either way, because Ghostex Classic draws where the user put a chat too (gx-core
//! `sidebar_view/placed_chats.rs`). The agent that keeps them organized, and the accounts and apps a
//! Space's chats get, wait for Flow to be on.

use ghostex_settings_catalog::built_in_extensions::{self, ISLANDS};
use serde_json::Value;

use crate::paths::GxserverPaths;

/// Whether Flow is on, read fresh from this gxserver's settings file.
pub(crate) fn flow_on(paths: &GxserverPaths) -> bool {
    flow_on_in(crate::shared_settings_file::read_shared_settings(paths).as_ref())
}

/// Whether Flow is on in `settings`.
pub(crate) fn flow_on_in(settings: Option<&Value>) -> bool {
    let saved = |key: &str| settings?.get(key)?.as_bool();
    if cfg!(test) {
        // GitHub runs the tests on Linux, where there is no Flow to turn on.
        return saved(ghostex_settings_catalog::flow::SWITCH_KEY) == Some(true);
    }
    built_in_extensions::on_with(ISLANDS, saved)
}

/// What a caller is told while Flow is off.
pub(super) fn flow_off_message() -> String {
    let computer = crate::connected_computers::this_computer_name();
    built_in_extensions::turned_off_on_message(ISLANDS, &computer)
}
