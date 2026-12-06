//! The ⋯ menu of a Live page open in the Files view: the page's Dark and Light, which the page no
//! longer draws itself when the Files view loads it (`native_docs_page_surface_url`,
//! CDXC:SessionChat 2026-12-06 DECISION in server/src/visual_pages/kit.rs). The floating page
//! window's ⋯ menu has the same rows (window/visual_page_modal/more_menu.rs).

use std::cell::Cell;
use std::time::Duration;

use futures::FutureExt as _;
use gpui::{Bounds, Context, Pixels, Window};
use serde_json::json;

use crate::GhostexGpuiApp;
use crate::app::context_menu::GpuiContextMenu;
use crate::app::window::visual_page_modal::{
    READ_PAGE_THEME, set_page_theme_script, switchable_theme,
};

thread_local! {
    /// Where the page header's ⋯ button is, so its menu opens below it.
    pub(crate) static PAGE_MORE_MENU_ANCHOR: Cell<Bounds<Pixels>> = Cell::new(Bounds::default());
}

/// How long the page has to say its theme before the menu opens without it.
const READ_TIMEOUT: Duration = Duration::from_secs(1);

impl GhostexGpuiApp {
    /// The page header's ⋯ button: asks the page for its theme, then opens Dark and Light below
    /// the button, ticked on the page's theme. A page that sets its own colours (or an older
    /// gxserver's page) cannot be switched, so its rows show greyed out.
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
                let mut menu = GpuiContextMenu::new();
                for (label, icon, value) in [
                    ("Dark", "modals/settings/moon.svg", "dark"),
                    ("Light", "modals/settings/sun.svg", "light"),
                ] {
                    menu = menu.menu_with_icon_and_check(
                        label,
                        icon,
                        theme == Some(value),
                        theme.is_none(),
                        super::actions::action(json!({ "type": "pageTheme", "theme": value })),
                    );
                }
                let trigger = PAGE_MORE_MENU_ANCHOR.with(|cell| cell.get());
                this.native_docs_show_menu(menu, trigger, true, window, cx);
            });
        })
        .detach();
    }

    /// Dark or Light from the page's ⋯ menu.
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
