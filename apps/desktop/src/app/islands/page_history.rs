//! Browser History in the strip: the visits of its pages, kept with those of today's window, and the
//! window that lists them, for the page that has the focus.

use ghostex_gx_core::MachineId;
use ghostex_islands_core::ContentId;
use gpui::Context;

use super::page_links::Near;
use super::pages::PageKey;
use crate::GhostexGpuiApp;
use crate::app::browser_history::history_page;
use crate::app::helpers::remote::attach::*;
use crate::app::model::browser_tabs::types::*;
use crate::app::model::sidebar_bridge_messages::*;
use crate::browser_history::{self, HistoryPage};
use crate::cef::BrowserPageMetadataEvent as PageEvent;

/// Stands for a pane of today's Browser where the history window asks for one.
pub(crate) const ISLAND_PAGE_PANE: BrowserPaneId = BrowserPaneId(u64::MAX - 1);

/// In place of the Browser runtime a visit is of (`browser_history::record`), which counts up from 0.
const ISLANDS_RUNTIME: u64 = u64::MAX;

/// Whether what a page says of itself belongs in its visit, and whether that is a new one.
pub(super) fn visit_of(event: &PageEvent) -> Option<bool> {
    match event {
        PageEvent::AddressChanged(_) => Some(true),
        PageEvent::TitleChanged(_)
        | PageEvent::FaviconUrlChanged(_)
        | PageEvent::LoadingStateChanged {
            is_loading: false, ..
        } => Some(false),
        _ => None,
    }
}

impl GhostexGpuiApp {
    pub(super) fn record_island_page_visit(&self, id: ContentId, page: &PageKey, new: bool) {
        let name = self.island_project_name(&page.project);
        let tab = self.island_page_tab(page);
        if let Some(visit) = tab.and_then(|tab| history_page(tab, &page.project, &name)) {
            browser_history::record((ISLANDS_RUNTIME, id.0), visit, new);
        }
    }

    pub(super) fn island_project_name(&self, project: &str) -> String {
        let remote = gpui_remote_project_reference_from_project_id(project);
        let (machine, project) = match remote {
            Some(remote) => (
                MachineId::Remote(remote.remote_machine_id),
                remote.project_id,
            ),
            None => (MachineId::Local, project.to_string()),
        };
        let machine = self.gx_store.core.presentation().loaded(&machine);
        let mut projects = machine.iter().flat_map(|machine| machine.projects());
        let known = projects.find(|known| known.project_id == project);
        known.map(|known| known.title.clone()).unwrap_or_default()
    }

    /// Opens the history window for the page that has the focus, whose project is its Current
    /// Project. Without one there is nothing to show it for, as outside today's Browser.
    pub(super) fn show_island_page_history(&mut self, id: ContentId, cx: &mut Context<Self>) {
        let Some(page) = self.islands.contents.page(id) else {
            return;
        };
        let project = page.project.clone();
        self.defer_in_main_window(cx, move |app, window, cx| {
            app.open_browser_history(ISLAND_PAGE_PANE, &project, window, cx);
        });
    }

    /// A visit picked there is a page beside the one that has the focus.
    pub(crate) fn open_island_history_visit(
        &mut self,
        visit: HistoryPage,
        url: String,
        cx: &mut Context<Self>,
    ) {
        let machine = |project: &String| {
            gpui_remote_project_reference_from_project_id(project)
                .map(|project| project.remote_machine_id)
        };
        // An address of another computer means something else on this one.
        let here = self.island_page_project();
        let here = here.filter(|project| machine(project) == visit.remote_machine_id);
        let project = here.unwrap_or(visit.project_id);
        let reuse = GpuiBrowserRendererOpenReuse::None;
        let near = Near::Island(None);
        self.islands_open_page_on(visit.remote_machine_id, project, url, reuse, near, true, cx);
    }
}
