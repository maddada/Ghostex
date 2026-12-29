//! The window of a sign-in popup that Ghostex draws itself (`draws_sign_in_popups` in
//! cef/shell/sign_in_popup.rs says when and why): an ordinary window whose whole content is the
//! popup's windowless page.
//!
//! SEE-ALSO: page_frame.rs (drawing and input), offscreen_page.rs (the same for a chat slot).

use super::page_frame::{
    PageFrame, PageFrameHooks, PageTarget, SharedPageFrame, host_display, page_file_drops,
    page_key_up, paint_page_frame, retry_while_app_borrowed,
};
use crate::cef::{self, DrawnSignInPopup, DrawnSignInPopupEvent};
use ::cef::{ImplBrowser as _, ImplBrowserHost as _};
use futures::StreamExt as _;
use gpui::{
    AnyWindowHandle, App, AppContext as _, Bounds, Context, FocusHandle, HitboxBehavior,
    InteractiveElement as _, IntoElement, KeyUpEvent, ParentElement as _, Pixels, Render,
    Styled as _, Subscription, Task, WeakEntity, Window, WindowBounds, WindowOptions, div, px,
    size,
};
use gpui_component::Root;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

thread_local! {
    static LIVE_SIGN_IN_WINDOWS: RefCell<Vec<WeakEntity<SignInWindow>>> =
        const { RefCell::new(Vec::new()) };
}

/// Closes every open drawn sign-in popup's CEF browser so Chromium stops respawning a crashing
/// GPU helper after repeated losses.
pub(crate) fn pause_all_sign_in_windows(cx: &mut App) {
    let windows: Vec<WeakEntity<SignInWindow>> = LIVE_SIGN_IN_WINDOWS.with(|list| {
        let mut list = list.borrow_mut();
        list.retain(|window| window.upgrade().is_some());
        list.clone()
    });
    for window in windows {
        let _ = window.update(cx, |page, cx| page.pause_windowless(cx));
    }
}

/// Opens a window for each drawn sign-in popup and closes it with its page. Once, at start.
pub(crate) fn install(cx: &mut App) {
    let (sender, mut events) = futures::channel::mpsc::unbounded::<DrawnSignInPopupEvent>();
    cef::set_drawn_sign_in_popup_sink(Rc::new(move |event| {
        let _ = sender.unbounded_send(event);
    }));
    cx.spawn(async move |cx| {
        let mut windows: HashMap<i32, AnyWindowHandle> = HashMap::new();
        while let Some(event) = events.next().await {
            let mut event = Some(event);
            // Chromium calls while its pump runs, which can be inside an app update.
            retry_while_app_borrowed(cx.background_executor().clone(), || {
                cx.update(|cx| match event.take() {
                    Some(DrawnSignInPopupEvent::Opened(popup)) => {
                        if cef::gpu_pages_paused() {
                            close_page(&popup.browser);
                            return;
                        }
                        let id = popup.browser.identifier();
                        let browser = popup.browser.clone();
                        match open_window(popup, cx) {
                            Ok(window) => {
                                windows.insert(id, window);
                            }
                            Err(error) => {
                                eprintln!("Ghostex: could not open the sign-in window: {error:#}");
                                close_page(&browser);
                            }
                        }
                    }
                    Some(DrawnSignInPopupEvent::Closed(id)) => {
                        if let Some(window) = windows.remove(&id) {
                            // Already gone when the user closed it.
                            let _ = window.update(cx, |_, window, _| window.remove_window());
                        }
                    }
                    None => {}
                });
                true
            })
            .await;
        }
    })
    .detach();
}

fn close_page(browser: &::cef::Browser) {
    if let Some(host) = browser.host() {
        host.close_browser(1);
    }
}

fn open_window(popup: DrawnSignInPopup, cx: &mut App) -> anyhow::Result<AnyWindowHandle> {
    let (width, height, _) = popup.view.size();
    // The page asked from the window in use.
    let (bounds, display_id) = crate::app::window::opener_screen::centered_over(
        cx.active_window(),
        size(px(width as f32), px(height as f32)),
        cx,
    );
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        display_id,
        window_min_size: Some(size(px(320.0), px(320.0))),
        app_id: crate::gpui_platform_window_app_id(),
        icon: crate::gpui_platform_window_icon(),
        focus: crate::app::window_activation::may_take_keyboard(cx),
        show: true,
        ..Default::default()
    };
    let window = cx.open_window(options, move |window, cx| {
        window.set_window_title("Sign in");
        let page = cx.new(|cx| SignInWindow::new(popup, window, cx));
        cx.new(|cx| Root::new(page, window, cx))
    })?;
    Ok(window.into())
}

struct SignInWindow {
    browser: Option<::cef::Browser>,
    view: Arc<cef::OffscreenView>,
    frame: SharedPageFrame,
    focus: FocusHandle,
    _frames: Option<Task<()>>,
    _focus_out: Subscription,
}

impl SignInWindow {
    fn new(popup: DrawnSignInPopup, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let DrawnSignInPopup { browser, view } = popup;
        cef::watch_for_repeated_losses(
            cx,
            crate::app::windowless_switch_back::web_pages_paused_after_gpu_loss,
        );
        let entity_id = cx.entity_id();
        let weak = cx.weak_entity();
        LIVE_SIGN_IN_WINDOWS.with(|list| {
            let mut list = list.borrow_mut();
            list.retain(|entry| entry.upgrade().is_some());
            list.push(weak);
        });
        cx.on_release(move |_, _| {
            LIVE_SIGN_IN_WINDOWS.with(|list| {
                list.borrow_mut()
                    .retain(|entry| entry.entity_id() != entity_id);
            });
        })
        .detach();
        let frame = PageFrame::shared();
        frame
            .borrow_mut()
            .set_target(Some(PageTarget::new(browser.clone(), view.clone())));
        let (wake, mut woken) = futures::channel::mpsc::unbounded::<()>();
        view.frames().set_waker(Arc::new(move || {
            let _ = wake.unbounded_send(());
        }));
        let frames = cx.spawn(async move |page, cx| {
            loop {
                let next = woken.next();
                let idle = cx
                    .background_executor()
                    .timer(cef::EXTERNAL_BEGIN_FRAME_IDLE_PROBE);
                futures::pin_mut!(next, idle);
                match futures::future::select(next, idle).await {
                    futures::future::Either::Left((Some(()), _)) => {
                        let drawn =
                            retry_while_app_borrowed(cx.background_executor().clone(), || {
                                page.update(cx, |_, cx| cx.notify()).is_ok()
                            })
                            .await;
                        if !drawn {
                            break;
                        }
                    }
                    futures::future::Either::Left((None, _)) => break,
                    futures::future::Either::Right(((), _)) => {
                        if page.upgrade().is_none() {
                            break;
                        }
                        let _ = page.read_with(cx, |page: &Self, _| {
                            if let Some(browser) = page.browser.as_ref() {
                                page.view.frame_rate().idle_probe(browser);
                            }
                        });
                    }
                }
            }
        });
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let focus_out = cx.on_focus_out(&focus, window, |page, _, _, _| {
            page.frame.borrow_mut().sync_focus(false);
        });
        Self {
            browser: Some(browser),
            view,
            frame,
            focus,
            _frames: Some(frames),
            _focus_out: focus_out,
        }
    }

    fn pause_windowless(&mut self, cx: &mut Context<Self>) {
        self.frame.borrow_mut().set_target(None);
        self.view.frames().clear();
        self._frames = None;
        if let Some(browser) = self.browser.take() {
            close_page(&browser);
        }
        cx.notify();
    }

    /// Layout placed the page: it takes the window's size.
    fn place(&self, bounds: Bounds<Pixels>, window: &Window, cx: &App) {
        let Some(browser) = self.browser.as_ref() else {
            return;
        };
        let on_screen = Bounds::new(window.bounds().origin + bounds.origin, bounds.size);
        let (page, scale) = crate::app::app_zoom::page_place(on_screen, window.scale_factor());
        // One it does not take yet is asked again on the next paint.
        self.view.place(
            browser,
            cef::shell::PagePlace {
                size: (
                    (page.size.width.round() as i32).max(1),
                    (page.size.height.round() as i32).max(1),
                ),
                scale,
                screen: (page.origin.x.round() as i32, page.origin.y.round() as i32),
                // Without the real monitor a site's human check fails (`screen_info` in
                // render_handler.rs).
                display: host_display(window, cx),
            },
        );
    }
}

/// The window is gone: so is its page.
impl Drop for SignInWindow {
    fn drop(&mut self) {
        self.frame.borrow_mut().set_target(None);
        if let Some(browser) = self.browser.take() {
            close_page(&browser);
        }
    }
}

impl Render for SignInWindow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.browser.is_none() || cef::gpu_pages_paused() {
            return crate::app::windowless_switch_back::render_paused_web_page(
                "sign-in-page-paused",
                "sign-in-page-paused-restart",
            );
        }
        let page = cx.entity();
        let frame = self.frame.clone();
        let tooltip_frame = self.frame.clone();
        let key_frame = self.frame.clone();
        let focus = self.focus.clone();
        let element = div()
            .id("sign-in-page")
            .size_full()
            .bg(gpui::white())
            .track_focus(&self.focus)
            .on_key_up(move |event: &KeyUpEvent, _, _| page_key_up(&key_frame, event));
        page_file_drops(element, &self.frame)
            .child(
                gpui::canvas(
                    move |bounds, window, cx| {
                        page.read(cx).place(bounds, window, cx);
                        super::page_tooltip::prepaint_page_tooltip(&tooltip_frame, window, cx);
                        window.insert_hitbox(bounds, HitboxBehavior::Normal)
                    },
                    move |bounds, hitbox, window, cx| {
                        paint_page_frame(
                            &frame,
                            bounds,
                            &hitbox,
                            gpui::Corners::default(),
                            &focus,
                            PageFrameHooks::default(),
                            window,
                            cx,
                        )
                    },
                )
                .size_full(),
            )
            .into_any_element()
    }
}
