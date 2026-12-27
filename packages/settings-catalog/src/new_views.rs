//! The views a new user starts without. Everyone else reads the defaults, where they are on.
//!
//! CDXC:Extensions 2026-12-27 DECISION:
//! User (Dec 19 Q6): Storybook, Jira and Canvas are off for new installs; Linear, GitHub, Automate and the web views stay on. Whoever used Ghostex before keeps them, also one who never touched their switches.
//! WHY: saved at the first start of an install, like the new user's rail (new_rail.rs), rather than by changing the defaults: the settings file of an install from before may leave these keys out, and it then reads the defaults.

use serde_json::{Map, Value};

/// Saved with the switches of a new user, so Reset all settings brings back what the install
/// started with. Not the rail's `NEW_RAIL_KEY`: whoever started on 14.3.0 has that one with these
/// views on.
pub const NEW_VIEWS_KEY: &str = "optionalViewsStartedOff";

/// The switches of Storybook, Jira and Canvas (data/official_extensions.rs); `true` hides.
const HIDDEN_KEYS: [&str; 3] = [
    "storybookViewTabHidden",
    "jiraViewTabHidden",
    "canvasViewTabHidden",
];

/// Whether this install started without them.
pub fn started_off(settings: &Map<String, Value>) -> bool {
    settings.get(NEW_VIEWS_KEY) == Some(&Value::Bool(true))
}

/// Turns the three off, over whatever `settings` has.
pub fn apply(settings: &mut Map<String, Value>) {
    for key in HIDDEN_KEYS.into_iter().chain([NEW_VIEWS_KEY]) {
        settings.insert(key.to_string(), Value::Bool(true));
    }
}

/// The first start of an install. `ran_before` as for `flow::seed_new_install`.
pub fn seed_new_install(settings: &mut Map<String, Value>, ran_before: bool) {
    if !ran_before && !HIDDEN_KEYS.iter().any(|key| settings.contains_key(*key)) {
        apply(settings);
    }
}
