use crate::rows::{row, section, Page, Section};

/// Settings › Computer Use: installing, managing and allowing the tools that let agents use the
/// apps on this computer: Fast Computer & Browser Use (Trycua's Cua Driver) and, on an Apple
/// Silicon Mac, SpaceO's hidden screen.
///
/// CDXC:Settings 2026-12-09 DECISION:
/// User (Q998): "i want a separate page called \"Browser Use\" and a separate page called \"Computer Use\". Each just specific to installing/managing/and other settins related to that feature specifically since those 2 are super important". Both pages come out of Integrations and sit right after it; Integrations keeps Floating Capture, the Ghostex CLI, Agent skills and Tools.
/// SEE-ALSO: pages/browser_use.rs, apps/desktop/src/app/window/settings_modal/tabs/integrations/tool_sections.rs (the page's sections).
pub(crate) fn page() -> Page {
    Page {
        id: "computerUse",
        title: "Computer Use",
        sections: vec![computer_use()],
    }
}

pub(crate) fn computer_use() -> Section {
    section(
        "computerUse",
        "Computer Use",
        vec![
            row("cuaDriver", "Fast Computer & Browser Use", "Install, update, reinstall or uninstall Trycua's Cua Driver, which lets any agent use the apps on your computer: it looks at the screen, clicks and types. It also adds the cua-driver skill agents read. Start it with the Computer use Boost; it uses many more tokens than reading a page as text."),
            row("cuaPermissions", "Fast Computer & Browser Use Permissions", "Fast Computer & Browser Use needs Accessibility to click and type in apps, and Screen Recording to understand what is visible on the desktop."),
            row("spaceo", "SpaceO", "On an Apple Silicon Mac with macOS 14 or later, install SpaceO so agents can use Mac apps on their own hidden screen while you keep your own screen, pointer and focus. Ghostex runs the official installer and keeps SpaceO running in the background, and agents read ghostex spaceo guide to use it; once installed, update, reinstall or uninstall it from the same row."),
            row("spaceoPermissions", "SpaceO Permissions", "SpaceO needs Accessibility to click and type in apps, and Screen Recording to take screenshots of the apps it runs."),
        ],
    )
}
