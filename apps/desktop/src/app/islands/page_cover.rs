//! Broadcast mode in the strip: a page stays away until the user allows it, with a card in its place
//! that says so (app/broadcast_cover.rs has the rule), and its bar names its site only.

use ghostex_islands_core::ContentId;
use gpui::{AnyElement, Context, Entity};

use super::page_pane::PagePane;
use crate::GhostexGpuiApp;
use crate::app::broadcast_cover::{
    CoverKey, broadcast_cover_card, broadcast_covers, site_of_url, url_is_this_computer,
};
use crate::app::element::cef_surface::CefSurface;
use crate::app::model::BrowserTab;
use crate::app::screenshot_mode::masked_string;

/// What there is to allow, while the page of `tab` is covered.
pub(super) fn cover_of(tab: &BrowserTab) -> Option<CoverKey> {
    let key = CoverKey::IslandPage(tab.notification_target);
    (broadcast_covers(&key) && !url_is_this_computer(&tab.url)).then_some(key)
}

/// A page's address as the screen may show it.
pub(super) fn shown_address(tab: &BrowserTab) -> String {
    match cover_of(tab) {
        Some(_) => site_of_url(&tab.url),
        None => masked_string(tab.address_value()),
    }
}

impl GhostexGpuiApp {
    pub(super) fn island_page_cover(&self, id: ContentId) -> Option<CoverKey> {
        cover_of(self.island_page_tab(self.islands.contents.page(id)?)?)
    }

    /// Broadcast mode was turned on or off, or a page allowed.
    pub(crate) fn cover_island_pages(&mut self, cx: &mut Context<Self>) {
        if self.islands_on() {
            self.islands_list_lone_pages(cx);
            self.islands_reconcile(cx);
        }
    }

    /// The strip's pages for the mask inside pages, with whether each is on this computer.
    pub(crate) fn island_pages_to_mask(&self) -> Vec<(Entity<CefSurface>, bool)> {
        let pages = self.running_island_pages();
        pages
            .map(|(_, tab, surface)| (surface.clone(), url_is_this_computer(&tab.url)))
            .collect()
    }
}

impl PagePane {
    pub(super) fn render_cover(&self, key: &CoverKey) -> AnyElement {
        let (app, key) = (self.app.clone(), key.clone());
        let id = format!("island-page-cover-{}", self.content.0);
        broadcast_cover_card(id, move |_, cx| {
            let _ = app.update(cx, |app, cx| {
                app.allow_broadcast_covered_page(key.clone(), cx);
            });
        })
    }
}
