//! The page's ⋯ menus, on the shared ⋯ menu of Settings (fields/more_menu.rs).
use super::super::super::fields::{HasMoreMenu, MenuRow, MoreMenu, OpenMenu, settings_more_menu};
use super::super::super::palette::SettingsPalette;
use super::AgentsTab;
use gpui::{AnyElement, Context};

impl HasMoreMenu for AgentsTab {
    fn open_more_menu(&mut self) -> &mut Option<OpenMenu> {
        &mut self.open_menu
    }
}

impl AgentsTab {
    /// A ⋯ button that opens `rows` under it; `key` tells the page's menus apart.
    pub(super) fn render_more_menu(
        &mut self,
        p: &SettingsPalette,
        key: &str,
        tooltip: &str,
        rows: Vec<MenuRow<Self>>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let menu = MoreMenu {
            page: "agents",
            key,
            tooltip: tooltip.to_string().into(),
            size: 26.0,
        };
        settings_more_menu(self, p, menu, rows, cx)
    }
}
