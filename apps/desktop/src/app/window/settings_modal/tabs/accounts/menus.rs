//! The page's ⋯ menus (the page menu in the Accounts header, each account's menu in its pane), on
//! the shared ⋯ menu of Settings (fields/more_menu.rs).
use super::super::super::fields::{HasMoreMenu, MoreMenu, OpenMenu, settings_more_menu};
use super::super::super::palette::SettingsPalette;
use super::AccountsTab;
use gpui::{AnyElement, Context};

pub(crate) type MenuRow = super::super::super::fields::MenuRow<AccountsTab>;

impl HasMoreMenu for AccountsTab {
    fn open_more_menu(&mut self) -> &mut Option<OpenMenu> {
        &mut self.open_menu
    }
}

impl AccountsTab {
    /// A ⋯ button that opens `rows` under it; `key` tells the page's menus apart.
    pub(crate) fn render_more_menu(
        &mut self,
        p: &SettingsPalette,
        key: &str,
        tooltip: &str,
        rows: Vec<MenuRow>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let menu = MoreMenu {
            page: "accounts",
            key,
            tooltip: tooltip.to_string().into(),
            size: 26.0,
        };
        settings_more_menu(self, p, menu, rows, cx)
    }
}
