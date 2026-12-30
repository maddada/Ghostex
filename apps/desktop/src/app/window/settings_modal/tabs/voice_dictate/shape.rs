//! How many rows Settings > Dictation has, by its answers alone: for the first visit ever, whose
//! skeletons would else be a guess. It gives the numbers that the drawn page remembers itself
//! ([`VoiceAgentTab::dictate_rows`]), and nothing else of an answer.
use super::super::super::saves::TOOLS_ENDPOINT;
use super::*;

/// One read: its path, its parameters and its answer, `None` when it failed.
pub(crate) type Answered = (&'static str, Value, Option<Value>);

/// The engine and what stands in its way, without the keys: the page's own read opens a saved key,
/// and a Mac may ask for the Keychain then. A gxserver that doesn't know this one yet refuses.
pub(super) const SHAPE: &str = "/api/readDictateShape";

/// The next read after those that ended; `None` when there is no other.
pub(crate) fn next_read(answered: &[Answered]) -> Option<(&'static str, Value)> {
    match answered {
        [] => Some((SHAPE, json!({}))),
        [(_, _, Some(answer))] if hex_installed(answer) => Some((
            TOOLS_ENDPOINT,
            json!({ "action": "setupState", "tool": "hex", "includeRemovable": true }),
        )),
        _ => None,
    }
}

/// Every list whose length these answers give, for `SettingsStore::remember_rows`.
pub(crate) fn shape(answered: &[Answered]) -> Vec<(&'static str, usize)> {
    let Some((_, _, Some(answer))) = answered.first() else {
        return Vec::new();
    };
    let Some(engine) = answer["settings"]["engine"].as_str() else {
        return Vec::new();
    };
    let hex = &answer["hex"];
    let offered = VoiceAgentTab::hex_offered(answer);
    let has_hex_row = engine == "hex" && offered;
    let setting_up = hex["setupPercent"].as_u64().is_some();
    let has_models = (hex["models"].as_array()).is_some_and(|models| !models.is_empty());
    let one_line = hex["state"] == "ready"
        && !setting_up
        && has_models
        && hex["problem"]["message"].as_str().is_none();
    let superwhisper = answer["superwhisper"]["available"] == true || engine == "superwhisper";
    let mut rows = vec![
        (
            HEX_LINES,
            match (has_hex_row, one_line) {
                (false, _) => 0,
                (true, true) => 1,
                (true, false) => 2,
            },
        ),
        (KEY_ROWS, usize::from(matches!(engine, "openai" | "xai"))),
        (LANGUAGE_ROWS, usize::from(engine != "superwhisper")),
        (HEX_CHOICES, usize::from(offered || engine == "hex")),
        (SUPERWHISPER_CHOICES, usize::from(superwhisper)),
    ];
    let removable = match answered.get(1) {
        Some((_, _, Some(state))) => Some(state["removableBytes"].as_u64().is_some()),
        // It may have a row: unknown.
        Some((_, _, None)) => None,
        None => Some(false),
    };
    rows.extend(removable.map(|removable| {
        let shown = removable && has_hex_row && !setting_up;
        (REMOVE_ROWS, usize::from(shown))
    }));
    rows
}
