//! A Browser page's DevTools, docked beside the page in the page's own pane.
//!
//! CDXC:Browser 2026-12-08 DECISION:
//! User picked "DevTools beside the page, in the same pane" (Q828): Toggle DevTools splits the
//! Browser pane, the page on the left and DevTools on the right, resizable, closed again with the
//! same row. DevTools used to open as a window of its own with no link to the app. It is now a
//! windowless page like the page it inspects, which GPUI draws beside the page
//! (`app/element/cef_surface.rs`). When CEF cannot make it, DevTools opens as the separate window
//! it always was (`show_browser_dev_tools_window`).
//!
//! SEE-ALSO: cef/shell/browser.rs (`CefBrowser` keeps one of these and mirrors its visibility onto
//! it), cef/shell/browser_handlers.rs (Inspect element).
use super::*;

/// The DevTools page docked beside one page. Lives as long as the page's `CefBrowser`; holds a
/// DevTools browser only while DevTools is open.
pub(crate) struct DockedDevTools {
    /// The page being inspected, to ask its host to show or close DevTools.
    page_id: i32,
    /// The DevTools browser, from its creation until it closes.
    browser: RefCell<Option<cef::Browser>>,
    /// What the DevTools page shares with the element drawing it, while open.
    view: RefCell<Option<Arc<OffscreenView>>>,
    /// The page's parent window, which CEF's menus and dialogs for DevTools take as theirs.
    parent: Cell<*mut c_void>,
    /// Where GPUI last placed the page, for the size DevTools is made with before GPUI places it.
    page_frame: Cell<Option<(Bounds<Pixels>, f32)>>,
    /// Where GPUI last placed DevTools, in window coordinates, and at what scale.
    last_bounds: Cell<Option<(Bounds<Pixels>, f32)>>,
    /// Whether DevTools was last put on screen.
    shown: Cell<Option<bool>>,
    /// Wakes the pane's element when DevTools has a new frame (`CefBrowser::set_frame_waker`).
    waker: RefCell<Option<Arc<dyn Fn() + Send + Sync>>>,
    /// Asked to redraw the page's pane when DevTools opens or closes (`CefSurface`).
    on_change: RefCell<Option<StdRc<dyn Fn()>>>,
}

/// The share of the pane DevTools takes when it opens (`app/element/cef_surface.rs` keeps the
/// same default).
pub(crate) const DEFAULT_DEVTOOLS_FRACTION: f32 = 0.4;

thread_local! {
    /// Each live page's docked DevTools, by the page's browser id, so Inspect element (which only
    /// has the page's `cef::Browser`) docks too.
    static DOCKED_DEVTOOLS_BY_PAGE: RefCell<HashMap<i32, std::rc::Weak<DockedDevTools>>> =
        RefCell::new(HashMap::new());
}

impl DockedDevTools {
    pub(crate) fn new(page_id: i32, parent: *mut c_void) -> StdRc<Self> {
        let docked = StdRc::new(Self {
            page_id,
            browser: RefCell::new(None),
            view: RefCell::new(None),
            parent: Cell::new(parent),
            page_frame: Cell::new(None),
            last_bounds: Cell::new(None),
            shown: Cell::new(None),
            waker: RefCell::new(None),
            on_change: RefCell::new(None),
        });
        DOCKED_DEVTOOLS_BY_PAGE.with(|pages| {
            pages
                .borrow_mut()
                .insert(page_id, StdRc::downgrade(&docked));
        });
        docked
    }

    /// GPUI placed the page (`CefBrowser::set_bounds`).
    pub(crate) fn note_page_frame(&self, bounds: Bounds<Pixels>, scale_factor: f32) {
        self.page_frame.set(Some((bounds, scale_factor)));
    }

    pub(crate) fn on_change(&self, handler: StdRc<dyn Fn()>) {
        *self.on_change.borrow_mut() = Some(handler);
    }

    pub(crate) fn set_waker(&self, waker: Arc<dyn Fn() + Send + Sync>) {
        if let Some(view) = self.view.borrow().as_ref() {
            view.frames().set_waker(waker.clone());
        }
        *self.waker.borrow_mut() = Some(waker);
    }

    fn changed(&self) {
        let handler = self.on_change.borrow().clone();
        if let Some(handler) = handler {
            handler();
        }
    }

    pub(crate) fn is_open(&self) -> bool {
        self.browser.borrow().is_some()
    }

    /// The DevTools page, while it is open beside the page.
    pub(crate) fn page(&self) -> Option<(cef::Browser, Arc<OffscreenView>)> {
        let browser = self.browser.borrow().clone()?;
        let view = self.view.borrow().clone()?;
        Some((browser, view))
    }

    /// Where GPUI last placed DevTools, while it is open.
    pub(crate) fn bounds(&self) -> Option<Bounds<Pixels>> {
        self.is_open()
            .then(|| self.last_bounds.get().map(|(bounds, _)| bounds))
            .flatten()
    }

    /// Opens DevTools beside `page`, inspecting the element at `inspect_at` when given. Returns
    /// false when DevTools could not be made beside the page, so the caller opens the window
    /// instead.
    pub(crate) fn open(
        docked: &StdRc<Self>,
        page: &cef::Browser,
        inspect_at: Option<&cef::Point>,
    ) -> bool {
        let Some(host) = page.host() else {
            return false;
        };
        if docked.is_open() {
            // Already beside the page: only Inspect element has something left to do.
            if let Some(point) = inspect_at {
                host.show_dev_tools(None, None, None, Some(point));
            }
            return true;
        }
        // A window from before (the fallback) goes; DevTools shows in one place at a time.
        if host.has_dev_tools() != 0 {
            host.close_dev_tools();
        }
        // The size GPUI will give it (the right part of the page's frame), so Chromium's first
        // frame is already the right size.
        let (width, height, scale) =
            docked
                .page_frame
                .get()
                .map_or((1, 1, 1.0), |(page, scale_factor)| {
                    (
                        ((page.size.width.as_f32() * DEFAULT_DEVTOOLS_FRACTION).round() as i32)
                            .max(1),
                        (page.size.height.as_f32().round() as i32).max(1),
                        scale_factor,
                    )
                });
        let view = OffscreenView::new(width, height, scale);
        if let Some(waker) = docked.waker.borrow().clone() {
            view.frames().set_waker(waker);
        }
        *docked.view.borrow_mut() = Some(view.clone());
        let window_info =
            windowless_window_info(platform::parent_window_handle(docked.parent.get()));
        let mut client = Some(GhostexGpuiCefClient::new(
            Some(GhostexDockedDevToolsLifeSpanHandler::new(StdRc::downgrade(
                docked,
            ))),
            None,
            Some(GhostexGpuiDisplayHandler::new(
                None,
                Cell::new(false),
                StdRc::new(Cell::new(false)),
                view.clone(),
            )),
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            Some(GhostexGpuiCefFocusHandler::new()),
            None,
            None,
            None,
            StdRc::new(Cell::new(false)),
            Some(view.render_handler()),
        ));
        let browser_settings = cef::BrowserSettings::default();
        host.show_dev_tools(
            Some(&window_info),
            client.as_mut(),
            Some(&browser_settings),
            inspect_at,
        );
        docked.changed();
        // CEF made the DevTools browser while showing it (`on_after_created`); a host that still
        // has none refused it.
        let opened = docked.is_open() || host.has_dev_tools() != 0;
        if !opened {
            *docked.view.borrow_mut() = None;
        }
        opened
    }

    /// Closes DevTools and gives its space back to the page.
    pub(crate) fn close(&self) {
        let Some(browser) = self.browser.borrow_mut().take() else {
            return;
        };
        self.last_bounds.set(None);
        self.shown.set(None);
        if let Some(view) = self.view.borrow_mut().take() {
            view.frames().clear();
        }
        if let Some(host) = browser.host() {
            unregister_native_view_browser(host_view_key(&host));
        }
        drop(browser);
        if let Some(host) = page_host(self.page_id) {
            host.close_dev_tools();
        }
        platform::schedule_message_pump_work(0);
        self.changed();
    }

    /// CEF made the DevTools browser: keep it and register it the way a page is registered.
    fn adopt(&self, browser: &cef::Browser) {
        let Some(host) = browser.host() else {
            return;
        };
        let view = host_view_key(&host);
        register_native_view_browser(view, browser, false, false);
        host.set_windowless_frame_rate(OFFSCREEN_FRAME_RATE);
        *self.browser.borrow_mut() = Some(browser.clone());
        crate::support_logs::append(
            crate::support_logs::GpuiSupportLog::TerminalFocus,
            "gpui.cef.dockedDevToolsCreated",
            serde_json::json!({
                "pageBrowserId": self.page_id,
                "browserId": browser.identifier(),
            }),
        );
        self.changed();
    }

    /// Gives DevTools its frame, in GPUI logical pixels of the window, as `CefBrowser::set_bounds`.
    pub(crate) fn place(&self, bounds: Bounds<Pixels>, scale_factor: f32) {
        if self.last_bounds.get() == Some((bounds, scale_factor)) {
            return;
        }
        let browser = self.browser.borrow();
        let Some(host) = browser.as_ref().and_then(|browser| browser.host()) else {
            return;
        };
        let Some(view) = self.view.borrow().clone() else {
            return;
        };
        self.last_bounds.set(Some((bounds, scale_factor)));
        let (resized, rescaled) = view.set_geometry(
            (bounds.size.width.as_f32().round() as i32).max(1),
            (bounds.size.height.as_f32().round() as i32).max(1),
            scale_factor,
            (
                bounds.origin.x.as_f32().round() as i32,
                bounds.origin.y.as_f32().round() as i32,
            ),
        );
        if rescaled {
            host.notify_screen_info_changed();
        }
        if resized || rescaled {
            host.was_resized();
        }
    }

    /// Puts DevTools on screen or takes it off, following the page (`CefBrowser`).
    pub(crate) fn set_shown(&self, shown: bool) {
        if self.shown.get() == Some(shown) {
            return;
        }
        let browser = self.browser.borrow();
        let Some(host) = browser.as_ref().and_then(|browser| browser.host()) else {
            return;
        };
        self.shown.set(Some(shown));
        set_cef_native_view_hidden(host_view_key(&host), !shown);
        host.set_windowless_frame_rate(if shown {
            OFFSCREEN_FRAME_RATE
        } else {
            OFFSCREEN_HIDDEN_FRAME_RATE
        });
        host.was_hidden(c_int::from(!shown));
    }

    /// The page is going: DevTools goes with it, quietly (the pane is going too).
    pub(crate) fn page_closing(&self) {
        *self.on_change.borrow_mut() = None;
        self.close();
        DOCKED_DEVTOOLS_BY_PAGE.with(|pages| {
            pages.borrow_mut().remove(&self.page_id);
        });
    }
}

/// The page's browser host, from the registry of live pages.
fn page_host(page_id: i32) -> Option<cef::BrowserHost> {
    CEF_BROWSERS_BY_NATIVE_VIEW.with(|browsers| {
        browsers
            .borrow()
            .values()
            .find(|browser| browser.identifier() == page_id)
            .and_then(|browser| browser.host())
    })
}

/// The docked DevTools of the page `browser` shows, when it has one (Browser panes and every
/// other page made by `CefBrowser::new`).
pub(crate) fn docked_devtools_for_page(browser: &cef::Browser) -> Option<StdRc<DockedDevTools>> {
    let id = browser.identifier();
    DOCKED_DEVTOOLS_BY_PAGE
        .with(|pages| pages.borrow().get(&id).and_then(|docked| docked.upgrade()))
}

wrap_life_span_handler! {
    pub(crate) struct GhostexDockedDevToolsLifeSpanHandler {
        docked: std::rc::Weak<DockedDevTools>,
    }

    impl LifeSpanHandler {
        fn on_after_created(&self, browser: Option<&mut cef::Browser>) {
            let (Some(browser), Some(docked)) = (browser, self.docked.upgrade()) else {
                return;
            };
            docked.adopt(browser);
        }

        fn do_close(&self, browser: Option<&mut cef::Browser>) -> c_int {
            // DevTools is windowless: returning 0 lets the close finish. A close CEF starts on its
            // own (DevTools' renderer went) gives the space back to the page.
            if let (Some(browser), Some(docked)) = (browser, self.docked.upgrade()) {
                let ours = docked
                    .browser
                    .borrow()
                    .as_ref()
                    .is_some_and(|held| held.identifier() == browser.identifier());
                if ours {
                    let mut task = GhostexCloseDockedDevTools::new(self.docked.clone());
                    post_task(ThreadId::UI, Some(&mut task));
                }
            }
            0
        }

        fn on_before_close(&self, browser: Option<&mut cef::Browser>) {
            let Some(browser) = browser else {
                return;
            };
            if let Some(host) = browser.host() {
                unregister_native_view_browser(host_view_key(&host));
            }
            // Closed without the app asking (the page went first): give the space back.
            if let Some(docked) = self.docked.upgrade() {
                let ours = docked
                    .browser
                    .borrow()
                    .as_ref()
                    .is_some_and(|held| held.identifier() == browser.identifier());
                if ours {
                    let mut task = GhostexCloseDockedDevTools::new(self.docked.clone());
                    post_task(ThreadId::UI, Some(&mut task));
                }
            }
        }
    }
}

// Finishes a DevTools close CEF started, outside CEF's own close callbacks.
wrap_task! {
    pub(crate) struct GhostexCloseDockedDevTools {
        docked: std::rc::Weak<DockedDevTools>,
    }

    impl Task {
        fn execute(&self) {
            if let Some(docked) = self.docked.upgrade() {
                docked.close();
            }
        }
    }
}
