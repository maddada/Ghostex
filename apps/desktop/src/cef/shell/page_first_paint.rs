//! Keeps a page's frames off screen, while Chromium still draws it, until Chromium reports that the
//! page painted its first frame, so what GPUI draws behind the page shows until the page itself does.
//!
//! CDXC:CefRuntime 2026-12-09 WHY:
//! A page fills its frames with the browser's background colour from its first frame until the renderer's first real frame, which on Windows took about half a second for a Live page: an opaque grey box over the page window's glass (reported 2026-12-03). The element draws no frame of a held page until the DevTools `Page.lifecycleEvent` named `firstPaint`, which Blink sends once the page's first frame was presented. No timer guesses when the page is ready. Windowless pages hold the same way on every OS, Linux included (supersedes the 2026-12-03 note about view opacity).
//! SEE-ALSO: app/element/cef_surface.rs (`hold_until_first_paint`), app/window/visual_page_modal.rs (the Live page window, its only caller).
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
    /// Keeps the page's frames off screen until the page paints its first frame, then runs
    /// `painted`, which ends the hold with `end_first_paint_hold`. Call it right after the browser
    /// is made, before its page can paint.
    pub fn hold_until_first_paint(&self, painted: PageFirstPaintHandler) {
        let browser = self.browser.borrow().clone();
        let Some(host) = browser.host() else {
            return;
        };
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

    /// Lets the page's frames show once it painted (`hold_until_first_paint`).
    pub fn end_first_paint_hold(&self) {
        if !self.first_paint_held.replace(false) {
            return;
        }
        forget_first_paint_hold(self.identifier());
        self.offscreen_view().frames().wake();
    }
}
