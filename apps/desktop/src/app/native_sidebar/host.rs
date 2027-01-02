//! The docked sidebar's own GPUI view, so a redraw that is not the sidebar's reuses its last frame.

use gpui::{
    AnyElement, AppContext as _, Context, Entity, IntoElement, Render, Styled as _, Subscription,
    WeakEntity, Window, div,
};

use crate::GhostexGpuiApp;

/// CDXC:Sidebar 2026-09-21 WHY:
/// The sidebar was drawn inline by the window root, so every chat redraw (a streamed token, a transcript scroll tick, a composer keystroke) rebuilt and laid out the whole sidebar as well.
/// As a cached view it is reused on those frames. Its state and listeners stay on `GhostexGpuiApp`, and it observes that entity, so every app notify redraws it in the same frame and nothing the sidebar reads can go stale: a focus move still repaints its highlight with the list update that caused it.
/// Moving sidebar state into this view so store updates notify it alone was weighed and left out: measured after the chat views were cached, the root and sidebar renders together cost under two percent of the main thread.
pub(crate) struct NativeSidebarHost {
    app: WeakEntity<GhostexGpuiApp>,
    _app_changed: Subscription,
}

impl NativeSidebarHost {
    fn new(app: &Entity<GhostexGpuiApp>, cx: &mut Context<Self>) -> Self {
        Self {
            app: app.downgrade(),
            _app_changed: cx.observe(app, |_, _, cx| cx.notify()),
        }
    }
}

impl Render for NativeSidebarHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        match self.app.upgrade() {
            #[cfg(not(ghostex_web))]
            Some(app) if app.read(cx).docked_sidebar_covered() => div().into_any_element(),
            Some(app) => app.update(cx, |app, cx| app.render_native_sidebar(window, cx)),
            None => div().into_any_element(),
        }
    }
}

impl GhostexGpuiApp {
    pub(crate) fn render_docked_native_sidebar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let app = cx.entity();
        let host = self
            .native_sidebar
            .host
            .get_or_insert_with(|| cx.new(|cx| NativeSidebarHost::new(&app, cx)))
            .clone();
        #[cfg(not(ghostex_web))]
        let skip_cache = self.sidebar_has_extension_web_content();
        #[cfg(ghostex_web)]
        let skip_cache = false;
        let sidebar = if skip_cache {
            // CDXC:Extensions 2026-12-30 WHY:
            // `extension_web_blocks_frame_start` clears `painted` on every window frame, so a
            // cached sidebar whose marker prepaint was skipped on a chat redraw caused
            // `extension_web_blocks_frame_end` to hide visible sidebar web pages on every streamed
            // token. Bypassing `.cached(...)` only while sidebar extension web content is active
            // keeps normal sidebars cached and keeps custom sidebar pages steady.
            gpui::AnyView::from(host).into_any_element()
        } else {
            gpui::AnyView::from(host)
                .cached(gpui::StyleRefinement::default().size_full())
                .into_any_element()
        };
        self.under_native_drop_line(sidebar, cx)
    }

    /// Repaints only the cached sidebar host view when the sidebar is docked, avoiding a full
    /// window-root repaint on 1-second working-timer ticks. Falls back to `cx.notify()` when the
    /// sidebar is drawn in the floating reveal panel or has no host yet.
    pub(crate) fn notify_native_sidebar(&self, cx: &mut Context<Self>) {
        #[cfg(not(ghostex_web))]
        let floating = self.floating_reveal.panel.is_some();
        #[cfg(ghostex_web)]
        let floating = self.sidebar_layout_collapsed();
        if !self.sidebar_collapsed
            && !floating
            && let Some(host) = &self.native_sidebar.host
        {
            host.update(cx, |_, cx| cx.notify());
            return;
        }
        cx.notify();
    }
}
