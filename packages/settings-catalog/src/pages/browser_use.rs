use crate::rows::{row, section, Page, Section};

/// Settings › Browser Use: how agents use websites. OpenCode Browse drives the user's own signed-in
/// Chrome (Ghostex shows whether it is set up and types its commands into a terminal; it installs
/// nothing itself), and the embedded browser section covers Ghostex's own Browser panes.
///
/// CDXC:Settings 2026-12-09 SEE-ALSO: the DECISION is in pages/computer_use.rs; the page is drawn by
/// apps/desktop/src/app/window/settings_modal/tabs/integrations/open_code_browse.rs and tool_sections.rs.
pub(crate) fn page() -> Page {
    Page {
        id: "browserUse",
        title: "Browser Use",
        sections: vec![browser_use()],
    }
}

pub(crate) fn browser_use() -> Section {
    section(
        "browserUse",
        "Browser Use",
        vec![
            row("openCodeBrowse", "OpenCode Browse (your own Chrome)", "Lets agents use your real, signed-in Chrome (or Edge, Brave, Arc and other Chromium browsers) in background tabs of their own, with the logins you already have. It is free and open source from the makers of OpenCode. Ghostex shows whether it is set up; Set up, Pair browser and Uninstall open a terminal with its command typed in for you to run. The Browser use Boost sends website tasks to it."),
            row("embeddedBrowser", "Embedded browser", "Agents can drive the pages in Ghostex's own Browser with ghostex browser, and the Embedded Browser use Boost asks for it. The Chromium runtime it runs on is in Settings > Browser."),
        ],
    )
}
