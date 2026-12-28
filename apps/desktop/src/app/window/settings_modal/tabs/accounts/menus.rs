//! Accounts' ⋯ menus (fields/more_menu.rs): the page menu and each account's.
use super::super::super::fields::{OwnsMoreMenus, render_more_menu};
use super::super::super::palette::SettingsPalette;
use super::AccountsTab;
use gpui::{AnyElement, Context};

pub(crate) type MenuRow = super::super::super::fields::MenuRow<AccountsTab>;

impl OwnsMoreMenus for AccountsTab {
    const MORE_MENUS: &'static str = "accounts";

    fn open_more_menu(&mut self) -> &mut Option<String> {
        &mut self.open_menu
    }
}

impl AccountsTab {
    pub(crate) fn render_more_menu(
        &mut self,
        p: &SettingsPalette,
        key: &str,
        tooltip: &str,
        rows: Vec<MenuRow>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        render_more_menu(self, p, key, tooltip, rows, cx)
    }
}
