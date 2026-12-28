//! Expand the last turn in Quiet View starts off since 2026-12-28: while the agent works, a chat
//! shows one line with its newest thought (gx-chat-core `transcript/quiet_view.rs`
//! `running_words`, where the user's decision is).

use super::*;
use serde_json::Value;

/// Turns the setting off in an existing settings file, once.
///
/// CDXC:SessionChat 2026-12-28 WHY:
/// Ghostex saves every setting, so the old default "on" stands in the file of people who never touched it, and a new default alone would reach nobody. A saved "on" cannot be told from a picked one; whoever turns it on again keeps it.
pub fn show_one_working_line_once() {
    super::sidebar_rail_bell::edit_settings_once(
        one_working_line_marker_file(),
        |settings| {
            let on = settings.get("chatQuietViewExpandLast") == Some(&Value::Bool(true));
            if on {
                settings.insert("chatQuietViewExpandLast".to_string(), Value::Bool(false));
            }
            on
        },
        (
            "the last turn no longer starts open",
            "the last turn did not start open",
        ),
        "show the running turn as one line",
    );
}

/// The marker of [`show_one_working_line_once`].
pub(crate) fn one_working_line_marker_file() -> std::path::PathBuf {
    ghostex_storage_paths()
        .state_dir
        .join("one-working-line-2026-12-28")
}
