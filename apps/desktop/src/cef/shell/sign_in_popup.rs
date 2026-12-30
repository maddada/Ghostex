//! Sign-in popups (Google, Apple, GitHub, any OAuth provider a page opens with `window.open` and
//! popup features): a real native window CEF creates for the page, in the page's own profile,
//! with `window.opener` and `postMessage` intact, which closes when the provider closes it.
//!
//! CDXC:Browser 2026-10-23 WHY:
//! Every popup used to become a Browser tab (CDXC:Browser 2026-06-22 in browser_handlers.rs), which cancels Chromium's popup: `window.open` returns nothing to the page, so Google Identity Services reported "Failed to open popup window" and claude.ai's Continue with Google failed in the Browser (seen 2026-10-23 in a Claude account's profile). A sign-in popup needs its opener to hand the result back, so a `window.open` that asks for a popup (Chromium's NEW_POPUP disposition, from popup features such as a width) or an OAuth page opened with `display=popup` is let through as its own native window, like the DevTools window. Plain `target=_blank` links and `window.open` without popup features still open as tabs.
//!
//! On Linux with pages drawn in the window, the popup's window is Ghostex's own instead
//! (`draws_sign_in_popups`).

use super::*;

/// A sign-in popup Ghostex draws in a window of its own (app/element/sign_in_window.rs).
pub(crate) struct DrawnSignInPopup {
    pub(crate) browser: cef::Browser,
    pub(crate) view: Arc<OffscreenView>,
}

/// What happens to a drawn popup, told to the app.
pub(crate) enum DrawnSignInPopupEvent {
    Opened(DrawnSignInPopup),
    /// The page closed (the provider's `window.close()`): by browser id.
    Closed(c_int),
}

type DrawnSignInPopupSink = StdRc<dyn Fn(DrawnSignInPopupEvent)>;

thread_local! {
    static DRAWN_POPUPS: RefCell<Option<DrawnSignInPopupSink>> = const { RefCell::new(None) };
}

/// Who opens the windows of drawn popups. Once, at start.
pub(crate) fn set_drawn_sign_in_popup_sink(sink: DrawnSignInPopupSink) {
    DRAWN_POPUPS.with(|current| *current.borrow_mut() = Some(sink));
}

fn tell_drawn_popup(event: DrawnSignInPopupEvent) {
    if let Some(sink) = DRAWN_POPUPS.with(|current| current.borrow().clone()) {
        sink(event);
    }
}

/// Whether Ghostex draws sign-in popups itself instead of giving Chromium a window for them.
///
/// CDXC:Browser 2026-12-25 WHY:
/// On Linux, windowless pages need Chromium on ANGLE's `gl-egl` (offscreen/gpu_frames/linux.rs), and on NVIDIA it finds no EGL config for a real window there ("No suitable EGL configs found"). Its answer is to turn GPU drawing off for the whole browser: after the first sign-in popup every page drew in software until Ghostex restarted, and a page resized in that moment (the popup tiled beside Ghostex) stayed frozen. Undoing the freeze (hiding and showing the page, holding its size or its frames back) left the slow drawing, so Chromium gets no window of its own at all.
fn draws_sign_in_popups() -> bool {
    cfg!(target_os = "linux")
        && crate::cef::windowless_pages()
        && DRAWN_POPUPS.with(|current| current.borrow().is_some())
}

/// Whether a popup request is a sign-in style popup the page has to keep talking to.
pub(crate) fn is_sign_in_popup(
    disposition: WindowOpenDisposition,
    target_url: Option<&CefString>,
) -> bool {
    if disposition == WindowOpenDisposition::NEW_POPUP {
        return true;
    }
    target_url
        .map(CefString::to_string)
        .is_some_and(|url| url.starts_with("https://") && url.contains("display=popup"))
}

/// Turns CEF's pre-filled popup into a top-level native window sized as the page asked (500x650
/// otherwise), on a client that lets its own close request through. Returns `false` when drawn
/// popups are paused after repeated GPU helper crashes so the caller cancels the popup.
pub(crate) fn prepare_sign_in_popup(
    window_info: &mut WindowInfo,
    client: &mut Option<Client>,
    popup_features: Option<&PopupFeatures>,
) -> bool {
    if draws_sign_in_popups() && super::offscreen::gpu_pages_paused() {
        return false;
    }
    let feature = |set: c_int, value: c_int, fallback: c_int| {
        if set != 0 && value > 0 {
            value
        } else {
            fallback
        }
    };
    let (width, height, x, y) = match popup_features {
        Some(features) => (
            feature(features.width_set, features.width, 500).clamp(320, 1200),
            feature(features.height_set, features.height, 650).clamp(320, 1000),
            feature(features.x_set, features.x, 160),
            feature(features.y_set, features.y, 120),
        ),
        None => (500, 650, 160, 120),
    };
    let runtime_style = window_info.runtime_style;
    if draws_sign_in_popups() {
        let view = OffscreenView::new(width, height, 1.0, true);
        // SAFETY: a null parent handle means "no parent window", as for a chat slot
        // (`OffscreenBrowser::create`).
        let no_parent: cef::sys::cef_window_handle_t = unsafe { std::mem::zeroed() };
        *window_info = windowless_window_info(no_parent, &view);
        window_info.runtime_style = runtime_style;
        *client = Some(sign_in_popup_client(Some(view)));
        return true;
    }
    *window_info = WindowInfo {
        window_name: CefString::from("Sign in"),
        bounds: cef::Rect {
            x,
            y,
            width,
            height,
        },
        runtime_style,
        ..Default::default()
    };
    *client = Some(sign_in_popup_client(None));
    true
}

/// The popup's client; `view` is where a drawn popup's frames go.
fn sign_in_popup_client(view: Option<Arc<OffscreenView>>) -> Client {
    let app_initiated_close = StdRc::new(Cell::new(false));
    GhostexGpuiCefClient::new(
        Some(GhostexSignInPopupLifeSpanHandler::new(view.clone())),
        // Chromium's own menu would be a window of its own.
        view.is_some().then(offscreen_context_menu_handler),
        view.clone().map(|view| {
            GhostexGpuiDisplayHandler::new(
                None,
                Cell::new(false),
                app_initiated_close.clone(),
                Some(view),
            )
        }),
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        Some(GhostexGpuiCefFocusHandler::new()),
        view.is_some()
            .then(|| surface_keyboard_handler(false, None, true, None, false))
            .flatten(),
        None,
        None,
        app_initiated_close,
        view.map(|view| view.render_handler()),
        None,
    )
}

wrap_life_span_handler! {
    pub(crate) struct GhostexSignInPopupLifeSpanHandler {
        // A drawn popup's; none when Chromium has its own window for it.
        view: Option<Arc<OffscreenView>>,
    }

    impl LifeSpanHandler {
        fn on_after_created(&self, browser: Option<&mut cef::Browser>) {
            // The same focus registration the DevTools window gets.
            let Some(browser) = browser else {
                return;
            };
            if let Some(view) = self.view.as_ref() {
                if let Some(host) = browser.host() {
                    host.set_windowless_frame_rate(OFFSCREEN_FRAME_RATE);
                    register_native_view_browser(host_view_key(&host), browser, false, false);
                }
                view.frame_rate().note_load_activity(browser);
                tell_drawn_popup(DrawnSignInPopupEvent::Opened(DrawnSignInPopup {
                    browser: browser.clone(),
                    view: view.clone(),
                }));
                return;
            }
            let mut task = GhostexRegisterDevToolsNativeView::new(browser.clone());
            post_task(ThreadId::UI, Some(&mut task));
        }

        fn do_close(&self, _browser: Option<&mut cef::Browser>) -> c_int {
            // A top-level window of its own: the provider's `window.close()` (or the window's
            // close button) closes it the normal way.
            0
        }

        fn on_before_close(&self, browser: Option<&mut cef::Browser>) {
            let Some(browser) = browser else {
                return;
            };
            if self.view.is_some() {
                tell_drawn_popup(DrawnSignInPopupEvent::Closed(browser.identifier()));
            }
            let Some(host) = browser.host() else {
                return;
            };
            if let Some(context) = host.request_context() {
                flush_persistent_cookies(&context);
            }
            unregister_native_view_browser(host_view_key(&host));
        }

        fn on_before_popup(
            &self,
            _browser: Option<&mut cef::Browser>,
            _frame: Option<&mut Frame>,
            _popup_id: c_int,
            _target_url: Option<&CefString>,
            _target_frame_name: Option<&CefString>,
            _target_disposition: WindowOpenDisposition,
            _user_gesture: c_int,
            popup_features: Option<&PopupFeatures>,
            window_info: Option<&mut WindowInfo>,
            client: Option<&mut Option<Client>>,
            _settings: Option<&mut BrowserSettings>,
            _extra_info: Option<&mut Option<DictionaryValue>>,
            _no_javascript_access: Option<&mut c_int>,
        ) -> c_int {
            // A provider's own popup (an account chooser) opens the same way.
            if let (Some(window_info), Some(client)) = (window_info, client) {
                return if prepare_sign_in_popup(window_info, client, popup_features) {
                    0
                } else {
                    1
                };
            }
            0
        }
    }
}
