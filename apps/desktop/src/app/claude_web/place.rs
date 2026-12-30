//! The built-in web pages that take the sessions column's place (claude_web/takeover.rs): Claude
//! (claude.ai on the saved Claude accounts' sign-ins, claude_web/accounts.rs), Grok (grok.com on
//! Ghostex's own Grok logins, claude_web/grok.rs), Codex Web and Hermes Web.
//!
//! CDXC:Extensions 2026-11-09 DECISION:
//! User: "let's please add an extension to the app like the claude one ... but this one is to open different grok bot logins". Grok is built the way Claude is, so it reuses Claude's takeover instead of copying it: one of them is on at a time, its sidebar button shows as on, and clicking the other one's button switches to it in place (the layout from before either of them is kept, so turning it off goes back there). Everything else Claude's takeover decided (the hidden panels, the header, opened sessions, showing the sidebar) holds for Grok unchanged.

use crate::app::consts::*;
use crate::app::model::titlebar_mode::*;
use crate::shared_settings;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WebPlace {
    Claude,
    Grok,
    Codex,
    Hermes,
    /// A link of the sidebar's ⋯ menu (app/custom_links/): one page for whichever link was opened.
    Link,
}

impl WebPlace {
    pub(crate) const ALL: [Self; 5] = [
        Self::Claude,
        Self::Grok,
        Self::Codex,
        Self::Hermes,
        Self::Link,
    ];

    pub(crate) fn view_id_str(self) -> &'static str {
        match self {
            Self::Claude => CLAUDE_WEB_VIEW_ID,
            Self::Grok => GROK_WEB_VIEW_ID,
            Self::Codex => CODEX_WEB_VIEW_ID,
            Self::Hermes => HERMES_WEB_VIEW_ID,
            Self::Link => LINK_WEB_VIEW_ID,
        }
    }

    pub(crate) fn view_id(self) -> ExtensionId {
        ExtensionId::new(self.view_id_str()).expect("built-in view ID")
    }

    pub(crate) fn mode(self) -> TitlebarMode {
        TitlebarMode::Extension(self.view_id())
    }

    pub(crate) fn title(self) -> &'static str {
        match self {
            Self::Claude => "Claude",
            Self::Grok => "Grok Bot",
            Self::Codex => "Codex Web",
            Self::Hermes => "Hermes Web",
            Self::Link => "The link",
        }
    }

    pub(crate) fn icon(self) -> &'static str {
        match self {
            Self::Claude => "agent-icons/claude.svg",
            Self::Grok => "agent-icons/grok-build.svg",
            Self::Codex => "agent-icons/codex.svg",
            Self::Hermes => "agent-icons/hermes-agent.svg",
            Self::Link => TITLEBAR_ICON_WORLD,
        }
    }

    /// Whether its built-in extension is on (Settings > Extensions).
    pub(crate) fn enabled(self) -> bool {
        let settings = shared_settings::shared_sidebar_settings_snapshot();
        match self {
            Self::Claude => settings.claude_web_enabled(),
            Self::Grok => settings.grok_web_enabled(),
            Self::Codex => settings.codex_web_enabled(),
            Self::Hermes => settings.hermes_web_enabled(),
            // Needs no extension: it is on while a link is picked (app/custom_links/).
            Self::Link => crate::app::custom_links::custom_link_page_link().is_some(),
        }
    }

    pub(crate) fn from_view_id(id: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|place| place.view_id_str() == id)
    }

    pub(crate) fn from_mode(mode: TitlebarMode) -> Option<Self> {
        match mode {
            TitlebarMode::Extension(id) => Self::from_view_id(id.as_str()),
            _ => None,
        }
    }

    /// The name the window's shell state saves it under.
    pub(crate) fn slug(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Grok => "grok",
            Self::Codex => "codex",
            Self::Hermes => "hermes",
            Self::Link => "link",
        }
    }

    pub(crate) fn from_slug(slug: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|place| place.slug() == slug)
    }
}

/// What a takeover shows in the sessions column's place (claude_web/takeover.rs): Claude's or
/// Grok's page, or one of the app's own pages opened from the rail.
///
/// CDXC:Sidebar 2026-11-20 DECISION:
/// User (rail build brief): "Agents Hub and All Automations open as full takeovers of the work area + side panel like the Claude/Grok embeds (Agents Hub stops being its own window when opened from the rail)". They share Claude's takeover instead of copying it: one page is on at a time, the sidebar, the side panel and the Commands pane step aside and come back the same way, a session opened any way turns it off, and its rail icon shows as on and turns it off again. Agents Hub opened from anywhere else (the sidebar menu, the palette, Session details) is still its own window. Since 2026-12-28 Agents Hub keeps the sidebar (`keeps_sidebar`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TakeoverPage {
    Web(WebPlace),
    AgentsHub,
    AllAutomations,
    /// Usage (app/window/usage_window/), from the rail's Usage button, Commands and its hotkey.
    Usage,
    /// Storage (app/native_storage/), from the rail's Storage button while its scanner is installed.
    Storage,
    /// The Library (app/native_library/), from the rail's Library button.
    Library,
    /// The Library with Media Gen on, from the rail's Media Gen button.
    MediaGen,
    /// Achievements (app/native_achievements/), from the rail's ⋯ menu.
    Achievements,
    /// Live pages (app/native_live_pages/), from the rail's Live pages button.
    LivePages,
    /// The Inbox of every project (app/native_inbox/), from the sidebar's Inbox row.
    Inbox,
}

impl TakeoverPage {
    pub(crate) fn web(self) -> Option<WebPlace> {
        match self {
            Self::Web(place) => Some(place),
            Self::AgentsHub
            | Self::AllAutomations
            | Self::Usage
            | Self::Storage
            | Self::Library
            | Self::MediaGen
            | Self::Achievements
            | Self::LivePages
            | Self::Inbox => None,
        }
    }

    /// Whether it is the Library, whose one view the two buttons switch between.
    pub(crate) fn is_library(self) -> bool {
        matches!(self, Self::Library | Self::MediaGen)
    }

    /// The name the window's shell state saves it under.
    pub(crate) fn slug(self) -> &'static str {
        match self {
            Self::Web(place) => place.slug(),
            Self::AgentsHub => "agentsHub",
            Self::AllAutomations => "allAutomations",
            Self::Usage => "usage",
            Self::Storage => "storage",
            Self::Library => "library",
            Self::MediaGen => "mediaGen",
            Self::Achievements => "achievements",
            Self::LivePages => "livePages",
            Self::Inbox => "inbox",
        }
    }

    /// Whether the sessions sidebar stays as it was while this page is on, instead of stepping
    /// aside with the side panel and the Commands pane.
    ///
    /// CDXC:Sidebar 2026-12-05 DECISION:
    /// User: "when i click on usage in the rail please show it in the main chat area without a sidepanel there but keep the sidebar please dont hide the sidebar". Usage alone keeps the sidebar: the side panel and the Commands pane still step aside, the sidebar's toggle only shows or hides the sidebar, and turning Usage off puts the rest back as before. The other pages keep the 2026-11-20 decision above.
    ///
    /// CDXC:Sidebar 2026-12-28 DECISION:
    /// User: "in the agents hub, keep the sidebar shown so i can switch between stuff", then picked the layout that keeps it (Q3325): Agents Hub opened from the rail keeps the sidebar like Usage. For the Hub this supersedes "the sidebar steps aside" of the 2026-11-20 decision above.
    ///
    /// Storage, the Library, Achievements, Live pages and the Inbox are hub pages like Usage, so they keep the sidebar the same
    /// way (the Inbox's own row is in it).
    pub(crate) fn keeps_sidebar(self) -> bool {
        matches!(
            self,
            Self::AgentsHub
                | Self::Usage
                | Self::Storage
                | Self::Library
                | Self::MediaGen
                | Self::Achievements
                | Self::LivePages
                | Self::Inbox
        )
    }

    pub(crate) fn from_slug(slug: &str) -> Option<Self> {
        match slug {
            "agentsHub" => Some(Self::AgentsHub),
            "allAutomations" => Some(Self::AllAutomations),
            "usage" => Some(Self::Usage),
            "storage" => Some(Self::Storage),
            "library" => Some(Self::Library),
            "mediaGen" => Some(Self::MediaGen),
            "achievements" => Some(Self::Achievements),
            "livePages" => Some(Self::LivePages),
            "inbox" => Some(Self::Inbox),
            _ => WebPlace::from_slug(slug).map(Self::Web),
        }
    }
}
