//! What a Browser tab shows when its page crashes: a card in its place, with a button that loads
//! the page again. The crashed page is kept (hidden), so that loading it keeps its way back.
//!
//! CDXC:Browser 2026-12-24 WHY:
//! A page never loads itself again after a crash. One that crashes while it loads would do so forever, and the user would not learn that what they typed there is gone. Any load ends the card: its button, Reload, a new address.

use gpui::{AnyElement, Entity, IntoElement as _};

use crate::GhostexGpuiApp;
use crate::app::broadcast_cover::page_stand_in_card;
use crate::app::element::cef_surface::CefSurface;
use crate::app::model::{BrowserTabId, PageCrash};

/// The card in place of `surface`, whose page crashed.
pub(crate) fn crash_card(id: String, crash: PageCrash, surface: Entity<CefSurface>) -> AnyElement {
    let message = match crash {
        PageCrash::Stopped => ghostex_i18n::tr(
            "It stopped working. Reload opens it again, but text you typed there may be lost.",
        ),
        PageCrash::OutOfMemory => ghostex_i18n::tr(
            "It ran out of memory. Reload opens it again, but text you typed there may be lost.",
        ),
    };
    page_stand_in_card(
        id,
        "titlebar/alert-triangle.svg",
        ghostex_i18n::tr("This page crashed"),
        message,
        ghostex_i18n::tr("Reload"),
        move |_, cx| surface.update(cx, |surface, _| surface.reload()),
    )
}

impl GhostexGpuiApp {
    /// Why the tab's page is gone; `None` while it runs, sleeps or loads again.
    pub(crate) fn browser_tab_crash(&self, tab: BrowserTabId) -> Option<PageCrash> {
        if crate::cef::gpu_pages_paused() {
            return None;
        }
        self.browser_surfaces.get(&tab)?;
        self.browser_tabs.tab(tab)?.runtime_crash
    }

    pub(crate) fn render_crashed_browser_tab(
        &self,
        tab: BrowserTabId,
        crash: PageCrash,
    ) -> AnyElement {
        match self.browser_surfaces.get(&tab) {
            Some(surface) => crash_card(
                format!("ghostex-gpui-browser-crash-{}", tab.0),
                crash,
                surface.clone(),
            ),
            None => gpui::Empty.into_any_element(),
        }
    }
}
