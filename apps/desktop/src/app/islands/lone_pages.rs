//! Web pages in no lane and with no chat beside them, for their rows in the sidebar. The list is kept
//! beside the strip, not in it: the sidebar draws again whenever something it read says it changed,
//! and the strip does on every frame of a slide.

use ghostex_islands_core::{Action, ContentId, Lanes};
use gpui::{Context, SharedString};

use super::page_cover::shown_address;
use super::page_links::Near;
use crate::GhostexGpuiApp;
use crate::app::model::{BrowserFaviconFetchSource, BrowserFaviconImage, BrowserTab};
use crate::app::screenshot_mode::masked_string;

#[derive(Clone, PartialEq)]
pub(crate) struct LonePage {
    /// Opaque; the same for as long as the page is open.
    pub(crate) id: SharedString,
    /// Never empty: the address until the page says its title.
    pub(crate) title: SharedString,
    pub(crate) address: SharedString,
    /// Both `None`: the globe.
    pub(crate) image: Option<BrowserFaviconImage>,
    pub(crate) fetch: Option<BrowserFaviconFetchSource>,
    pub(crate) focused: bool,
}

fn content_of(id: &str) -> Option<ContentId> {
    id.parse().ok().map(ContentId)
}

impl GhostexGpuiApp {
    /// In the overview's order; none in Classic.
    pub(crate) fn islands_lone_pages(&self) -> &[LonePage] {
        &self.islands.lone_pages
    }

    /// Lists them again, after the strip or a page changed.
    pub(super) fn islands_list_lone_pages(&mut self, cx: &mut Context<Self>) {
        let stage = self.islands.stage.as_ref().filter(|_| self.islands_on());
        let pages = stage
            .map(|stage| self.lone_pages_of(&stage.read(cx).scene.lanes))
            .unwrap_or_default();
        if self.islands.lone_pages != pages {
            self.islands.lone_pages = pages;
            self.gx_store_flow_pages_changed(cx);
        }
    }

    fn lone_pages_of(&self, lanes: &Lanes) -> Vec<LonePage> {
        let contents = &self.islands.contents;
        let alone = lanes.all().filter(|lane| {
            let mut open = lane.contents();
            lane.ungrouped && open.all(|content| contents.page(content.id).is_some())
        });
        let pages = alone.flat_map(|lane| lane.contents()).filter_map(|page| {
            let tab = self.island_page_tab(contents.page(page.id)?)?;
            Some(self.lone_page(page.id, tab))
        });
        pages.collect()
    }

    fn lone_page(&self, id: ContentId, tab: &BrowserTab) -> LonePage {
        let address = shown_address(tab);
        let mut title = masked_string(tab.display_title_ref());
        if title.is_empty() {
            title.clone_from(&address);
        }
        LonePage {
            id: id.0.to_string().into(),
            title: title.into(),
            address: address.into(),
            image: tab.runtime_favicon_image.clone(),
            fetch: tab.runtime_favicon_fetch.clone(),
            focused: self.islands.last_focused == Some(id),
        }
    }

    pub(crate) fn islands_open_lone_page(&mut self, id: &str, cx: &mut Context<Self>) {
        let page = content_of(id).and_then(|id| self.islands.contents.page(id));
        if let Some(page) = page.cloned() {
            self.islands_put_page(page, Near::Island(None), true, cx);
        }
    }

    pub(crate) fn islands_close_lone_page(&mut self, id: &str, cx: &mut Context<Self>) {
        let stage = self.islands_stage(cx);
        let place = content_of(id).and_then(|id| stage.read(cx).scene.lanes.place(id));
        if let Some(at) = place {
            self.islands_close(Action::CloseTab(at.tile, at.tab), "sidebar", cx);
        }
    }

    /// To a lane of the sidebar, by its id. The view stays where it is.
    pub(crate) fn islands_move_lone_page(&mut self, id: &str, lane: &str, cx: &mut Context<Self>) {
        let Some(id) = content_of(id) else {
            return;
        };
        let stage = self.islands_stage(cx);
        let book = &mut self.islands.lanes;
        stage.update(cx, |stage, cx| {
            let lane = book.id_of(lane, &mut stage.scene.lanes);
            stage.take_to_lane(id, lane, cx);
        });
    }
}
