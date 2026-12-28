//! The pages the old General page split into, each with the search sections it renders.
//!
//! CDXC:Settings 2026-10-29 DECISION:
//! User (Q5, "tiers"): General is gone. Each of its rail groups is a Settings page of its own (Chat,
//! Sidebar & Sessions, Terminal, Notifications, Files & Links, Power & Sleep), listed in the rail's
//! App tier with Theme and Hotkeys; the Setup tier holds Agents, Accounts, Integrations, Remote,
//! Projects and About; Extensions and its folded pages stay at the bottom. (The App and Setup tiers
//! are superseded by the labelled groups of CDXC:Settings 2026-11-11 at `RailTier` in model.rs.) Q7: the Tools group is
//! called Files & Links. Q8: the Terminal page is always in the rail. The old Advanced group is
//! gone too: Sleeping Sessions joined Sidebar & Sessions and Experimental moved to About. Q6 ("keep
//! mode", superseded the same day by the Advanced fold, CDXC:Settings 2026-10-29 in
//! data/sections.rs): advanced rows fold at the bottom of each page. A group's id
//! is its page's tab id (`SettingsTabId::id`), and `settings` still opens the first page, Chat.
//! SEE-ALSO: apps/desktop/src/app/window/settings_modal/model.rs (`SettingsTabId::RAIL_ORDER`, `general_page`).

/// A page the General page split into, and the search sections it renders, in rendered order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GeneralGroup {
    pub id: &'static str,
    pub title: &'static str,
    pub sections: &'static [&'static str],
}

/// One of the General pages, in rail order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NavItem {
    pub id: &'static str,
    pub title: &'static str,
}

/// Which search sections each General page renders, in rendered order. Single-section pages
/// keep using that section's own search result (no separate page-title match). `appearance` is
/// Themes, which keeps its own tab (`theme`).
///
/// CDXC:Settings 2026-12-28 DECISION:
/// User, on the General page with its two rows: "very empty settings page please tell me best options abut this", then picked "A. General becomes the start page" and "Yes, as in the list" for the other near-empty pages (Q3364, Q3365). General holds the language, the terminal question, the app's font and Scale under Text and size, and When your computer starts (from Power & Sleep); Text & Fonts, Size & Zoom and Window & Layout are gone, and their rare rows are in General's Power User Flags. Browser Profiles is Browser's last group, and Debugging shows its two rows without a fold. The old page ids still open where their rows went (`OLD_SETTINGS_PAGES`). Supersedes the four Interface pages of 2026-11-18, the Browser Profiles page of 2026-12-06, and When your computer starts standing first on Power & Sleep (2026-11-06).
pub const GENERAL_GROUPS: &[GeneralGroup] = &[
    group(
        "experience",
        "General",
        &[
            "experience",
            "textFonts",
            "sizeZoom",
            "computerStartup",
            "windowLayout",
        ],
    ),
    group("appearance", "Interface", &["theming"]),
    group("chat", "Chat", &["chat", "markedHandovers"]),
    // CDXC:Settings 2026-12-10 (general/chat.rs `chat_box`): Chat Box and Chat Transcript, right after Chat.
    group("chatBox", "Chat Box", &["chatBox"]),
    group("chatTranscript", "Chat Transcript", &["chatTranscript"]),
    // CDXC:Settings 2026-12-07 (general/sidebar.rs `sidebar_look`): the Sidebar page, right before Sessions.
    group("sidebarLook", "Sidebar", &["sidebarLook"]),
    group(
        "sidebar",
        "Sessions",
        &[
            "sidebar",
            "spaces",
            "sessionCards",
            "sidebarTags",
            "sleepingSessions",
        ],
    ),
    group(
        "terminal",
        "Terminal",
        &[
            "terminal",
            "terminalColours",
            "terminalText",
            "terminalWidth",
            "terminalBehavior",
            "terminalScrolling",
            "terminalCommandsPane",
            "terminalConfig",
        ],
    ),
    group(
        "tools",
        "Files & Links",
        &["fileOpening", "editor", "terminalDevServers"],
    ),
    // CDXC:Settings 2026-11-26: the Browser page, after Files & Links (general/browser.rs).
    group(
        "browser",
        "Browser",
        &[
            "browserAgents",
            "browserLinks",
            "browserPages",
            "browserRuntime",
            "browserSignIns",
            "browserProfiles",
        ],
    ),
    group("notifications", "Notifications", &["sounds", "muted"]),
    group(
        "system",
        "Power & Sleep",
        &["memoryGuard", "autoSleep", "power"],
    ),
    // CDXC:Settings 2026-12-10 (general/tools.rs `grok_web`): the Grok Bot Embed extension's own
    // page, listed under Extensions while it is on.
    group("grokWeb", "Grok Bot Embed", &["grokWeb"]),
];

const fn group(
    id: &'static str,
    title: &'static str,
    sections: &'static [&'static str],
) -> GeneralGroup {
    GeneralGroup {
        id,
        title,
        sections,
    }
}

pub fn general_group(id: &str) -> Option<&'static GeneralGroup> {
    GENERAL_GROUPS.iter().find(|group| group.id == id)
}

/// The General pages in rail order (the Help files list them in this order too). Theme sits
/// between Terminal and Notifications in the rail but keeps its own tab, so it is not listed.
///
/// CDXC:Theming 2026-09-23 DECISION:
/// User: "make theme into it's own page in settings below General". The Theme and App Icon sections render on the Theme page, so they are not a General page; their search rows and the `appearance` group stay in this catalog so one query still finds them.
///
/// CDXC:Settings 2026-06-12-04:13:
/// Ghostty terminal controls belong in the Settings window's own search so one query can find app settings and terminal settings together.
pub fn general_navigation() -> Vec<NavItem> {
    vec![
        nav("experience", "General"),
        nav("chat", "Chat"),
        nav("chatBox", "Chat Box"),
        nav("chatTranscript", "Chat Transcript"),
        nav("sidebarLook", "Sidebar"),
        nav("sidebar", "Sessions"),
        nav("terminal", "Terminal"),
        nav("notifications", "Notifications"),
        nav("tools", "Files & Links"),
        nav("browser", "Browser"),
        nav("system", "Power & Sleep"),
        nav("grokWeb", "Grok Bot Embed"),
    ]
}

const fn nav(id: &'static str, title: &'static str) -> NavItem {
    NavItem { id, title }
}
