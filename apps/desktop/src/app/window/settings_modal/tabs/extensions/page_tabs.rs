//! The Extensions page's tabs (CDXC:Extensions 2026-11-09 in filter_bar.rs `render_page_tabs`):
//! which built-in categories, Store groups and sections each one shows.

/// One tab of the Extensions page, in the strip's order (Experimental last).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PageTab {
    /// The extensions we would turn on first, grouped by what they are for (CDXC:Extensions
    /// 2026-11-27 in staff_picks.rs). First, and where the page opens until you pick another tab.
    StaffPicks,
    /// Everything that is on, from every other tab (CDXC:Extensions 2026-11-11 in sections.rs
    /// `render_on_section`).
    On,
    BuiltIn,
    Views,
    PanelsMenus,
    Installed,
    Community,
    Experimental,
}

impl PageTab {
    pub(crate) const ALL: [PageTab; 8] = [
        PageTab::StaffPicks,
        PageTab::On,
        PageTab::BuiltIn,
        PageTab::Views,
        PageTab::PanelsMenus,
        PageTab::Installed,
        PageTab::Community,
        PageTab::Experimental,
    ];

    /// The id saved as `extensionsTab` in `settingsModalNavigation`.
    pub(crate) fn id(self) -> &'static str {
        match self {
            PageTab::StaffPicks => "staffPicks",
            PageTab::On => "on",
            PageTab::BuiltIn => "builtIn",
            PageTab::Views => "views",
            PageTab::PanelsMenus => "panelsMenus",
            PageTab::Installed => "installed",
            PageTab::Community => "community",
            PageTab::Experimental => "experimental",
        }
    }

    pub(crate) fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|tab| tab.id() == id)
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            PageTab::StaffPicks => "Staff picks",
            PageTab::On => "On",
            PageTab::BuiltIn => "Built-in",
            PageTab::Views => "Views",
            PageTab::PanelsMenus => "Panels & menus",
            PageTab::Installed => "Installed",
            PageTab::Community => "Community",
            PageTab::Experimental => "Beta",
        }
    }

    /// What the tab is for, behind the (i) at the end of the strip. Staff picks' groups and Views'
    /// sections have titles with an (i) of their own.
    pub(crate) fn about(self) -> Option<&'static str> {
        match self {
            PageTab::StaffPicks | PageTab::Views => None,
            PageTab::On => Some(
                "Everything you have turned on, from every tab. Something you turn off here stays until you leave the tab.",
            ),
            PageTab::BuiltIn => Some("Parts of Ghostex you can switch off."),
            PageTab::PanelsMenus => Some(
                "Buttons in the work area header and entries in the sidebar's and the rail's menus.",
            ),
            PageTab::Installed => Some(
                "Extensions you installed, and Collab, which Ghostex downloads when you turn it on.",
            ),
            PageTab::Community => Some("Reviewed and tested by @maddada."),
            PageTab::Experimental => Some("Early features. Most are off until you turn them on."),
        }
    }

    /// The built-in categories (the catalog's `GHOSTEX_OFFICIAL_EXTENSION_CATEGORIES` ids) it shows.
    pub(crate) fn categories(self) -> &'static [&'static str] {
        match self {
            PageTab::BuiltIn => &["features"],
            PageTab::Views => &["project-websites", "code-and-files", "planning"],
            PageTab::PanelsMenus => &["header-buttons", "menus-and-panels"],
            PageTab::Experimental => &["experimental"],
            PageTab::StaffPicks | PageTab::On | PageTab::Installed | PageTab::Community => &[],
        }
    }

    /// The tab a built-in category is listed under.
    pub(crate) fn of_category(category: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|tab| tab.categories().contains(&category))
            .unwrap_or(PageTab::BuiltIn)
    }
}
