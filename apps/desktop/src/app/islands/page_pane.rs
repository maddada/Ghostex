//! An island's web page: the page itself once it runs (`pages` makes it), or what stands in for it.

use std::cell::Cell;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

use gpui::{
    App, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, Styled as _, Subscription, Task, WeakEntity, Window, div,
};

use ghostex_islands_core::ContentId;

use super::page_notice::FirstPicture;
use crate::GhostexGpuiApp;
use crate::app::broadcast_cover::CoverKey;
use crate::app::browser_page_crash::crash_card;
use crate::app::consts::BROWSER_KEY_CONTEXT;
use crate::app::element::cef_surface::CefSurface;
use crate::app::element::page_frame::{retry_while_app_borrowed, sweep_retired_without_window};
use crate::app::helpers::web_runtime::web_runtime_install_prompt;
use crate::app::model::runtime_state::PROJECT_WORKAREA_PAGE_SKELETON_MAX;
use crate::app::model::{GpuiBrowserMediaPermissionPrompt, PageCrash};
use crate::app::page_find_bar::PageFind;
use crate::app::view_skeletons::{ViewSkeletonKind, render_view_skeleton};
use crate::cef::browser_pane_background;

/// How often a page is looked at while it loads for the first time.
const LOOK: Duration = Duration::from_millis(500);

#[derive(Clone, PartialEq)]
pub(super) enum Shows {
    /// It does not run, as in the overview.
    Nothing,
    Starting,
    Page(Entity<CefSurface>),
    /// It runs, but Broadcast mode keeps it off the screen.
    Covered(CoverKey),
    /// It crashed, and waits to be loaded again.
    Crashed(PageCrash, Entity<CefSurface>),
}

pub(crate) struct PagePane {
    pub(super) app: WeakEntity<GhostexGpuiApp>,
    pub(super) content: ContentId,
    shows: Shows,
    /// The page had the keyboard when it was last drawn.
    painted_focused: Cell<bool>,
    watched: Option<Subscription>,
    pub(super) find: PageFind,
    /// What the page's site wants to use, the first one asked about first.
    pub(super) questions: VecDeque<GpuiBrowserMediaPermissionPrompt>,
    pub(super) first_picture: FirstPicture,
    /// Since when the page loads what it was started with.
    first_load: Option<(Instant, Task<()>)>,
}

impl PagePane {
    pub(super) fn new(app: WeakEntity<GhostexGpuiApp>, content: ContentId) -> Self {
        Self {
            app,
            content,
            shows: Shows::Nothing,
            painted_focused: Cell::default(),
            watched: None,
            find: PageFind::default(),
            questions: VecDeque::new(),
            first_picture: FirstPicture::default(),
            first_load: None,
        }
    }

    pub(super) fn page(&self) -> Option<&Entity<CefSurface>> {
        match &self.shows {
            Shows::Page(surface) => Some(surface),
            Shows::Nothing | Shows::Starting | Shows::Covered(_) | Shows::Crashed(..) => None,
        }
    }

    /// There is nothing to see of it yet.
    pub(super) fn waits(&self) -> bool {
        matches!(self.shows, Shows::Nothing | Shows::Starting)
    }

    /// As it was last drawn, its page had not drawn anything.
    #[cfg(not(target_os = "macos"))]
    pub(super) fn was_blank(&self, cx: &App) -> bool {
        let page = self.page();
        page.is_some_and(|page| page.read(cx).lacks_its_picture())
    }

    /// Its page loads for the first time, since then. It paints its empty ground before it has
    /// anything to show.
    #[cfg(not(target_os = "macos"))]
    pub(super) fn loads_since(&self) -> Option<Instant> {
        let (since, _) = self.first_load.as_ref()?;
        // Should the word that it is over be lost, it ends all the same.
        let most = PROJECT_WORKAREA_PAGE_SKELETON_MAX + 4 * LOOK;
        (since.elapsed() < most).then_some(*since)
    }

    /// What a page loaded is painted a moment after the load is over, so that has to be over at two
    /// looks in a row. One that goes on and on counts as loaded then, as a view's page does.
    fn watch_first_load(cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            let start = Instant::now();
            let mut over = false;
            while start.elapsed() < PROJECT_WORKAREA_PAGE_SKELETON_MAX {
                cx.background_executor().timer(LOOK).await;
                let before = over;
                let loaded = this.read_with(cx, |this, cx| {
                    let page = this.page().map(|page| page.read(cx));
                    page.is_some_and(|page| {
                        let drew = page.has_drawn_windowless_frame();
                        drew && page.browser().is_some_and(|browser| !browser.is_loading())
                    })
                });
                over = loaded.unwrap_or_default();
                if before && over {
                    break;
                }
            }
            let executor = cx.background_executor().clone();
            let end = || this.update(cx, Self::first_load_is_over).is_ok();
            retry_while_app_borrowed(executor, end).await;
        })
    }

    fn first_load_is_over(&mut self, cx: &mut Context<Self>) {
        self.first_load = None;
        // One that was hidden by then holds the last it drew, which can be its empty ground.
        let hidden = |page: &Entity<CefSurface>| {
            let hidden = page.read(cx).hidden_for();
            hidden.is_some_and(|hidden| hidden >= LOOK)
        };
        if let Some(page) = self.page().cloned().filter(hidden)
            && page.update(cx, |page, _| page.let_go_of_hidden_frame())
        {
            sweep_retired_without_window(cx);
        }
        cx.notify();
    }

    pub(super) fn keyboard(&self, cx: &App) -> Option<FocusHandle> {
        let page = self.page()?;
        Some(page.read(cx).focus_handle.clone())
    }

    pub(super) fn painted_focused(&self) -> bool {
        self.painted_focused.get()
    }

    pub(super) fn set_painted_focused(&self, focused: bool) {
        self.painted_focused.set(focused);
    }

    pub(super) fn show(&mut self, shows: Shows, cx: &mut Context<Self>) {
        if self.shows == shows {
            return;
        }
        let last = self.page().cloned();
        self.find.close(last.as_ref(), cx);
        self.questions.clear();
        self.shows = shows;
        self.watch_first_picture(cx);
        // Only the pictures of Windows and Linux ask for it.
        let new = self.page().filter(|_| cfg!(not(target_os = "macos")));
        let new = new.is_some_and(|page| !page.read(cx).has_drawn_windowless_frame());
        self.first_load = new.then(|| (Instant::now(), Self::watch_first_load(cx)));
        // It is drawn inside this view, which is drawn again only when it is told.
        self.watched = match &self.shows {
            Shows::Page(surface) => Some(cx.observe(surface, |_, _, cx| cx.notify())),
            Shows::Nothing | Shows::Starting | Shows::Covered(_) | Shows::Crashed(..) => None,
        };
        cx.notify();
    }
}

impl Render for PagePane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let keyboard = self.keyboard(cx);
        self.set_painted_focused(keyboard.is_some_and(|keyboard| keyboard.is_focused(window)));
        let background = browser_pane_background();
        let find = self.render_find(window, cx);
        let page = div()
            .id(("island-page", self.content.0))
            .key_context(BROWSER_KEY_CONTEXT)
            .size_full()
            .flex()
            .flex_col()
            .bg(background)
            .children(self.render_question(cx))
            .children(find);
        let body = div()
            .relative()
            .w_full()
            .flex_1()
            .min_h_0()
            .overflow_hidden();
        match &self.shows {
            Shows::Nothing => page,
            Shows::Covered(key) => page.child(body.child(self.render_cover(key))),
            Shows::Crashed(crash, surface) => {
                let id = format!("island-page-crash-{}", self.content.0);
                page.child(body.child(crash_card(id, *crash, surface.clone())))
            }
            Shows::Page(surface) => {
                let missing = self.render_missing_picture(cx);
                page.child(body.child(surface.clone()).children(missing))
            }
            Shows::Starting => {
                // Chromium is still being downloaded, or could not be.
                let missing = web_runtime_install_prompt().and_then(|prompt| {
                    let card = self.app.update(cx, |app, cx| {
                        app.render_web_runtime_prompt_card("island-page-runtime", prompt, None, cx)
                    });
                    card.ok()
                });
                page.child(body.child(missing.unwrap_or_else(|| {
                    render_view_skeleton(
                        ViewSkeletonKind::Web,
                        ("island-page-skeleton", self.content.0),
                        background,
                    )
                })))
            }
        }
    }
}
