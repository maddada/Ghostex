//! The app's own commands: What's New, Check for Updates, New Window, How Ghostex Works, Restart and the two Quits.
//!
//! One list, so the sidebar menu and Quick Access's Commands tab offer the same rows with the same
//! words, and post the same message for the host to perform. Only the desktop app can do any of
//! them; a host that cannot says so (`MenuHost::app_lifecycle`, `QuickAccessData::app_lifecycle`)
//! and the rows are not offered.
//!
//! SEE-ALSO: apps/desktop/src/app/helpers/os_cli/main_menus.rs (the macOS menu bar's Ghostex menu,
//! whose labels these match), apps/desktop/src/app/gx_store/sidebar_more_menu.rs (the host).

/// The message type both surfaces post: `{ type, action }`, `action` being an [`AppLifecycleAction::id`].
pub const APP_LIFECYCLE_MESSAGE_TYPE: &str = "runAppLifecycleAction";

/// One app command as a menu row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AppLifecycleAction {
    pub id: &'static str,
    pub title: &'static str,
    pub icon: &'static str,
    /// The words Quick Access matches the row by.
    pub search_text: &'static str,
}

impl AppLifecycleAction {
    /// Whether the sidebar menu lists it under Updates; the others are under Ghostex.
    pub fn in_updates_menu(&self) -> bool {
        matches!(self.id, "whatsNew" | "checkForUpdates")
    }
}

/// Menu order, top to bottom: the Updates menu's rows ([`AppLifecycleAction::in_updates_menu`]),
/// then the Ghostex menu's.
///
/// CDXC:Updates 2026-12-30 DECISION:
/// User: What's New and Check for Updates shouldn't sit "in between other things that are unrelated". Of six layouts they picked "An Updates menu" (Q3984): the sidebar's menu has an Updates row above Ghostex that opens What's New, Check for Updates and Update Settings, and the Ghostex menu keeps the rest. Check for Updates wears two round arrows, no longer the download arrow of Import Chats, and the macOS menu bar has What's New right above it (Q3985). Supersedes What's New as the first row under Ghostex, from the same day.
pub const APP_LIFECYCLE_ACTIONS: [AppLifecycleAction; 7] = [
    AppLifecycleAction {
        id: "whatsNew",
        title: "What's New",
        icon: "sparkles",
        search_text: "What's New whats new release changelog changes update version news",
    },
    AppLifecycleAction {
        id: "checkForUpdates",
        title: "Check for Updates…",
        icon: "refresh",
        search_text: "Check for Updates update upgrade new version release install",
    },
    AppLifecycleAction {
        id: "newWindow",
        title: "New Window",
        icon: "copy-plus",
        search_text: "New Window open another second window monitor screen",
    },
    AppLifecycleAction {
        id: "howGhostexWorks",
        title: "How Ghostex Works",
        icon: "book",
        search_text: "How Ghostex Works start tour intro guide help learn coordinator",
    },
    AppLifecycleAction {
        id: "restart",
        title: "Restart Ghostex",
        icon: "rotate-clockwise",
        search_text: "Restart Ghostex relaunch reopen app",
    },
    AppLifecycleAction {
        id: "quit",
        title: "Quit Ghostex",
        icon: "x",
        search_text: "Quit Ghostex exit close app",
    },
    AppLifecycleAction {
        id: "quitWithBackgroundServices",
        title: "Quit Ghostex & BG Service",
        icon: "player-stop",
        search_text:
            "Quit Ghostex & BG Service exit stop background services gxserver daemons sessions",
    },
];
