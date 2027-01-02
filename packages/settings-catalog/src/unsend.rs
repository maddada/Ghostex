//! Who has Unsend, and who is asked about it. How it works is in
//! packages/gx-chat-core/src/composer/unsend.rs.
//!
//! CDXC:SessionChat 2026-12-28 DECISION:
//! User: "in next update if someone has Unsend enabled then when they send a message tell him if they want Unsend or want to disable it (ask just once in bottom of sidebar). Make it default to 5 seconds, and for new users have Unsend disabled and don't show that message to enable it." The question is the card of apps/desktop/src/app/native_sidebar/unsend_card.rs. Superseded for new users, and for when the card comes, by the next one.
//!
//! CDXC:SessionChat 2026-12-30 DECISION:
//! User: "I believe we should enable it for all existing and new users (5 seconds to unsend), but then show them the thing to keep it enabled or disabled after they see it a few times." Their picks on its page (Q3775 to Q3778): the card comes after 3 messages that waited; whoever switched Unsend off themselves keeps it off; whoever answered the card is not asked again; Enter in the empty chat box stays without a meaning while a message waits.
//! WHY: nothing saved means on and not asked yet, for a new install as for an old one, so a first start saves nothing about Unsend. The installs that started between those two days saved it off without anybody choosing that; `STARTED_OFF_KEY` marks them, and settings sync, which knows whether somebody ever chose, turns it on there (server/src/settings_sync/unsend_start.rs).

use serde_json::{Map, Value};

/// Settings > Chat > Unsend.
pub const SWITCH_KEY: &str = "chatUnsend";

/// The question was answered, or is never asked here. Synced, so one answer counts on every
/// computer.
pub const ASKED_KEY: &str = "chatUnsendAsked";

/// This install started without Unsend, as new ones did for a while in December 2026: the values
/// its first start saved are nobody's choice. Not synced. Settings sync ends it
/// (server/src/settings_sync/unsend_start.rs), and nothing sets it any more.
pub const STARTED_OFF_KEY: &str = "chatUnsendStartedOff";

/// How many messages waited here before the question, up to [`ASK_AFTER`]. Not synced: it counts
/// what was seen on this computer.
pub const WAITS_KEY: &str = "chatUnsendWaits";

/// The question comes with this message that waits.
pub const ASK_AFTER: u64 = 3;

/// Whether this install started without Unsend.
pub fn started_off(settings: &Map<String, Value>) -> bool {
    settings.get(STARTED_OFF_KEY) == Some(&Value::Bool(true))
}

/// Whether Unsend is on.
pub fn is_on(settings: &Map<String, Value>) -> bool {
    settings.get(SWITCH_KEY) != Some(&Value::Bool(false))
}

/// Whether the question is still to be asked, or waits for its answer.
pub fn question_open(settings: &Map<String, Value>) -> bool {
    is_on(settings) && settings.get(ASKED_KEY) != Some(&Value::Bool(true))
}

/// How many messages waited, with one more now; `None` when there is nothing left to count.
pub fn count_wait(settings: &Map<String, Value>) -> Option<u64> {
    let waited = waits(settings);
    (question_open(settings) && waited < ASK_AFTER).then_some(waited + 1)
}

/// Whether enough messages waited for the question to come up.
pub fn question_due(settings: &Map<String, Value>) -> bool {
    question_open(settings) && waits(settings) >= ASK_AFTER
}

fn waits(settings: &Map<String, Value>) -> u64 {
    // The app saves its numbers as floats.
    settings
        .get(WAITS_KEY)
        .and_then(Value::as_f64)
        .map_or(0, |waited| waited.max(0.0) as u64)
}

/// What a first start saved while new installs began without Unsend, for telling such a file from
/// one with a choice in it (first_start.rs).
pub(crate) fn once_started_off(settings: &mut Map<String, Value>) {
    settings.insert(SWITCH_KEY.to_string(), Value::Bool(false));
    settings.insert(ASKED_KEY.to_string(), Value::Bool(true));
    settings.insert(STARTED_OFF_KEY.to_string(), Value::Bool(true));
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn object(value: Value) -> Map<String, Value> {
        value.as_object().cloned().expect("an object")
    }

    #[test]
    fn nothing_saved_is_on_and_asked_after_three_that_waited() {
        // What most people have, new or not, and it has to go on meaning on.
        for saved in [json!({}), json!({ "chatUnsendSeconds": 9 })] {
            let mut settings = object(saved);
            assert!(is_on(&settings) && question_open(&settings));
            for waited in 1..=ASK_AFTER {
                assert!(!question_due(&settings));
                assert_eq!(count_wait(&settings), Some(waited));
                settings.insert(WAITS_KEY.to_string(), json!(waited as f64));
            }
            assert!(question_due(&settings));
            assert_eq!(count_wait(&settings), None);
            settings.insert(ASKED_KEY.to_string(), json!(true));
            assert!(!question_due(&settings));
        }
        assert_eq!(
            crate::default_value(SWITCH_KEY),
            Some(&crate::J::Bool(true))
        );
    }

    #[test]
    fn whoever_chose_is_not_counted() {
        for saved in [
            json!({ "chatUnsend": false }),
            json!({ "chatUnsendAsked": true }),
            json!({ "chatUnsend": false, "chatUnsendAsked": true, "chatUnsendWaits": 3 }),
        ] {
            let settings = object(saved);
            assert!(count_wait(&settings).is_none() && !question_due(&settings));
        }
    }
}
