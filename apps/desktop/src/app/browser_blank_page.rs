//! Opens a Browser page that stays blank once more, with CPU frames (app/element/blank_page.rs).

use std::collections::HashSet;

use gpui::{Context, Entity};

use crate::GhostexGpuiApp;
use crate::app::element::cef_surface::{CefSurface, PageStaysBlank};
use crate::cef;

/// The tabs whose pages are made with CPU frames for the rest of this run, by the id a tab keeps
/// while its page sleeps or its project is parked (`BrowserTab::notification_target`).
#[derive(Default)]
pub(crate) struct CpuFrameTabs(HashSet<uuid::Uuid>);

impl CpuFrameTabs {
    /// Runs `create`, which makes the page of `tab`.
    pub(crate) fn create<R>(&self, tab: Option<uuid::Uuid>, create: impl FnOnce() -> R) -> R {
        if tab.is_some_and(|tab| self.0.contains(&tab)) {
            cef::create_with_cpu_frames(create)
        } else {
            create()
        }
    }
}

impl GhostexGpuiApp {
    pub(crate) fn repair_page_if_blank(
        &mut self,
        surface: &Entity<CefSurface>,
        tab: uuid::Uuid,
        cx: &mut Context<Self>,
    ) {
        cx.subscribe(surface, move |this, surface, _: &PageStaysBlank, cx| {
            this.open_blank_page_again(&surface, tab, cx);
        })
        .detach();
    }

    fn open_blank_page_again(
        &mut self,
        surface: &Entity<CefSurface>,
        tab: uuid::Uuid,
        cx: &mut Context<Self>,
    ) {
        if cef::gpu_pages_paused() {
            return;
        }
        // One try for each tab: a page made with CPU frames never asks again.
        if !self.cpu_frame_tabs.0.insert(tab) {
            return;
        }
        eprintln!("Ghostex: a web page stayed blank; opening it again with CPU frames");
        if self.open_island_page_again(surface, cx) {
            return;
        }
        let shown = self
            .browser_surfaces
            .iter()
            .find_map(|(tab, shown)| (shown == surface).then_some(*tab));
        let Some(tab_id) = shown else {
            return;
        };
        self.sleep_browser_tab(tab_id, cx);
        if let Some(tab) = self.browser_tabs.tab(tab_id) {
            let (url, profile_id) = (tab.cef_url(), tab.profile_id);
            self.ensure_browser_surface_for_tab(tab_id, url, profile_id, cx);
        }
        self.update_active_mode_cef_child_visibility(cx);
        cx.notify();
    }
}
