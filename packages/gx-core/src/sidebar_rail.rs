//! The rail: the narrow column of pinnable icons at the window's left edge.
//! Which items exist, their ⋯ menu groups, the default pins, and how a pin, an unpin or a drag
//! changes `sidebarRailPins`. The desktop and the web build draw it (app/sidebar_rail/).
//!
//! CDXC:Sidebar 2026-11-20 DECISION:
//! User (rail page, Q4297 C; then the build brief for 11.12.0): "add a new static sidebar on Ghostex that allows the user to pin stuff there". A 40px rail of 20px icons at the window's left that stays when the sidebar hides. Pinned by default: Search, Notifications, Main Hub, Agents Hub, All Automations, Hermes, Claude and Grok Bot; everything else is under its ⋯ menu, each row with a pin ("Pin to rail"); pinned icons drag into any order; an unpinned row still opens on a click and its icon shows under a dashed line while its view is showing, then leaves. The account usage toggle sits at the rail's foot and is no pin.
//!
//! CDXC:Sidebar 2026-12-07 DECISION:
//! User: "please fully remove "Classic" rail style we don't need it just keep the newer one." The rail is the only sidebar layout: the Sidebar layout setting (`sidebarLayout`, Rail or Classic) and the Classic sidebar's top row (Toggle sidebar, Search and the bell) are gone, on the desktop and the web build. A settings file that still says `sidebarLayout` "classic" is read as usual and the key is ignored, so it opens on the rail. Supersedes the 2026-11-20 decisions on the Rail and Classic choice and the one-time switch of existing settings files to the rail.
//! SEE-ALSO: packages/settings-catalog/src/data/defaults.rs (`sidebarRailPins`, the same default list), apps/desktop/src/app/sidebar_rail/ (the renderer).

use serde_json::{Map, Value};

/// The settings key holding the pinned items' keys, top to bottom.
pub const RAIL_PINS_SETTINGS_KEY: &str = "sidebarRailPins";

/// The host command type of the rail's menu rows (pin, unpin, move, run).
pub const RAIL_COMMAND_TYPE: &str = "sidebarRail";

/// One thing the rail can show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RailItem {
    /// Stored in `sidebarRailPins`; never rename one.
    pub key: &'static str,
    pub label: &'static str,
    /// Its ⋯ menu group (`RAIL_MENU_GROUPS`).
    pub group: &'static str,
}

const fn item(key: &'static str, label: &'static str, group: &'static str) -> RailItem {
    RailItem { key, label, group }
}

/// The ⋯ menu's groups, in order.
///
/// CDXC:Sidebar 2026-11-22 DECISION:
/// User: remove Connect a Phone and Settings from the rail's ⋯ menu (they stay in the ☰ main menu)
/// and drop the now-empty "This computer" heading.
///
/// CDXC:Sidebar 2026-11-25 DECISION:
/// User: "please add by default settings as a button to the bottom of the left side rail of the app" and "please add theme to the 3 dots so i click on it and it shows the mini theming thingy we have", then picked from the rail-settings mockups: the gear fixed at the very bottom of the rail under the Account usage switch (Q4953 B); Theme in ⋯, opening the compact Theme editor beside ⋯ (its place: 2026-12-19 below), with a pin like every other row (Q4955), so it can sit on the rail too. The gear's own pin, and its row in ⋯ that brought an unpinned gear back, went on 2026-12-27 (`RAIL_FOOT_ITEM`).
///
/// CDXC:Sidebar 2026-12-19 DECISION:
/// User (screenshot of ⋯): "move the add ones under a line / and move theme up please / also let's please move the ones under "Tools" down here in the rail instead of under tools". Theme is the menu's first row, without the Appearance heading (supersedes Q4954 B of 2026-11-25); Extensions, Dev servers and Resources (`RAIL_MENU_PANELS`) left the ☰ menu's Tools submenu, which is gone, for rows after the General items; Add link… and Add separator end the menu under a line. Then: "please add labels for each section like you have for "Agents" there", so every section has its heading: General, Tools, Agents, Extensions, Links and Add (supersedes the 2026-12-13 removal of the Go to and Links headings).
pub const RAIL_MENU_GROUPS: [&str; 2] = ["General", "Agents"];

/// The groups of ⋯ in the order it lists them, each with its items. The new user's rail has Agents
/// first, and Agents Hub first in General (CDXC:Sidebar 2026-12-27 in
/// packages/settings-catalog/src/new_rail.rs).
pub fn rail_menu_groups(settings: &Map<String, Value>) -> Vec<(&'static str, Vec<RailItem>)> {
    let new = ghostex_settings_catalog::new_rail::started_new(settings);
    let mut groups = RAIL_MENU_GROUPS.map(|group| {
        let items = RAIL_ITEMS.iter().filter(|item| item.group == group);
        (group, items.copied().collect::<Vec<_>>())
    });
    if new {
        groups.reverse();
        for (_, items) in &mut groups {
            items.sort_by_key(|item| item.key != "agentsHub");
        }
    }
    groups.into()
}

/// The app's panels that are rows of ⋯ after the General items, under Tools, in order: each one's label, menu
/// icon and panel id. They open a panel beside ⋯ and are no rail items, so they have no pin: the
/// 2026-11-21 DECISION on `RAIL_ITEMS` keeps them off the rail itself.
pub const RAIL_MENU_PANELS: [(&str, &str, &str); 3] = [
    (
        "Installed extensions",
        "puzzle",
        crate::MENU_PANEL_EXTENSIONS,
    ),
    ("Dev servers", "world", crate::MENU_PANEL_DEV_SERVERS),
    ("Resources", "device-desktop", crate::MENU_PANEL_RESOURCES),
];

/// The Settings gear: always the rail's very last button, with the Account usage switch, which is no
/// item, always right above it. Its key in `sidebarRailPins`, which older versions read, changes
/// nothing.
///
/// CDXC:Sidebar 2026-12-27 DECISION:
/// User: "and in the rail let's please move docs and usage to be up with the others above in the rail, just keep usage at the bottom and keep usage always shown like setting (right abovesetting". So Docs and the Usage page's button are ordinary icons at the end of the upper ones, Docs then Usage: dragged, pinned, unpinned and tucked away like any other. The foot holds two buttons, the Account usage switch right above the gear, which are always there: never unpinned, tucked away or dragged, no right-click menu, no row in ⋯. With no account to show, the switch opens Settings › Accounts. Saved pins get the move once (`move_docs_and_usage_up_on_saved_rail_pins` in packages/settings-catalog). Supersedes Usage as "3rd from bottom" (2026-12-03, Q5862), Docs at the foot above it (2026-12-18, icon A) and the gear that could be unpinned (2026-11-25, Q4955).
pub const RAIL_FOOT_ITEM: &str = "settings";

/// Whether `key` is drawn at the rail's foot rather than among the pins.
pub fn is_rail_foot_item(key: &str) -> bool {
    key == RAIL_FOOT_ITEM
}

/// Classic and Flow, the two kinds of window: a click shows that one, and the one on screen is lit.
/// A click on Flow while it is lit goes back to Classic. Drawn only where Flow is on. While they stand first on the rail a line sets them apart
/// (apps/desktop/src/app/sidebar_rail/render.rs).
///
/// CDXC:Islands 2026-12-27 DECISION:
/// User: "let's please move classic to be unpinned in the rail (under the 3 dots)". Both are ordinary icons: pinned, unpinned, dragged and tucked away like the others. Flow starts first, Classic in ⋯; in a window that shows Classic its icon is under the dashed line, as any unpinned one that is on screen. For whoever had both buttons too, once (`pin_flow_on_saved_rail_pins` in packages/settings-catalog). Supersedes the two fixed buttons at the rail's top (2026-12-23).
///
/// CDXC:Islands 2026-12-28 DECISION:
/// User: "i think we agreed we toggle classic/flow by clicking on the button itself in the sidebar for now". So Flow's button goes there and back, and its tooltip says where. For someone whose Classic is off (a new user, new_rail.rs in packages/settings-catalog) a click on it in Flow does nothing.
pub const RAIL_CLASSIC_ITEM: &str = "classic";
pub const RAIL_FLOW_ITEM: &str = "flow";

/// Whether `key` is one of the two kinds of window.
pub fn is_rail_window_item(key: &str) -> bool {
    key == RAIL_CLASSIC_ITEM || key == RAIL_FLOW_ITEM
}

/// Flow's overview of every open pane, drawn while the window shows Flow: a click opens it, the next
/// one closes it, and it is lit meanwhile.
///
/// CDXC:Islands 2026-12-28 DECISION:
/// User, on the page "Flow: where the button for all panes goes": "rail". With a mouse there was nothing to click for the overview. So it is an icon of its own on the rail, first under Toggle sidebar (right under Flow where Flow is on the rail, so that Flow's button, which goes to Classic and back, stays under the pointer) and in view, for new users and once on every saved rail (`pin_all_panes_on_saved_rail_pins` in packages/settings-catalog), and unpinned, dragged and tucked away like the others; not in a pane's bar, whose buttons keep the order the user gave them, and without a switch of its own in Settings.
pub const RAIL_ALL_PANES_ITEM: &str = "allPanes";

/// Every item, in ⋯ menu order.
///
/// CDXC:Sidebar 2026-11-21 DECISION:
/// User: views on the rail "don't make sense", "even when I have a view open in the side panel, don't show it in the left-side rail"; the rail is for agents and hubs (Hermes, the Claude and Grok bots, Voice Call, All Automations, Main Hub, Agents Hub, Search). So the side panel views (Files, Changes, Browser, Project Board, Dev servers, Resources, Extensions) are no rail items: never an icon, not even while open, never a pin, and no Views group in ⋯ (coordinator's call; they stay in the side panel and their usual buttons). Notifications left too: the bell is in the sidebar's top bar. Saved pins of theirs are not read, and the desktop drops them from the settings file once (`drop_retired_rail_pins` in packages/settings-catalog). Supersedes the Views group and the Notifications row of the 2026-11-20 rail. Since 2026-11-26 the user's extensions' views are pinnable, app-wide ones only since 2026-12-10 (`RAIL_EXTENSION_PIN_PREFIX`); the built-in views stay off.
pub const RAIL_ITEMS: &[RailItem] = &[
    // First in ⋯ (CDXC:Sidebar 2026-12-19 on `RAIL_MENU_GROUPS`).
    item("theme", "Theme", "General"),
    item("search", "Search", "General"),
    // CDXC:Sessions 2026-11-27 DECISION: Search by Prompt left the rail with its window; the
    // Sessions search finds chats by what was said in them (gx-core quick_access/sessions.rs).
    item("agentsHub", "Agents Hub", "General"),
    item(RAIL_CLASSIC_ITEM, "Classic", "General"),
    item(RAIL_FLOW_ITEM, "Flow", "General"),
    item(RAIL_ALL_PANES_ITEM, "All panes", "General"),
    item("allAutomations", "All Automations", "General"),
    // CDXC:Achievements 2026-12-27 DECISION: User: "we need to have achievements in ghostex in the rail unpinned". Never pinned by default; a click opens the page in the work area (apps/desktop/src/app/native_achievements/).
    item("achievements", "Achievements", "General"),
    // CDXC:LivePages 2026-12-29 DECISION:
    // User, on a place for all Live pages: "yes put it as an icon in the rail"; then, with it built right under Search: "Pls put this one in rail under the 3 dots sub menu". So it is a row of ⋯ for everyone until it is pinned, never pinned by default or on saved pins. A click opens the page in the work area (apps/desktop/src/app/native_live_pages/).
    item("livePages", "Live pages", "General"),
    // Everything the agents made (apps/desktop/src/app/native_library/): a row of ⋯ until it is
    // pinned, as Live pages is. Media Gen's button below opens the same page with Media Gen on.
    item("library", "Library", "General"),
    item("commands", "Commands", "General"),
    // CDXC:RemoteMachines 2026-12-14 DECISION:
    // Devices opens Settings › Devices, the one home for computers and phones (Live page option A). Not pinned by default; it keeps the pin, drag and menu behavior of the other buttons so anyone can pin it from ⋯. The key stays `remote` so saved pins keep working. Supersedes the 2026-12-13 Remote rail page.
    item("remote", "Devices", "General"),
    // CDXC:RemoteScreen 2026-12-14 DECISION:
    // User (Q1567): "i want to have a "Remote screen" button in the rail when i click on it you show me a dropdown that lists the machines that have remote screen control availabe". Pinned by default and on saved pins once (`pin_remote_screen_on_saved_rail_pins` in packages/settings-catalog); drawn while another computer is saved. Its click opens a menu beside it: each connected computer with Remote screen on opens its screen; one that is off but can be switched from here offers Turn on.
    item("remoteScreen", "Remote screen", "General"),
    // CDXC:Sidebar 2026-12-03 DECISION:
    // User (Q5862 note, Q5863 "line"): "Should be pinned by default", with the line chart. On saved pins once (`pin_usage_on_saved_rail_pins` in packages/settings-catalog). Its place: `RAIL_FOOT_ITEM`, 2026-12-27.
    item("usage", "Usage", "General"),
    // CDXC:Storage 2026-12-16 DECISION:
    // User (Storage design page, approved): "a Storage button on the rail that opens a map of what fills each of your computers", next to Usage, "and only once the extension is installed". A hub page like Usage, so it fits the 2026-11-21 rule above. Pinned by default and on saved pins once (`pin_storage_on_saved_rail_pins` in packages/settings-catalog), drawn only while the Storage scanner is installed on this computer (`/api/storageState`, apps/desktop/src/app/native_storage/presence.rs); a click opens the Storage page in the work area (claude_web/place.rs `TakeoverPage::Storage`).
    // CDXC:Storage 2026-12-19 DECISION:
    // User: "also I don't see the way to check storage used". Until the scanner is installed, ⋯ lists Storage with "Install" (pinned or not) wherever this computer can install it; the row opens the Storage page, whose card installs it, and the button then takes its place on the rail.
    item("storage", "Storage", "General"),
    item("mediaGen", "Media Gen", "General"),
    // CDXC:GhostexDocs 2026-12-18 DECISION:
    // User: "we need to add ghostex docs as one of the default sidebar rail icons". Like Settings it opens a window of its own ("a popup just like settings"), so it never shows as on. Pinned by default and on saved pins once (`pin_docs_on_saved_rail_pins` in packages/settings-catalog). Its place: `RAIL_FOOT_ITEM`, 2026-12-27.
    item("docs", "Docs", "General"),
    item("settings", "Settings", "General"),
    item("hermes", "Hermes bots", "Agents"),
    // Shows only Autopilot's rows in the sidebar (CDXC:Autopilot 2026-12-05 in
    // sidebar_view/chief.rs `split_autopilot_rows`); drawn only while some computer has one.
    item("autopilot", "Autopilot", "Agents"),
    item("claude", "Claude", "Agents"),
    item("codexWeb", "Codex Web", "Agents"),
    item("hermesWeb", "Hermes Web", "Agents"),
    item("grok", "Grok Bot", "Agents"),
    item("voiceCall", "Voice Call", "Agents"),
    // CDXC:Freefall 2026-12-15 DECISION:
    // User: "show it as a new button in the rail i can click to activate this mode (similar ui to the voice agent we already have)". Pinned by default and on saved pins once (`pin_freefall_on_saved_rail_pins` in packages/settings-catalog), drawn only while the Freefall built-in extension is on (Mac, Linux and Windows). A click turns Freefall on or off; the button stays lit while it is on.
    item("freefall", "Freefall", "Agents"),
    // CDXC:HeyGhostex 2026-12-27 DECISION in apps/desktop/src/app/hey_ghostex/rail.rs: one click turns
    // Hey Ghostex on or off. Pinned by default and on saved pins once
    // (`pin_hey_ghostex_on_saved_rail_pins` in packages/settings-catalog); it stays in view for
    // whoever has set Hey Ghostex up. A page has no such button.
    item("heyGhostex", "Hey Ghostex", "General"),
];

/// A rail item, or a panel of its ⋯ menu, that belongs to an extension or a Settings page.
///
/// CDXC:Extensions 2026-12-27 DECISION:
/// User: "how do i access storage view where i see what is using how much? i installed the extension but i can't access it in settings i'm lost". Whatever has a page of its own gets Open in Settings, where it is installed or turned on, with a line that says where it lives from then on.
pub struct ExtensionPlace {
    /// The built-in extension's id, or the id of its Settings page.
    pub owner: &'static str,
    /// A `RAIL_ITEMS` key, or a `RAIL_MENU_PANELS` id.
    pub key: &'static str,
    /// What the app's search finds the page by besides its name; empty for a page it does not list
    /// (All Automations has a command of its own).
    pub search_words: &'static str,
}

const fn place(
    owner: &'static str,
    key: &'static str,
    search_words: &'static str,
) -> ExtensionPlace {
    ExtensionPlace {
        owner,
        key,
        search_words,
    }
}

/// The list of every GBot, a page of the sidebar.
///
/// CDXC:GBots 2026-12-30 DECISION:
/// User: "this way we can take away gbots from the rail". GBots stand among the projects (sidebar_view/gbots.rs), so the rail has no GBots button: the list opens from All GBots in the sidebar's menu and New GBot is in the menu beside New session (Q4033). Supersedes the button of 2026-12-10 (Q1210).
pub const GBOTS_PLACE: &str = "gbots";
pub const GBOTS_PLACE_LABEL: &str = "All GBots";

pub const EXTENSION_PLACES: &[ExtensionPlace] = &[
    place(
        "storage",
        "storage",
        "disk space usage what uses space using how much free up full drive clean up folders",
    ),
    place(
        "mediaGen",
        "mediaGen",
        "generate images pictures video sound audio voice music gallery",
    ),
    place(
        "achievements",
        "achievements",
        "badges trophies progress what have i done learn ghostex",
    ),
    place(
        "library",
        "library",
        "agents folder files made by agents pictures films sounds documents downloads find a file gallery",
    ),
    place(
        "livePages",
        "livePages",
        "visual pages html pages answers questions videos pictures starred browse all",
    ),
    place(GBOTS_PLACE, GBOTS_PLACE, "ghostex bots"),
    place("allAutomations", "allAutomations", ""),
    place("bots", "hermes", ""),
    place("claudeWeb", "claude", ""),
    place("codexWeb", "codexWeb", ""),
    place("hermesWeb", "hermesWeb", ""),
    place("grokWeb", "grok", ""),
    place("extensionsButton", crate::MENU_PANEL_EXTENSIONS, ""),
    place("devServers", crate::MENU_PANEL_DEV_SERVERS, ""),
    place("resources", crate::MENU_PANEL_RESOURCES, ""),
];

/// What the key of a built-in side panel view's place starts with; its extension id follows.
pub const SIDE_PANEL_VIEW_PLACE: &str = "view:";

/// Where every built-in side panel view is, for the line beside its Open button.
pub const SIDE_PANEL_VIEW_LINE: &str = "Also under + in the side panel.";

/// The place of the extension or Settings page `owner`.
pub fn extension_place(owner: &str) -> Option<&'static ExtensionPlace> {
    EXTENSION_PLACES.iter().find(|place| place.owner == owner)
}

/// Whether rail item `key` exists in this version: `false` while its extension is `unreleased` or
/// not made for this platform (packages/settings-catalog/src/data/official_extensions.rs). All
/// Automations, for now (CDXC:Automations 2026-12-27 there). Its pins are kept, not drawn.
pub fn rail_item_ready(key: &str) -> bool {
    EXTENSION_PLACES
        .iter()
        .find(|place| place.key == key)
        .is_none_or(|place| {
            ghostex_settings_catalog::built_in_extensions::available_on(
                place.owner,
                ghostex_settings_catalog::Platform::current(),
            )
        })
}

/// Where rail item or panel `key` is now, for the line beside its Open button.
pub fn rail_place_line(settings: &Map<String, Value>, key: &str) -> &'static str {
    if key == GBOTS_PLACE {
        return "Also in the sidebar's menu, as All GBots.";
    }
    let layout = rail_layout(settings);
    if crate::sidebar_rail_off::rail_is_off(settings, key) {
        "Hidden from the rail. Turn it on under Panels & menus."
    } else if !layout.contains(key) {
        "Also in the rail's ⋯ menu."
    } else if rail_kept(settings, &layout).contains(key) {
        "Also on the left rail."
    } else {
        "Also behind the arrow on the left rail."
    }
}

/// Pinned when `sidebarRailPins` is missing.
///
/// CDXC:Sidebar 2026-11-20 DECISION:
/// User (Q4318 B): with the rail on, the notifications bell sits in the sidebar's top bar at its top left, the corner Toggle sidebar left for the rail's foot. So the bell is no longer pinned by default; it stays in ⋯ for anyone who wants it on the rail too, and a saved `sidebarRailPins` that has it keeps it (coordinator's call).
pub const RAIL_DEFAULT_PINS: &[&str] = &[
    RAIL_FLOW_ITEM,
    RAIL_ALL_PANES_ITEM,
    "search",
    "heyGhostex",
    "allAutomations",
    "remoteScreen",
    "hermes",
    "autopilot",
    "claude",
    "grok",
    "codexWeb",
    // Like Claude, Grok and Codex Web: pinned, but drawn only while its built-in extension is on
    // (CDXC:Extensions 2026-12-13 in packages/settings-catalog/src/data/official_extensions.rs).
    "hermesWeb",
    // Drawn only while the Freefall built-in extension is on (CDXC:Freefall 2026-12-15 above).
    "freefall",
    // Drawn only while the Storage scanner is installed (CDXC:Storage 2026-12-16 above).
    "storage",
    // Media Gen gallery & quick generator (apps/desktop/src/app/native_media_gen/).
    "mediaGen",
    "docs",
    "usage",
    "settings",
];

/// The settings key holding the keys that stay in view while the rail's other icons are tucked away.
///
/// CDXC:Sidebar 2026-12-22 DECISION:
/// User: "i wanna live page with lots of options on how to show much less icons in the rail until i hit a button then like the rail shows more for a bit then automatically it closes that space"; then picked on that page (Q2309 to Q2318): 6 icons stay (Toggle sidebar, Search, Ask Ghostex AI, Agents Hub, an arrow and Settings), and a click on the arrow opens the other pinned icons in place, with ⋯. They close right after the user leaves the rail and what hangs on it (2026-12-30 in apps/desktop/src/app/sidebar_rail/fold.rs, instead of after a pick or 8 seconds), unless the arrow's second click pins them open (2026-12-27 there). The user chooses what stays by dragging across the arrow or with Keep in rail and Tuck away in an icon's right-click menu. A tucked icon that needs the user puts its dot on the arrow. The rest slides open in the panels' motion. This tucks away Docs, Usage and GBots, which earlier decisions keep on the rail by default: they are still pinned, one click further; the Account usage switch is always in view since 2026-12-27 (`RAIL_FOOT_ITEM`).
/// WHY: what stays is a list of its own beside `sidebarRailPins`, so the pins and their one-time steps mean what they always did, an older version shows every pin, and an icon that a new feature pins starts out tucked away.
pub const RAIL_KEPT_SETTINGS_KEY: &str = "sidebarRailKept";

/// What stays in view until the user chooses (`RAIL_KEPT_SETTINGS_KEY`). The same list is the
/// setting's default in packages/settings-catalog/src/data/defaults.rs.
///
/// CDXC:Sidebar 2026-12-27 DECISION:
/// User: "also please remove ghostex ai from sidebar i feel it doesn't need to be pinned in the rail or even ever shown in the rail since in the sidebar anyways / and unpin agents hub in the rail, it should be under the 3 dots". So Ghostex AI is no rail item at all, pinned or in ⋯, for anyone (a saved `mainHub` pin is dropped as the pins are read), and Agents Hub is a row of ⋯ until it is pinned. Agents Hub moves only on a rail nobody has changed: saved pins stay, and so does a saved choice to keep it in view (`rail_layout`). Supersedes both among the icons that stay, in the 2026-12-22 decision above, and the 2026-11-21 decision that showed Main Hub's button while the sidebar had no row for it.
pub const RAIL_DEFAULT_KEPT: &[&str] = &[RAIL_FLOW_ITEM, RAIL_ALL_PANES_ITEM, "search", "settings"];

/// What stays in view on a rail whose pins the user changed before choosing what stays: the
/// defaults of 2026-12-22 without Ghostex AI, and as many of the other top icons as they had (Classic,
/// Flow and All panes not counted: many computers don't draw them).
const RAIL_KEPT_BESIDE_SAVED_PINS: &[&str] = &[
    RAIL_FLOW_ITEM,
    RAIL_ALL_PANES_ITEM,
    "search",
    "agentsHub",
    "settings",
];
const RAIL_TOP_BESIDE_SAVED_PINS: usize = 2;

/// The item with `key`.
pub fn rail_item(key: &str) -> Option<RailItem> {
    RAIL_ITEMS.iter().copied().find(|item| item.key == key)
}

/// The start of a link's pin key (`link:<id>`): one of the user's own links (custom_links.rs).
///
/// CDXC:Sidebar 2026-11-22 DECISION:
/// User: "please allow pinning custom links that are added by the user to the rail". A link pins
/// like any rail item: Pin to rail and Unpin from rail on its ⋯ menu row (hover pin, or the row's
/// right-click menu), drag into any order among the other pins, Move up and Move down. Its pin is
/// `link:<id>` in `sidebarRailPins`, the same list, so the order is one order; the icon is the
/// site's icon once its page has been opened (the globe until then), the tooltip its name, and a
/// click opens its page. A pin whose link is gone is dropped when the pins are read, and removing
/// a link unpins it. Like the links (and `sidebarRailPins` itself), the pins stay on this computer.
pub const RAIL_LINK_PIN_PREFIX: &str = "link:";

/// The pin key of link `id`.
pub fn rail_link_pin_key(id: &str) -> String {
    format!("{RAIL_LINK_PIN_PREFIX}{id}")
}

/// The link id of pin `key`, when it is a link's.
pub fn rail_link_pin_id(key: &str) -> Option<&str> {
    key.strip_prefix(RAIL_LINK_PIN_PREFIX)
        .filter(|id| !id.is_empty())
}

/// The start of an extension view's pin key (`ext:<id>`): an installed extension with a side
/// panel view.
///
/// CDXC:Sidebar 2026-12-10 DECISION:
/// User (Q1164): "it can't be rail man, because rail is for stuff that's more general (App wide stuff mostly). the header above makes more sense … this extension is for the current project only"; then (Q1181, option A): "Each extension says its scope: an extension marks itself project or app-wide. Project ones (Mobile Emulators, Storybook…) live in the header only; app-wide ones (Tower, btop) can go on the rail." So only an enabled extension whose manifest `scope` is `app` (a sidebar extension's side panel by default) is a row under Extensions in ⋯, pinnable like a link, and a click opens or focuses its view in the side panel the way `ghostex extensions open` does; a project extension launches from the work area header only. Its pin is `ext:<id>` in `sidebarRailPins`, the same list and order as every other pin. A pin of an extension that is off, uninstalled or project-scoped is kept but not drawn, as a pinned Hermes is while bots are off. Supersedes the 2026-11-26 rule that offered every extension view on the rail ("please also allow me to pin views / extensions that are views … to the left rail").
pub const RAIL_EXTENSION_PIN_PREFIX: &str = "ext:";

/// The pin key of extension `id`'s view.
pub fn rail_extension_pin_key(id: &str) -> String {
    format!("{RAIL_EXTENSION_PIN_PREFIX}{id}")
}

/// The extension id of pin `key`, when it is an extension view's.
pub fn rail_extension_pin_id(key: &str) -> Option<&str> {
    key.strip_prefix(RAIL_EXTENSION_PIN_PREFIX)
        .filter(|id| !id.is_empty())
}

/// The start of a separator's key (`sep:<id>`): a thin horizontal divider line on the rail.
///
/// CDXC:Sidebar 2026-11-22 DECISION:
/// User: "Add separator" in any rail icon's right-click menu inserts a non-clickable thin line
/// right below that icon, draggable to reorder like icons, with its own right-click menu (Add
/// separator, Remove), saved and synced with `sidebarRailPins`.
pub const RAIL_SEPARATOR_PREFIX: &str = "sep:";

/// The rail key of separator `id`.
pub fn rail_separator_key(id: &str) -> String {
    format!("{RAIL_SEPARATOR_PREFIX}{id}")
}

/// Whether `key` is a rail separator (`sep:<id>`).
pub fn is_rail_separator_key(key: &str) -> bool {
    key.strip_prefix(RAIL_SEPARATOR_PREFIX)
        .is_some_and(|id| !id.is_empty())
}

/// The next unused separator key (`sep:1`, `sep:2`, …) not already in `pins`.
pub fn next_rail_separator_key<S: AsRef<str>>(pins: &[S]) -> String {
    let mut n: usize = 1;
    loop {
        let candidate = rail_separator_key(&n.to_string());
        if !pins.iter().any(|pin| pin.as_ref() == candidate) {
            return candidate;
        }
        n += 1;
    }
}

/// Whether `key` can be pinned: a rail item, a link, an extension's view, or a separator.
fn pinnable(key: &str) -> bool {
    rail_item(key).is_some()
        || rail_link_pin_id(key).is_some()
        || rail_extension_pin_id(key).is_some()
        || is_rail_separator_key(key)
}

/// The section of the rail where a pinned entry sits: top (below Toggle sidebar, above ⋯) or
/// bottom (above the foot's two buttons).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RailSection {
    Top,
    Bottom,
}

/// The sentinel entry inside `sidebarRailPins` separating top pins from bottom pins.
///
/// CDXC:Sidebar 2026-11-22 DECISION:
/// User: "please allow me to pin things bottom of the sidebar or top of the sidebar anywhere i
/// want there. i dont see separator that i can pin in the sidebar also please fix this too".
/// Keeping `sidebarRailPins` as a flat JSON string array with an optional `"slot:bottom"` marker
/// keeps older saved layouts working unchanged (arrays without the marker place all entries at the
/// top), lets older builds skip the marker cleanly, and preserves existing settings migrations
/// (`unpin_bell_from_saved_rail_pins`, `drop_retired_rail_pins`). When `bottom` is empty, the
/// marker is omitted on save so top-only layouts keep the exact same JSON shape.
pub const RAIL_BOTTOM_MARKER: &str = "slot:bottom";

/// The rail's pinned entries split into its top and bottom groups, each in top-to-bottom order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RailLayout {
    pub top: Vec<String>,
    pub bottom: Vec<String>,
}

impl RailLayout {
    /// Every pinned key across top then bottom, without the section marker.
    pub fn all(&self) -> Vec<String> {
        let mut all = Vec::with_capacity(self.top.len() + self.bottom.len());
        all.extend(self.top.iter().cloned());
        all.extend(self.bottom.iter().cloned());
        all
    }

    /// Whether `key` is pinned in either section.
    pub fn contains(&self, key: &str) -> bool {
        self.top.iter().any(|pin| pin == key) || self.bottom.iter().any(|pin| pin == key)
    }

    /// Which section and index within that section `key` sits at.
    pub fn position(&self, key: &str) -> Option<(RailSection, usize)> {
        if let Some(index) = self.top.iter().position(|pin| pin == key) {
            return Some((RailSection::Top, index));
        }
        self.bottom
            .iter()
            .position(|pin| pin == key)
            .map(|index| (RailSection::Bottom, index))
    }

    pub fn section(&self, section: RailSection) -> &[String] {
        match section {
            RailSection::Top => &self.top,
            RailSection::Bottom => &self.bottom,
        }
    }

    fn section_mut(&mut self, section: RailSection) -> &mut Vec<String> {
        match section {
            RailSection::Top => &mut self.top,
            RailSection::Bottom => &mut self.bottom,
        }
    }

    /// Next unused separator key (`sep:1`, `sep:2`, …) across both sections.
    pub fn next_separator_key(&self) -> String {
        next_rail_separator_key(&self.all())
    }

    /// This layout with `key` removed from both sections and, when `pinned`, appended to `section`.
    pub fn with_pin(&self, key: &str, section: RailSection, pinned: bool) -> Self {
        let mut next = self.without(key);
        if pinned && pinnable(key) {
            next.section_mut(section).push(key.to_string());
        }
        next
    }

    /// This layout with `key` removed from whichever section holds it.
    pub fn without(&self, key: &str) -> Self {
        Self {
            top: self
                .top
                .iter()
                .filter(|pin| pin.as_str() != key)
                .cloned()
                .collect(),
            bottom: self
                .bottom
                .iter()
                .filter(|pin| pin.as_str() != key)
                .cloned()
                .collect(),
        }
    }

    /// This layout with `new_key` inserted right after `after_key` in the same section (or appended
    /// to the top section when `after_key` is not pinned).
    pub fn insert_after(&self, after_key: &str, new_key: &str) -> Self {
        let mut next = self.without(new_key);
        if !pinnable(new_key) {
            return next;
        }
        match next.position(after_key) {
            Some((section, index)) => next
                .section_mut(section)
                .insert(index + 1, new_key.to_string()),
            None => next.top.push(new_key.to_string()),
        }
        next
    }

    /// This layout with `new_key` appended to `section`.
    pub fn push_in(&self, section: RailSection, new_key: &str) -> Self {
        self.with_pin(new_key, section, true)
    }

    /// This layout with `key` placed at `index` in `section` (counted in `section` without `key`).
    pub fn moved_in_section(&self, key: &str, section: RailSection, index: usize) -> Self {
        let mut next = self.without(key);
        if !pinnable(key) {
            return next;
        }
        let target = next.section_mut(section);
        let at = index.min(target.len());
        target.insert(at, key.to_string());
        next
    }

    /// This layout with `key` dropped before `target_index` in `target_section` (or at the end of
    /// `target_section` when `target_index >= section.len()`).
    pub fn dropped(&self, key: &str, target_section: RailSection, target_index: usize) -> Self {
        let to = match self.position(key) {
            Some((from_section, from_index))
                if from_section == target_section && from_index < target_index =>
            {
                target_index - 1
            }
            _ => target_index,
        };
        self.moved_in_section(key, target_section, to)
    }

    /// This layout with `key` moved to the end of `target_section`.
    pub fn move_to_section(&self, key: &str, target_section: RailSection) -> Self {
        self.with_pin(key, target_section, true)
    }

    /// Serializes this layout for `sidebarRailPins`. Omits `RAIL_BOTTOM_MARKER` when `bottom` is
    /// empty so top-only layouts keep the exact legacy array format.
    pub fn to_value(&self) -> Value {
        let mut entries: Vec<Value> = self
            .top
            .iter()
            .map(|key| Value::String(key.clone()))
            .collect();
        if !self.bottom.is_empty() {
            entries.push(Value::String(RAIL_BOTTOM_MARKER.to_string()));
            entries.extend(self.bottom.iter().map(|key| Value::String(key.clone())));
        }
        Value::Array(entries)
    }
}

/// The rail's pinned layout (top and bottom groups): known items, saved links, and separators,
/// each at most once across both groups.
pub fn rail_layout(settings: &Map<String, Value>) -> RailLayout {
    let Some(saved) = settings
        .get(RAIL_PINS_SETTINGS_KEY)
        .and_then(Value::as_array)
    else {
        let mut top: Vec<String> = RAIL_DEFAULT_PINS
            .iter()
            .map(|key| key.to_string())
            .collect();
        // Chosen to stay in view while it was still pinned by default (2026-12-27 above).
        let kept = settings.get(RAIL_KEPT_SETTINGS_KEY);
        let kept = kept.and_then(Value::as_array);
        if kept.is_some_and(|kept| kept.iter().any(|key| key == "agentsHub")) {
            let after_search = top
                .iter()
                .position(|key| key == "search")
                .map_or(0, |at| at + 1);
            top.insert(after_search, "agentsHub".to_string());
        }
        return RailLayout {
            top,
            bottom: Vec::new(),
        };
    };
    let links = crate::custom_links::custom_links_from_settings(settings);
    let mut layout = RailLayout::default();
    let mut in_bottom = false;
    for key in saved.iter().filter_map(Value::as_str) {
        if key == RAIL_BOTTOM_MARKER {
            in_bottom = true;
            continue;
        }
        let known = match rail_link_pin_id(key) {
            Some(id) => links.iter().any(|link| link.id == id),
            None => {
                rail_item(key).is_some()
                    || rail_extension_pin_id(key).is_some()
                    || is_rail_separator_key(key)
            }
        };
        if known && !layout.contains(key) {
            let target = if in_bottom {
                &mut layout.bottom
            } else {
                &mut layout.top
            };
            target.push(key.to_string());
        }
    }
    layout
}

/// Which icons stay in view; every other pinned one is tucked away behind the rail's arrow.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RailKept(Vec<String>);

impl RailKept {
    pub fn contains(&self, key: &str) -> bool {
        self.0.iter().any(|kept| kept == key)
    }

    /// This list with `key` kept in view or tucked away.
    pub fn with(&self, key: &str, kept: bool) -> Self {
        let mut keys: Vec<String> = self.0.iter().filter(|k| *k != key).cloned().collect();
        if kept {
            keys.push(key.to_string());
        }
        Self(keys)
    }

    /// Serializes this list for `sidebarRailKept`.
    pub fn to_value(&self) -> Value {
        rail_pins_value(&self.0)
    }
}

/// The icons that stay in view. Until the user chooses, that is `RAIL_DEFAULT_KEPT`, and a rail
/// without some of its top icons keeps its first other ones instead, so it never shrinks to the
/// arrow alone.
pub fn rail_kept(settings: &Map<String, Value>, layout: &RailLayout) -> RailKept {
    if let Some(saved) = settings
        .get(RAIL_KEPT_SETTINGS_KEY)
        .and_then(Value::as_array)
    {
        return RailKept(
            saved
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect(),
        );
    }
    let list = |keys: &[&str]| keys.iter().map(|key| key.to_string()).collect::<Vec<_>>();
    let pins_saved = settings
        .get(RAIL_PINS_SETTINGS_KEY)
        .is_some_and(Value::is_array);
    if !pins_saved {
        return RailKept(list(RAIL_DEFAULT_KEPT));
    }
    let mut kept = list(RAIL_KEPT_BESIDE_SAVED_PINS);
    let of_top = |kept: &[String]| {
        layout
            .top
            .iter()
            .filter(|key| {
                kept.contains(key)
                    && !is_rail_foot_item(key)
                    && !is_rail_window_item(key)
                    && *key != RAIL_ALL_PANES_ITEM
            })
            .count()
    };
    for key in &layout.top {
        if of_top(&kept) >= RAIL_TOP_BESIDE_SAVED_PINS {
            break;
        }
        if !kept.contains(key) && !is_rail_separator_key(key) && !is_rail_foot_item(key) {
            kept.push(key.clone());
        }
    }
    RailKept(kept)
}

impl RailLayout {
    /// Where a drop at the end of `section`'s kept (or tucked away) icons lands: right after the
    /// last of them. Without any, the kept ones start the section and the tucked ones end it.
    pub fn end_index(&self, section: RailSection, kept: &RailKept, in_view: bool) -> usize {
        let keys = self.section(section);
        keys.iter()
            .rposition(|key| kept.contains(key) == in_view)
            .map_or(if in_view { 0 } else { keys.len() }, |index| index + 1)
    }

    /// This layout with the pinned `key` last among its section's kept icons (`in_view`), or first
    /// among its tucked away ones: right beside the arrow either way. An item at the rail's foot
    /// has its place there and stays.
    pub fn moved_beside_arrow(&self, key: &str, kept: &RailKept, in_view: bool) -> Self {
        let Some((section, _)) = self.position(key).filter(|_| !is_rail_foot_item(key)) else {
            return self.clone();
        };
        let without = self.without(key);
        let index = if in_view {
            without.end_index(section, kept, true)
        } else {
            let keys = without.section(section);
            keys.iter()
                .position(|key| !kept.contains(key))
                .unwrap_or(keys.len())
        };
        without.moved_in_section(key, section, index)
    }
}

/// The pinned items' keys, top to bottom across both groups: known items, saved links, and
/// separators, each once.
pub fn rail_pins(settings: &Map<String, Value>) -> Vec<String> {
    rail_layout(settings).all()
}

/// `pins` with `key` pinned (at the end) or unpinned.
pub fn rail_pins_with<S: AsRef<str>>(pins: &[S], key: &str, pinned: bool) -> Vec<String> {
    let mut next: Vec<String> = pins
        .iter()
        .map(|pin| pin.as_ref().to_string())
        .filter(|pin| pin != key)
        .collect();
    if pinned && pinnable(key) {
        next.push(key.to_string());
    }
    next
}

/// `pins` with `new_key` inserted right after `after_key` (or at the end when `after_key` is not in
/// `pins`).
pub fn rail_pins_insert_after<S: AsRef<str>>(
    pins: &[S],
    after_key: &str,
    new_key: &str,
) -> Vec<String> {
    let mut next: Vec<String> = pins
        .iter()
        .map(|pin| pin.as_ref().to_string())
        .filter(|pin| pin != new_key)
        .collect();
    if !pinnable(new_key) {
        return next;
    }
    let at = next
        .iter()
        .position(|pin| pin == after_key)
        .map_or(next.len(), |index| index + 1);
    next.insert(at, new_key.to_string());
    next
}

/// `pins` with `key` moved to `index` (counted in the list without it), pinning it there when it
/// was not pinned (a ⋯ row dropped on the rail).
pub fn rail_pins_moved<S: AsRef<str>>(pins: &[S], key: &str, index: usize) -> Vec<String> {
    let mut next: Vec<String> = pins.iter().map(|pin| pin.as_ref().to_string()).collect();
    if !pinnable(key) {
        return next;
    }
    next.retain(|pin| pin != key);
    next.insert(index.min(next.len()), key.to_string());
    next
}

/// `pins` with the pinned `key` dropped on the pin at `target` (an index into `pins`; `pins.len()`
/// drops it after the last one): it takes that pin's place, before it, whichever way it moved.
pub fn rail_pins_dropped<S: AsRef<str>>(pins: &[S], key: &str, target: usize) -> Vec<String> {
    let Some(from) = pins.iter().position(|pin| pin.as_ref() == key) else {
        return rail_pins_moved(pins, key, target);
    };
    // `rail_pins_moved` counts in the list without the dragged pin, where everything after it
    // sits one place higher.
    let to = if from < target { target - 1 } else { target };
    rail_pins_moved(pins, key, to)
}

/// `pins` as the settings value.
pub fn rail_pins_value<S: AsRef<str>>(pins: &[S]) -> Value {
    Value::Array(
        pins.iter()
            .map(|key| Value::String(key.as_ref().to_string()))
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const PINS: &[&str] = &["search", "notifications", "docs"];

    #[test]
    fn a_pin_dropped_on_a_later_pin_takes_its_place() {
        assert_eq!(
            rail_pins_dropped(PINS, "search", 2),
            ["notifications", "search", "docs"]
        );
        assert_eq!(
            rail_pins_dropped(PINS, "search", 1),
            ["search", "notifications", "docs"]
        );
    }

    #[test]
    fn a_pin_dropped_on_an_earlier_pin_takes_its_place() {
        assert_eq!(
            rail_pins_dropped(PINS, "docs", 0),
            ["docs", "search", "notifications"]
        );
    }

    #[test]
    fn a_pin_dropped_after_the_last_one_ends_the_rail() {
        assert_eq!(
            rail_pins_dropped(PINS, "search", PINS.len()),
            ["notifications", "docs", "search"]
        );
    }

    #[test]
    fn pins_keep_known_keys_once() {
        let mut settings = Map::new();
        settings.insert(
            RAIL_PINS_SETTINGS_KEY.to_string(),
            serde_json::json!(["claude", "nope", "claude", "grok"]),
        );
        assert_eq!(rail_pins(&settings), ["claude", "grok"]);
        assert_eq!(rail_pins(&Map::new()), RAIL_DEFAULT_PINS);
    }

    #[test]
    fn extension_view_pins_are_kept_in_order() {
        let mut settings = Map::new();
        settings.insert(
            RAIL_PINS_SETTINGS_KEY.to_string(),
            serde_json::json!(["search", "ext:mobile-pane", "ext:", "claude"]),
        );
        assert_eq!(
            rail_pins(&settings),
            ["search", "ext:mobile-pane", "claude"]
        );
        assert_eq!(
            rail_extension_pin_id("ext:mobile-pane"),
            Some("mobile-pane")
        );
        assert_eq!(rail_extension_pin_key("mobile-pane"), "ext:mobile-pane");
        assert_eq!(
            rail_pins_with(PINS, "ext:mobile-pane", true),
            ["search", "notifications", "docs", "ext:mobile-pane"]
        );
    }

    #[test]
    fn pinning_adds_at_the_end_and_unpinning_removes() {
        assert_eq!(
            rail_pins_with(PINS, "grok", true),
            ["search", "notifications", "docs", "grok"]
        );
        assert_eq!(
            rail_pins_with(PINS, "search", false),
            ["notifications", "docs"]
        );
    }
}
