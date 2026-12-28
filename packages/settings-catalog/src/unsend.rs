//! Who starts without Unsend, and who is asked about it. How it works is in
//! packages/gx-chat-core/src/composer/unsend.rs.
//!
//! CDXC:SessionChat 2026-12-28 DECISION:
//! User: "in next update if someone has Unsend enabled then when they send a message tell him if they want Unsend or want to disable it (ask just once in bottom of sidebar). Make it default to 5 seconds, and for new users have Unsend disabled and don't show that message to enable it." The question is the card of apps/desktop/src/app/native_sidebar/unsend_card.rs. Supersedes "enabled by default" of 2026-12-23 for new users only: whoever used Ghostex before keeps it on.
//! WHY: the default of `chatUnsend` stays on, because an install from before that never touched the switch has nothing saved and reads the default. So the first start of a new install saves it off instead, like Flow and the views a new user starts without (flow.rs, new_views.rs).

use serde_json::{Map, Value};

/// Settings > Chat > Unsend.
pub const SWITCH_KEY: &str = "chatUnsend";

/// The question was answered, or is never asked here. Synced, so one answer counts on every
/// computer.
pub const ASKED_KEY: &str = "chatUnsendAsked";

/// This install started without Unsend. Not synced: it tells settings sync that the values saved
/// at the first start are nobody's choice (server/src/settings_sync/unsend_start.rs), and a reset
/// that off is where this install began.
pub const STARTED_OFF_KEY: &str = "chatUnsendStartedOff";

/// Whether this install started without Unsend.
pub fn started_off(settings: &Map<String, Value>) -> bool {
    settings.get(STARTED_OFF_KEY) == Some(&Value::Bool(true))
}

/// Whether Unsend is on.
pub fn is_on(settings: &Map<String, Value>) -> bool {
    settings.get(SWITCH_KEY) != Some(&Value::Bool(false))
}

/// Whether the next message sent brings the question.
pub fn question_open(settings: &Map<String, Value>) -> bool {
    is_on(settings) && settings.get(ASKED_KEY) != Some(&Value::Bool(true))
}

/// Off and never asked, over whatever `settings` has.
pub fn start_off(settings: &mut Map<String, Value>) {
    settings.insert(SWITCH_KEY.to_string(), Value::Bool(false));
    settings.insert(ASKED_KEY.to_string(), Value::Bool(true));
    settings.insert(STARTED_OFF_KEY.to_string(), Value::Bool(true));
}

/// The first start of an install. `ran_before` as for `flow::seed_new_install`: in doubt it is an
/// old install, which keeps Unsend.
pub fn seed_new_install(settings: &mut Map<String, Value>, ran_before: bool) {
    if !ran_before && !settings.contains_key(SWITCH_KEY) {
        start_off(settings);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn object(value: Value) -> Map<String, Value> {
        value.as_object().cloned().expect("an object")
    }

    #[test]
    fn a_new_user_starts_without_it_and_is_never_asked() {
        let mut settings = Map::new();
        seed_new_install(&mut settings, false);
        assert!(!is_on(&settings) && !question_open(&settings));
        // Turned on in Settings: still no question.
        settings.insert(SWITCH_KEY.to_string(), json!(true));
        assert!(is_on(&settings) && !question_open(&settings));
    }

    #[test]
    fn whoever_has_it_keeps_it() {
        // Nothing saved is what most people have, and it has to go on meaning on.
        for saved in [json!({}), json!({ "chatUnsendSeconds": 9 })] {
            let mut settings = object(saved.clone());
            seed_new_install(&mut settings, true);
            assert_eq!(Value::Object(settings.clone()), saved);
            assert!(is_on(&settings) && question_open(&settings));
        }
        for on in [true, false] {
            let mut settings = object(json!({ "chatUnsend": on }));
            seed_new_install(&mut settings, false);
            assert_eq!(Value::Object(settings), json!({ "chatUnsend": on }));
        }
        assert_eq!(
            crate::default_value(SWITCH_KEY),
            Some(&crate::J::Bool(true))
        );
    }
}
