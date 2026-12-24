//! A page's right-click menu, and the rows an island's own menu has for its page.

use ghostex_islands_core::ContentId;
use gpui::{Context, Window, point, px};
use serde_json::{Value, json};

use super::page_bar::PageWish;
use super::pages::PageKey;
use crate::GhostexGpuiApp;
use crate::app::helpers::*;
use crate::app::window::GpuiTitlebarPopupKind;
use crate::app::workspace_reconcile::browser_page_gpui_context_menu;
use crate::cef;

/// What an island's menu can do with its page, by what a picked row says.
const ROWS: [(&str, &str, &str); 4] = [
    ("history", "History", "history"),
    ("copyAddress", "Copy address", "copy"),
    ("openOutside", "Open in default browser", "external-link"),
    ("openInClassic", "Open in Classic", "app-window"),
];

pub(super) fn page_rows(page: ContentId, row: impl Fn(&str, &str, Value) -> Value) -> Vec<Value> {
    let rows = ROWS.iter();
    rows.map(|(does, label, icon)| row(label, icon, json!({ "do": does, "content": page.0 })))
        .collect()
}

pub(super) fn wish_of_row(does: &str) -> Option<PageWish> {
    Some(match does {
        "history" => PageWish::History,
        "copyAddress" => PageWish::CopyAddress,
        "openOutside" => PageWish::OpenOutside,
        "openInClassic" => PageWish::OpenInClassic,
        _ => return None,
    })
}

impl GhostexGpuiApp {
    /// Chromium's rows for a right-click, where the page was clicked.
    pub(super) fn show_island_page_menu(
        &mut self,
        id: ContentId,
        menu: cef::BrowserPageContextMenu,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let surface = self.island_page_surface(id);
        let Some(origin) = surface.and_then(|surface| surface.read(cx).view_origin()) else {
            return;
        };
        let position = point(origin.x + px(menu.x), origin.y + px(menu.y));
        browser_page_gpui_context_menu(menu).show_for_app(cx.entity(), position, window, cx);
    }

    /// Escape, which only the page got (CDXC:ContextMenus 2026-12-15 in cef/shell/lifecycle.rs).
    pub(super) fn close_island_page_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let menu = GpuiTitlebarPopupKind::ContextMenu;
        if self.titlebar_popup_menu_open(menu) {
            self.close_gpui_titlebar_popup(Some(menu), window, cx);
        }
    }

    pub(super) fn copy_island_page_address(&mut self, page: &PageKey, cx: &mut Context<Self>) {
        if let Some(tab) = self.island_page_tab(page) {
            gpui_copy_to_clipboard(gpui::ClipboardItem::new_string(tab.url.clone()), cx);
        }
    }

    pub(super) fn open_island_page_outside(&mut self, page: &PageKey, cx: &mut Context<Self>) {
        if let Some(tab) = self.island_page_tab(page).cloned() {
            self.open_browser_page_externally(&tab, cx);
        }
    }

    /// The same tab in today's window.
    pub(super) fn open_island_page_in_classic(&mut self, page: &PageKey, cx: &mut Context<Self>) {
        let Some(tab) = self.island_page_tab(page) else {
            return;
        };
        let target = tab.notification_target;
        self.defer_in_main_window(cx, move |this, window, cx| {
            this.leave_islands_for_todays_window(cx);
            this.show_browser_tab_of_notification(target, window, cx);
        });
    }
}
