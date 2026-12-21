//! Keeps a page out of sight, while Chromium still draws it, until Chromium reports that the page
//! painted its first frame, so what is behind the page shows until the page itself does.
//!
//! CDXC:CefRuntime 2026-12-03 WHY:
//! A windowed CEF browser fills its view with its default background colour from the moment the view is on screen until the renderer's first frame arrives, which on Windows took about half a second for a Live page: an opaque grey box over the page window's glass (reported 2026-12-03). That colour cannot be made see-through (CEF takes a windowed browser's background alpha as "use the global colour"), and a view that is hidden outright is one Chromium may stop drawing, so the view stays on screen at zero opacity instead (an NSView's alpha on macOS, the layered host window's alpha on Windows) and is made opaque on the DevTools `Page.lifecycleEvent` named `firstPaint`, which Blink sends once the page's first frame was presented. No timer guesses when the page is ready. Linux cannot make a child X window see-through, so there the Live page window keeps the view off screen until the page has loaded instead (`VIEW_WAITS_FOR_LOAD` in app/window/visual_page_modal.rs). A windowless page (Windowless web views on) is held the same way on every OS, Linux included: its element draws none of its frames until `firstPaint`.
//! SEE-ALSO: app/element/cef_surface.rs (`hold_until_first_paint`), app/window/visual_page_modal.rs (the Live page window, its only caller), cef/windows.rs and cef/macos.rs (`set_native_view_paint_held`).
use super::*;
use cef::{
    DevToolsMessageObserver, ImplDevToolsMessageObserver, WrapDevToolsMessageObserver,
    wrap_dev_tools_message_observer,
};

/// What runs once the page held by `hold_until_first_paint` painted.
pub type PageFirstPaintHandler = std::rc::Rc<dyn Fn()>;

struct FirstPaintHold {
    _registration: Option<cef::Registration>,
    /// Taken by the first `firstPaint`, so it runs once.
    painted: Option<PageFirstPaintHandler>,
}

thread_local! {
    static FIRST_PAINT_HOLDS: RefCell<HashMap<c_int, FirstPaintHold>> = RefCell::new(HashMap::new());
}

wrap_dev_tools_message_observer! {
    struct FirstPaintObserver {}

    impl DevToolsMessageObserver {
        fn on_dev_tools_event(
            &self,
            browser: Option<&mut cef::Browser>,
            method: Option<&CefString>,
            params: Option<&[u8]>,
        ) {
            if method.map(CefString::to_string).as_deref() != Some("Page.lifecycleEvent")
                || !params.is_some_and(is_first_paint)
            {
                return;
            }
            let Some(browser) = browser else {
                return;
            };
            let browser_id = browser.identifier();
            // Taken out before it runs: the handler may end the hold, which takes the registry.
            let painted = FIRST_PAINT_HOLDS.with(|holds| {
                holds
                    .borrow_mut()
                    .get_mut(&browser_id)
                    .and_then(|hold| hold.painted.take())
            });
            if let Some(painted) = painted {
                painted();
            }
        }
    }
}

/// `{"frameId":…,"loaderId":…,"name":"firstPaint","timestamp":…}`. Any frame's counts: a child
/// frame is only on screen inside its parent's frame.
fn is_first_paint(params: &[u8]) -> bool {
    serde_json::from_slice::<serde_json::Value>(params)
        .ok()
        .is_some_and(|value| value.get("name").and_then(|name| name.as_str()) == Some("firstPaint"))
}

pub(crate) fn forget_first_paint_hold(browser_id: c_int) {
    FIRST_PAINT_HOLDS.with(|holds| {
        holds.borrow_mut().remove(&browser_id);
    });
}

impl CefBrowser {
    /// Keeps the page out of sight (its view at zero opacity, or a windowless page's frames
    /// undrawn) until the page paints its first frame, then runs `painted`, which ends the hold
    /// with `end_first_paint_hold`. Call it right after the browser is made, before its page can
    /// paint. A windowed page is not held where its view cannot be made see-through (Linux).
    pub fn hold_until_first_paint(&self, painted: PageFirstPaintHandler) {
        let browser = self.browser.borrow().clone();
        let Some(host) = browser.host() else {
            return;
        };
        if !self.is_windowless() {
            let native_view = platform::native_view_ptr(host.window_handle());
            if !platform::set_native_view_paint_held(native_view, true) {
                return;
            }
        }
        self.first_paint_held.set(true);
        let mut observer = FirstPaintObserver::new();
        let registration = host.add_dev_tools_message_observer(Some(&mut observer));
        FIRST_PAINT_HOLDS.with(|holds| {
            holds.borrow_mut().insert(
                browser.identifier(),
                FirstPaintHold {
                    _registration: registration,
                    painted: Some(painted),
                },
            );
        });
        // Lifecycle events come only while the Page domain is on and they are asked for.
        host.execute_dev_tools_method(
            next_page_appearance_devtools_message_id(),
            Some(&CefString::from("Page.enable")),
            None,
        );
        let Some(mut params) = cef::dictionary_value_create() else {
            return;
        };
        params.set_bool(Some(&CefString::from("enabled")), 1);
        host.execute_dev_tools_method(
            next_page_appearance_devtools_message_id(),
            Some(&CefString::from("Page.setLifecycleEventsEnabled")),
            Some(&mut params),
        );
    }

    /// Shows the page once it painted (`hold_until_first_paint`).
    pub fn end_first_paint_hold(&self) {
        if !self.first_paint_held.replace(false) {
            return;
        }
        forget_first_paint_hold(self.identifier());
        if self.is_windowless() {
            self.offscreen_view().frames().wake();
            return;
        }
        // On macOS a panel slide uses the same opacity, and shows the page when it settles.
        if cfg!(target_os = "macos") && self.motion_hidden.get() {
            return;
        }
        if let Some(native_view) = self.native_view() {
            platform::set_native_view_paint_held(native_view, false);
        }
    }
}
