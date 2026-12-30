//! Which buttons Settings > Voice Agent and the key row of Settings > Dictation have, before either
//! was ever opened: the numbers that the page remembers itself (`remember_buttons`).
use super::*;
use serde_json::Value;

/// The page's own read opens a saved key, and a Mac may ask for the Keychain then.
pub(crate) const SHAPE: &str = "/api/readVoiceAgentShape";

/// For `SettingsStore::remember_rows`; nothing when `answer` says nothing.
pub(crate) fn shape(answer: &Value) -> Vec<(&'static str, usize)> {
    let Some(keys) = answer["keys"].as_object() else {
        return Vec::new();
    };
    let has = |yes: &Value| *yes == true;
    let mut rows: Vec<_> = KEY_BUTTONS
        .iter()
        .map(|(provider, list)| {
            let key = keys.get(provider.id()).is_some_and(has);
            (*list, key_buttons(key))
        })
        .collect();
    rows.push((SIGN_IN_BUTTON, usize::from(has(&answer["offersSignIn"]))));
    rows.push((FORGET_BUTTON, usize::from(has(&answer["remembers"]))));
    rows
}
