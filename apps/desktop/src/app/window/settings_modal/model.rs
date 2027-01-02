//! The Settings pages, the open request (deep links), and what the modal asks its host to do.
use serde_json::{Map, Value};
use std::rc::Rc;

/// The Settings pages (`SETTINGS_MODAL_NAVIGATION_TABS`), with their stored ids.
///
/// CDXC:Settings 2026-10-29 DECISION:
/// User (Q5, "tiers"): the General page is gone; each of its rail groups is a page of its own
/// (Chat, Sidebar & Sessions, Terminal, Notifications, Files & Links, Power & Sleep), and the rail
/// shows three labelled tiers (`RailTier`): App, Setup and More (superseded by the groups of
/// CDXC:Settings 2026-11-11 at `RailTier`). Q7: the Tools group is called
/// Files & Links. Q8: Terminal is always in the rail. Q6 ("keep mode", superseded the same day
/// by the Advanced fold, CDXC:Settings 2026-10-29 in search.rs): advanced rows fold at the bottom
/// of their page. Sleeping Sessions joined Sidebar & Sessions and
/// Experimental (with Reset to defaults) moved to About. The `settings` id still opens the first
/// page, Chat, so saved navigation, `ghostex settings open --tab settings` and old deep links keep
/// working; a General section deep link (`initialSection`) opens the page that renders it.
/// SEE-ALSO: packages/settings-catalog/src/layout.rs (`GENERAL_GROUPS`), store.rs (`initial_tab`), rail.rs (`render_rail`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum SettingsTabId {
    Updates,
    Experience,
    Chat,
    /// Chat Box (id `chatBox`) and Chat Transcript (id `chatTranscript`): the chat box's and the
    /// transcript's rows beside a preview of each (tabs/general/chat_look/), right after Chat.
    ChatBox,
    ChatTranscript,
    /// Sidebar (id `sidebarLook`): how the sidebar looks, beside a preview of it
    /// (tabs/general/sidebar_look/), right before Sessions.
    SidebarLook,
    Sidebar,
    Terminal,
    /// Permissions (id `macPermissions`): what macOS lets Ghostex do on each Mac
    /// (tabs/mac_permissions.rs), the System group's first page.
    MacPermissions,
    Notifications,
    FilesLinks,
    /// Browser (id `browser`), right after Files & Links (CDXC:Settings 2026-11-26 at `RAIL_ORDER`).
    Browser,
    PowerSleep,
    /// Themes (id `theme`): the first page of the rail's Interface group.
    Theme,
    /// Broadcast Mode (id `broadcastMode`): what Ghostex hides while the screen is shared
    /// (tabs/broadcast_mode.rs), the Interface group's last page.
    BroadcastMode,
    /// Flow (id `flow`): turning Ghostex Flow on and every setting that only counts in it
    /// (tabs/flow.rs), wherever Flow exists.
    Flow,
    Integrations,
    /// Browser Use (id `browserUse`) and Computer Use (id `computerUse`), right after Integrations
    /// (CDXC:Settings 2026-12-09 at `RAIL_ORDER`).
    BrowserUse,
    ComputerUse,
    GrokBot,
    CloudBoxes,
    Extensions,
    OsIntegration,
    /// Devices > Your devices (id `remote`, the id Devices had as one page): the map, the computers,
    /// the phones and this computer's screen. The Devices pages are drawn by the app
    /// (`shell::DevicesPage`) and share the catalog's `remote` page, each showing some of its
    /// sections (`devices_page_of`).
    Remote,
    /// Devices > Ways to connect (id `easyConnect`): Easy Connect, Tailscale, SSH, Power User Flags.
    DevicesPairing,
    /// Devices > Remote screen (id `remoteScreen`).
    DevicesScreen,
    /// Devices > Apps (id `outsideApps`): Claude, Grok Bot and others that may use Ghostex.
    DevicesApps,
    Sync,
    Projects,
    Agents,
    /// Background model (id `backgroundModel`): the small, fast model for automatic and on-demand
    /// background jobs (tabs/background_model.rs).
    BackgroundModel,
    /// Media Gen (id `mediaGen`): what pictures, videos and sounds cost, which model makes them, the plans
    /// and keys behind them, and where they are kept (tabs/media_gen.rs).
    MediaGen,
    Accounts,
    /// Coordinators (id `coordinators`): the setup every coordinator shares (tabs/coordinators.rs).
    Coordinators,
    /// Agent Permissions (id `permissions`): how agents ask before acting (tabs/permissions.rs).
    Permissions,
    Autopilot,
    Boosts,
    Collab,
    Sharing,
    Secrets,
    Actions,
    OpenTargets,
    Beads,
    /// Storage (id `storage`): the Storage extension's own page, install and its cleanups
    /// (tabs/storage.rs, rows in packages/settings-catalog/src/pages/storage.rs).
    Storage,
    /// Grok Bot Embed (id `grokWeb`): the Grok Bot view's rows, the Grok Bot Embed built-in
    /// extension's own page (packages/settings-catalog general/tools.rs `grok_web`).
    GrokWeb,
    Hotkeys,
    Debugging,
    About,
    Workspaces,
    Connectors,
    Dictation,
    VoiceAgent,
    /// The Freefall built-in extension's own page (packages/settings-catalog/src/pages/freefall.rs).
    Freefall,
    /// The Bots mode (Gx Air) built-in extension's own page (packages/settings-catalog/src/pages/gx_air.rs).
    GxAir,
}

/// The icon rail's entries (CDXC:Settings 2026-12-02 and 2026-12-05 below): seven groups, one icon
/// button each with the group's pages listed beside it, and three pages that stand on the rail by
/// themselves (Updates, Experience, About) with no list beside them.
///
/// CDXC:Settings 2026-11-11 DECISION:
/// User: "notifications under appearance makes 0 sense, same for hotkeys. please adjust the headings for the sections in the sidebar of the settings and move settings around so things make full sense". Q2510 (arrangement A, "Each heading names its pages"): Updates and Interface stand on top with no label; Working (Chat, Sidebar & Sessions, Terminal, Files & Links, Projects), Keyboard & voice (Hotkeys, Dictation, Voice Agent), Agents & accounts (Agents, Accounts, Autopilot, Secrets, Integrations), Connections (Remote, Sync, Collab) and System (Notifications, Power & Sleep, Security, About). Extensions and the pages that fold under it are unchanged, and no page is renamed, split or merged. Every page keeps its own show/hide rule; a group whose pages are all hidden shows no label. Supersedes the six groups of 2026-11-08 (Q1770: Working, Appearance, Voice, Agents & accounts, Connections, Privacy & system) and Q1771's Updates alone on top.
///
/// CDXC:Settings 2026-12-02 DECISION:
/// User (Q5668 = icon-rail, Q5669 = inside-extensions, for 12.8): the single scrolling sidebar is replaced by two columns: a narrow icon rail (64px) with one neutral icon and short label for each of the eight groups (General, Interface, Working, Keys, Agents, Connect, System, Extensions) beside a sub-page list showing the selected group's pages with full labels (its heading is gone since 2026-12-26, CDXC:Settings at `rail_columns` in rail.rs). About joins General (Updates, Experience, About); Extensions lists the Extensions page first followed flatly by each enabled extension's page (Workspaces, Cloud Boxes, Connectors, Actions, Open In, Beads, OS Integration, Debugging) with the Installed fold removed. Empty groups (from search, Experience/Power User Flags or disabled extensions) hide their icon. Supersedes the single-column labelled rail of 2026-11-11 and the Installed fold of 2026-10-27. The General group and the Keys label are superseded by 2026-12-05 below.
///
/// CDXC:Settings 2026-12-05 DECISION:
/// User: "please make these 3 appear without being under a tag in the sidebar. make about appear bottom of the main settings sidebar rail ... i just dont want general to have these 3 basically, they should be outside on the main rail directly instead", and "doesn't make sense we have the voice agent and dictation under 'keys' call them input instead please". The General group is gone: Updates (with its count) and Experience stand on the icon rail by themselves at the top, where General was, and About stands alone at the rail's bottom; picking one opens its page with no page list beside it. The Keys group (Hotkeys, Dictation, Voice Agent) is called Input, on the rail and as its heading. Page ids are unchanged, so saved navigation and deep links keep working. Supersedes the General group and the Keys / Keyboard & voice labels of 2026-12-02.
///
/// CDXC:Settings 2026-12-12 DECISION:
/// User, on the Accounts design review: "i want to move accounts to be a main sidebar page in the settings not sub thing under agents basically", then "implement pls" on the final walkthrough. Accounts stands on the icon rail by itself directly below Agents (no page list beside it); the Agents group (its heading now just "Agents") keeps Agents, Coordinators, Permissions, Autopilot, Secrets, Integrations, Browser Use, Computer Use and Grok Bot. The `accounts` page id is unchanged, so deep links and saved navigation keep working.
///
/// CDXC:Settings 2026-12-24 DECISION:
/// User: "let's please move devices to be on the left on the rail in settings, and the tabs here at the top should be on the left instead of on the top like we have them now". Devices is a rail entry of its own right above Connect, and its tabs are the pages listed beside it (since 2026-12-28 Your devices, Ways to connect and Remote screen, CDXC:Settings in packages/settings-catalog/src/pages/remote.rs); the tab row on the page is gone. Connect keeps Sync, Shared Chats and Share Links. The `remote` id opens Your devices and a section's id opens its page, so deep links and saved navigation keep working. Supersedes Devices as Connect's first page and its tab strip (CDXC:RemoteMachines 2026-12-13 in native_sidebar/device_checks/controls.rs).
///
/// CDXC:Settings 2026-12-27: Experience is called General since the levels left it (CDXC:Experience 2026-12-27 in packages/settings-catalog/src/agents_in_terminal.rs); its id and place are unchanged. It is one page, not the group the 2026-12-05 decision took away.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum RailTier {
    /// Updates on its own, first on the rail.
    Updates,
    /// General on its own, right under Updates.
    Experience,
    /// Themes, Sidebar, Sessions, Flow, Broadcast Mode (CDXC:Settings 2026-11-18 at
    /// `SettingsTabId::tier`).
    Interface,
    /// Chat, Boosts, Sidebar & Sessions, Terminal, Files & Links, Browser, Projects.
    Working,
    /// Input: Hotkeys, Dictation, Voice Agent.
    Input,
    /// Agents, Coordinators, Agent Permissions, Autopilot, Secrets, Integrations, Browser Use,
    /// Computer Use, Grok Bot.
    AgentsAccounts,
    /// Accounts on its own, right under Agents (CDXC:Settings 2026-12-12 at `RailTier`).
    Accounts,
    /// Devices: Your devices, Ways to connect, Remote screen once it is on, and Apps.
    Devices,
    /// Sync, Collab, Sharing.
    Connections,
    /// Permissions, Notifications, Power & Sleep.
    System,
    /// Extensions catalog and each enabled built-in extension's page.
    Extensions,
    /// About on its own, at the rail's bottom.
    About,
}

/// A group's name in the rail. Other languages say it with another word than the same English
/// elsewhere (an agent's state "Working", the theme "System"), so it has a text of its own.
fn group_name(english: &'static str, own: &'static str) -> &'static str {
    match ghostex_i18n::tr(own) {
        words if words == own => english,
        words => words,
    }
}

impl RailTier {
    /// The rail's entries in order.
    pub(crate) const ALL: [RailTier; 12] = [
        RailTier::Updates,
        RailTier::Experience,
        RailTier::Interface,
        RailTier::Working,
        RailTier::Input,
        RailTier::AgentsAccounts,
        RailTier::Accounts,
        RailTier::Devices,
        RailTier::Connections,
        RailTier::System,
        RailTier::Extensions,
        RailTier::About,
    ];

    /// The page an entry that stands on the rail by itself opens; `None` for a group.
    pub(crate) fn single_page(self) -> Option<SettingsTabId> {
        match self {
            RailTier::Updates => Some(SettingsTabId::Updates),
            RailTier::Experience => Some(SettingsTabId::Experience),
            RailTier::Accounts => Some(SettingsTabId::Accounts),
            RailTier::About => Some(SettingsTabId::About),
            _ => None,
        }
    }

    /// Stable element/accessibility id suffix for the icon-rail button.
    pub(crate) fn id(self) -> &'static str {
        match self {
            RailTier::Updates => "updates",
            RailTier::Experience => "experience",
            RailTier::About => "about",
            RailTier::Interface => "interface",
            RailTier::Working => "working",
            RailTier::Input => "input",
            RailTier::AgentsAccounts => "agents",
            RailTier::Accounts => "accounts",
            RailTier::Devices => "devices",
            RailTier::Connections => "connect",
            RailTier::System => "system",
            RailTier::Extensions => "extensions",
        }
    }

    /// The short label shown under the icon in the narrow icon rail.
    pub(crate) fn short_label(self) -> &'static str {
        match self {
            RailTier::Updates | RailTier::Experience | RailTier::Accounts | RailTier::About => {
                self.single_page().map_or("", SettingsTabId::title)
            }
            RailTier::Interface => "Interface",
            RailTier::Working => group_name("Working", "Working (group of Settings pages)"),
            RailTier::Input => "Input",
            RailTier::AgentsAccounts => "Agents",
            RailTier::Devices => "Devices",
            RailTier::Connections => "Connect",
            RailTier::System => group_name("System", "System (group of Settings pages)"),
            RailTier::Extensions => "Extensions",
        }
    }

    /// The group's full name, which screen readers hear for its rail button and its page list.
    pub(crate) fn title(self) -> &'static str {
        match self {
            RailTier::Updates | RailTier::Experience | RailTier::Accounts | RailTier::About => {
                self.short_label()
            }
            RailTier::Interface => "Interface",
            RailTier::Working => group_name("Working", "Working (group of Settings pages)"),
            RailTier::Input => "Input",
            RailTier::AgentsAccounts => "Agents",
            RailTier::Devices => "Devices",
            RailTier::Connections => "Connections",
            RailTier::System => group_name("System", "System (group of Settings pages)"),
            RailTier::Extensions => "Extensions",
        }
    }

    /// The icon shown for this group in the icon rail.
    ///
    /// CDXC:Settings 2026-12-28 DECISION: User: "icon for \"system\" in settings should be different than current one, i would like the icon of the current OS". System wears the logo of the system Ghostex runs on, a Linux distribution's own where Ghostex has it, and in the browser the serving computer's (`system_icon` in host_name.rs). It was the bell, which Notifications has too.
    pub(crate) fn icon(self) -> &'static str {
        match self {
            RailTier::Updates | RailTier::Experience | RailTier::Accounts | RailTier::About => {
                self.single_page().map_or("", SettingsTabId::icon)
            }
            RailTier::Interface => "modals/settings/palette.svg",
            RailTier::Working => "modals/settings/message-circle.svg",
            RailTier::Input => "modals/settings/keyboard.svg",
            RailTier::AgentsAccounts => "modals/settings/code-dots.svg",
            RailTier::Devices => "titlebar/devices.svg",
            RailTier::Connections => "modals/settings/cloud.svg",
            RailTier::System => crate::host_name::system_icon(),
            RailTier::Extensions => "modals/settings/puzzle.svg",
        }
    }
}

impl SettingsTabId {
    /// The rail order across all its entries (CDXC:Settings 2026-12-05 at `RailTier`). Pages the
    /// shell filters (Collab while uninstalled, OS Integration, Connectors, the built-in
    /// extensions' pages while off) leave the rail while hidden.
    pub(crate) const RAIL_ORDER: [SettingsTabId; 54] = [
        SettingsTabId::Updates,
        SettingsTabId::Experience,
        SettingsTabId::Theme,
        // CDXC:Settings 2026-12-07 DECISION (#1353, in the settings catalog's general/sidebar.rs `sidebar_look`): the Sidebar page sits right before Sidebar & Sessions.
        SettingsTabId::SidebarLook,
        SettingsTabId::Sidebar,
        // CDXC:Islands 2026-12-26 DECISION (in packages/settings-catalog/src/pages/flow.rs): "a new settings page in settings under interface called flow".
        SettingsTabId::Flow,
        // CDXC:ScreenshotMode 2026-12-23 DECISION (in app/screenshot_mode.rs): Broadcast Mode is a page of the Interface group, last because it covers the whole app and not one part of its look.
        SettingsTabId::BroadcastMode,
        SettingsTabId::Chat,
        // CDXC:Settings 2026-12-10 DECISION (Q1151, in the settings catalog's general/chat.rs `chat_box`): Chat Box and Chat Transcript sit right after Chat.
        SettingsTabId::ChatBox,
        SettingsTabId::ChatTranscript,
        SettingsTabId::Boosts,
        SettingsTabId::Terminal,
        SettingsTabId::FilesLinks,
        // CDXC:Settings 2026-11-26 DECISION:
        // User (Q5021-Q5023, #762): a Settings > Browser page gathers the Browser's settings, in the Working group right after Files & Links: Let agents open and switch pages without asking (new, `agentPagesOpenWithoutAsking`) and Agents open pages in; Open links in and Open session links in (from Files & Links > Browser); Show pages in their own row and Reload open pages on launch (from Files & Links > Browser), and Browser sleeps after (from Power & Sleep > Auto Sleep, whose Views auto sleep after still sets it); the Chromium runtime (CEF) row (from Integrations > Embedded browser, which keeps a line pointing here because the runtime also serves the VS Code view, website views and HTML in Files); and this window's workspace's Browser sign-ins and Site permissions (Workspaces keeps them for every workspace). The Grok Bot rows stay on Files & Links (superseded 2026-12-10: they are the Grok Bot Embed extension's own page, CDXC:Settings in the catalog's general/tools.rs `grok_web`). It is a catalog group like the other General pages (packages/settings-catalog/src/general/browser.rs), so search, the Help files and `initialTab`/`initialSection: "browser"` reach it.
        SettingsTabId::Browser,
        SettingsTabId::Projects,
        SettingsTabId::Hotkeys,
        SettingsTabId::Dictation,
        SettingsTabId::VoiceAgent,
        SettingsTabId::Agents,
        SettingsTabId::BackgroundModel,
        SettingsTabId::MediaGen,
        // CDXC:Coordinators 2026-12-04 DECISION: User (Q401): "A Coordinators page in Settings, under Agents and accounts", after Accounts (since 2026-12-12 Accounts stands on the rail by itself below the Agents group, CDXC:Settings at `RailTier`, so Coordinators follows Agents).
        SettingsTabId::Coordinators,
        // CDXC:Permissions 2026-12-06 DECISION: the design page puts Permissions under Agents & accounts, between Agents and Autopilot (Coordinators keeps its place after Accounts). User: "I wanna move most stuff to a new permissions page and keep autopilot just for few things that it makes sense to keep it for".
        SettingsTabId::Permissions,
        SettingsTabId::Autopilot,
        SettingsTabId::Secrets,
        SettingsTabId::Integrations,
        // CDXC:Settings 2026-12-09 DECISION:
        // User (Q998): "i want a separate page called \"Browser Use\" and a separate page called \"Computer Use\". Each just specific to installing/managing/and other settins related to that feature specifically since those 2 are super important". Both come out of Integrations and sit right after it: Browser Use holds OpenCode Browse (your own Chrome, which the Browser's Lend to Agent menu opens) and the Embedded browser section; Computer Use holds Fast Computer Use (Cua Driver) and SpaceO with their permissions. Integrations keeps Floating Capture, the Ghostex CLI, Agent skills and Tools, and a picked remote machine's integrations. The rows are packages/settings-catalog/src/pages/browser_use.rs and computer_use.rs; the pages are tabs/integrations.rs, which draws all three (`IntegrationsTab::tab`).
        SettingsTabId::BrowserUse,
        SettingsTabId::ComputerUse,
        // CDXC:GrokBot 2026-11-19 DECISION: User (Q4206): Grok Bot is "a new page in settings below integrations", the Grok Bot Integration built-in extension's own page; it stays listed while the extension is off, to show the switch that turns it back on (official_extensions.rs).
        SettingsTabId::GrokBot,
        SettingsTabId::Accounts,
        SettingsTabId::Remote,
        SettingsTabId::DevicesPairing,
        SettingsTabId::DevicesScreen,
        SettingsTabId::DevicesApps,
        SettingsTabId::Sync,
        SettingsTabId::Collab,
        SettingsTabId::Sharing,
        // CDXC:MacPermissions 2026-12-24 DECISION: User (Q2563-Q2565, on the design page): one list of everything macOS has to allow is the System group's first page, and the agents' page is renamed Agent Permissions (its `permissions` id stays, so saved navigation, `ghostex settings open --tab permissions` and older phones keep working). Listed on a Mac, and elsewhere once a connected computer is one (`mac_permissions_listed` in tabs/mac_permissions.rs). User, 2026-12-28: "for macOS permissions i would prefer rename this one to \"Permissions\" and have different icon for it not mac apple icon"; they picked the open lock over a hand and a shield (Q3264); this replaces the name macOS Permissions of 2026-12-24, and its texts say macOS in the sentence. Its id stays `macPermissions` (`permissions` is Agent Permissions).
        SettingsTabId::MacPermissions,
        SettingsTabId::Notifications,
        SettingsTabId::PowerSleep,
        SettingsTabId::Extensions,
        SettingsTabId::Workspaces,
        SettingsTabId::CloudBoxes,
        SettingsTabId::Connectors,
        SettingsTabId::Actions,
        SettingsTabId::OpenTargets,
        SettingsTabId::Beads,
        SettingsTabId::Storage,
        // CDXC:Settings 2026-12-10 DECISION (in the settings catalog's general/tools.rs `grok_web`): the Grok Bot Embed extension's own page, listed while it is on.
        SettingsTabId::GrokWeb,
        // CDXC:Freefall 2026-12-15 DECISION: User: "i want it to have settings page under extensions for configuring stuff like which model etc". Listed while the Freefall extension is on (`settingsPages` in official_extensions.rs).
        SettingsTabId::Freefall,
        // CDXC:GxAir 2026-12-30 DECISION: User (Q3828): "please set a setting page for this on the 2ndary sidebar". Listed while the Bots mode extension is on (`settingsPages` in official_extensions.rs).
        SettingsTabId::GxAir,
        SettingsTabId::OsIntegration,
        SettingsTabId::Debugging,
        SettingsTabId::About,
    ];

    /// CDXC:Settings 2026-10-27 DECISION:
    /// User, about the old "Store" row inside the group: "I dont like how store looks like the other ones here and i dont like that it's hidden there and i dont like that it's called store". Q640-Q641: the catalog page is called "Extensions" and is its own rail row at the bottom, drawn like the other top-level rows; clicking it opens the page, and a chevron "below the extensinos button" folds and unfolds the switched-on extensions' pages listed here. About moves up "to be last one with the ones up top so it's not next to extensions". Q642: no update count. Q643: the phone is left alone. This supersedes the 2026-10-19 Q308 decision (the page renamed "Store", first item in the group, a header that only folds); the rest of 2026-10-19 still holds: Q306 the group holds Workspaces, Connectors, Cloud Boxes, Actions, Open In, OS Integration and Debugging; Q307 the fold is "Collapsed the first time, then remembers" (`settingsModalNavigation`); a search opens it and lists only its matching pages; a deep link to one of its pages opens it; folded over the open page, its chevron row shows the selected fill. Q313: Connectors, OS Integration and Debugging are built-in extensions with "Switch on top of the gate" (CDXC:Extensions 2026-10-19 in official_extensions.rs).
    /// Superseded in layout on 2026-12-02 (CDXC:Settings at `RailTier`): Extensions is its own icon-rail group listing the Extensions page first followed flatly by each enabled extension's page below with no Installed fold; since 2026-12-05 About stands alone at the rail's bottom, below Extensions.
    /// CDXC:VoiceMode 2026-10-25 DECISION:
    /// User: "voice agent needs to be moved under extensions in the sidebar of the settings of the gpui app too". Voice agent is the group's first page now that the voice agent is a built-in extension (official_extensions.rs). Deep links (`initialTab: "voiceAgent"`, the voice panel's Open Settings, `ghostex settings open --tab voiceAgent`) open the group like any page in it.
    /// CDXC:VoiceMode 2026-11-08 DECISION: User: "we need to call Voice page in settings "Dictation" and have "Voice Agent" as a separate page"; Q1710: Voice Agent sits right under Dictation, both in the App tier after Power & Sleep. Dictation has the new `dictation` id and `voice` opens it; Voice Agent keeps `voiceAgent` and leaves the rail while its extension is off (`settingsPages` in official_extensions.rs), since Dictation now holds the keys it needs and the Dictation history. Supersedes Q1269's single Voice page (2026-11-05) and the 2026-10-25 move under Extensions. The two pages sit in the rail's Input group (Keyboard & voice until 2026-12-05), after Hotkeys (CDXC:Settings 2026-11-11 at `RailTier`), Voice Agent still right under Dictation.
    pub(crate) const EXTENSIONS_GROUP: [SettingsTabId; 12] = [
        SettingsTabId::Workspaces,
        SettingsTabId::CloudBoxes,
        SettingsTabId::Connectors,
        SettingsTabId::Actions,
        SettingsTabId::OpenTargets,
        SettingsTabId::Beads,
        SettingsTabId::Storage,
        SettingsTabId::GrokWeb,
        SettingsTabId::Freefall,
        SettingsTabId::GxAir,
        SettingsTabId::OsIntegration,
        SettingsTabId::Debugging,
    ];

    /// Whether the page is one of the extension-owned sub-pages under the Extensions group.
    pub(crate) fn in_extensions_group(self) -> bool {
        Self::EXTENSIONS_GROUP.contains(&self)
    }

    /// The rail group the page is listed under (CDXC:Settings 2026-12-02 at `RailTier`).
    pub(crate) fn tier(self) -> RailTier {
        match self {
            SettingsTabId::Updates => RailTier::Updates,
            SettingsTabId::Experience => RailTier::Experience,
            SettingsTabId::About => RailTier::About,
            // CDXC:Settings 2026-11-18 DECISION:
            // User (Q4153 and Q4154's note): the Interface page is four focused pages "under a new section in the sidebar called interface", where Interface was: Themes (themes, colours and glass in one place, keeping the `theme` id), Text & Fonts, Size & Zoom and Window & Layout. Supersedes Interface as one page in the top group (Q2510, 2026-11-11, above). Since 2026-12-28 only Themes is left of the four: the rows of the other three are on General (CDXC:Settings in the settings catalog's layout.rs).
            SettingsTabId::Theme
            // CDXC:Settings 2026-12-07 DECISION:
            // User: "please move sidebar related stuff to interface since it's interface not "working" IMO". Sidebar and Sidebar & Sessions are Interface pages, right after Themes (only Broadcast Mode follows them since 2026-12-23); Working keeps Chat, Boosts, Terminal, Files & Links, Browser and Projects.
            | SettingsTabId::SidebarLook
            | SettingsTabId::Sidebar
            | SettingsTabId::Flow
            | SettingsTabId::BroadcastMode => RailTier::Interface,
            SettingsTabId::Chat
            | SettingsTabId::ChatBox
            | SettingsTabId::ChatTranscript
            | SettingsTabId::Terminal
            | SettingsTabId::FilesLinks
            | SettingsTabId::Browser
            | SettingsTabId::Boosts
            | SettingsTabId::Projects => RailTier::Working,
            SettingsTabId::Hotkeys | SettingsTabId::Dictation | SettingsTabId::VoiceAgent => {
                RailTier::Input
            }
            SettingsTabId::Accounts => RailTier::Accounts,
            SettingsTabId::Agents
            | SettingsTabId::BackgroundModel
            | SettingsTabId::MediaGen
            | SettingsTabId::Coordinators
            | SettingsTabId::Permissions
            | SettingsTabId::Autopilot
            | SettingsTabId::Secrets
            | SettingsTabId::Integrations
            | SettingsTabId::BrowserUse
            | SettingsTabId::ComputerUse
            | SettingsTabId::GrokBot => RailTier::AgentsAccounts,
            SettingsTabId::Remote
            | SettingsTabId::DevicesPairing
            | SettingsTabId::DevicesScreen
            | SettingsTabId::DevicesApps => RailTier::Devices,
            SettingsTabId::Sync
            | SettingsTabId::Collab
            | SettingsTabId::Sharing => RailTier::Connections,
            SettingsTabId::MacPermissions
            | SettingsTabId::Notifications
            | SettingsTabId::PowerSleep => RailTier::System,
            SettingsTabId::Extensions
            | SettingsTabId::Workspaces
            | SettingsTabId::CloudBoxes
            | SettingsTabId::Connectors
            | SettingsTabId::Actions
            | SettingsTabId::OpenTargets
            | SettingsTabId::Beads
            | SettingsTabId::Storage
            | SettingsTabId::GrokWeb
            | SettingsTabId::Freefall
            | SettingsTabId::GxAir
            | SettingsTabId::OsIntegration
            | SettingsTabId::Debugging => RailTier::Extensions,
        }
    }

    /// The catalog group (`GENERAL_GROUPS`) a page General split into renders, by the group's id.
    pub(crate) fn general_group(self) -> Option<&'static str> {
        match self {
            SettingsTabId::Experience => Some("experience"),
            SettingsTabId::Chat => Some("chat"),
            SettingsTabId::ChatBox => Some("chatBox"),
            SettingsTabId::ChatTranscript => Some("chatTranscript"),
            SettingsTabId::SidebarLook => Some("sidebarLook"),
            SettingsTabId::Sidebar => Some("sidebar"),
            SettingsTabId::Terminal => Some("terminal"),
            SettingsTabId::Notifications => Some("notifications"),
            SettingsTabId::FilesLinks => Some("tools"),
            SettingsTabId::Browser => Some("browser"),
            SettingsTabId::PowerSleep => Some("system"),
            SettingsTabId::GrokWeb => Some("grokWeb"),
            _ => None,
        }
    }

    /// Whether the page is one General split into (rendered by `tabs/general`).
    pub(crate) fn is_general_page(self) -> bool {
        self.general_group().is_some()
    }

    /// The page that renders catalog group `group`.
    pub(crate) fn general_page(group: &str) -> Option<Self> {
        Self::RAIL_ORDER
            .into_iter()
            .find(|tab| tab.general_group() == Some(group))
    }

    /// The id the settings file and the open message use (`SettingsModalTab`). Every id is also in
    /// the catalog's `SETTINGS_PAGES`, which the check below this `impl` enforces.
    pub(crate) const fn id(self) -> &'static str {
        match self {
            SettingsTabId::Updates => "updates",
            SettingsTabId::Experience => "experience",
            SettingsTabId::Chat => "chat",
            SettingsTabId::ChatBox => "chatBox",
            SettingsTabId::ChatTranscript => "chatTranscript",
            SettingsTabId::SidebarLook => "sidebarLook",
            SettingsTabId::Sidebar => "sidebar",
            SettingsTabId::Terminal => "terminal",
            SettingsTabId::MacPermissions => "macPermissions",
            SettingsTabId::Notifications => "notifications",
            SettingsTabId::FilesLinks => "tools",
            SettingsTabId::Browser => "browser",
            SettingsTabId::PowerSleep => "system",
            SettingsTabId::Theme => "theme",
            SettingsTabId::BroadcastMode => "broadcastMode",
            SettingsTabId::Flow => ghostex_settings_catalog::FLOW_PAGE,
            SettingsTabId::Integrations => "integrations",
            SettingsTabId::BrowserUse => "browserUse",
            SettingsTabId::ComputerUse => "computerUse",
            SettingsTabId::GrokBot => "grokBot",
            SettingsTabId::CloudBoxes => "cloudBoxes",
            SettingsTabId::Extensions => "extensions",
            SettingsTabId::OsIntegration => "osIntegration",
            SettingsTabId::Remote => "remote",
            SettingsTabId::DevicesPairing => "easyConnect",
            SettingsTabId::DevicesScreen => "remoteScreen",
            SettingsTabId::DevicesApps => "outsideApps",
            SettingsTabId::Sync => "sync",
            SettingsTabId::Projects => "projects",
            SettingsTabId::Agents => "agents",
            SettingsTabId::BackgroundModel => "backgroundModel",
            SettingsTabId::MediaGen => "mediaGen",
            SettingsTabId::Accounts => "accounts",
            SettingsTabId::Coordinators => "coordinators",
            SettingsTabId::Permissions => "permissions",
            SettingsTabId::Autopilot => "autopilot",
            SettingsTabId::Boosts => "boosts",
            SettingsTabId::Collab => "collab",
            SettingsTabId::Sharing => "sharing",
            SettingsTabId::Secrets => "secrets",
            SettingsTabId::Actions => "actions",
            SettingsTabId::OpenTargets => "openTargets",
            SettingsTabId::Beads => "beads",
            SettingsTabId::Storage => "storage",
            SettingsTabId::GrokWeb => "grokWeb",
            SettingsTabId::Hotkeys => "hotkeys",
            SettingsTabId::Debugging => "debugging",
            SettingsTabId::About => "about",
            SettingsTabId::Workspaces => "workspaces",
            SettingsTabId::Connectors => "connectors",
            SettingsTabId::Dictation => "dictation",
            SettingsTabId::VoiceAgent => "voiceAgent",
            SettingsTabId::Freefall => "freefall",
            SettingsTabId::GxAir => ghostex_settings_catalog::built_in_extensions::GX_AIR,
        }
    }

    /// The page `id` opens, old ids included (`settings`, the old General page's id, opens Chat;
    /// `OLD_SETTINGS_PAGES` in the settings catalog).
    ///
    /// CDXC:Permissions 2026-12-08 DECISION: the user (Q795) merged Security into one Permissions page; its rows are a section group at the bottom of Permissions (tabs/security.rs). The old `security` id (saved navigation, `ghostex settings open --tab security`, the bell's security rows, older phones and links) opens Permissions.
    pub(crate) fn from_id(id: &str) -> Option<Self> {
        let id = ghostex_settings_catalog::settings_page(id)?;
        Self::RAIL_ORDER.into_iter().find(|tab| tab.id() == id)
    }

    /// Whether this is one of the Devices pages.
    pub(crate) fn is_devices_page(self) -> bool {
        self.tier() == RailTier::Devices
    }

    /// The catalog section a Devices page opens at, the first it shows
    /// (`ghostex_settings_catalog::DEVICES_PAGES`).
    pub(crate) fn devices_section(self) -> Option<&'static str> {
        match self {
            SettingsTabId::Remote => Some("yourComputers"),
            tab if tab.is_devices_page() => Some(tab.id()),
            _ => None,
        }
    }

    /// The Devices page that shows `section`: a catalog section, or a name links use for one.
    pub(crate) fn devices_page_of(section: &str) -> Option<Self> {
        let page = match section {
            "addComputer" | "addComputerSsh" | "overview" | "yourComputers" => "remote",
            "advancedRemote" => "remoteAdvanced",
            // The Tailscale steps' SSH line: SSH access is a way to connect.
            "currentMachineSsh" => "easyConnect",
            // The other section names are what their pages were called (`OLD_SETTINGS_PAGES`).
            other => other,
        };
        Self::from_id(page).filter(|tab| tab.is_devices_page())
    }

    /// The page's name away from its list ("Matches on:"), where Your devices is Devices itself.
    pub(crate) fn result_title(self) -> String {
        let title = ghostex_i18n::tr(self.title());
        match self {
            SettingsTabId::Remote => ghostex_i18n::tr(RailTier::Devices.title()).to_string(),
            tab if tab.is_devices_page() => {
                format!("{} › {title}", ghostex_i18n::tr(RailTier::Devices.title()))
            }
            _ => title.to_string(),
        }
    }

    /// A product-state label drawn beside the page's title and its search result ("Beta").
    ///
    /// CDXC:Connectors 2026-12-11 DECISION: the user asked to mark the Connectors page and the Connectors Hub as Beta for now: a Beta badge beside its title in Settings, its Settings search row and the phone's Connectors screen.
    pub(crate) fn badge(self) -> Option<&'static str> {
        match self {
            SettingsTabId::Connectors | SettingsTabId::GxAir => Some("Beta"),
            _ => None,
        }
    }

    /// The rail label.
    ///
    /// CDXC:Settings 2026-12-08 DECISION:
    /// The user picked new page names on the Settings page names review (thread G44xk): Sidebar & Sessions is Sessions, Collab is Shared Chats, Sharing is Share Links and OS Integration is Default Apps. Only the names changed: the stored ids (`sidebar`, `collab`, `sharing`, `osIntegration`) stay, so saved navigation, `ghostex settings open --tab <id>`, deep links and older phones keep working.
    pub(crate) fn title(self) -> &'static str {
        match self {
            SettingsTabId::Updates => "Updates",
            SettingsTabId::Experience => "General",
            SettingsTabId::Chat => "Chat",
            SettingsTabId::ChatBox => "Chat Box",
            SettingsTabId::ChatTranscript => "Chat Transcript",
            SettingsTabId::SidebarLook => "Sidebar",
            SettingsTabId::Sidebar => "Sessions",
            SettingsTabId::Terminal => "Terminal",
            SettingsTabId::MacPermissions => "Permissions",
            SettingsTabId::Notifications => "Notifications",
            SettingsTabId::FilesLinks => "Files & Links",
            SettingsTabId::Browser => "Browser",
            SettingsTabId::PowerSleep => "Power & Sleep",
            // CDXC:Settings 2026-10-31 DECISION: User: "let's also rename the theme page in settings to Interface". Only its name changed: its stored id stays `theme`, so saved navigation, `ghostex settings open --tab theme` and old deep links keep working, and `interface` opens it too. Since 2026-11-18 (`tier`) Interface names the rail group and this first page of it is Themes; `theme` and `interface` still open it.
            SettingsTabId::Theme => "Themes",
            SettingsTabId::BroadcastMode => "Broadcast Mode",
            SettingsTabId::Flow => "Flow",
            SettingsTabId::Integrations => "Integrations",
            SettingsTabId::BrowserUse => "Browser Use",
            SettingsTabId::ComputerUse => "Computer Use",
            SettingsTabId::GrokBot => "Grok Bot",
            SettingsTabId::CloudBoxes => "Cloud Boxes",
            SettingsTabId::Extensions => "Extensions",
            SettingsTabId::OsIntegration => "Default Apps",
            SettingsTabId::Remote => "Your devices",
            SettingsTabId::DevicesPairing => "Ways to connect",
            SettingsTabId::DevicesScreen => "Remote screen",
            SettingsTabId::DevicesApps => "Apps",
            SettingsTabId::Sync => "Sync",
            SettingsTabId::Projects => "Projects",
            SettingsTabId::Agents => "Agents",
            SettingsTabId::BackgroundModel => "Background model",
            SettingsTabId::MediaGen => "Media Gen",
            SettingsTabId::Accounts => "Accounts",
            SettingsTabId::Coordinators => "Coordinators",
            SettingsTabId::Permissions => "Agent Permissions",
            SettingsTabId::Autopilot => "Autopilot",
            SettingsTabId::Boosts => "Boosts",
            SettingsTabId::Collab => "Shared Chats",
            SettingsTabId::Sharing => "Share Links",
            SettingsTabId::Secrets => "Secrets",
            SettingsTabId::Actions => "Actions",
            SettingsTabId::OpenTargets => "Open In",
            SettingsTabId::Beads => "Beads",
            SettingsTabId::Storage => "Storage",
            SettingsTabId::GrokWeb => "Grok Bot Embed",
            SettingsTabId::Hotkeys => "Hotkeys",
            SettingsTabId::Debugging => "Debugging",
            SettingsTabId::About => "About",
            SettingsTabId::Workspaces => "Workspaces",
            SettingsTabId::Connectors => "Connectors",
            SettingsTabId::Dictation => "Dictation",
            SettingsTabId::VoiceAgent => "Voice Agent",
            SettingsTabId::Freefall => "Freefall",
            SettingsTabId::GxAir => "Bots mode",
        }
    }

    /// The rail icon (the Tabler icon `sidebar-pages.ts` (deleted 2026-10-01) draws).
    pub(crate) fn icon(self) -> &'static str {
        match self {
            SettingsTabId::Updates => "modals/settings/circle-arrow-up.svg",
            SettingsTabId::Experience => "titlebar/settings.svg",
            SettingsTabId::Chat => "modals/settings/message-circle.svg",
            SettingsTabId::ChatBox => "titlebar/send.svg",
            SettingsTabId::ChatTranscript => "titlebar/messages.svg",
            SettingsTabId::SidebarLook => "titlebar/layout-sidebar-left-expand.svg",
            SettingsTabId::Sidebar => "modals/settings/layout-sidebar.svg",
            SettingsTabId::Terminal => "modals/settings/terminal-2.svg",
            SettingsTabId::MacPermissions => "modals/settings/lock-open.svg",
            SettingsTabId::Notifications => "modals/settings/bell.svg",
            SettingsTabId::FilesLinks => "modals/settings/file-text.svg",
            SettingsTabId::Browser => "modals/settings/world.svg",
            SettingsTabId::PowerSleep => "modals/settings/moon.svg",
            SettingsTabId::Theme => "modals/settings/palette.svg",
            SettingsTabId::BroadcastMode => "titlebar/broadcast.svg",
            SettingsTabId::Flow => "titlebar/islands.svg",
            SettingsTabId::Integrations => "modals/settings/tools.svg",
            SettingsTabId::BrowserUse => "modals/settings/browser.svg",
            SettingsTabId::ComputerUse => "modals/settings/device-laptop.svg",
            SettingsTabId::GrokBot => "agent-icons/grok-build.svg",
            SettingsTabId::CloudBoxes => "modals/settings/box.svg",
            SettingsTabId::Extensions => "modals/settings/puzzle.svg",
            SettingsTabId::OsIntegration => "modals/settings/device-desktop.svg",
            SettingsTabId::Remote => "titlebar/devices.svg",
            SettingsTabId::DevicesPairing => "modals/settings/plug-connected.svg",
            SettingsTabId::DevicesScreen => "modals/settings/device-desktop.svg",
            SettingsTabId::DevicesApps => "modals/settings/apps.svg",
            SettingsTabId::Sync => "modals/settings/refresh.svg",
            SettingsTabId::Projects => "modals/settings/folder-open.svg",
            SettingsTabId::Agents => "modals/settings/code-dots.svg",
            SettingsTabId::BackgroundModel => "modals/settings/bolt.svg",
            SettingsTabId::MediaGen => "modals/settings/photo.svg",
            SettingsTabId::Accounts => "modals/settings/users.svg",
            SettingsTabId::Coordinators => {
                ghostex_gx_core::protocol::coordinator_icon::COORDINATOR_ICON_PATH
            }
            SettingsTabId::Permissions => "modals/settings/barrier-block.svg",
            SettingsTabId::Autopilot => "modals/settings/plane.svg",
            SettingsTabId::Boosts => "modals/settings/sparkles.svg",
            SettingsTabId::Collab => ghostex_gx_core::protocol::collab_icon::COLLAB_ICON_PATH,
            SettingsTabId::Sharing => "titlebar/link.svg",
            SettingsTabId::Secrets => "modals/settings/key.svg",
            SettingsTabId::Actions => "modals/settings/player-play.svg",
            SettingsTabId::OpenTargets => "modals/settings/external-link.svg",
            SettingsTabId::Beads => "titlebar/route.svg",
            SettingsTabId::Storage => "titlebar/database.svg",
            SettingsTabId::GrokWeb => "agent-icons/grok-build.svg",
            SettingsTabId::Hotkeys => "modals/settings/keyboard.svg",
            SettingsTabId::Debugging => "modals/settings/bug.svg",
            SettingsTabId::About => "modals/settings/info-circle.svg",
            SettingsTabId::Workspaces => "modals/settings/briefcase.svg",
            SettingsTabId::Connectors => "modals/settings/plug-connected.svg",
            SettingsTabId::Dictation => "modals/settings/microphone.svg",
            SettingsTabId::VoiceAgent => "titlebar/headset.svg",
            SettingsTabId::Freefall => "titlebar/parachute.svg",
            SettingsTabId::GxAir => "gbots/ghost.svg",
        }
    }
}

/// Every page is in the catalog's `SETTINGS_PAGES`, which `ghostex settings open` reads
/// (CDXC:Settings 2026-12-24 in packages/settings-catalog/src/pages_list.rs).
const _: () = {
    let pages = SettingsTabId::RAIL_ORDER;
    assert!(
        pages.len() == ghostex_settings_catalog::SETTINGS_PAGES.len(),
        "add or remove the page's id in SETTINGS_PAGES (packages/settings-catalog/src/pages_list.rs)"
    );
    let mut index = 0;
    while index < pages.len() {
        assert!(
            ghostex_settings_catalog::is_settings_page(pages[index].id()),
            "a Settings page's id is missing in SETTINGS_PAGES (packages/settings-catalog/src/pages_list.rs)"
        );
        index += 1;
    }
};

/// The deep-link fields of a Settings `open` message (`modal-host.tsx` (deleted 2026-10-01)), kept for the pages that
/// honour them. Only an open of the `settings` kind carries them; the other kinds pick the start
/// page (`getSettingsInitialTab`).
#[derive(Clone, Debug, Default)]
pub(crate) struct SettingsOpenRequest {
    /// `initialTab` as the React modal received it: the `initialTab` field of a `settings` open,
    /// else the page the modal kind names, else `settings`.
    pub(crate) initial_tab: Option<SettingsTabId>,
    /// A section to scroll to (`MainSettingsScrollTargetId` for the General pages, which also
    /// picks the page that renders it: `SettingsStore::initial_tab`).
    pub(crate) initial_section: Option<String>,
    /// Text for a new Boost (Save as Boost on selected text), with `initialSection: "newBoost"`
    /// (tabs/boosts.rs).
    pub(crate) initial_boost_text: Option<String>,
    /// `createTag`: open Sidebar Tags' New tag form on arrival.
    pub(crate) initial_sidebar_tags_action: Option<String>,
    pub(crate) initial_search_query: Option<String>,
    pub(crate) initial_remote_machine_id: Option<String>,
    /// `easyConnect`, `tailscale`, or `addComputerSsh` / its older name `addComputer` (the Add a
    /// computer dialog, Connect a computer's Use SSH details).
    pub(crate) initial_remote_section: Option<String>,
    /// `agentHooks`.
    pub(crate) initial_agents_section: Option<String>,
    /// The remote machine Agents and Integrations open on (their machine picker).
    pub(crate) initial_machine_id: Option<String>,
    /// The agent (`claude`, `codex`) whose accounts the Accounts page opens on: an account
    /// toast's Open Accounts button (`GpuiAppToastAction::OpenAccounts`).
    pub(crate) initial_accounts_provider: Option<String>,
    /// The chat which opened Settings, and a local destination for Start chatting.
    pub(crate) account_chat: Option<super::tabs::accounts::current_chat::CurrentChat>,
    pub(crate) account_launch_group: Option<String>,
    /// The accounts the sidebar shows, of every connected computer: Accounts draws them until its own
    /// answer comes (filled in by the host).
    pub(crate) sidebar_accounts: Vec<Value>,
    /// The saved account whose sign-in starts as the Accounts page opens.
    pub(crate) initial_accounts_reconnect: Option<String>,
    /// The saved account whose page the Accounts page opens on, with no sign-in started: the
    /// usage pop-up's computer rows (their settings button).
    pub(crate) initial_accounts_account: Option<String>,
    /// The agent whose sign-in Accounts shows as it opens (`antigravity`): Media Gen's Sign In.
    /// Set by that page, never by an open message.
    pub(crate) accounts_sign_in: Option<String>,
    /// The voice agent key field (`xai`, `openai`) Voice agent focuses on arrival: Dictate's Add
    /// key / Check key (`native_chat/dictation.rs` `open_voice_agent_key`).
    pub(crate) initial_voice_agent_key: Option<String>,
    pub(crate) initial_custom_view_id: Option<String>,
    /// The computer Sync asks about on arrival, as if it was picked in its Main computer row: a
    /// pick from the GBots list that changes settings elsewhere (native_sidebar/gbots_main_card.rs).
    pub(crate) initial_main_computer: Option<String>,
    /// The Extensions page tab to open on (`initialExtensionsTab`, a `PageTab` id such as
    /// `panelsMenus`): the header ⋯ menu's Customize header buttons row.
    pub(crate) initial_extensions_tab: Option<String>,
    pub(crate) initial_view_scope_key: Option<String>,
    /// The project the Projects page lists first and links and searches open: `initialProjectId`,
    /// else the opening window's current project (filled in by the host).
    pub(crate) initial_project_id: Option<String>,
    /// The workspace of the window that opened Settings, `None` for the default workspace (filled in
    /// by the host, never by the open message): Settings > Browser's sign-in rows act on it.
    pub(crate) window_workspace_id: Option<String>,
    /// This computer's workspaces as the sidebar knows them (`sidebarWorkspaces`): Workspaces draws
    /// them until its own answer comes (filled in by the host).
    pub(crate) sidebar_workspaces: Option<Value>,
    /// Opens the Pick Color dialog of this colour setting (the preview binary's `pick-color`
    /// state, and the host where it has no system colour panel; no open message carries it).
    pub(crate) open_color_picker: Option<String>,
    /// Opens this setting's dropdown on arrival (the preview binary's `select` state).
    pub(crate) open_select: Option<String>,
    /// The host can reach the local gxserver (the React page's `tailcatRpc` was defined): set
    /// by the host after reading the open message, never by the message itself.
    pub(crate) gxserver_rpc_available: bool,
    /// Read aloud's Voice choices, `(value, label)`, System voice first: this computer's voices,
    /// listed by the host when Settings opens (`app/read_aloud/voices.rs`). Empty in the preview
    /// binary, which offers System voice alone.
    pub(crate) read_aloud_voices: Vec<(String, String)>,
    /// The store behind the page the app draws for Devices, not the Settings window's own: it
    /// never saves which page Settings reopens on.
    pub(crate) drawn_by_app: bool,
    /// The simple settings of Gx Air (settings_modal/air/), set by the host.
    pub(crate) air: bool,
    /// Permissions asks for Skip permissions as it opens: Gx Air's "Ask me before anything big".
    pub(crate) ask_to_skip: bool,
    /// The preview binary's state name, for page states no open message reaches (an open
    /// dialog, an expanded row, a scripted interaction). Always `None` in the app.
    pub(crate) preview_state: Option<String>,
}

fn optional_text(message: &Value, key: &str) -> Option<String> {
    message.get(key).and_then(Value::as_str).map(str::to_string)
}

/// The section a link to a page that was merged into another one opens at: the page's old id, which
/// its section kept (Text & Fonts, Size & Zoom, Window & Layout and Browser Profiles since
/// 2026-12-28). A link that also brings a search shows the search.
fn merged_page_section(message: &Value) -> Option<String> {
    let id = message.get("initialTab").and_then(Value::as_str)?;
    let merged = ghostex_settings_catalog::settings_page(id).is_some_and(|page| page != id)
        && ghostex_settings_catalog::general_group(ghostex_settings_catalog::settings_page(id)?)
            .is_some_and(|page| page.sections.contains(&id));
    (merged && message.get("initialSearchQuery").is_none()).then(|| id.to_string())
}

impl SettingsOpenRequest {
    /// Reads an `open` message for one of the Settings kinds (`settings`, `hotkeys`,
    /// `configureAgents`, `configureActions`, `openTargets`), the way modal-host.tsx (deleted 2026-10-01) does.
    pub(crate) fn from_open_message(modal_id: &str, message: &Value) -> Self {
        let kind_tab = match modal_id {
            "configureAgents" => Some(SettingsTabId::Agents),
            "configureActions" => Some(SettingsTabId::Actions),
            "hotkeys" => Some(SettingsTabId::Hotkeys),
            "openTargets" => Some(SettingsTabId::OpenTargets),
            _ => None,
        };
        if modal_id != "settings" {
            return Self {
                initial_tab: kind_tab,
                ..Self::default()
            };
        }
        // Accounts > Privacy > Broadcast privacy is the Broadcast Mode page since 2026-12-23
        // (CDXC:ScreenshotMode in app/screenshot_mode.rs); a link to the old section opens it.
        let initial_section = optional_text(message, "initialSection");
        let old_broadcast_section = initial_section.as_deref() == Some("accounts-screen-sharing");
        Self {
            initial_tab: if old_broadcast_section {
                Some(SettingsTabId::BroadcastMode)
            } else {
                message
                    .get("initialTab")
                    .and_then(Value::as_str)
                    .and_then(SettingsTabId::from_id)
            },
            initial_section: initial_section
                .filter(|_| !old_broadcast_section)
                .or_else(|| merged_page_section(message)),
            initial_boost_text: optional_text(message, "initialBoostText"),
            initial_sidebar_tags_action: optional_text(message, "initialSidebarTagsAction")
                .filter(|action| action == "createTag"),
            initial_search_query: optional_text(message, "initialSearchQuery"),
            initial_remote_machine_id: optional_text(message, "initialRemoteMachineId")
                .filter(|id| !id.trim().is_empty()),
            // CDXC:RemotePairing 2026-11-16 WHY: this list once kept only easyConnect and
            // tailscale, so the `addComputerSsh` that Use SSH details sends was dropped here and
            // Settings opened on Remote with no Add a computer form ("clicking on use ssh details
            // does nothing"). Every section the Remote page reads (`apply_deep_links`) must pass.
            initial_remote_section: optional_text(message, "initialRemoteSection").filter(
                |section| {
                    matches!(
                        section.as_str(),
                        "easyConnect"
                            | "tailscale"
                            | "addComputer"
                            | "addComputerSsh"
                            | "remoteScreen"
                            | "outsideApps"
                            | "advancedRemote"
                            | "remoteMachines"
                            | "currentMachine"
                            | "currentMachineSsh"
                            | "remoteAdvanced"
                            | "manage"
                            | "overview"
                            | "yourComputers"
                    )
                },
            ),
            initial_agents_section: optional_text(message, "initialAgentsSection")
                .filter(|section| section == "agentHooks"),
            initial_machine_id: optional_text(message, "initialMachineId")
                .filter(|id| !id.trim().is_empty()),
            initial_accounts_provider: optional_text(message, "initialAccountsProvider")
                .filter(|provider| provider == "claude" || provider == "codex"),
            account_chat: None,
            account_launch_group: None,
            sidebar_accounts: Vec::new(),
            initial_accounts_reconnect: optional_text(message, "initialAccountsReconnect")
                .filter(|id| !id.trim().is_empty()),
            initial_accounts_account: optional_text(message, "initialAccountsAccount")
                .filter(|id| !id.trim().is_empty()),
            accounts_sign_in: None,
            initial_voice_agent_key: optional_text(message, "initialVoiceAgentKey")
                .filter(|provider| provider == "xai" || provider == "openai"),
            initial_custom_view_id: optional_text(message, "initialCustomViewId"),
            initial_main_computer: optional_text(message, "initialMainComputer"),
            initial_extensions_tab: optional_text(message, "initialExtensionsTab")
                .filter(|tab| super::tabs::extensions::page_tabs::PageTab::from_id(tab).is_some()),
            initial_view_scope_key: optional_text(message, "initialViewScopeKey"),
            initial_project_id: optional_text(message, "initialProjectId")
                .filter(|id| !id.trim().is_empty()),
            window_workspace_id: None,
            sidebar_workspaces: None,
            open_color_picker: None,
            open_select: None,
            gxserver_rpc_available: false,
            read_aloud_voices: Vec::new(),
            drawn_by_app: false,
            air: false,
            ask_to_skip: false,
            preview_state: None,
        }
    }

    /// The Devices page this open lands on; `None` for an open of any other page. A saved computer
    /// or a section wins over the page's own id, so an old `remote` address with a section opens
    /// that section's page.
    pub(crate) fn devices_page(&self) -> Option<SettingsTabId> {
        if let Some(tab) = self.initial_tab
            && !tab.is_devices_page()
            && self.initial_remote_section.is_none()
            && self.initial_remote_machine_id.is_none()
        {
            return None;
        }
        if self.initial_remote_machine_id.is_some() {
            return Some(SettingsTabId::Remote);
        }
        self.initial_remote_section
            .as_deref()
            .or(self.initial_section.as_deref())
            .and_then(SettingsTabId::devices_page_of)
            .or(self.initial_tab.filter(|tab| tab.is_devices_page()))
            .or(self
                .initial_remote_section
                .as_ref()
                .map(|_| SettingsTabId::Remote))
    }

    /// Opens Gx Air's simple settings, on General unless a page is named.
    #[cfg(not(ghostex_web))]
    pub(crate) fn show_air(&mut self) {
        self.air = true;
        let named = self.initial_tab.is_some()
            || self.initial_section.is_some()
            || self.initial_sidebar_tags_action.is_some()
            || self.devices_page().is_some();
        if !named {
            self.initial_tab = Some(super::air::GENERAL);
        }
    }

    /// Whether this Settings never changes where the next one opens.
    pub(crate) fn leaves_no_memory(&self) -> bool {
        self.drawn_by_app || self.air
    }

    /// The page asked for, or General, the start page of Settings.
    pub(crate) fn requested_tab(&self) -> SettingsTabId {
        self.initial_tab.unwrap_or(SettingsTabId::Experience)
    }
}

/// What the New chats start with row asks for before it reads the facts again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DefaultAgentAction {
    Read,
    /// The setting was just picked in the row: it is the choice again where a chat's pick had
    /// taken over ("one choice for every project").
    Picked,
    /// Every project and Space forgets its own pick.
    UseEverywhere,
}

/// What the New chats start with row shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct DefaultAgentFacts {
    /// The agent a project without its own pick starts now.
    pub(crate) current: Option<String>,
    /// The names of the projects (or Spaces) that keep starting another agent than the default.
    pub(crate) others: Vec<String>,
    /// `others` are Spaces: Remember the agent you pick is Per Space.
    pub(crate) others_are_spaces: bool,
}

/// What the Undo button of a notice does.
pub(crate) type NoticeUndo = std::rc::Rc<dyn Fn(&mut gpui::App)>;

/// What the Settings modal asks the app to do. The native twin of the React modal's props
/// (`onPatch`, `onChange`, `onClose`) and of every `vscode.postMessage` it made.
pub(crate) enum SettingsModalCommand {
    /// `updateSettingsPatch`: a granular save merged onto the stored settings.
    SavePatch {
        patch: Map<String, Value>,
        source: String,
    },
    /// `updateSettings`: a whole-settings save (presets, Reset to defaults, the Ghostty buttons).
    SaveSettings {
        settings: Map<String, Value>,
        source: String,
    },
    /// How many rows some lists have, for `listRows` in the `settingsModalNavigation` as it is saved
    /// now (`store::with_list_rows`): from a page that never saves where Settings reopens.
    SaveListRows(Map<String, Value>),
    /// A message the React modal posted with `vscode.postMessage` (it reached the app as
    /// `{ type: "sidebarCommand", message }`), handled exactly as that message is.
    PostMessage(Value),
    /// In Auto, the Themes page shows the setup the computer is not using (`Some(light)`) live
    /// while it is edited, or goes back to the computer's (`None`) (CDXC:Theming 2026-12-03 in
    /// helpers/titlebar/chrome_colors.rs).
    PreviewAppearance(Option<bool>),
    /// One of the app's notices, over Settings while it is open (window/toast/placement.rs).
    Toast {
        level: String,
        title: String,
        description: String,
        /// What its Undo button does; without one it has no button.
        undo: Option<NoticeUndo>,
    },
    /// `ColorField`'s swatch (`<input type="color">`): the system colour panel, owned by the
    /// Settings window, starting at `initial` (`#rrggbb`). Each colour it picks comes back
    /// through `GpuiSettingsModalWindow::receive_system_color(key, ..)`, which saves it as the
    /// input's `onChange` did.
    PickSystemColor { key: String, initial: String },
    /// A POST to the local gxserver (`/api/tailcatStatus`, `/api/agentCliMaintenance`, ...) the
    /// way the React page's `RemoteSetupRpc` / `AgentCliConnection` called it; `reply` runs on
    /// the main thread with the envelope's `result` or the error message.
    GxserverRpc {
        path: String,
        params: Value,
        timeout: std::time::Duration,
        reply: GxserverRpcReply,
    },
    /// Approves approval request `id` of this computer's gxserver for the owner: the system
    /// prompt (Touch ID / Windows Hello / polkit), then the signed approval (the app's
    /// `owner_security`, GitHub #495). Settings > Devices's Approve on a waiting phone or computer.
    ApproveRequest { id: String, reply: GxserverRpcReply },
    /// [`Self::GxserverRpc`] sent to a connected remote machine's gxserver through its tunnel
    /// (`remote_conn/settings_rpc.rs`): Settings > Agents and Integrations with that machine picked.
    RemoteGxserverRpc {
        machine_id: String,
        path: String,
        params: Value,
        timeout: std::time::Duration,
        reply: GxserverRpcReply,
    },
    /// The agent new chats start with and the projects that keep another one, for Settings > Agents
    /// > New chats start with, after doing `action` (gx_store/default_agent.rs).
    DefaultAgent {
        action: DefaultAgentAction,
        reply: Box<dyn FnOnce(DefaultAgentFacts, &mut gpui::App)>,
    },
    /// Writes `text` to the clipboard with the app's copy feedback (`playCopySound` and the
    /// "Copied!" bubble) the React copy buttons gave.
    CopyToClipboard(String),
    /// A plain HTTP GET the React page made with `fetch` (an extension's README, changelog and
    /// screenshots from the catalog). A `url` that starts with `/` is a gxserver path (the
    /// extension icons under `/ext/<id>/...`); `reply` runs on the main thread with the body.
    HttpGet { url: String, reply: HttpGetReply },
    /// A PNG picture of the app's main window as it is on screen now (Submit to Community themes),
    /// or why there is none.
    CaptureAppWindow { reply: HttpGetReply },
    /// Puts a PNG picture on the clipboard (the screenshot Submit to Community themes asks the
    /// person to paste into the GitHub issue).
    CopyImageToClipboard(Vec<u8>),
    /// A message the React page posted to the app-modal host itself (`postAppModalHostMessage`:
    /// `accountTitlebarChanged`, `accountSetup`), handled exactly as the host bridge handles it.
    HostMessage(Value),
    /// Stores the dialogs and forms Settings has open (`OPEN_FORMS_STORAGE_KEY`, see
    /// settings_modal/restore.rs); `None` removes the stored value.
    SaveOpenForms(Option<String>),
    /// The modal removed its own window.
    Close,
    /// Closes Settings and opens the compact floating Theme Editor window (Q4386).
    OpenThemeEditor,
    /// Closes the floating Theme Editor and opens Settings > Themes (Q4386).
    OpenThemeSettings,
    /// From Gx Air's settings.
    SwitchToGxMax,
    /// A sign-in the Accounts page started finished after the page closed: show Settings at
    /// Accounts (`tabs/accounts/sign_in_watch.rs`).
    OpenAccounts,
}

/// The answer of a [`SettingsModalCommand::GxserverRpc`].
pub(crate) type GxserverRpcReply = Box<dyn FnOnce(Result<Value, String>, &mut gpui::App)>;

/// The answer of a [`SettingsModalCommand::HttpGet`].
pub(crate) type HttpGetReply = Box<dyn FnOnce(Result<Vec<u8>, String>, &mut gpui::App)>;

pub(crate) type SettingsModalHost = Rc<dyn Fn(SettingsModalCommand, &mut gpui::App)>;

#[cfg(test)]
mod tests {
    use super::{RailTier, SettingsTabId};

    /// CDXC:Settings 2026-10-29: General's groups are pages of their own and `settings` still
    /// opens Chat.
    #[test]
    fn general_split_into_pages() {
        assert_eq!(
            SettingsTabId::from_id("settings"),
            Some(SettingsTabId::Chat)
        );
        assert_eq!(
            SettingsTabId::from_id("tools"),
            Some(SettingsTabId::FilesLinks)
        );
        // The pages merged on 2026-12-28 open where their rows went.
        for (old, page) in [
            ("textFonts", SettingsTabId::Experience),
            ("sizeZoom", SettingsTabId::Experience),
            ("windowLayout", SettingsTabId::Experience),
            ("browserProfiles", SettingsTabId::Browser),
        ] {
            assert_eq!(SettingsTabId::from_id(old), Some(page), "{old}");
            let open = super::SettingsOpenRequest::from_open_message(
                "settings",
                &serde_json::json!({ "initialTab": old }),
            );
            assert_eq!(open.initial_section.as_deref(), Some(old));
            assert_eq!(
                super::super::search::general_page_of_section(old),
                Some(page)
            );
        }
        assert_eq!(SettingsTabId::FilesLinks.title(), "Files & Links");
        assert_eq!(
            SettingsTabId::general_page("system"),
            Some(SettingsTabId::PowerSleep)
        );
        for tab in SettingsTabId::RAIL_ORDER {
            assert_eq!(SettingsTabId::from_id(tab.id()), Some(tab), "{tab:?}");
            assert_eq!(tab.is_general_page(), tab.general_group().is_some());
        }
    }

    /// CDXC:Settings 2026-12-05 and 2026-12-12: the icon rail's entries in order, each one unbroken run in
    /// `RAIL_ORDER`: Updates and Experience alone on top, Accounts alone below Agents, About alone at the bottom, and Extensions
    /// holding the catalog page first followed by the extension-owned pages.
    #[test]
    fn rail_lists_the_top_pages_then_five_groups_then_extensions() {
        let grouped: Vec<(&str, &str, Vec<&str>)> = {
            let mut groups: Vec<(&str, &str, Vec<&str>)> = Vec::new();
            for tab in SettingsTabId::RAIL_ORDER {
                let tier = tab.tier();
                match groups.last_mut() {
                    Some((short, title, pages))
                        if *short == tier.short_label() && *title == tier.title() =>
                    {
                        pages.push(tab.title())
                    }
                    _ => groups.push((tier.short_label(), tier.title(), vec![tab.title()])),
                }
            }
            groups
        };
        assert_eq!(
            grouped,
            [
                ("Updates", "Updates", vec!["Updates"]),
                ("General", "General", vec!["General"]),
                (
                    "Interface",
                    "Interface",
                    vec!["Themes", "Sidebar", "Sessions", "Flow", "Broadcast Mode"]
                ),
                (
                    "Working",
                    "Working",
                    vec![
                        "Chat",
                        "Chat Box",
                        "Chat Transcript",
                        "Boosts",
                        "Terminal",
                        "Files & Links",
                        "Browser",
                        "Projects"
                    ]
                ),
                (
                    "Input",
                    "Input",
                    vec!["Hotkeys", "Dictation", "Voice Agent"]
                ),
                (
                    "Agents",
                    "Agents",
                    vec![
                        "Agents",
                        "Background model",
                        "Media Gen",
                        "Coordinators",
                        "Agent Permissions",
                        "Autopilot",
                        "Secrets",
                        "Integrations",
                        "Browser Use",
                        "Computer Use",
                        "Grok Bot"
                    ]
                ),
                ("Accounts", "Accounts", vec!["Accounts"]),
                (
                    "Devices",
                    "Devices",
                    vec!["Your devices", "Ways to connect", "Remote screen", "Apps"]
                ),
                (
                    "Connect",
                    "Connections",
                    vec!["Sync", "Shared Chats", "Share Links"]
                ),
                (
                    "System",
                    "System",
                    vec!["Permissions", "Notifications", "Power & Sleep"]
                ),
                (
                    "Extensions",
                    "Extensions",
                    vec![
                        "Extensions",
                        "Workspaces",
                        "Cloud Boxes",
                        "Connectors",
                        "Actions",
                        "Open In",
                        "Beads",
                        "Storage",
                        "Grok Bot Embed",
                        "Freefall",
                        "Bots mode",
                        "Default Apps",
                        "Debugging"
                    ]
                ),
                ("About", "About", vec!["About"]),
            ]
        );
        let mut runs: Vec<RailTier> = SettingsTabId::RAIL_ORDER
            .iter()
            .map(|tab| tab.tier())
            .collect();
        runs.dedup();
        assert_eq!(runs, RailTier::ALL);
    }

    /// The seven pages Devices had until 2026-12-28 are saved in navigation, links and commands.
    #[test]
    fn every_old_devices_page_and_link_opens_the_page_that_has_it_now() {
        let page = SettingsTabId::devices_page_of;
        for old in [
            "remote",
            "yourComputers",
            "remoteMachines",
            "currentMachine",
            "addComputer",
        ] {
            assert_eq!(page(old), Some(SettingsTabId::Remote), "{old}");
        }
        for old in [
            "easyConnect",
            "tailscale",
            "remoteAdvanced",
            "currentMachineSsh",
        ] {
            assert_eq!(page(old), Some(SettingsTabId::DevicesPairing), "{old}");
        }
        assert_eq!(page("remoteScreen"), Some(SettingsTabId::DevicesScreen));
        assert_eq!(page("outsideApps"), Some(SettingsTabId::DevicesApps));
        assert_eq!(page("accounts"), None);
        for (section, title) in ghostex_settings_catalog::DEVICES_PAGES {
            assert_eq!(page(section).map(SettingsTabId::title), Some(title));
        }
    }

    /// CDXC:VoiceMode 2026-11-08: Voice Agent sits right under Dictation in their group; `voice`
    /// opens Dictation and `voiceAgent` Voice Agent.
    #[test]
    fn voice_agent_follows_dictation() {
        let order = SettingsTabId::RAIL_ORDER;
        let position = |tab| order.iter().position(|t| *t == tab).unwrap();
        assert_eq!(
            position(SettingsTabId::VoiceAgent),
            position(SettingsTabId::Dictation) + 1
        );
        for tab in [SettingsTabId::Dictation, SettingsTabId::VoiceAgent] {
            assert_eq!(tab.tier(), RailTier::Input);
            assert!(!tab.in_extensions_group());
        }
        assert_eq!(SettingsTabId::Dictation.title(), "Dictation");
        assert_eq!(SettingsTabId::VoiceAgent.title(), "Voice Agent");
        assert_eq!(
            SettingsTabId::from_id("dictation"),
            Some(SettingsTabId::Dictation)
        );
        assert_eq!(
            SettingsTabId::from_id("voice"),
            Some(SettingsTabId::Dictation)
        );
        assert_eq!(
            SettingsTabId::from_id("voiceAgent"),
            Some(SettingsTabId::VoiceAgent)
        );
    }

    /// CDXC:Settings 2026-12-05: About stands alone at the bottom; Extensions is its own icon-rail group with
    /// the Extensions page first followed flatly by the extension-owned pages; the page keeps its
    /// `extensions` id for deep links.
    #[test]
    fn extensions_page_sits_below_about_with_its_folding_pages_after_it() {
        let order = SettingsTabId::RAIL_ORDER;
        let position = |tab| order.iter().position(|t| *t == tab).unwrap();
        assert_eq!(SettingsTabId::About.tier(), RailTier::About);
        assert_eq!(order.last(), Some(&SettingsTabId::About));
        assert_eq!(SettingsTabId::Extensions.tier(), RailTier::Extensions);
        assert!(!SettingsTabId::Extensions.in_extensions_group());
        assert!(!SettingsTabId::About.in_extensions_group());
        for tab in SettingsTabId::EXTENSIONS_GROUP {
            assert_eq!(tab.tier(), RailTier::Extensions, "{tab:?}");
            assert!(
                position(tab) > position(SettingsTabId::Extensions),
                "{tab:?}"
            );
        }
        assert_eq!(
            SettingsTabId::EXTENSIONS_GROUP[0],
            SettingsTabId::Workspaces
        );
        assert_eq!(
            SettingsTabId::from_id("extensions"),
            Some(SettingsTabId::Extensions)
        );
        assert_eq!(SettingsTabId::Extensions.title(), "Extensions");
    }
}
