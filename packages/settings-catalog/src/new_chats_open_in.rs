//! New chats open in (`sessionChatDetailedView`): the view a chat with no view of its own opens in,
//! Summary, Normal or Detailed.
//!
//! CDXC:SessionChat 2026-12-29 DECISION:
//! User (Q3651, GitHub issue #3265), asked whether new chats should be able to open in Summary too: "Yes, for 15.1". The on/off Default to Detailed view became this choice of three; Normal stays the default, and a chat whose view the user picked keeps it.
//!
//! CDXC:SettingsSync 2026-12-29 WHY:
//! The setting syncs between computers that may run an older Ghostex, which knows only `false` (Normal) and `true` (Detailed). So those two are still saved that way and only Summary is a new value, the word `summary`: an older computer opens such chats in Normal and hands the word back unchanged. Saving words for all three would open Detailed as Normal there, and rewriting every saved `false` would look like a new choice to sync. The words `normal` and `detailed` are read as well.

use serde_json::Value;

use crate::json::{opt, Opt};
use crate::J;

pub const SETTING_KEY: &str = "sessionChatDetailedView";

pub const SUMMARY: &str = "summary";
pub const NORMAL: &str = "normal";
pub const DETAILED: &str = "detailed";

/// The choices, in the order of a chat's View menu.
pub const OPTIONS: &[Opt] = &[
    opt("Summary", SUMMARY),
    opt("Normal", NORMAL),
    opt("Detailed", DETAILED),
];

/// The choice a value names, `None` for anything the setting doesn't take.
pub fn choice(value: &Value) -> Option<&'static str> {
    match value {
        Value::Bool(false) => Some(NORMAL),
        Value::Bool(true) => Some(DETAILED),
        Value::String(word) => OPTIONS
            .iter()
            .map(|option| option.value)
            .find(|choice| *choice == word.as_str()),
        _ => None,
    }
}

/// The choice a settings file's value makes: Normal when it holds none, or one a newer Ghostex
/// added.
pub fn from_setting(value: Option<&Value>) -> &'static str {
    value.and_then(choice).unwrap_or(NORMAL)
}

/// What the settings file holds for `choice`.
pub fn saved(choice: &str) -> Value {
    match choice {
        SUMMARY => Value::String(SUMMARY.to_string()),
        DETAILED => Value::Bool(true),
        _ => Value::Bool(false),
    }
}

/// Setting `key`'s saved value as people and agents name it: this setting's as its choice, every
/// other as it is.
pub fn named(key: &str, value: Value) -> Value {
    match choice(&value) {
        Some(choice) if key == SETTING_KEY => Value::String(choice.to_string()),
        _ => value,
    }
}

/// [`named`]'s way back: what the settings file holds for `value` of setting `key`.
pub fn as_saved(key: &str, value: Value) -> Value {
    match choice(&value) {
        Some(choice) if key == SETTING_KEY => saved(choice),
        _ => value,
    }
}

/// The default as the Help catalog names it.
pub(crate) fn named_default(key: &str) -> Option<&'static J> {
    (key == SETTING_KEY).then_some(&J::Str(NORMAL))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// What 15.0 saved still reads the same, and Normal and Detailed are still saved in the form
    /// 15.0 reads, so computers on both sides of the change agree.
    #[test]
    fn the_old_yes_and_no_stay_readable_both_ways() {
        assert_eq!(from_setting(Some(&json!(false))), NORMAL);
        assert_eq!(from_setting(Some(&json!(true))), DETAILED);
        assert_eq!(from_setting(None), NORMAL);
        assert_eq!(from_setting(Some(&json!("later"))), NORMAL);
        assert_eq!(saved(NORMAL), json!(false));
        assert_eq!(saved(DETAILED), json!(true));
        for option in OPTIONS {
            assert_eq!(from_setting(Some(&saved(option.value))), option.value);
        }
        assert_eq!(
            crate::default_value(SETTING_KEY)
                .map(|default| crate::ToJson::to_json(default).to_value()),
            Some(saved(NORMAL))
        );
    }

    #[test]
    fn other_settings_keep_their_values() {
        assert_eq!(named("chatUnsend", json!(true)), json!(true));
        assert_eq!(
            as_saved("sidebarView", json!("detailed")),
            json!("detailed")
        );
    }
}
