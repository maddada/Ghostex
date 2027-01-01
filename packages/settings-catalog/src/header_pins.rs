//! Which controls at the top of a chat are pinned there; the others are rows of its three dots.
//! The header, a pane's bar in Ghostex Flow and Customize (Settings > Extensions > Panels & menus)
//! read and write the same pins.

use serde_json::{Map, Value};

/// The setting: an object of control key → pinned. One it does not name takes its default.
pub const HEADER_PINS_KEY: &str = "workareaHeaderPins";

/// The retired switch of the Session details panel extension (CDXC:SessionDetails 2026-11-27 in
/// data/official_extensions.rs).
const RETIRED_SESSION_DETAILS_HIDDEN_KEY: &str = "sessionDetailsPanelHidden";

/// The controls that can be pinned, in the order they stand there, and whether they are at first.
///
/// CDXC:Titlebar 2026-12-27 DECISION:
/// User: "also let's please unpin the open and commit buttons so they're in the 3 dots". Only the default: a saved pin, on or off, stays. Supersedes their place in the header in the 2026-11-19 decision in apps/desktop/src/app/render/workarea_header/header_pins.rs, in Classic and in a pane's bar in Ghostex Flow.
pub const HEADER_PINS: [(&str, bool); 10] = [
    ("voice", false),
    ("start", true),
    ("open", false),
    ("commit", false),
    ("sessionDetails", true),
    ("share", false),
    ("popout", false),
    // Only a pane's bar in Ghostex Flow has it.
    ("newPane", true),
    ("bottomPanel", true),
    ("sidePanel", true),
];

/// Whether the control `key` can be pinned and starts pinned.
pub fn pinned_by_default(key: &str) -> bool {
    HEADER_PINS.contains(&(key, true))
}

/// Whether the control `key` is pinned in `settings`.
///
/// CDXC:SessionDetails 2026-11-27 DECISION:
/// User: "we can't disable session details panel and it's no longer shown in extensions, but it can be removed from the top if someone wants". Someone who had turned the Session details panel extension off (`sessionDetailsPanelHidden` true) and never pinned or unpinned the button starts with it unpinned: off the header, still in its ⋯ menu.
pub fn header_pinned(settings: &Map<String, Value>, key: &str) -> bool {
    if !HEADER_PINS.iter().any(|(pin, _)| *pin == key) {
        return false;
    }
    let saved = settings
        .get(HEADER_PINS_KEY)
        .and_then(|pins| pins.get(key))
        .and_then(Value::as_bool);
    saved.unwrap_or_else(|| {
        let turned_off = key == "sessionDetails"
            && settings.get(RETIRED_SESSION_DETAILS_HIDDEN_KEY) == Some(&Value::Bool(true));
        !turned_off && pinned_by_default(key)
    })
}

/// The pins of `settings` with the control `key` pinned or not.
pub fn with_header_pin(settings: &Map<String, Value>, key: &str, pinned: bool) -> Value {
    let pins = settings.get(HEADER_PINS_KEY).and_then(Value::as_object);
    let mut pins = pins.cloned().unwrap_or_default();
    pins.insert(key.to_string(), Value::Bool(pinned));
    Value::Object(pins)
}

/// The start of a view's key among the pins: `view:<slug>`.
const VIEW_PIN_PREFIX: &str = "view:";

/// Whether the view `slug` is pinned to the bar of a pane in Ghostex Flow. None is at first.
///
/// CDXC:Islands 2026-12-28 DECISION:
/// User, of the menu of New pane: "allow me to pin from here to the top bar if someone wants". So a view is pinned beside the bar's other controls, with the same words and in the same setting, which Classic's header leaves alone, for its views have tabs.
pub fn view_pinned(settings: &Map<String, Value>, slug: &str) -> bool {
    let pins = settings.get(HEADER_PINS_KEY);
    let pin = pins.and_then(|pins| pins.get(format!("{VIEW_PIN_PREFIX}{slug}")));
    pin == Some(&Value::Bool(true))
}

/// The pins of `settings` with the view `slug` pinned or not.
pub fn with_view_pin(settings: &Map<String, Value>, slug: &str, pinned: bool) -> Value {
    with_header_pin(settings, &format!("{VIEW_PIN_PREFIX}{slug}"), pinned)
}

/// Whether any view is pinned.
pub fn any_view_pinned(settings: &Map<String, Value>) -> bool {
    let pins = settings.get(HEADER_PINS_KEY).and_then(Value::as_object);
    let mut pins = pins.into_iter().flatten();
    pins.any(|(key, pin)| key.starts_with(VIEW_PIN_PREFIX) && *pin == Value::Bool(true))
}
