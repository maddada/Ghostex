//! Popping a view out of the window. Reordering and pinning live in `view_strip_order.rs`.

use crate::app::core::*;
use crate::app::model::browser_tabs::types::*;
use crate::app::model::runtime_state::*;
use crate::app::model::titlebar_mode::*;
use crate::app::open_outside::{Closed, Leaving};
use crate::app::open_outside_notice::OutsideFrom;
use crate::prelude::*;

impl GhostexGpuiApp {
    /// CDXC:Workarea 2026-09-20 DECISION:
    /// User (screen 09): "Pop out (next to expand) moves the view to its own window, for a second
    /// monitor." Every view Ghostex can pop out is a page served over local HTTP (code-server for
    /// Code, gxserver for Kanban, Automate and Docs, the extension's own server, the tab's own
    /// address for Browser), so popping out hands that exact page to a window of its own instead of
    /// building a second CEF host inside the app. Since 2026-12-27 the view then closes here
    /// (CDXC:Browser 2026-12-27 DECISION in open_outside.rs). A view with no page yet cannot be popped out, and
    /// the control says so rather than opening an empty window. Since 2026-11-27 the Browser's
    /// control sits in its toolbar (DECISION in titlebar/icon_button_and_browser_toolbar.rs).
    /// CDXC:Docs 2026-10-01 DECISION:
    /// User chose option 3A: Files is drawn natively and has no page of its own, so its Open Externally pops out the open HTML, Markdown or Excalidraw file through gxserver's file link (`native_docs/open_externally.rs`) instead of staying disabled; its embed page is never handed out, because it only works inside Ghostex.
    /// CDXC:ProjectBoard 2026-10-10 WHY:
    /// Kanban has no page to hand out (its React page is gone, CDXC:ProjectBoard 2026-09-30 in
    /// native_kanban/render.rs), so its pop-out opens the native board in a window of Ghostex's own
    /// instead (native_kanban/window.rs), and the same control brings it back while it is out.
    pub(crate) fn view_can_pop_out(&self, mode: TitlebarMode) -> bool {
        match mode {
            TitlebarMode::Manage => self.native_docs_external_file().is_some(),
            TitlebarMode::Kanban => self.native_kanban_can_open_window(),
            _ => self.view_pop_out_url(mode).is_some(),
        }
    }

    /// Whether the toolbar of a Browser pane (or of the link page) has a page for Open Externally.
    pub(crate) fn browser_pane_can_open_externally(
        &self,
        pane_id: BrowserPaneId,
        cx: &gpui::App,
    ) -> bool {
        let web = |url: &str| url.starts_with("http://") || url.starts_with("https://");
        if pane_id == crate::app::custom_links::CUSTOM_LINK_PAGE_PANE {
            return web(&self.custom_link_toolbar_page().0);
        }
        self.browser_tabs
            .active_tab_for_pane(pane_id)
            .is_some_and(|tab| web(&tab.url))
            || self.typed_browser_address(pane_id, cx).is_some()
    }

    /// What the pop-out control is called for `mode`: Kanban moves between the panel and a window
    /// of Ghostex's own, the rest leave for the browser or another app.
    pub(crate) fn view_pop_out_label(&self, mode: TitlebarMode, menu: bool) -> &'static str {
        match (mode, self.native_kanban_detached(), menu) {
            (TitlebarMode::Kanban, true, false) => "Bring Back to Panel",
            (TitlebarMode::Kanban, true, true) => "Bring back to panel",
            (TitlebarMode::Kanban, false, false) => "Open in New Window",
            (TitlebarMode::Kanban, false, true) => "Open in new window",
            (_, _, false) => "Open Externally",
            (_, _, true) => "Open externally",
        }
    }

    /// The page a view's pop-out opens in the system browser.
    fn view_pop_out_url(&self, mode: TitlebarMode) -> Option<String> {
        if mode == TitlebarMode::Manage {
            return None;
        }
        if mode == TitlebarMode::Browser {
            return self
                .browser_tabs
                .active_tab()
                .filter(|tab| tab.url.starts_with("http://") || tab.url.starts_with("https://"))
                .map(|tab| tab.url.clone());
        }
        let slot = ProjectWorkareaCefSurfaceSlotKey::for_titlebar_mode(mode)?;
        self.project_workarea_runtime_url_for_slot(self.shown_workarea_slot(slot))
            .map(|runtime_url| runtime_url.value.clone())
            .filter(|url| url.starts_with("http://") || url.starts_with("https://"))
    }

    /// Runs the pop-out control for `mode`: Files opens its file externally, Kanban moves between
    /// the panel and its own window, and the rest open their page in the browser.
    pub(crate) fn pop_out_view(&mut self, mode: TitlebarMode, cx: &mut gpui::Context<Self>) {
        if mode == TitlebarMode::Manage {
            if let Some(path) = self.native_docs_external_file() {
                self.native_docs_open_externally(&path, None, cx);
            }
            return;
        }
        if mode == TitlebarMode::Kanban {
            if self.native_kanban_detached() {
                self.native_kanban_bring_back(cx);
            } else {
                self.native_kanban_open_window(cx);
            }
            return;
        }
        if mode == TitlebarMode::Browser {
            if let Some(tab) = self.browser_tabs.active_tab().cloned() {
                self.open_browser_tab_outside(&tab, OutsideFrom::Menu, None, cx);
            }
            return;
        }
        let Some(url) = self.view_pop_out_url(mode) else {
            return;
        };
        let slot = ProjectWorkareaCefSurfaceSlotKey::for_titlebar_mode(mode)
            .map(|slot| self.shown_workarea_slot(slot));
        let page = slot
            .as_ref()
            .and_then(|slot| self.project_workarea_runtime_cef_surfaces.get(slot))
            .map(|page| page.surface.clone());
        let code_window = self
            .code_windows
            .active
            .filter(|_| mode == TitlebarMode::Source);
        let opened = url.clone();
        self.open_outside(
            Leaving::web(url, page.as_ref(), move |this, window, cx| {
                // Another project, or another VS Code window, may be in front by now.
                let window_shown = this
                    .code_windows
                    .active
                    .filter(|_| mode == TitlebarMode::Source);
                let same = window_shown == code_window
                    && this.view_pop_out_url(mode).is_some_and(|url| url == opened);
                match code_window {
                    _ if !same => {}
                    Some(id) => this.close_code_window(id, window, cx),
                    None => this.close_view_tab(mode, window, cx),
                }
                Closed::Done
            }),
            cx,
        );
    }
}
