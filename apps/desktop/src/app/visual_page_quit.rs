//! The app's quit saves every Live page before the links to other computers close.
//!
//! CDXC:SessionChat 2026-12-05 WHY:
//! A remote computer's page loads from this computer's end of the link (`http://127.0.0.1:<tunnel port>/visual/<id>`, helpers/remote/machine_urls.rs), so its last save at quit (`__flush`) has to go out over that link. The main window's quit hook ran first (GPUI calls quit hooks in the order they were added) and closed every ssh tunnel and Easy Connect link at once, before the page window's own hook asked the page to save, so the save of a remote page never arrived (found on a MacBook from the code, not reproduced). Now the main window's hook asks every page window, shown or put aside, to save, and closes the links only after `FLUSH_ON_QUIT_WAIT` inside GPUI's 200 ms quit limit. The hook does not hold the page windows through the wait: on Windows the app's own quit hook shuts CEF down in the same wait (cef/shell/lifecycle.rs `register_windows_shutdown`), which needs every browser gone first, and a window released inside the wait is never cleaned up before that. So a page whose browser closes before its save goes out (GPUI drops the windows right after the quit hooks run) relies on the copy on disk below. The wait runs while a page window is open in any of the app's windows, since at quit every window counts as the last one and the last one stops the process-wide Easy Connect forwarders (`is_last_workspace_window`). The links are taken out of the app first, since dropping the app closes whatever it still holds (core.rs), and they close when dropped too, so a quit that runs out of time still closes them. A save that still misses is kept on this computer's disk and sent when the page opens again (window/visual_page_modal/kept_draft.rs).
//! SEE-ALSO: app/modals/modal_messages_and_toasts.rs `flush_gpui_quit_persistence`, app/remote_conn/presentation_and_watchdog.rs `take_all_gpui_remote_gxserver_connections`, app/window/visual_page_modal.rs (the page window's own quit hook).

use crate::app::core::*;
use crate::app::model::app_modal_kind::*;
use crate::app::remote_conn::presentation_and_watchdog::RemoteLinksToClose;
use crate::app::window::visual_page_modal::{
    FLUSH_DRAFT, FLUSH_ON_QUIT_WAIT, GpuiVisualPageModalWindow,
};
use futures::FutureExt as _;
use futures::future::LocalBoxFuture;
use gpui::Entity;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Page windows open in the whole app, in any of its windows.
static OPEN_PAGE_WINDOWS: AtomicUsize = AtomicUsize::new(0);

/// Held by each page window, so the quit knows one is open in some window of the app.
pub(crate) struct OpenPageWindow(());

impl OpenPageWindow {
    pub(crate) fn new() -> Self {
        OPEN_PAGE_WINDOWS.fetch_add(1, Ordering::AcqRel);
        Self(())
    }
}

impl Drop for OpenPageWindow {
    fn drop(&mut self) {
        OPEN_PAGE_WINDOWS.fetch_sub(1, Ordering::AcqRel);
    }
}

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
            .chain(self.gx_air_page_view())
            .chain(self.hidden_visual_pages.iter().map(|page| page.view()))
            .collect()
    }

    /// Asks every open Live page (popup windows, Gx Air beside-the-chat, Inbox Catch up, chat
    /// Catch up, and Files view) to save its draft and scroll position synchronously, then returns
    /// the quit's wait, which closes `links` once it is over.
    pub(crate) fn save_visual_pages_before_links_close(
        &mut self,
        links: RemoteLinksToClose,
        cx: &mut gpui::Context<Self>,
    ) -> LocalBoxFuture<'static, ()> {
        let mut flushed_embedded = false;
        for page in self.visual_page_windows() {
            page.update(cx, |page, cx| page.flush_draft(cx));
        }
        #[cfg(not(ghostex_web))]
        {
            // Flush Live pages embedded in Inbox Catch up, Files view, or a chat's Catch up panel.
            for inbox in [self.inbox_takeover.clone(), self.islands_inbox().cloned()]
                .into_iter()
                .flatten()
            {
                if let Some(surface) = inbox.read(cx).open_live_page_surface() {
                    flushed_embedded = true;
                    surface.update(cx, |surface, _| {
                        surface.execute_app_owned_script(FLUSH_DRAFT)
                    });
                }
            }
            if let Some(surface) = self
                .native_docs
                .page_surface
                .as_ref()
                .and_then(gpui::WeakEntity::upgrade)
            {
                flushed_embedded = true;
                surface.update(cx, |surface, _| {
                    surface.execute_app_owned_script(FLUSH_DRAFT)
                });
            }
            for chat in self.native_chat_views.values().cloned().collect::<Vec<_>>() {
                if let Some(surface) = chat.read(cx).catch_up_live_surface() {
                    flushed_embedded = true;
                    surface.update(cx, |surface, _| {
                        surface.execute_app_owned_script(FLUSH_DRAFT)
                    });
                }
            }
        }
        if OPEN_PAGE_WINDOWS.load(Ordering::Acquire) == 0 && !flushed_embedded {
            links.stop();
            return async {}.boxed_local();
        }
        let wait = cx.background_executor().timer(FLUSH_ON_QUIT_WAIT);
        async move {
            wait.await;
            links.stop();
        }
        .boxed_local()
    }
}
