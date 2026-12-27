//! Who starts in Ghostex Flow: a new install on a computer that has Flow, and an install whose user
//! asked for it (the message for people who update). The switch itself is `islandsEnabled`
//! (`built_in_extensions::ISLANDS`), whose default stays off.
//!
//! CDXC:Islands 2026-12-27 DECISION:
//! User: "pls keep in mind we should use flow by default from 14.3.0 / let's please move classic to be unpinned in the rail (under the 3 dots)", and "All three" to the question Mac only, or Linux and Windows too. A new user starts in Flow, and their new windows open in it, on every system in `READY_ON`; a system joins that list when Flow works well there. Whoever used Ghostex before keeps what they had, also one who never saved the switch, until they turn Flow on.
//! WHY: the default of `islandsEnabled` stays off, because an install from before that never saved the switch reads the default. So the first start of a new install saves it instead (`seed_new_install`, called where Spaces is seeded: apps/desktop/src/shared_settings/native_mode_intro.rs and server/src/native_mode_default.rs, whichever starts first). An install made before its system was ready has had its first start, so it stays an old one.

use serde_json::{Map, Value};

use crate::built_in_extensions::{self, ISLANDS};
use crate::{Platform, J};

/// A local build with `GHOSTEX_FLOW_EVERYWHERE=1` set has Flow on every system, to test it where
/// it isn't ready.
const EVERYWHERE: bool = option_env!("GHOSTEX_FLOW_EVERYWHERE").is_some();

// For local builds only: published apps are built by GitHub Actions, and this stops the build there.
const _: () = assert!(!EVERYWHERE || option_env!("GITHUB_ACTIONS").is_none());

/// The systems Flow is ready on, and the only list of them: everywhere else it doesn't exist, in
/// Settings, on the rail and in gxserver (the `platforms` of its card in
/// data/official_extensions.rs). The browser version never has it (`islands_available` in the app).
pub const READY_ON: J = if EVERYWHERE {
    J::Arr(&[J::Str("macos"), J::Str("linux"), J::Str("windows")])
} else {
    J::Arr(&[J::Str("macos"), J::Str("linux")])
};

/// Flow's switch.
pub const SWITCH_KEY: &str = "islandsEnabled";

/// Whether a new window opens in Flow (`true`) or in Classic. Has
/// no row in Settings: it is saved with [`turn_on_for_install`], and from then on it follows the
/// window the user last chose.
pub const OPENS_WINDOWS_KEY: &str = "flowOpensWindows";

/// The user was told where Classic is once Flow took its place in the window.
pub const WAY_BACK_SHOWN_KEY: &str = "flowWayBackShown";

/// Whether a new window opens in Flow.
pub fn opens_windows(settings: &Map<String, Value>) -> bool {
    settings.get(OPENS_WINDOWS_KEY) == Some(&Value::Bool(true))
}

/// Flow on, and new windows in it. Returns whether that changed anything.
pub fn turn_on_for_install(settings: &mut Map<String, Value>) -> bool {
    let mut changed = false;
    for key in [SWITCH_KEY, OPENS_WINDOWS_KEY] {
        changed |= settings.insert(key.to_string(), Value::Bool(true)) != Some(Value::Bool(true));
    }
    changed
}

/// Puts Classic back in the rail's ⋯ when it was turned off there (`sidebarRailOff`, gx-core
/// `rail_is_off`), so whoever switched to Flow from it finds the way back.
///
/// CDXC:Islands 2026-12-27 WHY:
/// A new user starts without Classic on the rail and can turn it on in Settings. Someone who comes from Classic must find it at once, also with a rail they changed or got from another computer through Settings Sync.
pub fn keep_classic_in_reach(settings: &Map<String, Value>, patch: &mut Map<String, Value>) {
    const RAIL_OFF_KEY: &str = "sidebarRailOff";
    let Some(Value::Object(off)) = settings.get(RAIL_OFF_KEY) else {
        return;
    };
    let mut off = off.clone();
    if off.remove("classic").is_some() {
        patch.insert(RAIL_OFF_KEY.to_string(), Value::Object(off));
    }
}

/// The first start of an install: Flow is on where it exists. `ran_before` is anything that says
/// Ghostex was used on this computer; in doubt it is an old install, which keeps what it has.
pub fn seed_new_install(
    settings: &mut Map<String, Value>,
    platform: Platform,
    ran_before: bool,
) -> bool {
    if ran_before
        || settings.contains_key(SWITCH_KEY)
        || !built_in_extensions::available_on(ISLANDS, platform)
    {
        return false;
    }
    turn_on_for_install(settings)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const PLATFORMS: [Platform; 3] = [Platform::MacOs, Platform::Linux, Platform::Windows];

    fn seeded(settings: Value, platform: Platform, ran_before: bool) -> Value {
        let mut settings = settings.as_object().cloned().unwrap_or_default();
        seed_new_install(&mut settings, platform, ran_before);
        Value::Object(settings)
    }

    #[test]
    fn a_new_install_starts_in_flow_where_it_is_ready() {
        for platform in PLATFORMS {
            let expected = match built_in_extensions::available_on(ISLANDS, platform) {
                true => json!({ "islandsEnabled": true, "flowOpensWindows": true }),
                false => json!({}),
            };
            assert_eq!(seeded(json!({}), platform, false), expected);
        }
        assert!(built_in_extensions::available_on(ISLANDS, Platform::MacOs));
    }

    #[test]
    fn an_old_install_keeps_what_it_had() {
        for saved in [
            json!({}),
            json!({ "islandsEnabled": false }),
            json!({ "islandsEnabled": true }),
        ] {
            for platform in PLATFORMS {
                assert_eq!(seeded(saved.clone(), platform, true), saved);
            }
        }
        // Never saved reads as off.
        assert_eq!(
            crate::default_value(SWITCH_KEY),
            Some(&crate::J::Bool(false))
        );
        assert!(!opens_windows(&Map::new()));
    }

    #[test]
    fn a_saved_switch_is_never_changed() {
        let off = json!({ "islandsEnabled": false });
        assert_eq!(seeded(off.clone(), Platform::MacOs, false), off);
    }
}
