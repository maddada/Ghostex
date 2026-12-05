//! The app's quit saves every Live page before the links to other computers close.
//!
//! CDXC:SessionChat 2026-12-05 WHY:
//! A remote computer's page loads from this computer's end of the link (`http://127.0.0.1:<tunnel port>/visual/<id>`, helpers/remote/machine_urls.rs), so its last save at quit (`__flush`) has to go out over that link. The main window's quit hook ran first (GPUI calls quit hooks in the order they were added) and closed every ssh tunnel and Easy Connect link at once, before the page window's own hook asked the page to save, so the save of a remote page never arrived (found on a MacBook from the code, not reproduced). Now the main window's hook asks every page window, shown or put aside, to save, and closes the links only after `FLUSH_ON_QUIT_WAIT` inside GPUI's 200 ms quit limit. GPUI drops the windows right after the quit hooks run, which closes a page's browser (`CefBrowser`'s drop), so the hook also holds the page windows until the wait is over. The links are taken out of the app first, since dropping the app closes whatever it still holds (core.rs), and they close when dropped too, so a quit that runs out of time still closes them. A save that still misses is kept on this computer's disk and sent when the page opens again (window/visual_page_modal/kept_draft.rs).
//! SEE-ALSO: app/modals/modal_messages_and_toasts.rs `flush_gpui_quit_persistence`, app/remote_conn/presentation_and_watchdog.rs `take_all_gpui_remote_gxserver_connections`, app/window/visual_page_modal.rs (the page window's own quit hook).

use crate::app::remote_conn::presentation_and_watchdog::RemoteLinksToClose;
use crate::app::window::visual_page_modal::{FLUSH_ON_QUIT_WAIT, GpuiVisualPageModalWindow};
use crate::*;
use futures::FutureExt as _;
use futures::future::LocalBoxFuture;
use gpui::Entity;

impl GhostexGpuiApp {
    /// Every page window this app has, shown or put aside.
    pub(crate) fn visual_page_windows(&self) -> Vec<Entity<GpuiVisualPageModalWindow>> {
        let shown = self
            .native_app_modal
            .as_ref()
            .filter(|modal| modal.kind == GpuiAppModalKind::VisualPage)
            .and_then(|modal| {
                modal
                    .view
                    .clone()
                    .downcast::<GpuiVisualPageModalWindow>()
                    .ok()
            });
        shown
            .into_iter()
            .chain(self.hidden_visual_pages.iter().map(|page| page.view()))
            .collect()
    }

    /// Asks every page window to save what its page has not saved yet, then returns the quit's
    /// wait, which holds the page windows and closes `links` once it is over.
    pub(crate) fn save_visual_pages_before_links_close(
        &mut self,
        links: RemoteLinksToClose,
        cx: &mut gpui::Context<Self>,
    ) -> LocalBoxFuture<'static, ()> {
        let pages = self.visual_page_windows();
        for page in &pages {
            page.update(cx, |page, cx| page.flush_draft(cx));
        }
        if pages.is_empty() {
            links.stop();
            return async {}.boxed_local();
        }
        let wait = cx.background_executor().timer(FLUSH_ON_QUIT_WAIT);
        async move {
            wait.await;
            drop(pages);
            links.stop();
        }
        .boxed_local()
    }
}
