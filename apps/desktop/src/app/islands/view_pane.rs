//! An island's view pane: either the "Open a view" picker (when a new pane or tab has no view yet)
//! or one of Classic's project views (Files, Changes, Code, Project Board, Automate, extensions,
//! etc.) drawn inside a movable Flow island.

use std::cell::Cell;
use std::rc::Rc;
#[cfg(not(target_os = "macos"))]
use std::time::Instant;

use ghostex_islands_core::ContentId;
use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Styled as _, Subscription, WeakEntity, Window, canvas, div,
};

use crate::GhostexGpuiApp;
use crate::app::element::cef_surface::CefSurface;
use crate::app::model::TitlebarMode;
use crate::app::render::view_picker::ViewPickerCards;
use crate::cef;

pub(crate) struct ViewPane {
    app: WeakEntity<GhostexGpuiApp>,
    content: ContentId,
    mode: Option<TitlebarMode>,
    /// The cards of its picker while it has no view.
    cards: Rc<ViewPickerCards>,
    painted_focused: Cell<bool>,
    /// Around everything in it, to tell whether one of its fields has the keyboard.
    focus: FocusHandle,
    /// The web page of its view, while it runs (`view_pages`).
    page: Option<(Entity<CefSurface>, Subscription)>,
    /// Whether the page was ready to be seen as the view was last drawn, if it was in it.
    page_drawn: Cell<Option<bool>>,
    /// Where it was drawn last, for its page to start at that size (`cef::CreatingDrawn`).
    area: Rc<Cell<Option<cef::NewPageFrame>>>,
    _app_changes: Option<Subscription>,
}

impl ViewPane {
    pub(super) fn new(
        app: WeakEntity<GhostexGpuiApp>,
        content: ContentId,
        mode: Option<TitlebarMode>,
        cx: &mut Context<Self>,
    ) -> Self {
        // The strip is drawn again only where something says so, and what a view shows is the app's.
        // A web page says so itself.
        let changes = app.upgrade().map(|app| {
            cx.observe(&app, |pane, app, cx| {
                if !pane.is_page() && app.read(cx).view_pane_on_screen(pane.content) {
                    cx.notify();
                }
            })
        });
        Self {
            app,
            content,
            mode,
            cards: Rc::default(),
            painted_focused: Cell::default(),
            focus: cx.focus_handle(),
            page: None,
            page_drawn: Cell::default(),
            area: Rc::default(),
            _app_changes: changes,
        }
    }

    pub(super) fn cards(&self) -> Option<Rc<ViewPickerCards>> {
        self.mode.is_none().then(|| self.cards.clone())
    }

    pub(super) fn area(&self) -> Option<cef::NewPageFrame> {
        self.area.get()
    }

    /// Draws nothing: it learns the pane's place.
    fn measure(&self) -> impl IntoElement {
        let (area, app) = (self.area.clone(), self.app.clone());
        canvas(
            move |bounds, window, cx| {
                if area
                    .replace(Some((bounds, window.scale_factor())))
                    .is_none()
                {
                    // Its page waited for this.
                    window.defer(cx, move |_, cx| {
                        let _ = app.update(cx, |app, cx| app.island_view_pages_due(cx));
                    });
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full()
    }

    pub(super) fn page(&self) -> Option<&Entity<CefSurface>> {
        self.page.as_ref().map(|(page, _)| page)
    }

    /// Returns whether it has a page now that it did not have.
    pub(super) fn set_page(
        &mut self,
        page: Option<Entity<CefSurface>>,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.page() == page.as_ref() {
            return false;
        }
        if let Some(page) = &page {
            page.update(cx, |page, cx| page.note_first_load(cx));
        }
        // What was drawn last had something else in its place.
        self.page_drawn.set(Some(false));
        // It is drawn inside this view, which is drawn again only when it is told.
        self.page = page.map(|page| {
            let watched = cx.observe(&page, |_, _, cx| cx.notify());
            (page, watched)
        });
        cx.notify();
        self.page.is_some()
    }

    /// The whole pane is a web page.
    pub(super) fn is_page(&self) -> bool {
        self.page.is_some() && self.mode != Some(TitlebarMode::Manage)
    }

    /// It is to be one, and does not run yet.
    #[cfg(not(target_os = "macos"))]
    pub(super) fn lacks_its_page(&self) -> bool {
        let page = |mode| super::view_pages::ViewScope::of(mode).is_page();
        self.page.is_none() && self.mode.is_some_and(page)
    }

    /// The view was last drawn with its page in it, which loads for the first time, since then.
    #[cfg(not(target_os = "macos"))]
    pub(super) fn loads_since(&self, cx: &App) -> Option<Instant> {
        let page = self.page().filter(|_| self.is_page())?;
        self.page_drawn.get()?;
        page.read(cx).loads_since()
    }

    /// The view is a web page, of which there was nothing to see as it was last drawn. A cover or a
    /// setup screen in its place is something to see.
    #[cfg(not(target_os = "macos"))]
    pub(super) fn was_blank(&self, cx: &App) -> bool {
        let Some(page) = self.page().filter(|_| self.is_page()) else {
            return false;
        };
        let drawn = self.page_drawn.get();
        drawn.is_some_and(|ready| !ready || page.read(cx).lacks_its_picture())
    }

    pub(super) fn set_mode(&mut self, mode: Option<TitlebarMode>, cx: &mut Context<Self>) {
        if self.mode == mode {
            return;
        }
        self.mode = mode;
        cx.notify();
    }

    pub(super) fn keyboard(&self, cx: &App) -> Option<FocusHandle> {
        let page = self.page().filter(|_| self.is_page())?;
        Some(page.read(cx).focus_handle.clone())
    }

    /// Whether something in it was clicked that takes keys, such as a text box.
    pub(super) fn holds_keyboard(&self, window: &Window, cx: &App) -> bool {
        self.focus.contains_focused(window, cx) && !self.focus.is_focused(window)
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
        // A press beside its text boxes: the keys are the window's, whose shortcuts look for that.
        if self.focus.is_focused(window) {
            let app = self.app.clone();
            window.defer(cx, move |window, cx| {
                let _ = app.update(cx, |app, cx| {
                    window.focus(&app.root_action_focus_handle, cx);
                });
            });
        }
        let keyboard = self.keyboard(cx);
        self.set_painted_focused(keyboard.is_some_and(|keyboard| keyboard.is_focused(window)));
        let content = self.content;
        let mode = self.mode;
        let cards = self.cards.clone();
        let page_drawn = &self.page_drawn;
        let body = self.app.update(cx, |app, cx| {
            app.take_view_page_drawn();
            let body = match mode {
                None if app.island_waits(content).is_some() => app.render_island_waiting(content),
                None => Some(app.render_island_view_picker(content, &cards, cx)),
                Some(mode) => app.render_island_view_surface(content, mode, window, cx),
            };
            page_drawn.set(app.take_view_page_drawn());
            body
        });
        // A pane that was closed fades away with the page it had.
        let last = || match self.page() {
            Some(page) if self.is_page() => page.clone().into_any_element(),
            _ => div().size_full().into_any_element(),
        };
        let body: AnyElement = body.ok().flatten().unwrap_or_else(last);
        div()
            .id(("island-view", content.0))
            .track_focus(&self.focus)
            .size_full()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .flex()
            .flex_col()
            .relative()
            .child(self.measure())
            .child(body)
    }
}
