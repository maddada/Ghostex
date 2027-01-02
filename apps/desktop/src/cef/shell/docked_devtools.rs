//! A Browser page's DevTools, docked beside the page in the page's own pane.
//!
//! Unused since 2026-12-10: DevTools opens as a window of its own on every platform
//! (CDXC:Browser 2026-12-10 DECISION in cef/shell/browser_handlers.rs, which supersedes the
//! 2026-12-08 "DevTools beside the page" decision, Q828). Nothing calls `DockedDevTools::open` any
//! more, so the docked view and its pane split never appear; this module and its pane split in
//! `app/element/cef_surface.rs` are to be removed.
//!
//! SEE-ALSO: cef/shell/browser.rs (`CefBrowser` keeps one of these and mirrors its visibility,
//! cover, slide and window moves onto it), cef/shell/browser_handlers.rs (Inspect element).
use super::*;

/// The DevTools view docked beside one page. Lives as long as the page's `CefBrowser`; holds a
/// DevTools browser only while DevTools is open.
pub(crate) struct DockedDevTools {
    /// The page being inspected, to ask its host to show or close DevTools.
    page_id: i32,
    /// The DevTools browser, from its creation until it closes.
    browser: RefCell<Option<cef::Browser>>,
    /// DevTools is a windowless page (Windowless web views, cef/windowless_pages.rs).
    windowless: bool,
    /// What the windowless DevTools page shares with the element drawing it, while open.
    view: RefCell<Option<Arc<OffscreenView>>>,
    /// Wakes the pane's element when windowless DevTools has a new frame
    /// (`CefBrowser::set_frame_waker`).
    waker: RefCell<Option<Arc<dyn Fn() + Send + Sync>>>,
    /// The view this side holds a reference to (macOS), as `CefBrowser` does for its page.
    #[cfg(target_os = "macos")]
    retained_view: Cell<*mut c_void>,
    /// The page's parent view, where the DevTools view is created next to it.
    parent: Cell<*mut c_void>,
    /// Where GPUI last placed the page, for the frame DevTools is made with before GPUI places it.
    page_frame: Cell<Option<(Bounds<Pixels>, f32)>>,
    /// Where GPUI last placed the view, in window coordinates, and at what scale.
    last_bounds: Cell<Option<(Bounds<Pixels>, f32)>>,
    /// Whether the view was last put on screen.
    shown: Cell<Option<bool>>,
    motion_hidden: Cell<bool>,
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    corner_radii: Cell<([f32; 4], f32)>,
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
    /// `windowless` as its page is.
    pub(crate) fn new(page_id: i32, parent: *mut c_void, windowless: bool) -> StdRc<Self> {
        let docked = StdRc::new(Self {
            page_id,
            browser: RefCell::new(None),
            windowless,
            view: RefCell::new(None),
            waker: RefCell::new(None),
            #[cfg(target_os = "macos")]
            retained_view: Cell::new(std::ptr::null_mut()),
            parent: Cell::new(parent),
            page_frame: Cell::new(None),
            last_bounds: Cell::new(None),
            shown: Cell::new(None),
            motion_hidden: Cell::new(false),
            #[cfg(any(target_os = "windows", target_os = "linux"))]
            corner_radii: Cell::new(([0.0; 4], 0.0)),
            on_change: RefCell::new(None),
        });
        DOCKED_DEVTOOLS_BY_PAGE.with(|pages| {
            pages
                .borrow_mut()
                .insert(page_id, StdRc::downgrade(&docked));
        });
        docked
    }

    /// The page's view moved to another parent (another window); DevTools follows it.
    pub(crate) fn set_parent(&self, parent: *mut c_void, from: *mut c_void) {
        if parent.is_null() {
            return;
        }
        self.parent.set(parent);
        if self.windowless {
            return;
        }
        if let Some(view) = self.native_view()
            && platform::reparent_pane_native_view(view, parent, from)
        {
            self.last_bounds.set(None);
        }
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

    /// DevTools' own view, while it is open as a windowed child view.
    pub(crate) fn native_view(&self) -> Option<*mut c_void> {
        if self.windowless {
            return None;
        }
        let browser = self.browser.borrow();
        browser
            .as_ref()
            .and_then(|browser| browser.host())
            .map(|host| platform::native_view_ptr(host.window_handle()))
            .filter(|view| !view.is_null())
    }

    /// The windowless DevTools page, while it is open beside the page.
    pub(crate) fn page(&self) -> Option<(cef::Browser, Arc<OffscreenView>)> {
        let browser = self.browser.borrow().clone()?;
        let view = self.view.borrow().clone()?;
        Some((browser, view))
    }

    /// Where GPUI last placed the view, while DevTools is open.
    pub(crate) fn bounds(&self) -> Option<Bounds<Pixels>> {
        self.is_open()
            .then(|| self.last_bounds.get().map(|(bounds, _)| bounds))
            .flatten()
    }

    /// Opens DevTools beside `page`, inspecting the element at `inspect_at` when given. Returns
    /// false when the docked view could not be made, so the caller opens the window instead.
    pub(crate) fn open(
        docked: &StdRc<Self>,
        page: &cef::Browser,
        inspect_at: Option<&cef::Point>,
    ) -> bool {
        let Some(host) = page.host() else {
            return false;
        };
        let parent = docked.parent.get();
        if parent.is_null() && !docked.windowless {
            return false;
        }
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
        if docked.windowless {
            return Self::open_windowless(docked, &host, inspect_at);
        }
        // Where GPUI will put it (the right part of the page's frame), so Chromium's first frame is
        // already the right size.
        let initial = docked.page_frame.get().map(|(page, scale_factor)| {
            let width = page.size.width * DEFAULT_DEVTOOLS_FRACTION;
            (
                Bounds::new(
                    gpui::point(page.right() - width, page.origin.y),
                    gpui::size(width, page.size.height),
                ),
                scale_factor,
            )
        });
        let window_info = platform::child_window_info(parent, &child_rect(initial));
        let mut client = Some(GhostexGpuiCefClient::new(
            Some(GhostexDockedDevToolsLifeSpanHandler::new(StdRc::downgrade(
                docked,
            ))),
            None,
            None,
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
            None,
            None,
        ));
        let browser_settings = cef::BrowserSettings::default();
        host.show_dev_tools(
            Some(&window_info),
            client.as_mut(),
            Some(&browser_settings),
            inspect_at,
        );
        if let Some(initial) = initial {
            docked.last_bounds.set(None);
            docked.place(initial.0, initial.1);
        }
        docked.changed();
        // CEF made the DevTools browser while showing it (`on_after_created`); a host that still
        // has none refused the child view.
        docked.is_open() || host.has_dev_tools() != 0
    }

    /// `open` for a windowless DevTools page (Windowless web views on).
    fn open_windowless(
        docked: &StdRc<Self>,
        host: &cef::BrowserHost,
        inspect_at: Option<&cef::Point>,
    ) -> bool {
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
        let view = OffscreenView::new(width, height, scale, true);
        if let Some(waker) = docked.waker.borrow().clone() {
            view.frames().set_waker(waker);
        }
        *docked.view.borrow_mut() = Some(view.clone());
        let window_info =
            windowless_window_info(platform::parent_window_handle(docked.parent.get()), &view);
        let mut client = Some(GhostexGpuiCefClient::new(
            Some(GhostexDockedDevToolsLifeSpanHandler::new(StdRc::downgrade(
                docked,
            ))),
            None,
            Some(GhostexGpuiDisplayHandler::new(
                None,
                Cell::new(false),
                StdRc::new(Cell::new(false)),
                Some(view.clone()),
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
            surface_keyboard_handler(false, None, true, None, false),
            None,
            None,
            StdRc::new(Cell::new(false)),
            Some(view.render_handler()),
            None,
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
        if self.take_and_release_view() {
            if let Some(host) = page_host(self.page_id) {
                // Backstop: taking the view out usually ends the DevTools browser already.
                host.close_dev_tools();
            }
            platform::schedule_message_pump_work(0);
            self.changed();
        }
    }

    /// Forgets the DevTools browser and takes its view out of the window; false when DevTools was
    /// not open.
    fn take_and_release_view(&self) -> bool {
        let Some(browser) = self.browser.borrow_mut().take() else {
            return false;
        };
        self.last_bounds.set(None);
        self.shown.set(None);
        self.motion_hidden.set(false);
        if self.windowless {
            if let Some(view) = self.view.borrow_mut().take() {
                view.frames().clear();
            }
            if let Some(host) = browser.host() {
                unregister_native_view_browser(host_view_key(&host));
            }
            drop(browser);
            return true;
        }
        #[cfg(target_os = "macos")]
        {
            let retained = self.retained_view.replace(std::ptr::null_mut());
            if !retained.is_null() {
                unregister_native_view_browser(retained);
                platform::release_native_view(retained);
            }
        }
        #[cfg(not(target_os = "macos"))]
        if let Some(host) = browser.host() {
            let view = platform::native_view_ptr(host.window_handle());
            unregister_native_view_browser(view);
            platform::release_native_view(view);
        }
        drop(browser);
        true
    }

    /// CEF made the DevTools browser: keep it and adopt its view the way a page's is adopted.
    fn adopt(&self, browser: &cef::Browser) {
        let Some(host) = browser.host() else {
            return;
        };
        if self.windowless {
            register_native_view_browser(host_view_key(&host), browser, false, false);
            host.set_windowless_frame_rate(OFFSCREEN_FRAME_RATE);
            if let Some(view) = self.view.borrow().as_ref() {
                view.frame_rate().note_load_activity(browser);
            }
            *self.browser.borrow_mut() = Some(browser.clone());
            crate::support_logs::append(
                crate::support_logs::GpuiSupportLog::TerminalFocus,
                "gpui.cef.dockedDevToolsCreated",
                serde_json::json!({
                    "pageBrowserId": self.page_id,
                    "browserId": browser.identifier(),
                    "windowless": true,
                }),
            );
            self.changed();
            return;
        }
        let view = platform::native_view_ptr(host.window_handle());
        #[cfg(target_os = "macos")]
        self.retained_view.set(platform::retain_native_view(view));
        platform::prepare_native_view_for_focus(view);
        register_native_view_browser(view, browser, false, false);
        *self.browser.borrow_mut() = Some(browser.clone());
        crate::support_logs::append(
            crate::support_logs::GpuiSupportLog::TerminalFocus,
            "gpui.cef.dockedDevToolsCreated",
            serde_json::json!({
                "pageBrowserId": self.page_id,
                "browserId": browser.identifier(),
                "nativeViewWasNull": view.is_null(),
            }),
        );
        self.changed();
    }

    /// Gives the view its frame, in GPUI logical pixels of the window, as `CefBrowser::set_bounds`.
    pub(crate) fn place(&self, bounds: Bounds<Pixels>, scale_factor: f32) {
        if self.last_bounds.get() == Some((bounds, scale_factor)) {
            return;
        }
        let browser = self.browser.borrow();
        let Some(host) = browser.as_ref().and_then(|browser| browser.host()) else {
            return;
        };
        if self.windowless {
            let Some(view) = self.view.borrow().clone() else {
                return;
            };
            let Some(browser) = browser.as_ref() else {
                return;
            };
            let (page, page_scale) = crate::app::app_zoom::page_place(bounds, scale_factor);
            let taken = view.place(
                browser,
                PagePlace {
                    size: (
                        page.size.width.round() as i32,
                        page.size.height.round() as i32,
                    ),
                    scale: page_scale,
                    screen: (page.origin.x.round() as i32, page.origin.y.round() as i32),
                    display: None,
                },
            );
            if taken {
                self.last_bounds.set(Some((bounds, scale_factor)));
            }
            return;
        }
        self.last_bounds.set(Some((bounds, scale_factor)));
        platform::set_native_view_frame(
            platform::native_view_ptr(host.window_handle()),
            bounds.origin.x.as_f32() as f64,
            bounds.origin.y.as_f32() as f64,
            bounds.size.width.as_f32().max(0.0) as f64,
            bounds.size.height.as_f32().max(0.0) as f64,
            scale_factor,
        );
        host.was_resized();
    }

    /// Whether `bounds` differs from the frame the view last took.
    pub(crate) fn bounds_differ(&self, bounds: Bounds<Pixels>, scale_factor: f32) -> bool {
        self.last_bounds.get() != Some((bounds, scale_factor))
    }

    /// Puts the view on screen or takes it off, following the page (`CefBrowser`).
    pub(crate) fn set_shown(&self, shown: bool) {
        if self.shown.get() == Some(shown) {
            return;
        }
        if self.windowless {
            let browser = self.browser.borrow();
            let Some(host) = browser.as_ref().and_then(|browser| browser.host()) else {
                return;
            };
            self.shown.set(Some(shown));
            set_cef_native_view_hidden(host_view_key(&host), !shown);
            // Hidden only, at its full frame rate (CDXC:CefRuntime 2026-12-09 in browser.rs
            // `set_visible`).
            host.was_hidden(c_int::from(!shown));
            if shown {
                host.invalidate(cef::PaintElementType::VIEW);
                if let (Some(browser), Some(view)) = (browser.as_ref(), self.view.borrow().as_ref())
                {
                    view.frame_rate().note_load_activity(browser);
                }
            }
            return;
        }
        let Some(view) = self.native_view() else {
            return;
        };
        self.shown.set(Some(shown));
        set_cef_native_view_hidden(view, !shown);
        platform::set_native_view_visible(view, shown);
    }

    /// Lightweight idle BeginFrame probe for visible windowless DevTools (`frame_rate.rs`).
    pub(crate) fn idle_probe(&self) {
        if !self.windowless || self.shown.get() != Some(true) {
            return;
        }
        if let (Some(browser), Some(view)) =
            (self.browser.borrow().as_ref(), self.view.borrow().as_ref())
        {
            view.frame_rate().idle_probe(browser);
        }
    }

    /// See `CefBrowser::set_motion_hidden`.
    pub(crate) fn set_motion_hidden(&self, hidden: bool, fade_in: std::time::Duration) {
        if self.motion_hidden.get() == hidden {
            return;
        }
        let Some(view) = self.native_view() else {
            return;
        };
        self.motion_hidden.set(hidden);
        platform::set_native_view_motion_hidden(view, hidden, fade_in.as_secs_f64());
    }

    /// See `CefBrowser::set_corner_radii`.
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    pub(crate) fn set_corner_radii(&self, radii: [f32; 4], scale_factor: f32) {
        if self.corner_radii.get() == (radii, scale_factor) {
            return;
        }
        let Some(view) = self.native_view() else {
            return;
        };
        self.corner_radii.set((radii, scale_factor));
        platform::set_native_view_corner_radii(view, radii, scale_factor);
    }

    pub(crate) fn order_front(&self) {
        if let Some(view) = self.native_view() {
            platform::order_native_view_front(view);
        }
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

/// The frame a child view is created with, as `CefBrowser::new` computes it: points on macOS,
/// physical pixels on Windows and Linux; 1x1 when GPUI has not placed it yet.
fn child_rect(initial: Option<(Bounds<Pixels>, f32)>) -> cef::Rect {
    initial.map_or(
        cef::Rect {
            x: 0,
            y: 0,
            width: 1,
            height: 1,
        },
        |(bounds, scale_factor)| {
            let scale = if cfg!(target_os = "macos") {
                1.0
            } else {
                scale_factor.max(1.0)
            };
            cef::Rect {
                x: (bounds.origin.x.as_f32() * scale).round() as i32,
                y: (bounds.origin.y.as_f32() * scale).round() as i32,
                width: ((bounds.size.width.as_f32() * scale).round() as i32).max(1),
                height: ((bounds.size.height.as_f32() * scale).round() as i32).max(1),
            }
        },
    )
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
            /*
            Same contract as `GhostexGpuiLifeSpanHandler::do_close`: the DevTools view is a child
            of a GPUI window, so CEF must never send that window a close. A close CEF starts on
            its own (DevTools' renderer went) still needs its view taken out to finish; the app's
            own close took it out before asking.
            */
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
            // A windowless DevTools page has no window: returning 0 lets the close finish.
            if cfg!(target_os = "linux")
                || self.docked.upgrade().is_some_and(|docked| docked.windowless)
            {
                return 0;
            }
            1
        }

        fn on_before_close(&self, browser: Option<&mut cef::Browser>) {
            let Some(browser) = browser else {
                return;
            };
            if let Some(host) = browser.host() {
                let view = host_view_key(&host);
                unregister_native_view_browser(view);
                #[cfg(target_os = "linux")]
                if !is_windowless_view_key(view) {
                    platform::browser_native_close_finished(view);
                }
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
