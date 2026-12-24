use crate::rows::{row, section, Page, Section};

/// Settings › Computer Use: installing and managing the tools that let agents use the
/// apps on this computer: Fast Computer Use (Trycua's Cua Driver) and, on an Apple
/// Silicon Mac, SpaceO's hidden screen.
///
/// CDXC:Settings 2026-12-09 DECISION:
/// User (Q998): "i want a separate page called \"Browser Use\" and a separate page called \"Computer Use\". Each just specific to installing/managing/and other settins related to that feature specifically since those 2 are super important". Both pages come out of Integrations and sit right after it; Integrations keeps Floating Capture, the Ghostex CLI, Agent skills and Tools.
/// CDXC:MacPermissions 2026-12-24 DECISION: User (Q2566 "one line"): Computer Use keeps one line about its macOS permissions that opens Settings > macOS Permissions, where they are allowed.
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
            row("cuaDriver", "Fast Computer Use", "Install, update, reinstall or uninstall Trycua's Cua Driver, which lets any agent use the apps on your computer: it looks at the screen, clicks and types. It also adds the cua-driver skill agents read. Start it with the Computer use Boost; it uses many more tokens than reading a page as text."),
            row("spaceo", "SpaceO", "SpaceO provides a separate display on Apple Silicon Macs running macOS 14 or later."),
            row("computerUsePermissions", "macOS permissions", "Whether macOS lets Fast Computer Use and SpaceO see the screen, click and type, with a button that opens Settings > macOS Permissions."),
        ],
    )
}
