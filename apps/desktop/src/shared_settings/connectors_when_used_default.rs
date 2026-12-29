//! Start connectors only when used starts on since 2026-12-29 (CDXC:Connectors 2026-12-29
//! DECISION in packages/settings-catalog/src/data/defaults.rs).

use super::*;
use serde_json::Value;

/// Turns `connectorsStartWhenUsed` on in an existing settings file, once.
///
/// CDXC:Connectors 2026-12-29 WHY:
/// Ghostex saves every setting, so the 15.0.0 default `false` stands in the file of people who
/// never touched it, and a new default alone would reach nobody who ran 15.0.0. Also writing
/// `true` when the key is missing keeps older phones (`settings.connectorsStartWhenUsed === true`)
/// showing the same choice. A saved `false` cannot be told from a picked one; whoever turns it
/// off again keeps it off because the marker prevents this step from running twice.
pub fn enable_connectors_when_used_once() {
    super::sidebar_rail_bell::edit_settings_once(
        connectors_when_used_default_marker_file(),
        |settings| {
            let already_on = settings.get("connectorsStartWhenUsed") == Some(&Value::Bool(true));
            if !already_on {
                settings.insert("connectorsStartWhenUsed".to_string(), Value::Bool(true));
            }
            !already_on
        },
        (
            "connectors start only when used turned on",
            "connectors start only when used was already on",
        ),
        "turn on Start connectors only when used",
    );
}

/// The marker of [`enable_connectors_when_used_once`].
pub(crate) fn connectors_when_used_default_marker_file() -> std::path::PathBuf {
    ghostex_storage_paths()
        .state_dir
        .join("connectors-when-used-default-2026-12-29")
}
