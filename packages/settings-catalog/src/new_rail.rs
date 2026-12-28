//! The rail a new user starts with. The rail of everyone else is gx-core's (`RAIL_DEFAULT_PINS`
//! and `RAIL_DEFAULT_KEPT` in sidebar_rail.rs) until they change it.
//!
//! CDXC:Sidebar 2026-12-27 DECISION:
//! User, who set it up on the page "The rail for new users": on the rail Search and Devices; behind the arrow Flow, Media Gen, Docs and Usage; in ⋯, in this order, Voice Call, Agents Hub, Theme, Commands, Storage, Dev servers and Resources; everything else off, Classic, Remote screen and Autopilot too. The arrow and ⋯ stay two levels ("keep"). It is only for new users: a rail from before stays as it is. All Automations was off on the page as well; it has no button until it is released, and its place is chosen then. Hey Ghostex came after the page and is where its own decision puts it (CDXC:HeyGhostex 2026-12-27 in apps/desktop/src/app/hey_ghostex/rail.rs): behind the arrow until it is set up. All panes came after it too, first on the rail (CDXC:Islands 2026-12-28 on gx-core `RAIL_ALL_PANES_ITEM`). Live pages came later still, and is behind the arrow (CDXC:LivePages 2026-12-29 on gx-core `RAIL_ITEMS`).
//! WHY: it is saved at the first start of an install, where Flow is turned on (`flow::seed_new_install`), rather than read from the defaults, because an install from before that never changed its rail reads the defaults. The items that have a switch of their own (GBots, Claude and the like) are pinned: they are drawn once their switch is on, behind the arrow.

use serde_json::{json, Map, Value};

/// Saved with the rail of a new user. ⋯ has another order then (gx-core `rail_menu_groups`), and
/// Reset all settings brings this rail back.
pub const NEW_RAIL_KEY: &str = "sidebarRailStartedNew";

/// Whether this install started with the new user's rail.
pub fn started_new(settings: &Map<String, Value>) -> bool {
    settings.get(NEW_RAIL_KEY) == Some(&Value::Bool(true))
}

/// The new user's rail, over whatever `settings` has.
pub fn apply(settings: &mut Map<String, Value>) {
    let rail = json!({
        NEW_RAIL_KEY: true,
        "sidebarRailPins": [
            "allPanes", "search", "remote",
            "flow", "livePages", "mediaGen", "docs", "usage", "heyGhostex",
            "gbots", "remoteScreen", "hermes", "autopilot", "claude", "grok", "codexWeb",
            "hermesWeb", "freefall", "settings",
        ],
        "sidebarRailKept": ["allPanes", "search", "remote", "settings"],
        // Those without a switch of their own (gx-core sidebar_rail_off.rs).
        "sidebarRailOff": { "classic": false, "remoteScreen": false, "autopilot": false },
    });
    if let Value::Object(rail) = rail {
        settings.extend(rail);
    }
}

/// The first start of an install. `ran_before` as for `flow::seed_new_install`.
pub fn seed_new_install(settings: &mut Map<String, Value>, ran_before: bool) {
    if !ran_before && !settings.contains_key("sidebarRailPins") {
        apply(settings);
    }
}
