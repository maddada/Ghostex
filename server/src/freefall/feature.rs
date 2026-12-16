//! Whether the Freefall built-in extension is on (`freefallEnabled` on Settings > Extensions, off
//! by default, on a Mac, x86_64 Linux and x86_64 Windows). Read fresh from the settings file on every call, so turning it off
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

/// Where Freefall runs: a Mac (Freefall's own Swift client), x86_64 Linux (Ghostex's fork's
/// `freefall-linux`, a static x86_64 build) and x86_64 Windows (the fork's `freefall-windows.exe`;
/// a gxserver in WSL is an x86_64 Linux build and serves a Windows desktop too).
pub(crate) fn platform_supported() -> bool {
    cfg!(target_os = "macos")
        || cfg!(all(target_os = "linux", target_arch = "x86_64"))
        || cfg!(all(windows, target_arch = "x86_64"))
}

pub(super) fn unsupported_message() -> &'static str {
    "Freefall works on a Mac, on Linux (x86_64) and on Windows (x86_64) only."
}

/// Whether Freefall is on, read fresh from this gxserver's settings file. Always off where it
/// can't run.
pub(crate) fn freefall_on(paths: &GxserverPaths) -> bool {
    platform_supported()
        && switch_on_in(crate::shared_settings_file::read_shared_settings(paths).as_ref())
}

/// What a caller is told while Freefall is off or can't run on this computer.
pub(super) fn off_message() -> String {
    if !platform_supported() {
        return unsupported_message().to_string();
    }
    format!(
        "{}{}",
        built_in_extensions::turned_off_message(FREEFALL),
        built_in_extensions::terminal_hint("freefallEnabled", true)
    )
}
