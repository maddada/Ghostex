//! The one list of Settings pages, by the id the settings file, the open message and
//! `ghostex settings open --tab` use.
//!
//! CDXC:Settings 2026-12-24 WHY: the `ghostex` CLI and the desktop's open command each trusted a hand-kept copy of these ids in gx-core, and ten new pages (Agent Permissions, Chat Box, Media Gen and others) were never added to it, so `ghostex settings open` refused them and every setting on them. The desktop now fails to compile when a `SettingsTabId` is missing here, so a new page can't be forgotten.
//! SEE-ALSO: apps/desktop/src/app/window/settings_modal/model.rs (`SettingsTabId`), packages/gx-core/src/renderer_commands/verbs.rs (`openSettings`), server/src/ghostex_cli/settings.rs.

/// Every Settings page's id, in rail order.
pub const SETTINGS_PAGES: &[&str] = &[
    "updates",
    "experience",
    "theme",
    "sidebarLook",
    "sidebar",
    crate::pages::FLOW_PAGE,
    "broadcastMode",
    "chat",
    "chatBox",
    "chatTranscript",
    "boosts",
    "terminal",
    "tools",
    "browser",
    "projects",
    "hotkeys",
    "dictation",
    "voiceAgent",
    "agents",
    "backgroundModel",
    "mediaGen",
    "coordinators",
    "permissions",
    "autopilot",
    "secrets",
    "integrations",
    "browserUse",
    "computerUse",
    "grokBot",
    "accounts",
    "remote",
    "easyConnect",
    "remoteScreen",
    "outsideApps",
    "sync",
    "collab",
    "sharing",
    "macPermissions",
    "notifications",
    "system",
    "extensions",
    "workspaces",
    "cloudBoxes",
    "connectors",
    "actions",
    "openTargets",
    "beads",
    "storage",
    "grokWeb",
    "freefall",
    "gxAir",
    "osIntegration",
    "debugging",
    "about",
];

/// `(old id, the page it opens now)`: ids of pages that were renamed, split or merged, which saved
/// navigation, links and commands still carry.
pub const OLD_SETTINGS_PAGES: &[(&str, &str)] = &[
    ("settings", "chat"),
    ("interface", "theme"),
    ("voice", "dictation"),
    ("security", "permissions"),
    // The Devices group's name, which opens its first page.
    ("devices", "remote"),
    // Rows of General and Browser since 2026-12-28 (CDXC:Settings in layout.rs): the ids are
    // still their sections', so the page opens at them.
    ("textFonts", "experience"),
    ("sizeZoom", "experience"),
    ("windowLayout", "experience"),
    ("browserProfiles", "browser"),
    // Parts of Your devices and Ways to connect since 2026-12-28 (CDXC:Settings in
    // pages/remote.rs): the ids are still their sections'.
    ("remoteMachines", "remote"),
    ("currentMachine", "remote"),
    ("tailscale", "easyConnect"),
    ("remoteAdvanced", "easyConnect"),
];

/// The page `id` opens: itself, or what an old id became. `None` when there is no such page.
pub fn settings_page(id: &str) -> Option<&'static str> {
    let current = OLD_SETTINGS_PAGES
        .iter()
        .find(|(old, _)| *old == id)
        .map_or(id, |(_, page)| *page);
    SETTINGS_PAGES.iter().copied().find(|page| *page == current)
}

/// Whether [`SETTINGS_PAGES`] lists `id`, usable in a compile-time check.
pub const fn is_settings_page(id: &str) -> bool {
    let mut page = 0;
    while page < SETTINGS_PAGES.len() {
        if same_text(SETTINGS_PAGES[page].as_bytes(), id.as_bytes()) {
            return true;
        }
        page += 1;
    }
    false
}

const fn same_text(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut index = 0;
    while index < left.len() {
        if left[index] != right[index] {
            return false;
        }
        index += 1;
    }
    true
}
