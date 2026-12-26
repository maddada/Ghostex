//! Turning things off from the rail's ⋯ menu: what each row's x does, what is off now, and what
//! turning it on again puts back. The desktop draws it (app/sidebar_rail/off.rs).
//!
//! CDXC:Sidebar 2026-12-27 DECISION:
//! User: "here in this menu please add x button to the left of the pin button, if i click it then it shows red for the x button so i click again to confirm removing it ok? / so if someoine wants to go thro and disable a bunch of extensinos or features of ghsotex very quick". So a row's x turns the thing off where it has a switch (a built-in extension's own switch, an installed extension's Enabled), and only hides it from the rail and ⋯ where it has none. Nothing is deleted: "Turned off" at the menu's end lists what was turned off here and turns each on again. A link has no switch and is really removed, with Undo. Extensions and Settings have no x, so the way to turn things on again always stays.
//! WHY: the list is beside `sidebarRailPins` rather than taking pins out, so turning a thing on puts its icon back where it was. A thing that has a switch counts as off only while that switch is off too, so turning it on in Settings > Extensions brings its row back by itself.

use ghostex_settings_catalog::built_in_extensions;
use serde_json::{Map, Value};

use crate::sidebar_rail::{
    rail_extension_pin_id, rail_item, rail_link_pin_id, RAIL_FOOT_ITEM, RAIL_ITEMS,
    RAIL_MENU_PANELS,
};

/// The settings key holding what was turned off from ⋯: each one's key, with whether turning it on
/// again turns its switch on too. Per computer, like the pins.
pub const RAIL_OFF_SETTINGS_KEY: &str = "sidebarRailOff";

/// The start of a menu panel's key (`panel:<id>`, `RAIL_MENU_PANELS`).
const RAIL_PANEL_PREFIX: &str = "panel:";

/// The key of the menu panel `id`.
pub fn rail_panel_key(id: &str) -> String {
    format!("{RAIL_PANEL_PREFIX}{id}")
}

/// The panel id of `key`, when it is a panel's.
pub fn rail_panel_id(key: &str) -> Option<&str> {
    key.strip_prefix(RAIL_PANEL_PREFIX)
        .filter(|id| !id.is_empty())
}

/// The built-in extension whose switch turns `key` on and off; `None` for one without a switch.
pub fn rail_switch(key: &str) -> Option<&'static str> {
    if let Some(panel) = rail_panel_id(key) {
        return match panel {
            crate::MENU_PANEL_DEV_SERVERS => Some("devServers"),
            crate::MENU_PANEL_RESOURCES => Some("resources"),
            _ => None,
        };
    }
    match key {
        "allAutomations" => Some("allAutomations"),
        "gbots" => Some(built_in_extensions::GBOTS),
        "hermes" => Some("bots"),
        "claude" => Some(built_in_extensions::CLAUDE_WEB),
        "codexWeb" => Some(built_in_extensions::CODEX_WEB),
        "hermesWeb" => Some(built_in_extensions::HERMES_WEB),
        "grok" => Some(built_in_extensions::GROK_WEB),
        "voiceCall" => Some(built_in_extensions::VOICE_AGENT),
        "freefall" => Some(built_in_extensions::FREEFALL),
        _ => None,
    }
}

/// Whether `key`'s row has an x.
pub fn rail_can_turn_off(key: &str) -> bool {
    if rail_link_pin_id(key).is_some() || rail_extension_pin_id(key).is_some() {
        return true;
    }
    if let Some(panel) = rail_panel_id(key) {
        return panel != crate::MENU_PANEL_EXTENSIONS;
    }
    key != RAIL_FOOT_ITEM && rail_item(key).is_some()
}

/// What the x on `key`'s row says the second click does. `running`: a call or Freefall is on.
pub fn rail_turn_off_hint(key: &str, running: bool) -> &'static str {
    if rail_link_pin_id(key).is_some() {
        return "Click twice to remove this link";
    }
    if rail_extension_pin_id(key).is_some() {
        return "Click twice to turn this extension off. Nothing is deleted.";
    }
    match key {
        "voiceCall" if running => "Click twice to turn it off. This ends your call.",
        "freefall" if running => "Click twice to turn it off. This stops Freefall.",
        "gbots" => "Click twice to turn it off. Your bots stop until you turn it on again.",
        "hermes" => "Click twice to turn it off. Your Hermes bots keep running.",
        "allAutomations" => "Click twice to turn it off. Your automations keep running.",
        "autopilot" => "Click twice to hide it here. Autopilot keeps running.",
        _ if rail_switch(key).is_some() => "Click twice to turn it off. Nothing is deleted.",
        _ => "Click twice to hide it here. Nothing is deleted.",
    }
}

fn switch_on(settings: &Map<String, Value>, id: &str) -> bool {
    built_in_extensions::enabled_with(id, |key| settings.get(key).and_then(Value::as_bool))
}

fn saved_off(settings: &Map<String, Value>) -> Map<String, Value> {
    settings
        .get(RAIL_OFF_SETTINGS_KEY)
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default()
}

/// Whether `key` was turned off here and still is. For an installed extension this says only that
/// it was turned off here: whether it is on is gxserver's to say.
pub fn rail_is_off(settings: &Map<String, Value>, key: &str) -> bool {
    settings
        .get(RAIL_OFF_SETTINGS_KEY)
        .and_then(Value::as_object)
        .is_some_and(|off| off.contains_key(key))
        && rail_switch(key).is_none_or(|id| !switch_on(settings, id))
}

/// Everything `rail_is_off` names, in the menu's order, installed extensions last.
pub fn rail_off_keys(settings: &Map<String, Value>) -> Vec<String> {
    let extensions = saved_off(settings);
    let extensions = extensions
        .keys()
        .filter(|key| rail_extension_pin_id(key).is_some())
        .cloned();
    let items = RAIL_ITEMS.iter().map(|item| item.key.to_string());
    let panels = RAIL_MENU_PANELS
        .iter()
        .map(|(_, _, panel)| rail_panel_key(panel));
    items
        .chain(panels)
        .chain(extensions)
        .filter(|key| rail_can_turn_off(key) && rail_is_off(settings, key))
        .collect()
}

/// The settings to save to turn `key` off.
pub fn rail_turn_off_patch(settings: &Map<String, Value>, key: &str) -> Map<String, Value> {
    let mut patch = Map::new();
    let switch = rail_switch(key).filter(|id| switch_on(settings, id));
    if let Some((setting, enables)) = switch.and_then(built_in_extensions::switch_key) {
        patch.insert(setting.to_string(), Value::Bool(!enables));
    }
    let mut off = saved_off(settings);
    off.insert(key.to_string(), Value::Bool(switch.is_some()));
    patch.insert(RAIL_OFF_SETTINGS_KEY.to_string(), Value::Object(off));
    patch
}

/// The settings to save to turn `key` on again: its switch too, when turning it off took that.
pub fn rail_turn_on_patch(settings: &Map<String, Value>, key: &str) -> Map<String, Value> {
    let mut patch = Map::new();
    let mut off = saved_off(settings);
    if off.remove(key) == Some(Value::Bool(true)) {
        if let Some((setting, enables)) = rail_switch(key).and_then(built_in_extensions::switch_key)
        {
            patch.insert(setting.to_string(), Value::Bool(enables));
        }
    }
    patch.insert(RAIL_OFF_SETTINGS_KEY.to_string(), Value::Object(off));
    patch
}
