//! An island's view pane: either the "Open a view" picker (when a new pane or tab has no view yet)
//! or one of Classic's project views (Files, Changes, Code, Project Board, Automate, extensions,
//! etc.) drawn inside a movable Flow island.

use std::cell::Cell;

use ghostex_islands_core::ContentId;
use gpui::{
    App, Context, FocusHandle, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    ScrollHandle, Styled as _, WeakEntity, Window, div,
};

use crate::GhostexGpuiApp;
use crate::app::model::TitlebarMode;

pub(crate) struct ViewPane {
    app: WeakEntity<GhostexGpuiApp>,
    content: ContentId,
    mode: Option<TitlebarMode>,
    scroll: ScrollHandle,
    painted_focused: Cell<bool>,
}

impl ViewPane {
    pub(super) fn new(
        app: WeakEntity<GhostexGpuiApp>,
        content: ContentId,
        mode: Option<TitlebarMode>,
    ) -> Self {
        Self {
            app,
            content,
            mode,
            scroll: ScrollHandle::new(),
            painted_focused: Cell::default(),
        }
    }

    pub(super) fn set_mode(&mut self, mode: Option<TitlebarMode>, cx: &mut Context<Self>) {
        if self.mode == mode {
            return;
        }
        self.mode = mode;
        cx.notify();
    }

    pub(super) fn keyboard(&self, _cx: &App) -> Option<FocusHandle> {
        None
    }

    pub(super) fn painted_focused(&self) -> bool {
        self.painted_focused.get()
    }

    pub(super) fn set_painted_focused(&self, focused: bool) {
        self.painted_focused.set(focused);
    }

    pub(super) fn waits(&self) -> bool {
        false
    }
}

impl Render for ViewPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = self.content;
        let mode = self.mode;
        let scroll = self.scroll.clone();
        let body = self
            .app
            .update(cx, |app, cx| match mode {
                None => app.render_island_view_picker(content, &scroll, cx),
                Some(mode) => app.render_island_view_surface(mode, window, cx),
            })
            .unwrap_or_else(|_| div().size_full().into_any_element());
        div()
            .id(("island-view", content.0))
            .size_full()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(body)
    }
}
