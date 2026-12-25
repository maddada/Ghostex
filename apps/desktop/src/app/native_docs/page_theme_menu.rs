//! The ⋯ menu of a Live page open in the Files view: the one row that switches the page's theme,
//! which the page no longer draws itself when the Files view loads it (`native_docs_page_surface_url`,
//! CDXC:SessionChat 2026-12-06 DECISION in server/src/visual_pages/kit.rs). The floating page
//! window's ⋯ menu has the same row (window/visual_page_modal/more_menu_panel.rs `page_theme_row`,
//! CDXC:SessionChat 2026-12-25 there).

use std::cell::Cell;
use std::time::Duration;

use futures::FutureExt as _;
use gpui::{Bounds, Context, Pixels, Window};
use serde_json::json;

use crate::GhostexGpuiApp;
use crate::app::context_menu::GpuiContextMenu;
use crate::app::window::visual_page_modal::{
    READ_PAGE_THEME, page_theme_row, set_page_theme_script, switchable_theme,
};

thread_local! {
    /// Where the page header's ⋯ button is, so its menu opens below it.
    pub(crate) static PAGE_MORE_MENU_ANCHOR: Cell<Bounds<Pixels>> = Cell::new(Bounds::default());
}

/// How long the page has to say its theme before the menu opens without it.
const READ_TIMEOUT: Duration = Duration::from_secs(1);

impl GhostexGpuiApp {
    /// The page header's ⋯ button: asks the page for its theme, then opens Dark theme or
    /// Light theme, the one the page is not on, below the button. A page that sets its own colours
    /// (or an older gxserver's page) cannot be switched, so its row shows greyed out.
    pub(crate) fn native_docs_show_page_theme_menu(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let surface = self.native_docs.page_surface.clone();
        cx.spawn_in(window, async move |this, cx| {
            let answer = match surface.as_ref().and_then(|surface| {
                surface
                    .update(cx, |surface, _| {
                        surface.evaluate_page_script(READ_PAGE_THEME)
                    })
                    .ok()
                    .flatten()
            }) {
                Some(mut pending) => {
                    let timeout = cx.background_executor().timer(READ_TIMEOUT);
                    let answer = futures::select! {
                        answer = (&mut pending.settled).fuse() => answer.ok().flatten(),
                        _ = timeout.fuse() => None,
                    };
                    drop(pending);
                    answer
                }
                None => None,
            };
            let theme = answer.as_deref().and_then(switchable_theme);
            let _ = this.update_in(cx, |this, window, cx| {
                let light = theme == Some("light");
                let (label, icon) = page_theme_row(light);
                let next = if light { "dark" } else { "light" };
                let menu = GpuiContextMenu::new().menu_with_icon_and_check(
                    label,
                    icon,
                    false,
                    theme.is_none(),
                    super::actions::action(json!({ "type": "pageTheme", "theme": next })),
                );
                let trigger = PAGE_MORE_MENU_ANCHOR.with(|cell| cell.get());
                this.native_docs_show_menu(menu, trigger, true, window, cx);
            });
        })
        .detach();
    }

    /// Dark theme or Light theme from the page's ⋯ menu.
    pub(crate) fn native_docs_set_page_theme(&mut self, theme: &str, cx: &mut Context<Self>) {
        let Some(surface) = self
            .native_docs
            .page_surface
            .as_ref()
            .and_then(|surface| surface.upgrade())
        else {
            return;
        };
        let script = set_page_theme_script(theme);
        surface.update(cx, |surface, _| surface.execute_app_owned_script(&script));
    }
}
