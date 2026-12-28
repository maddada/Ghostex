//! Files' own GPUI view in the side panel, so scrolling a file or the files list redraws Files alone.

use gpui::{
    AnyElement, AnyView, AppContext as _, Context, IntoElement, Render, WeakEntity, Window, div,
};

use crate::GhostexGpuiApp;
use crate::app::model::titlebar_mode::TitlebarMode;

/// CDXC:Docs 2026-12-28 WHY:
/// Files was drawn by the window root itself, so each step of a scroll in it counted as a change of the app: the sidebar, its rail and the header were built and laid out again for every picture, a third of the work of scrolling a document.
/// It is not cached: Files reads the whole app and many fields of its own, so it is drawn whenever the root is, as before.
pub(crate) struct NativeDocsHost {
    app: WeakEntity<GhostexGpuiApp>,
}

impl Render for NativeDocsHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        match self.app.upgrade() {
            Some(app) => app.update(cx, |app, cx| {
                app.render_project_editor_surface(TitlebarMode::Manage, window, cx)
            }),
            None => div().into_any_element(),
        }
    }
}

impl GhostexGpuiApp {
    /// The side panel's view in the main window. A view in a window of its own or in a Flow pane
    /// already sits in one.
    pub(crate) fn render_view_panel_surface(
        &mut self,
        mode: TitlebarMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if mode != TitlebarMode::Manage {
            return self.render_project_editor_surface(mode, window, cx);
        }
        let app = cx.weak_entity();
        let host = (self.native_docs.host)
            .get_or_insert_with(|| cx.new(|_| NativeDocsHost { app }))
            .clone();
        AnyView::from(host).into_any_element()
    }
}
