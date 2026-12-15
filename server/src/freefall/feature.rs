//! Whether the Freefall built-in extension is on (`freefallEnabled` on Settings > Extensions, off
//! by default, macOS only). Read fresh from the settings file on every call, so turning it off
//! refuses the next start without a restart.

use ghostex_settings_catalog::built_in_extensions::{self, FREEFALL};
use serde_json::Value;

use crate::paths::GxserverPaths;

fn switch_on_in(settings: Option<&Value>) -> bool {
    built_in_extensions::on_with(FREEFALL, |key| {
        settings
            .and_then(|settings| settings.get(key))
            .and_then(Value::as_bool)
    })
}

/// Whether Freefall is on, read fresh from this gxserver's settings file. Always off away from a
/// Mac: Freefall captures the screen and acts through macOS-only frameworks.
pub(crate) fn freefall_on(paths: &GxserverPaths) -> bool {
    cfg!(target_os = "macos")
        && switch_on_in(crate::shared_settings_file::read_shared_settings(paths).as_ref())
}

/// What a caller is told while Freefall is off or this computer is not a Mac.
pub(super) fn off_message() -> String {
    if !cfg!(target_os = "macos") {
        return "Freefall works on a Mac only.".to_string();
    }
    format!(
        "{}{}",
        built_in_extensions::turned_off_message(FREEFALL),
        built_in_extensions::terminal_hint("freefallEnabled", true)
    )
}
