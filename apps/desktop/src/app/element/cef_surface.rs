// C1 wave-2 extraction: the CefSurface entity and CefElement (Element/IntoElement) impls moved verbatim out of main.rs (pure
// move, no logic changes; items made pub(crate) so main.rs and sibling
// modules can still reach them). See docs/2026-08-22/repo-restructure/SPLITS.md C1.

use crate::*;
use gpui::{Corners, CursorStyle, KeyUpEvent, MouseMoveEvent, SharedString};

#[path = "cef_surface_site_prompt.rs"]
mod site_prompt;
pub(crate) use site_prompt::{SitePromptContent, SitePromptIcon, cef_surface_for_browser};

#[path = "blank_page.rs"]
mod blank_page;
pub(crate) use blank_page::PageStaysBlank;
#[path = "first_load.rs"]
mod first_load;
#[path = "gpu_pause_guard.rs"]
mod gpu_pause_guard;
#[path = "live_video.rs"]
mod live_video;
#[path = "cef_surface_picture.rs"]
mod picture;
pub(crate) use picture::decode as decode_page_picture;

use super::page_frame::{
    PageFrame, PageFrameHooks, PageTarget, SharedPageFrame, page_file_drops, page_key_up,
    page_pinch, paint_page_frame,
};

/// What a page's script posted through its bridge (`CefSurface::install_page_bridge`), while
/// this is kept. Dropping it stops listening.
///
/// CDXC:SessionChat 2026-10-23 WHY: the fields stay private and messages are read with `next`. The page window and Browser notifications kept their bridge by moving it into an `async move` task that only touched `bridge.messages`; a Rust 2021 closure then captures that one field and drops the rest at once, which cancelled the driver here and, before it, dropped the DevTools observer registration of the binding bridge, so no message ever arrived (seen 2026-10-23).
pub(crate) struct PageBridge {
    messages: futures::channel::mpsc::UnboundedReceiver<String>,
    _driver: gpui::Task<()>,
}

impl PageBridge {
    /// The page's next message; `None` once the page is gone.
    pub(crate) async fn next(&mut self) -> Option<String> {
        futures::StreamExt::next(&mut self.messages).await
    }
}

/// After a failed wait (the page navigated), how long before asking its next document.
const PAGE_BRIDGE_RETRY_INITIAL: std::time::Duration = std::time::Duration::from_millis(50);
const PAGE_BRIDGE_RETRY_MAX: std::time::Duration = std::time::Duration::from_secs(1);

/// How long a hidden windowless page retains its last CPU/GPU frame before releasing RAM/VRAM.
/// Fast back-and-forth switches under this timeout stay instant; pages left hidden release their
/// retained buffers and repaint on `set_visible(true)` (`host.invalidate(VIEW)`).
const HIDDEN_FRAME_EVICT_AFTER: std::time::Duration = std::time::Duration::from_secs(45);
/// Cooldown before re-evicting if a late frame arrives on an already-evicted hidden page.
const HIDDEN_LATE_FRAME_EVICT_AFTER: std::time::Duration = std::time::Duration::from_secs(5);
/// Backstop wait after showing a previously evicted windowless page before issuing one extra
/// `draw_again()` if no repainted frame arrived yet.
const EVICTED_REPAINT_RETRY_AFTER: std::time::Duration = std::time::Duration::from_millis(300);

enum FrameWakeSignal {
    /// Chromium delivered a new frame or cursor update.
    Frame,
    /// `CefSurface::set_visible` transitioned visibility.
    VisibilityChanged,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum HiddenEvictOutcome {
    NotDue,
    Evicted,
    NothingToEvict,
}

/// DevTools beside the page (cef/shell/docked_devtools.rs): the narrowest it gets, the narrowest
/// the page keeps while it is dragged wider, and the divider between them.
const DEVTOOLS_MIN_WIDTH: f32 = 320.0;
const DEVTOOLS_PAGE_MIN_WIDTH: f32 = 240.0;
const DEVTOOLS_DIVIDER_WIDTH: f32 = 5.0;

/// DevTools' width in a pane `row` wide when it would take `wanted`: at least
/// `DEVTOOLS_MIN_WIDTH`, leaving the page `DEVTOOLS_PAGE_MIN_WIDTH`, as far as the pane allows.
fn dev_tools_width(wanted: f32, row: f32) -> f32 {
    let max = (row - DEVTOOLS_PAGE_MIN_WIDTH - DEVTOOLS_DIVIDER_WIDTH).max(0.0);
    wanted.clamp(DEVTOOLS_MIN_WIDTH.min(max), max)
}

thread_local! {
    /// Every live windowless `CefSurface`, so repeated GPU helper crashes can close and pause all
    /// of them at once even if a window is hidden.
    static LIVE_WINDOWLESS_SURFACES: std::cell::RefCell<Vec<gpui::WeakEntity<CefSurface>>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// Pauses every live windowless `CefSurface` after repeated GPU helper crashes (keeping any page
/// that reports unsaved typed text open while it still draws, until it stays silent or the GPU
/// helper crashes again).
pub(crate) fn pause_all_windowless_surfaces(cx: &mut gpui::App) {
    let surfaces: Vec<gpui::WeakEntity<CefSurface>> = LIVE_WINDOWLESS_SURFACES.with(|list| {
        let mut list = list.borrow_mut();
        list.retain(|surface| surface.upgrade().is_some());
        list.clone()
    });
    for surface in surfaces {
        let _ = surface.update(cx, |surface, cx| surface.pause_or_protect_windowless(cx));
    }
}

pub(crate) struct CefSurface {
    background: Hsla,
    browser: Option<Rc<CefBrowser>>,
    windowless: bool,
    pub(crate) focus_handle: FocusHandle,
    id: String,
    visible: bool,
    /// True while hidden behind a loading skeleton on screen: Chromium stays awake and receives
    /// BeginFrame ticks so initial load and first paint run un-throttled.
    keep_awake: bool,
    /// When the page last went off screen, for the idle sweep (`app/web_page_sleep.rs`).
    hidden_since: Option<std::time::Instant>,
    /// Light, chrome, content, glass and 24-hour times, as the page last heard them.
    workarea_theme: Option<(bool, u32, u32, bool, bool)>,
    /// What the page asked of the computer, waiting for an answer (`site_prompt`).
    site_prompts: site_prompt::SitePromptQueue,
    /// The id the DevTools endpoint lists this page under, once asked (`learn_devtools_target_id`).
    devtools_target_id: Option<String>,
    /// The page's view goes on screen only from a paint that placed it (`show_when_placed`).
    show_when_placed: bool,
    /// Asked to show while held: `Some(false)` until a paint places it, `Some(true)` once a paint
    /// already moved it and the next one shows it (`CefElement::prepaint`).
    pending_show: std::cell::Cell<Option<bool>>,
    /// What stands in for the page while something covers it (`picture`, `page_cover.rs`).
    picture: picture::SharedPagePicture,
    /// DevTools beside the page: its share of the pane's width, kept while the app runs.
    dev_tools_fraction: f32,
    /// A divider drag in progress: where it started and the share DevTools had then.
    dev_tools_drag: Option<(f32, f32)>,
    /// The width of the pane's row DevTools shares, from the last paint.
    dev_tools_row_width: Rc<std::cell::Cell<f32>>,
    /// A pressed Live page movie stays within the last placed page in either viewer.
    video: live_video::Playback,
    pub(crate) video_bounds: std::cell::Cell<Option<(gpui::AnyWindowHandle, Bounds<Pixels>)>>,
    /// A windowless page: its picture and pointer (page_frame.rs), and
    /// DevTools' beside it.
    frame: SharedPageFrame,
    dev_tools_frame: SharedPageFrame,
    dev_tools_focus: FocusHandle,
    /// Runs on every press in a windowless page (`on_page_pointer_down`).
    page_pointer_down: std::cell::RefCell<Option<Rc<dyn Fn()>>>,
    /// Redraws a windowless page's surface when the page has a new frame.
    _frame_wake: Option<gpui::Task<()>>,
    /// Wakes `_frame_wake` when a windowless surface changes visibility.
    frame_wake_tx: Option<futures::channel::mpsc::UnboundedSender<FrameWakeSignal>>,
    /// True after hidden eviction dropped this page's buffers, cleared once a fresh frame arrives
    /// (or after the single post-show repaint retry fires).
    evicted_while_hidden: bool,
    blank_check: blank_page::BlankCheck,
    first_load: first_load::FirstLoad,
    /// Keeps a windowless surface with unsaved typed text open while it still draws after repeated
    /// GPU losses, and pauses it once clean, silent, or the helper crashes again.
    _gpu_pause_guard: Option<gpui::Task<()>>,
}

impl CefSurface {
    /*
    CDXC:CefRuntime 2026-07-11:
    CEF child-browser creation can fail transiently (CreateBrowserSync
    returns null while a fresh per-profile request context is still
    initializing asynchronously). Surface construction is therefore fallible
    and happens BEFORE entity creation; callers must handle the error path
    (skip this pass, record a failure, or surface a toast) instead of the
    previous process-aborting expect. Ensure-style reconcile callers retry
    naturally on their next pass.
    */
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn try_new(
        id: String,
        parent_ns_view: *mut std::ffi::c_void,
        url: String,
        profile: String,
        prepaint_background_color: u32,
        uses_system_page_appearance: bool,
        background: Hsla,
        trusted_clipboard_origin: Option<String>,
        visible: bool,
        popup_open_handler: Option<cef::BrowserPopupOpenHandler>,
        code_window_popup_handler: Option<cef::BrowserPopupOpenHandler>,
        page_metadata_handler: Option<cef::BrowserPageMetadataHandler>,
        media_access_handler: Option<cef::BrowserMediaAccessHandler>,
        project_workarea_bridge_event_handler: Option<cef::ProjectWorkareaBridgeEventHandler>,
        manage_docs_resource_scope: Option<cef::ManageDocsResourceScope>,
        page_load_end_handler: Option<cef::PageLoadEndHandler>,
        mobile_user_agent: Option<cef::BrowserMobileUserAgent>,
        initial_frame: Option<(Bounds<Pixels>, f32)>,
        cx: &mut gpui::App,
    ) -> Result<gpui::Entity<Self>, String> {
        let windowless = crate::cef::new_page_is_drawn();
        if windowless && crate::cef::gpu_pages_paused() {
            if let Some(on_load_end) = page_load_end_handler {
                cx.defer(move |_| on_load_end());
            }
            return Ok(cx.new(|cx| Self::paused(id, background, visible, true, cx)));
        }
        let browser = Rc::new(CefBrowser::new(
            parent_ns_view,
            &url,
            &profile,
            prepaint_background_color,
            uses_system_page_appearance,
            trusted_clipboard_origin,
            popup_open_handler,
            code_window_popup_handler,
            page_metadata_handler,
            media_access_handler,
            project_workarea_bridge_event_handler,
            manage_docs_resource_scope,
            None,
            None,
            page_load_end_handler,
            mobile_user_agent,
            initial_frame,
            windowless,
        )?);
        Ok(cx.new(|cx| Self::from_browser(id, background, visible, browser, cx)))
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn try_new_extension(
        id: String,
        parent_ns_view: *mut std::ffi::c_void,
        url: String,
        profile: String,
        prepaint_background_color: u32,
        uses_system_page_appearance: bool,
        background: Hsla,
        visible: bool,
        bridge_surface: cef::ExtensionBridgeSurfaceSpec,
        bridge_event_handler: cef::ExtensionBridgeEventHandler,
        page_load_end_handler: Option<cef::PageLoadEndHandler>,
        cx: &mut gpui::App,
    ) -> Result<gpui::Entity<Self>, String> {
        Self::try_new_extension_with_mode(
            id,
            parent_ns_view,
            url,
            profile,
            prepaint_background_color,
            uses_system_page_appearance,
            background,
            visible,
            bridge_surface,
            bridge_event_handler,
            page_load_end_handler,
            crate::cef::new_page_is_drawn(),
            cx,
        )
    }

    /// Always-windowless extension surface (used by custom sidebar pages so the app's background
    /// stays visible behind them and Ghostex's menus paint above them regardless of the global
    /// `windowlessWebViews` setting).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn try_new_windowless_extension(
        id: String,
        parent_ns_view: *mut std::ffi::c_void,
        url: String,
        profile: String,
        prepaint_background_color: u32,
        background: Hsla,
        visible: bool,
        bridge_surface: cef::ExtensionBridgeSurfaceSpec,
        bridge_event_handler: cef::ExtensionBridgeEventHandler,
        page_load_end_handler: Option<cef::PageLoadEndHandler>,
        cx: &mut gpui::App,
    ) -> Result<gpui::Entity<Self>, String> {
        Self::try_new_extension_with_mode(
            id,
            parent_ns_view,
            url,
            profile,
            prepaint_background_color,
            false,
            background,
            visible,
            bridge_surface,
            bridge_event_handler,
            page_load_end_handler,
            true,
            cx,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn try_new_extension_with_mode(
        id: String,
        parent_ns_view: *mut std::ffi::c_void,
        url: String,
        profile: String,
        prepaint_background_color: u32,
        uses_system_page_appearance: bool,
        background: Hsla,
        visible: bool,
        bridge_surface: cef::ExtensionBridgeSurfaceSpec,
        bridge_event_handler: cef::ExtensionBridgeEventHandler,
        page_load_end_handler: Option<cef::PageLoadEndHandler>,
        windowless: bool,
        cx: &mut gpui::App,
    ) -> Result<gpui::Entity<Self>, String> {
        if windowless && crate::cef::gpu_pages_paused() {
            if let Some(on_load_end) = page_load_end_handler {
                cx.defer(move |_| on_load_end());
            }
            return Ok(cx.new(|cx| Self::paused(id, background, visible, true, cx)));
        }
        let browser = Rc::new(CefBrowser::new(
            parent_ns_view,
            &url,
            &profile,
            prepaint_background_color,
            uses_system_page_appearance,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            Some(bridge_surface),
            Some(bridge_event_handler),
            page_load_end_handler,
            None,
            None,
            windowless,
        )?);
        Ok(cx.new(|cx| Self::from_browser(id, background, visible, browser, cx)))
    }

    /// A windowless surface created after repeated GPU helper crashes paused windowless pages for
    /// the rest of this run: owns no CEF browser and draws the quiet restart line instead.
    pub(crate) fn paused(
        id: String,
        background: Hsla,
        visible: bool,
        windowless: bool,
        cx: &mut gpui::Context<Self>,
    ) -> Self {
        Self {
            background,
            browser: None,
            windowless,
            focus_handle: cx.focus_handle().tab_stop(false),
            id,
            visible,
            keep_awake: false,
            hidden_since: (!visible).then(std::time::Instant::now),
            workarea_theme: None,
            site_prompts: site_prompt::SitePromptQueue::new(cx),
            devtools_target_id: None,
            show_when_placed: false,
            pending_show: std::cell::Cell::new(None),
            picture: Default::default(),
            dev_tools_fraction: crate::cef::DEFAULT_DEVTOOLS_FRACTION,
            dev_tools_drag: None,
            dev_tools_row_width: Rc::new(std::cell::Cell::new(0.0)),
            video: Default::default(),
            video_bounds: Default::default(),
            frame: PageFrame::shared(),
            dev_tools_frame: PageFrame::shared(),
            dev_tools_focus: cx.focus_handle().tab_stop(false),
            page_pointer_down: std::cell::RefCell::new(None),
            _frame_wake: None,
            frame_wake_tx: None,
            evicted_while_hidden: false,
            blank_check: Default::default(),
            first_load: Default::default(),
            _gpu_pause_guard: None,
        }
    }

    /// A page paused after repeated graphics crashes has no browser, so it never drew: a custom
    /// sidebar then gives way to the normal one.
    pub(crate) fn has_drawn_windowless_frame(&self) -> bool {
        self.browser.as_ref().is_some_and(|browser| {
            browser.is_windowless() && browser.offscreen_view().frames().drew_page()
        })
    }

    pub(crate) fn from_browser(
        id: String,
        background: Hsla,
        visible: bool,
        browser: Rc<CefBrowser>,
        cx: &mut gpui::Context<Self>,
    ) -> Self {
        browser.set_visible(visible);
        let windowless = browser.is_windowless();
        // A windowless page paints on CEF's thread; each new frame (or cursor) redraws this
        // surface.
        let frame = PageFrame::shared();
        let (frame_wake, frame_wake_tx) = if windowless {
            let (wake, mut woken) = futures::channel::mpsc::unbounded::<FrameWakeSignal>();
            let wake_tx = wake.clone();
            browser.set_frame_waker(Arc::new(move || {
                let _ = wake.unbounded_send(FrameWakeSignal::Frame);
            }));
            frame.borrow_mut().set_target(Some(PageTarget::new(
                browser.cef_browser(),
                browser.offscreen_view().clone(),
            )));
            let external_bf = browser.offscreen_view().frame_rate().external_begin_frame();
            let task = cx.spawn(async move |surface, cx| {
                use futures::StreamExt as _;
                let mut evicted_at: Option<std::time::Instant> = None;
                let mut repaint_retry_deadline: Option<std::time::Instant> = None;
                loop {
                    let state = surface.read_with(cx, |surface, _| {
                        let visible = surface.visible;
                        let keep_awake = surface.keep_awake;
                        let mut has_frames = surface.has_retained_windowless_frames();
                        if !visible && !keep_awake && !has_frames {
                            // Clear any non-frame wake (such as a cursor update while hidden)
                            // before parking in `woken.next().await`, then re-check under the
                            // slot lock so a concurrently pushed frame cannot miss its wake.
                            if let Some(browser) = surface.browser.as_ref() {
                                browser.clear_offscreen_woken();
                            }
                            has_frames = surface.has_retained_windowless_frames();
                        }
                        (
                            visible,
                            keep_awake,
                            surface.hidden_for(),
                            has_frames,
                            surface.evicted_while_hidden,
                        )
                    });
                    let (is_visible, is_keep_awake, hidden_for, has_frames, evicted_while_hidden) =
                        match state {
                            Ok(state) => state,
                            Err(_) if surface.upgrade().is_none() => break,
                            Err(_) => {
                                cx.background_executor()
                                    .timer(std::time::Duration::from_millis(16))
                                    .await;
                                continue;
                            }
                        };
                    if is_visible || is_keep_awake {
                        evicted_at = None;
                        if is_visible && evicted_while_hidden {
                            if has_frames {
                                repaint_retry_deadline = None;
                                let _ = surface.update(cx, |surface, _| {
                                    surface.evicted_while_hidden = false;
                                });
                            } else if repaint_retry_deadline.is_none() {
                                repaint_retry_deadline =
                                    Some(std::time::Instant::now() + EVICTED_REPAINT_RETRY_AFTER);
                            }
                        } else {
                            repaint_retry_deadline = None;
                        }
                        let loading_probe = std::time::Duration::from_millis(32);
                        let wait_for = match (
                            external_bf,
                            is_visible,
                            repaint_retry_deadline,
                        ) {
                            (true, true, Some(deadline)) => Some(
                                crate::cef::EXTERNAL_BEGIN_FRAME_IDLE_PROBE.min(
                                    deadline.saturating_duration_since(std::time::Instant::now()),
                                ),
                            ),
                            (true, true, None) => Some(crate::cef::EXTERNAL_BEGIN_FRAME_IDLE_PROBE),
                            (true, false, _) => Some(loading_probe),
                            (false, true, Some(deadline)) => {
                                Some(deadline.saturating_duration_since(std::time::Instant::now()))
                            }
                            (false, _, _) => None,
                        };
                        let woke = if let Some(wait) = wait_for {
                            let next_wake = woken.next();
                            let timer = cx.background_executor().timer(wait);
                            futures::pin_mut!(next_wake, timer);
                            match futures::future::select(next_wake, timer).await {
                                futures::future::Either::Left((Some(_), _)) => true,
                                futures::future::Either::Left((None, _)) => break,
                                futures::future::Either::Right(((), _)) => {
                                    if surface.upgrade().is_none() {
                                        break;
                                    }
                                    if repaint_retry_deadline.is_some_and(|deadline| {
                                        std::time::Instant::now() >= deadline
                                    }) {
                                        if crate::app::element::page_frame::retry_while_app_borrowed(
                                            cx.background_executor().clone(),
                                            || {
                                                surface
                                                    .update(cx, |surface, cx| {
                                                        if surface.visible {
                                                            if surface.evicted_while_hidden
                                                                && !surface
                                                                    .has_retained_windowless_frames()
                                                                && let Some(browser) =
                                                                    surface.browser.as_ref()
                                                            {
                                                                browser.draw_again();
                                                                cx.notify();
                                                            }
                                                            surface.evicted_while_hidden = false;
                                                        }
                                                    })
                                                    .is_ok()
                                            },
                                        )
                                        .await
                                        {
                                            repaint_retry_deadline = None;
                                        } else {
                                            break;
                                        }
                                    } else if external_bf {
                                        let _ = surface.read_with(cx, |surface, _| {
                                            if (surface.visible || surface.keep_awake)
                                                && let Some(browser) = surface.browser.as_ref()
                                            {
                                                browser.idle_probe();
                                            }
                                        });
                                    }
                                    false
                                }
                            }
                        } else {
                            match woken.next().await {
                                Some(_) => true,
                                None => break,
                            }
                        };
                        if woke
                            && !crate::app::element::page_frame::retry_while_app_borrowed(
                                cx.background_executor().clone(),
                                || {
                                    surface
                                        .update(cx, |surface, cx| {
                                            if surface.visible {
                                                cx.notify();
                                            }
                                        })
                                        .is_ok()
                                },
                            )
                            .await
                        {
                            break;
                        }
                    } else {
                        repaint_retry_deadline = None;
                        if !has_frames {
                            match woken.next().await {
                                Some(FrameWakeSignal::VisibilityChanged) => {
                                    if !crate::app::element::page_frame::retry_while_app_borrowed(
                                        cx.background_executor().clone(),
                                        || {
                                            surface
                                                .update(cx, |surface, cx| {
                                                    if surface.visible {
                                                        cx.notify();
                                                    }
                                                })
                                                .is_ok()
                                        },
                                    )
                                    .await
                                    {
                                        break;
                                    }
                                }
                                Some(FrameWakeSignal::Frame) => {}
                                None => break,
                            }
                            continue;
                        }
                        let wait = if let Some(last_evict) = evicted_at {
                            HIDDEN_LATE_FRAME_EVICT_AFTER.saturating_sub(last_evict.elapsed())
                        } else {
                            HIDDEN_FRAME_EVICT_AFTER
                                .saturating_sub(hidden_for.unwrap_or_default())
                        };
                        let next_wake = woken.next();
                        let evict_timer = cx.background_executor().timer(wait);
                        futures::pin_mut!(next_wake, evict_timer);
                        match futures::future::select(next_wake, evict_timer).await {
                            futures::future::Either::Left((
                                Some(FrameWakeSignal::VisibilityChanged),
                                _,
                            )) => {
                                if !crate::app::element::page_frame::retry_while_app_borrowed(
                                    cx.background_executor().clone(),
                                    || {
                                        surface
                                            .update(cx, |surface, cx| {
                                                if surface.visible {
                                                    cx.notify();
                                                }
                                            })
                                            .is_ok()
                                    },
                                )
                                .await
                                {
                                    break;
                                }
                            }
                            futures::future::Either::Left((Some(FrameWakeSignal::Frame), _)) => {}
                            futures::future::Either::Left((None, _)) => break,
                            futures::future::Either::Right(((), _)) => {
                                let mut outcome = HiddenEvictOutcome::NotDue;
                                if !crate::app::element::page_frame::retry_while_app_borrowed(
                                    cx.background_executor().clone(),
                                    || {
                                        surface
                                            .update(cx, |surface, _| {
                                                outcome = surface.evict_hidden_windowless_frames();
                                            })
                                            .is_ok()
                                    },
                                )
                                .await
                                {
                                    break;
                                }
                                match outcome {
                                    HiddenEvictOutcome::Evicted => {
                                        evicted_at = Some(std::time::Instant::now());
                                        let _ = cx.update(
                                            crate::app::element::page_frame::sweep_retired_without_window,
                                        );
                                    }
                                    HiddenEvictOutcome::NothingToEvict => {
                                        evicted_at = Some(std::time::Instant::now());
                                    }
                                    HiddenEvictOutcome::NotDue => {}
                                }
                            }
                        }
                    }
                }
            });
            (Some(task), Some(wake_tx))
        } else {
            (None, None)
        };
        #[cfg(target_os = "linux")]
        if !windowless {
            // CDXC:FocusRouting 2026-09-19 WHY:
            // Native Chromium clicks bypass GPUI's mouse listeners; mirror their focus into the existing handle so the address bar blurs.
            // Subscribe to actual pointer presses rather than CEF focus notifications, which can recursively fire during programmatic handoffs.
            let surface = cx.entity().downgrade();
            let async_cx = cx.to_async();
            let foreground = cx.foreground_executor().clone();
            browser.on_native_pointer_focus(Rc::new(move || {
                let surface = surface.clone();
                let mut async_cx = async_cx.clone();
                foreground
                    .spawn(async move {
                        let _ = surface.update_in(&mut async_cx, |surface, window, cx| {
                            if surface.visible
                                && surface
                                    .browser
                                    .as_ref()
                                    .is_some_and(|browser| browser.owns_native_focus())
                            {
                                surface.focus_handle.focus(window, cx);
                            }
                        });
                    })
                    .detach();
            }));
        }
        {
            // Windows: a left press in the page or the page taking focus is the click in it that
            // GPUI never sees, which closes the popups drawn in this window
            // (popup_dismissal::PagePointerPress). Only Windows calls this
            // (`receive_native_page_press`, `receive_native_page_focus`).
            let surface = cx.entity().downgrade();
            let async_cx = cx.to_async();
            let foreground = cx.foreground_executor().clone();
            browser.on_native_page_focus(Rc::new(move || {
                let surface = surface.clone();
                let mut async_cx = async_cx.clone();
                foreground
                    .spawn(async move {
                        let _ = surface.update_in(&mut async_cx, |surface, window, cx| {
                            if surface.visible {
                                crate::app::window::popup_dismissal::note_page_focus(
                                    gpui::Window::window_handle(window).window_id(),
                                    cx,
                                );
                            }
                        });
                    })
                    .detach();
            }));
        }
        {
            // DevTools opening or closing beside the page (the ⋯ menu, Inspect element, or CEF
            // closing it) lays the pane out again.
            let surface = cx.entity().downgrade();
            let async_cx = cx.to_async();
            let foreground = cx.foreground_executor().clone();
            browser.on_dev_tools_change(Rc::new(move || {
                let surface = surface.clone();
                let mut async_cx = async_cx.clone();
                foreground
                    .spawn(async move {
                        let _ = surface.update(&mut async_cx, |surface, cx| {
                            if !surface
                                .browser
                                .as_ref()
                                .is_some_and(|browser| browser.dev_tools_docked())
                            {
                                surface.dev_tools_drag = None;
                            }
                            cx.notify();
                        });
                    })
                    .detach();
            }));
        }
        let browser_id = browser.identifier();
        site_prompt::register_site_prompt_surface(browser_id, cx.weak_entity());
        if windowless {
            let weak = cx.weak_entity();
            LIVE_WINDOWLESS_SURFACES.with(|list| {
                let mut list = list.borrow_mut();
                list.retain(|entry| entry.upgrade().is_some());
                list.push(weak);
            });
        }
        let entity_id = cx.entity_id();
        cx.on_release(move |_, _| {
            site_prompt::unregister_site_prompt_surface(browser_id, entity_id);
            if windowless {
                LIVE_WINDOWLESS_SURFACES.with(|list| {
                    list.borrow_mut()
                        .retain(|entry| entry.entity_id() != entity_id);
                });
            }
        })
        .detach();
        Self {
            background,
            browser: Some(browser),
            windowless,
            focus_handle: cx.focus_handle().tab_stop(false),
            id,
            visible,
            keep_awake: false,
            hidden_since: (!visible).then(std::time::Instant::now),
            workarea_theme: None,
            site_prompts: site_prompt::SitePromptQueue::new(cx),
            devtools_target_id: None,
            show_when_placed: false,
            pending_show: std::cell::Cell::new(None),
            picture: Default::default(),
            dev_tools_fraction: crate::cef::DEFAULT_DEVTOOLS_FRACTION,
            dev_tools_drag: None,
            dev_tools_row_width: Rc::new(std::cell::Cell::new(0.0)),
            video: Default::default(),
            video_bounds: Default::default(),
            frame,
            dev_tools_frame: PageFrame::shared(),
            dev_tools_focus: cx.focus_handle().tab_stop(false),
            page_pointer_down: std::cell::RefCell::new(None),
            _frame_wake: frame_wake,
            frame_wake_tx,
            evicted_while_hidden: false,
            blank_check: Default::default(),
            first_load: Default::default(),
            _gpu_pause_guard: None,
        }
    }

    /// Closes this windowless surface's live CEF browser after repeated GPU helper crashes so
    /// Chromium stops respawning the crashing helper while keeping its pane metadata intact.
    fn pause_windowless(&mut self, cx: &mut gpui::Context<Self>) {
        if !self.windowless {
            return;
        }
        self.stop_page_video();
        self.video_bounds.set(None);
        self.dev_tools_drag = None;
        self.frame.borrow_mut().set_target(None);
        self.dev_tools_frame.borrow_mut().set_target(None);
        self._frame_wake = None;
        self.frame_wake_tx = None;
        self._gpu_pause_guard = None;
        drop(self.browser.take());
        cx.notify();
    }

    /// Whether this surface is windowless (remains true after pausing for GPU loss).
    pub(crate) fn is_windowless(&self) -> bool {
        self.windowless
    }

    /// The id the DevTools endpoint lists this page under; `None` until the page has answered.
    pub(crate) fn devtools_target_id(&self) -> Option<&str> {
        self.devtools_target_id.as_deref()
    }

    /// Asks the page for its DevTools target id (`cef/shell/page_target_id.rs`) and keeps the
    /// answer. A page keeps its id for its whole life, so it is asked once.
    pub(crate) fn learn_devtools_target_id(surface: &Entity<Self>, cx: &mut gpui::App) {
        let Some(request) = surface
            .read(cx)
            .browser
            .as_ref()
            .and_then(|browser| browser.request_devtools_target_id())
        else {
            return;
        };
        let surface = surface.downgrade();
        cx.spawn(async move |cx| {
            let Ok(Some(target_id)) = request.target_id.await else {
                return;
            };
            let _ = surface.update(cx, |surface, _| {
                surface.devtools_target_id = Some(target_id);
            });
        })
        .detach();
    }

    pub(crate) fn load_url(&mut self, url: &str) {
        self.stop_page_video();
        self.picture.borrow_mut().invalidate();
        if let Some(browser) = self.browser.as_ref() {
            browser.load_url(url);
        }
    }

    pub(crate) fn refresh_workarea_theme(&mut self, light: bool) {
        let chrome = crate::app::consts::GPUI_TITLEBAR_BACKGROUND_RGB
            .load(std::sync::atomic::Ordering::Relaxed) as u32;
        let content = crate::app::helpers::work_area_background_for_variant(
            crate::shared_settings::shared_sidebar_settings_snapshot().object(),
            light,
        );
        let glass = crate::app::helpers::window_glass_active();
        let look = Some((light, chrome, content, glass, ghostex_i18n::clock::hour24()));
        if self.workarea_theme != look
            && self.execute_app_owned_script(&workarea_theme_script(light, chrome, content, glass))
        {
            self.workarea_theme = look;
            self.background = gpui::rgb(content).into();
        }
    }

    pub(crate) fn set_background(&mut self, background: Hsla, cx: &mut gpui::Context<Self>) {
        if self.background != background {
            self.background = background;
            cx.notify();
        }
    }

    /// Runs `handler` on every real press in the page: a windowed page's presses GPUI never sees
    /// (macOS only), or every press in a windowless page.
    pub(crate) fn on_page_pointer_down(&self, handler: Rc<dyn Fn()>) {
        if self.windowless {
            *self.page_pointer_down.borrow_mut() = Some(handler);
        } else if let Some(browser) = self.browser.as_ref() {
            browser.on_native_page_pointer_down(handler);
        }
    }

    /// The top-left corner of the page's view in the window, once a paint has placed it.
    pub(crate) fn view_origin(&self) -> Option<Point<Pixels>> {
        self.browser
            .as_ref()
            .and_then(|browser| browser.view_origin())
    }

    pub(crate) fn can_go_back(&self) -> bool {
        self.browser
            .as_ref()
            .is_some_and(|browser| browser.can_go_back())
    }

    pub(crate) fn go_back(&mut self) {
        if let Some(browser) = self.browser.as_ref() {
            browser.go_back();
        }
    }

    pub(crate) fn can_go_forward(&self) -> bool {
        self.browser
            .as_ref()
            .is_some_and(|browser| browser.can_go_forward())
    }

    pub(crate) fn go_forward(&mut self) {
        if let Some(browser) = self.browser.as_ref() {
            browser.go_forward();
        }
    }

    pub(crate) fn set_waiting(&mut self, waiting: bool) {
        if let Some(browser) = self.browser.as_ref() {
            browser.set_waiting(waiting);
        }
    }

    pub(crate) fn set_muted(&mut self, muted: bool) {
        if let Some(browser) = self.browser.as_ref() {
            browser.set_muted(muted);
        }
    }

    pub(crate) fn reload(&mut self) {
        if let Some(browser) = self.browser.as_ref() {
            browser.reload();
        }
    }

    pub(crate) fn stop_load(&mut self) {
        if let Some(browser) = self.browser.as_ref() {
            browser.stop_load();
        }
    }

    pub(crate) fn find_text(&mut self, search_text: &str, forward: bool, find_next: bool) {
        if let Some(browser) = self.browser.as_ref() {
            browser.find_text(search_text, forward, find_next);
        }
    }

    pub(crate) fn stop_finding(&mut self, clear_selection: bool) {
        if let Some(browser) = self.browser.as_ref() {
            browser.stop_finding(clear_selection);
        }
    }

    /// The address of what the page shows now.
    pub(crate) fn page_url(&self) -> String {
        self.browser
            .as_ref()
            .map_or_else(String::new, |browser| browser.page_url())
    }

    /// Ctrl+F in the page and its find counts, for a page made without a page metadata handler.
    pub(crate) fn set_find_callbacks(&self, callbacks: Option<cef::BrowserFindCallbacks>) {
        if let Some(browser) = self.browser.as_ref() {
            browser.set_find_callbacks(callbacks);
        }
    }

    pub(crate) fn is_zoomed(&self) -> bool {
        self.zoom_level().abs() > BROWSER_ZOOM_EPSILON
    }

    pub(crate) fn zoom_level(&self) -> f64 {
        self.browser
            .as_ref()
            .map_or(0.0, |browser| browser.zoom_level())
    }

    pub(crate) fn zoom_in(&mut self) {
        if let Some(browser) = self.browser.as_ref() {
            browser.zoom_in();
        }
    }

    pub(crate) fn zoom_out(&mut self) {
        if let Some(browser) = self.browser.as_ref() {
            browser.zoom_out();
        }
    }

    pub(crate) fn set_zoom_level(&mut self, level: f64) {
        if let Some(browser) = self.browser.as_ref() {
            browser.set_zoom_level(level);
        }
    }

    pub(crate) fn reset_zoom(&mut self) {
        if let Some(browser) = self.browser.as_ref() {
            browser.reset_zoom();
        }
    }

    pub(crate) fn toggle_dev_tools(&mut self) {
        if let Some(browser) = self.browser.as_ref() {
            browser.toggle_dev_tools();
        }
    }

    /// Follows a drag of the divider between the page and DevTools.
    fn drag_dev_tools_divider(&mut self, x: f32, pressed: bool, cx: &mut gpui::Context<Self>) {
        let Some((start_x, start_fraction)) = self.dev_tools_drag else {
            return;
        };
        if !pressed {
            self.dev_tools_drag = None;
            cx.notify();
            return;
        }
        let row = self.dev_tools_row_width.get();
        if row <= 0.0 {
            return;
        }
        // DevTools is on the right: moving left widens it.
        let width = dev_tools_width(start_fraction * row + (start_x - x), row);
        self.dev_tools_fraction = width / row;
        cx.notify();
    }

    /// Windowless DevTools beside a windowless page: its own page frame, focus and keys.
    fn render_windowless_dev_tools(
        &self,
        browser: Rc<CefBrowser>,
        view: Entity<Self>,
        width: gpui::Length,
    ) -> AnyElement {
        let frame = self.dev_tools_frame.clone();
        frame.borrow_mut().set_target(
            browser
                .dev_tools_page()
                .map(|(page, offscreen)| PageTarget::new(page, offscreen)),
        );
        let weak_browser = Rc::downgrade(&browser);
        let focus_handle = self.dev_tools_focus.clone();
        let up = frame.clone();
        div()
            .id(SharedString::from(format!("{}-devtools", self.id)))
            .key_context(CEF_KEY_CONTEXT)
            .track_focus(&focus_handle)
            .on_key_up(move |event: &KeyUpEvent, _, _| page_key_up(&up, event))
            .flex_none()
            .h_full()
            .w(width)
            .bg(self.background)
            .child(
                canvas(
                    move |bounds, window, cx| {
                        if view.read(cx).visible
                            && let Some(browser) = weak_browser.upgrade()
                        {
                            browser.place_dev_tools(bounds, window.scale_factor());
                        }
                        window.insert_hitbox(bounds, gpui::HitboxBehavior::Normal)
                    },
                    move |bounds, hitbox, window, cx| {
                        let corners =
                            super::work_area_frame::work_area_frame_corner_radii(bounds, window)
                                .unwrap_or_default();
                        paint_page_frame(
                            &frame,
                            bounds,
                            &hitbox,
                            corners,
                            &focus_handle,
                            PageFrameHooks::default(),
                            window,
                            cx,
                        );
                    },
                )
                .size_full(),
            )
            .into_any_element()
    }

    /// The page with DevTools beside it, a divider between them that drags to resize.
    fn render_docked_dev_tools(
        &self,
        browser: Rc<CefBrowser>,
        page: gpui::Stateful<gpui::Div>,
        under_site_prompt: bool,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let row_width = self.dev_tools_row_width.clone();
        let dragging = self.dev_tools_drag.is_some();
        let row = row_width.get();
        let width: gpui::Length = if row > 0.0 {
            px(dev_tools_width(self.dev_tools_fraction * row, row)).into()
        } else {
            gpui::relative(self.dev_tools_fraction).into()
        };
        let view = cx.entity();
        let divider_line = if dragging {
            sidebar_divider_hover_line_color()
        } else {
            sidebar_divider_line_color()
        };
        let divider = div()
            .id(SharedString::from(format!("{}-devtools-divider", self.id)))
            .flex()
            .flex_none()
            .justify_center()
            .w(px(DEVTOOLS_DIVIDER_WIDTH))
            .h_full()
            .bg(self.background)
            .cursor(CursorStyle::ResizeLeftRight)
            .group("cef-devtools-divider")
            .child(
                div()
                    .w(px(1.0))
                    .h_full()
                    .bg(divider_line)
                    .group_hover("cef-devtools-divider", |style| {
                        style.bg(sidebar_divider_hover_line_color())
                    }),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.dev_tools_drag =
                        Some((event.position.x.as_f32(), this.dev_tools_fraction));
                    cx.notify();
                }),
            );
        let dev_tools = if browser.is_windowless() {
            self.render_windowless_dev_tools(browser, view.clone(), width)
        } else {
            let view = view.clone();
            let focus_handle = self.focus_handle.clone();
            let surface_id = self.id.clone();
            div()
                .flex_none()
                .h_full()
                .w(width)
                .bg(self.background)
                .child(
                    canvas(
                        move |bounds, window, cx| {
                            if view.read(cx).visible {
                                place_dev_tools_view(&browser, &surface_id, bounds, window);
                            }
                            window.occlude_native_region(bounds);
                            bounds
                        },
                        move |_, bounds, window, _| {
                            // A press GPUI sees in DevTools takes the keyboard off GPUI's own fields,
                            // as one on the page does (`CefElement::paint`).
                            let focus_handle = focus_handle.clone();
                            window.on_mouse_event(
                                move |event: &MouseDownEvent, phase, window, cx| {
                                    if phase.bubble()
                                        && event.button == MouseButton::Left
                                        && bounds.contains(&event.position)
                                    {
                                        focus_handle.focus(window, cx);
                                    }
                                },
                            );
                        },
                    )
                    .size_full(),
                )
                .into_any_element()
        };
        div()
            .relative()
            .flex()
            .flex_row()
            .when(!under_site_prompt, |row| row.size_full())
            .when(under_site_prompt, |row| row.w_full().flex_1().min_h_0())
            .child(
                canvas(
                    move |bounds, _, _| row_width.set(bounds.size.width.as_f32()),
                    move |_, _, window, _| {
                        if !dragging {
                            return;
                        }
                        // The drag follows the pointer anywhere in the window, over the page and
                        // DevTools too, until the button comes up.
                        let view_move = view.clone();
                        window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                            if phase.bubble() {
                                view_move.update(cx, |surface, cx| {
                                    surface.drag_dev_tools_divider(
                                        event.position.x.as_f32(),
                                        event.pressed_button == Some(MouseButton::Left),
                                        cx,
                                    );
                                });
                            }
                        });
                        let view_up = view.clone();
                        window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                            if phase.bubble() && event.button == MouseButton::Left {
                                view_up.update(cx, |surface, cx| {
                                    surface.drag_dev_tools_divider(0.0, false, cx);
                                });
                            }
                        });
                    },
                )
                .absolute()
                .size_full(),
            )
            .child(page)
            .child(divider)
            .child(dev_tools)
            .into_any_element()
    }

    pub(crate) fn set_mobile_user_agent(&mut self, agent: Option<cef::BrowserMobileUserAgent>) {
        if let Some(browser) = self.browser.as_ref() {
            browser.set_mobile_user_agent(agent);
        }
    }

    /// A screenshot of the top of the page (`cef/shell/page_screenshot.rs`).
    pub(crate) fn capture_page_top(
        &self,
        width: f64,
        height: f64,
        scale: f64,
    ) -> Option<cef::PageScreenshot> {
        self.browser
            .as_ref()
            .and_then(|browser| browser.capture_page_top(width, height, scale))
    }

    /// Answers once the page has loaded with its web fonts and pictures, or after `timeout_ms`,
    /// saying whether it is at its top (`cef/shell/page_screenshot.rs`).
    pub(crate) fn wait_for_page_settled(&self, timeout_ms: u64) -> Option<cef::PageSettled> {
        self.browser
            .as_ref()
            .and_then(|browser| browser.wait_for_page_settled(timeout_ms))
    }

    /// Evaluates an async JS expression in the page and returns its string result
    /// (`cef/shell/page_screenshot.rs`).
    pub(crate) fn evaluate_page_script(&self, script: &str) -> Option<cef::PageSettled> {
        self.browser
            .as_ref()
            .and_then(|browser| browser.evaluate_page_script(script))
    }

    /// Overrides the viewport default background to transparent (or clears the override) for
    /// transparent PNG capture (`cef/shell/page_screenshot.rs`).
    pub(crate) fn set_default_background_transparent(
        &self,
        transparent: bool,
    ) -> Option<cef::PageSettled> {
        self.browser
            .as_ref()
            .and_then(|browser| browser.set_default_background_transparent(transparent))
    }

    pub(crate) fn browser(&self) -> Option<&Rc<CefBrowser>> {
        self.browser.as_ref()
    }

    pub(crate) fn frame(&self) -> &SharedPageFrame {
        &self.frame
    }

    pub(crate) fn browser_identifier(&self) -> i32 {
        self.browser
            .as_ref()
            .map_or(0, |browser| browser.identifier())
    }

    pub(crate) fn focus(&mut self) {
        if let Some(browser) = self.browser.as_ref() {
            browser.focus();
        }
    }

    /// Whether the page has the keyboard, for a caller that borrows it and gives it back.
    pub(crate) fn has_keyboard(&self) -> bool {
        self.browser
            .as_ref()
            .is_some_and(|browser| browser.owns_native_focus())
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn owns_native_focus(&self) -> bool {
        self.browser
            .as_ref()
            .is_some_and(|browser| browser.owns_native_focus())
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn native_view_contains_responder(&self, responder: *mut std::ffi::c_void) -> bool {
        self.browser
            .as_ref()
            .and_then(|browser| browser.native_view())
            .is_some_and(|native_view| cef::native_view_contains_responder(native_view, responder))
    }

    pub(crate) fn inject_feedback_tool_script(&mut self, script: &str) -> bool {
        /*
        CDXC:Browser 2026-06-23-11:04:
        Toolbar feedback injection goes through the tab-owned CEF surface so Browser wake/focus, GitHub disablement, and loaded-surface ownership stay in GPUI's normal Browser path. CEF main-frame execution is fire-and-forget; a false result means only that no main frame was available or the page never loaded, not that page-side feedback completed.
        */
        self.browser.as_ref().is_some_and(|browser| {
            !browser.page_load_failed() && browser.execute_java_script_in_main_frame(script)
        })
    }

    pub(crate) fn execute_app_owned_script(&mut self, script: &str) -> bool {
        /*
        CDXC:CefRuntime 2026-06-24-11:03:
        Project-workarea response dispatch uses the same app-owned CEF main-frame execution boundary as Browser tooling. Callers pass only generated event-dispatch scripts built from serialized app responses; the CEF wrapper does not log script bodies, page URLs, file contents, board payloads, cookies, tokens, or paths.

        CDXC:AppModal 2026-06-24-11:09:
        The GPUI app-modal window also uses this app-owned script boundary to dispatch serialized modal-host CustomEvents into the bundled React modal host. Keep callers responsible for generated first-party event scripts only, with no arbitrary page injection, raw bridge payload logging, WebKit fallback, or placeholder modal UI.

        CDXC:RemoteMachines 2026-06-24-16:48:
        GPUI remote-machine status, sanitized request responses, and presentation refreshes use the same first-party script boundary to dispatch sidebar-only CustomEvents. Callers must serialize only app-owned event payloads and never inject tokens, SSH details, command text, URLs, paths, daemon bodies, or renderer-provided scripts.
        */
        self.browser
            .as_ref()
            .is_some_and(|browser| browser.execute_java_script_in_main_frame(script))
    }

    pub(crate) fn dispatch_extension_bridge_message(
        &mut self,
        message: &serde_json::Value,
    ) -> bool {
        /*
        CDXC:Extensions 2026-08-28:
        Outbound bridge dispatch injects the app-owned context payload as script
        source in the page's own world, and a remote `server.url` page could
        define `__ghostexExtensionBridgeReceive` itself to read it. Surfaces
        without an installed bridge get nothing.
        */
        let Some(browser) = self.browser.as_ref() else {
            return false;
        };
        if !browser.extension_bridge_installed() || !browser.extension_bridge_main_frame_matches() {
            return false;
        }
        let Ok(payload) = serde_json::to_string(message) else {
            return false;
        };
        let Ok(serialized_payload) = serde_json::to_string(&payload) else {
            return false;
        };
        browser.execute_java_script_in_main_frame(&format!(
            "window.__ghostexExtensionBridgeReceive?.({serialized_payload});"
        ))
    }

    /// Gives the page a frame before its window first paints; painting places it from then on.
    pub(crate) fn set_initial_bounds(&self, bounds: Bounds<Pixels>, scale_factor: f32) {
        if let Some(browser) = self.browser.as_ref() {
            browser.set_bounds(bounds, scale_factor);
        }
    }

    /// Gives a page that is made hidden a frame to lay out and render in; nothing once it is on
    /// screen, where painting places it.
    pub(crate) fn set_background_bounds(&self, bounds: Bounds<Pixels>, scale_factor: f32) {
        if !self.visible
            && let Some(browser) = self.browser.as_ref()
        {
            browser.set_bounds(bounds, scale_factor);
        }
    }

    /// See `PageFrame::follow_width`.
    pub(crate) fn follow_width(&self, widths: Option<(f32, f32)>) {
        self.frame.borrow_mut().follow_width(widths);
    }

    /// See `PageFrame::keep_in_middle`; a windowed page is its own view and places itself.
    pub(crate) fn keep_page_in_middle(&self) {
        self.frame.borrow_mut().keep_in_middle();
    }

    /// From now on the page's view goes on screen only from a paint that placed it at its frame,
    /// never straight from `set_visible`. For a surface made hidden (`visible: false`).
    ///
    /// CDXC:SessionChat 2026-11-11 WHY:
    /// User: "after i open a inline html (ghsotex page) i see it show as collpased to the top left for a split second then return to normal size (just the html part of the page)". A Ghostex page's view was on screen before it had its real frame and scale: the floating window's page was made visible at 1x1, and the Files view's page was shown by `set_visible` before any paint had placed it. Chromium draws a frame made for an older size in the view's top-left corner until a frame at the new size arrives, which is that flash. A held surface stays hidden (Chromium keeps loading it and takes every resize) until a paint has placed it; when that paint moved it, the next paint shows it, so Chromium has taken the resize first. A page that keeps moving shows on that next paint anyway, so the open is as fast as before. Showing the view does not wait for the page to paint; a surface that must not show the browser's background before then also asks for `hold_until_first_paint`. Ordinary surfaces still show straight from `set_visible`.
    /// SEE-ALSO: apps/desktop/src/cef/shell/browser.rs (`initial_frame`: a page made at its real frame), apps/desktop/src/app/window/visual_page_modal.rs, apps/desktop/src/app/native_docs/published_page.rs.
    pub(crate) fn show_when_placed(&mut self) {
        self.show_when_placed = true;
    }

    /// Keeps the page's view see-through, while Chromium draws it, until the page has painted its
    /// first frame (CDXC:CefRuntime 2026-12-03 in cef/shell/page_first_paint.rs), so what GPUI
    /// paints under the view shows until then instead of the browser's default background. Give
    /// such a surface a transparent `background`, or that is what shows. Call it right after the
    /// surface is made.
    pub(crate) fn hold_until_first_paint(surface: &Entity<Self>, cx: &mut gpui::App) {
        let weak = surface.downgrade();
        let async_cx = cx.to_async();
        let foreground = cx.foreground_executor().clone();
        // Called from inside CEF's message pump: the hold ends on the next turn.
        let painted: cef::PageFirstPaintHandler = Rc::new(move || {
            let weak = weak.clone();
            let mut async_cx = async_cx.clone();
            foreground
                .spawn(async move {
                    let _ = weak.update(&mut async_cx, |surface, _| {
                        if let Some(browser) = surface.browser.as_ref() {
                            browser.end_first_paint_hold();
                        }
                    });
                })
                .detach();
        });
        if let Some(browser) = surface.read(cx).browser.as_ref() {
            browser.hold_until_first_paint(painted);
        }
    }

    pub(crate) fn set_visible(&mut self, visible: bool) {
        self.set_visible_with_keep_awake(visible, false);
    }

    pub(crate) fn set_visible_with_keep_awake(&mut self, visible: bool, keep_awake: bool) {
        if visible
            && !self.visible
            && crate::app::panel_motion::view_panel_would_slide_open()
            && let Some(browser) = self.browser.as_ref()
        {
            browser.set_motion_hidden(true, std::time::Duration::ZERO);
        }
        if !visible {
            self.stop_page_video();
            self.video_bounds.set(None);
            self.picture.borrow_mut().page_hidden();
        }
        if visible || keep_awake {
            self.hidden_since = None;
        } else if self.visible || self.hidden_since.is_none() {
            self.hidden_since = Some(std::time::Instant::now());
        }
        let was_visible = self.visible;
        let was_keep_awake = self.keep_awake;
        self.visible = visible;
        self.keep_awake = keep_awake;
        if (visible != was_visible || keep_awake != was_keep_awake)
            && let Some(tx) = &self.frame_wake_tx
        {
            let _ = tx.unbounded_send(FrameWakeSignal::VisibilityChanged);
        }
        let Some(browser) = self.browser.as_ref() else {
            self.pending_show.set(None);
            return;
        };
        if visible && self.show_when_placed && !browser.is_windowless() && !browser.is_shown() {
            if self.pending_show.get().is_none() {
                self.pending_show.set(Some(false));
            }
            return;
        }
        self.pending_show.set(None);
        browser.set_visible_with_keep_awake(visible, keep_awake);
    }

    /// Whether the page is meant to be on screen (`set_visible`).
    pub(crate) fn is_visible(&self) -> bool {
        self.visible
    }

    /// How long the page has been off screen, `None` while it is shown.
    pub(crate) fn hidden_for(&self) -> Option<std::time::Duration> {
        self.hidden_since.map(|since| since.elapsed())
    }

    /// Whether this windowless surface currently holds any CPU/GPU frame or picture buffer.
    fn has_retained_windowless_frames(&self) -> bool {
        self.frame.borrow().has_picture()
            || self.dev_tools_frame.borrow().has_picture()
            || self
                .browser
                .as_ref()
                .is_some_and(|browser| browser.has_retained_offscreen_frames())
    }

    /// As it was last drawn there was nothing of the page to see: it runs, but has not drawn yet, or
    /// what it drew was let go while it was hidden.
    #[cfg(not(target_os = "macos"))]
    pub(crate) fn lacks_its_picture(&self) -> bool {
        self.browser.as_ref().is_some_and(|browser| {
            let drew = browser.offscreen_view().frames().drew_page();
            browser.is_windowless() && !(drew && self.frame.borrow().has_picture())
        })
    }

    /// Releases retained CPU/GPU frame buffers when this windowless surface has remained hidden
    /// for at least `HIDDEN_FRAME_EVICT_AFTER`.
    fn evict_hidden_windowless_frames(&mut self) -> HiddenEvictOutcome {
        let Some(browser) = self.browser.as_ref() else {
            return HiddenEvictOutcome::NotDue;
        };
        if !browser.is_windowless()
            || self.visible
            || self
                .hidden_for()
                .is_none_or(|hidden| hidden < HIDDEN_FRAME_EVICT_AFTER)
        {
            return HiddenEvictOutcome::NotDue;
        }
        if browser.is_shown() {
            browser.set_visible(false);
        }
        let mut evicted = self.frame.borrow_mut().evict_picture();
        evicted |= self.dev_tools_frame.borrow_mut().evict_picture();
        evicted |= browser.evict_offscreen_frames();
        if evicted {
            self.evicted_while_hidden = true;
            HiddenEvictOutcome::Evicted
        } else {
            HiddenEvictOutcome::NothingToEvict
        }
    }

    /// The address it shows now, as the browser has it (never what the page says of itself).
    pub(crate) fn address(&self) -> Option<String> {
        self.browser.as_ref()?.main_frame_address()
    }

    pub(crate) fn typed_in_frame(&self) -> bool {
        self.browser
            .as_ref()
            .is_some_and(|browser| browser.typed_in_frame())
    }

    pub(crate) fn page_keep_awake(&self) -> crate::cef::PageKeepAwake {
        self.browser
            .as_ref()
            .map_or(crate::cef::PageKeepAwake::Release, |browser| {
                browser.page_keep_awake()
            })
    }

    pub(crate) fn ask_page_keep_awake(&self) {
        if let Some(browser) = self.browser.as_ref() {
            browser.ask_page_keep_awake();
        }
    }

    /// Puts `script` into every document of this page, the current one included; nothing comes
    /// back from it (cef/shell/page_bridge.rs).
    pub(crate) fn add_page_script(&self, script: &str) -> bool {
        self.browser
            .as_ref()
            .is_some_and(|browser| browser.add_page_script(script))
    }

    /// Puts `script` into every document of this page and hears what it posts with
    /// `window.__ghostexPageBridge(json)` (cef/shell/page_bridge.rs), for as long as the bridge is
    /// kept and the page lives. `None` when the page has no browser yet.
    pub(crate) fn install_page_bridge(
        surface: &Entity<Self>,
        script: &str,
        cx: &mut gpui::App,
    ) -> Option<PageBridge> {
        let reader = uuid::Uuid::new_v4();
        let installed = surface
            .read(cx)
            .browser
            .as_ref()
            .is_some_and(|browser| browser.install_page_bridge_script(script, reader));
        support_logs::append_for_scenario(
            support_logs::GpuiSupportLog::SidebarRefresh,
            "native.sidebar.refresh",
            "gpui.pageBridge.install",
            serde_json::json!({ "installed": installed }),
        );
        if !installed {
            return None;
        }
        let (sender, messages) = futures::channel::mpsc::unbounded();
        let surface = surface.downgrade();
        let driver = cx.spawn(async move |cx| {
            let mut retry_delay = PAGE_BRIDGE_RETRY_INITIAL;
            loop {
                let Ok(Some(answer)) = surface.update(cx, |surface, _| {
                    surface
                        .browser
                        .as_ref()
                        .and_then(|browser| browser.wait_for_page_messages(reader))
                }) else {
                    return;
                };
                let answer = answer.await;
                support_logs::append_for_scenario(
                    support_logs::GpuiSupportLog::SidebarRefresh,
                    "native.sidebar.refresh",
                    "gpui.pageBridge.answer",
                    serde_json::json!({
                        "answer": match &answer {
                            Ok(Some(text)) => format!("{} bytes", text.len()),
                            Ok(None) => "failed".to_string(),
                            Err(_) => "pageGone".to_string(),
                        }
                    }),
                );
                match answer {
                    Ok(Some(text)) => {
                        retry_delay = PAGE_BRIDGE_RETRY_INITIAL;
                        let batch: Vec<String> = serde_json::from_str(&text).unwrap_or_default();
                        for message in batch {
                            if sender.unbounded_send(message).is_err() {
                                return;
                            }
                        }
                    }
                    // The page navigated and its context went with the question; ask its next one.
                    Ok(None) => {
                        cx.background_executor().timer(retry_delay).await;
                        retry_delay = (retry_delay * 2).min(PAGE_BRIDGE_RETRY_MAX);
                    }
                    // The page is gone.
                    Err(_) => return,
                }
            }
        });
        Some(PageBridge {
            messages,
            _driver: driver,
        })
    }

    /// The claude.ai page reader (cef/shell/claude_cloud_page.rs).
    pub(crate) fn ask_claude_cloud_page(&self) {
        if let Some(browser) = self.browser.as_ref() {
            browser.ask_claude_cloud_page();
        }
    }

    pub(crate) fn take_claude_cloud_page_answer(&self) -> Option<String> {
        self.browser
            .as_ref()
            .and_then(|browser| browser.take_claude_cloud_page_answer())
    }

    pub(crate) fn reparent_native_view(
        &self,
        parent: *mut std::ffi::c_void,
        from: *mut std::ffi::c_void,
    ) {
        if let Some(browser) = self.browser.as_ref() {
            browser.reparent_native_view(parent, from);
        }
    }

    pub(crate) fn order_front(&mut self) {
        if let Some(browser) = self.browser.as_ref() {
            browser.order_front();
        }
    }

    /// Changes when the page's compositor hands its view a new surface (macOS); 0 elsewhere.
    pub(crate) fn content_identity(&self) -> u64 {
        self.browser
            .as_ref()
            .map_or(0, |browser| browser.content_identity())
    }
}

impl Render for CefSurface {
    fn render(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let Some(browser) = self.browser.clone() else {
            return crate::app::windowless_switch_back::render_paused_web_page(
                SharedString::from(format!("{}-paused", self.id)),
                SharedString::from(format!("{}-paused-restart", self.id)),
            );
        };
        // A page drawn in another window than the one holding it moves there live (the side
        // panel's own window, app/side_panel_window/).
        if let Ok(parent) = cef_parent_native_view(window) {
            self.reparent_native_view(parent, std::ptr::null_mut());
        }
        let view = cx.entity().clone();
        let focus_handle = self.focus_handle.clone();
        let id = self.id.clone();
        let site_prompt_row = self.render_site_prompt_row(window, cx);
        let dev_tools_docked = browser.dev_tools_docked();
        let windowless = browser.is_windowless();
        let pinch_zoom = browser.pinch_zoom();
        let up = self.frame.clone();

        let page = div()
            .id(id)
            .key_context(CEF_KEY_CONTEXT)
            .track_focus(&focus_handle)
            // A windowless page's key downs reach it before Ghostex's shortcuts
            // (app/element/page_keys.rs); its key ups go from here.
            .when(windowless, |page| {
                page.on_key_up(move |event: &KeyUpEvent, _, _| page_key_up(&up, event))
            })
            // Beside DevTools the page takes what DevTools and the divider leave.
            .when(dev_tools_docked, |page| page.h_full().flex_1().min_w_0())
            .when(!dev_tools_docked && site_prompt_row.is_none(), |page| {
                page.size_full()
            })
            .when(!dev_tools_docked && site_prompt_row.is_some(), |page| {
                page.w_full().flex_1().min_h_0()
            })
            .bg(if self.id == "gpui-sidebar" {
                titlebar_background()
            } else if self.id.starts_with("ghostex-gpui-session-chat-renderer-") {
                gpui_session_chat_background_color()
            } else {
                self.background
            })
            .when(!windowless, |page| {
                page.child({
                    let view = view.clone();
                    canvas(
                        move |bounds, window, cx| {
                            view.update(cx, |surface, _| {
                                if let Some(browser) = surface.browser.as_ref() {
                                    if surface.visible {
                                        place_browser_view(browser, bounds, window);
                                    } else {
                                        browser.set_visible(false);
                                    }
                                }
                            })
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .size_full()
                })
            })
            .child(CefElement::new(
                browser.clone(),
                view,
                focus_handle,
                self.frame.clone(),
                self.id.clone(),
                window,
                cx,
            ));
        let page = if windowless {
            let page = page_file_drops(page, &self.frame);
            if pinch_zoom {
                page_pinch(page, &self.frame)
            } else {
                page
            }
        } else {
            page
        };
        let page = if dev_tools_docked {
            self.render_docked_dev_tools(browser, page, site_prompt_row.is_some(), cx)
        } else {
            page.into_any_element()
        };
        // A page's question sits above the page, which shrinks to make room (`site_prompt`).
        match site_prompt_row {
            Some(row) => div()
                .size_full()
                .flex()
                .flex_col()
                .child(row)
                .child(page)
                .into_any_element(),
            None => page,
        }
    }
}

/// Gives the page's native view its frame. A slide that only pushes the page (app/panel_motion.rs)
/// resizes it live, the way a divider drag does. While the view panel itself slides, a page whose
/// frame would change, or which would poke outside the clip GPUI draws it in, keeps its last frame
/// and goes transparent until the slide settles, because GPUI cannot clip an AppKit child view.
fn place_browser_view(browser: &CefBrowser, bounds: Bounds<Pixels>, window: &Window) {
    let scale_factor = window.scale_factor();
    let hold = crate::app::panel_motion::view_panel_sliding() && {
        let mask = window.content_mask().bounds;
        let tolerance = px(0.5);
        let clipped = bounds.origin.x < mask.origin.x - tolerance
            || bounds.origin.y < mask.origin.y - tolerance
            || bounds.right() > mask.right() + tolerance
            || bounds.bottom() > mask.bottom() + tolerance;
        clipped || browser.bounds_differ(bounds, scale_factor)
    };
    browser.set_motion_hidden(
        hold,
        crate::app::panel_motion::panel_content_fade_duration(),
    );
    if !hold {
        browser.set_bounds(bounds, scale_factor);
    }
}

/// Gives DevTools beside the page its frame, held through a panel slide as the page is
/// (`place_browser_view`), and clips it to the work area card's corners where it meets them.
fn place_dev_tools_view(
    browser: &CefBrowser,
    surface_id: &str,
    bounds: Bounds<Pixels>,
    window: &Window,
) {
    let scale_factor = window.scale_factor();
    let hold = crate::app::panel_motion::view_panel_sliding() && {
        let mask = window.content_mask().bounds;
        let tolerance = px(0.5);
        let clipped = bounds.origin.x < mask.origin.x - tolerance
            || bounds.origin.y < mask.origin.y - tolerance
            || bounds.right() > mask.right() + tolerance
            || bounds.bottom() > mask.bottom() + tolerance;
        clipped || browser.dev_tools_bounds_differ(bounds, scale_factor)
    };
    browser.set_dev_tools_motion_hidden(
        hold,
        crate::app::panel_motion::panel_content_fade_duration(),
    );
    if !hold {
        browser.place_dev_tools(bounds, scale_factor);
    }
    if surface_id == APP_MODAL_HOST_ID {
        return;
    }
    #[cfg(target_os = "macos")]
    if let Some(native_view) = browser.dev_tools_native_view() {
        super::work_area_frame::refresh_native_work_area_frame_clip(native_view, window);
    }
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    {
        let radii = super::work_area_frame::work_area_frame_corner_radii(bounds, window).map_or(
            [0.0; 4],
            |corners| {
                [
                    corners.top_left.as_f32(),
                    corners.top_right.as_f32(),
                    corners.bottom_right.as_f32(),
                    corners.bottom_left.as_f32(),
                ]
            },
        );
        browser.set_dev_tools_corner_radii(radii, scale_factor);
    }
}

/// A page in the window: a windowed page's native view placed at the element's bounds, or a
/// windowless page's frames drawn inside them with the input GPUI sees handed to it
/// (app/element/page_frame.rs).
pub(crate) struct CefElement {
    browser: Rc<CefBrowser>,
    focus_handle: FocusHandle,
    parent: Entity<CefSurface>,
    frame: SharedPageFrame,
    surface_id: String,
}

impl CefElement {
    fn new(
        browser: Rc<CefBrowser>,
        parent: Entity<CefSurface>,
        focus_handle: FocusHandle,
        frame: SharedPageFrame,
        surface_id: String,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Self {
        Self {
            browser,
            focus_handle,
            parent,
            frame,
            surface_id,
        }
    }
}

impl CefElement {
    /// Draws a windowless page's frames and hands it the pointer (`paint` with Windowless web views
    /// on).
    fn paint_windowless(
        &mut self,
        bounds: Bounds<Pixels>,
        hitbox: &Hitbox,
        window: &mut Window,
        cx: &mut App,
    ) {
        // A page on screen arms the check that pages draw at all this way here (CDXC:CefRuntime
        // 2026-12-17 in cef/windowless_pages.rs).
        // Only these app pages count: a chat extension slot's frames say nothing about them.
        let view = self.browser.offscreen_view();
        if view.frames().drew_page() {
            crate::cef::note_windowless_frame();
        }
        if bounds.size.width > px(0.0) && bounds.size.height > px(0.0) {
            if view.frames().picture_missing() {
                CefSurface::check_for_blank_page(&self.parent, cx);
            }
            // One that is opened before the reader gets to it may be slow and is closed unseen.
            if !self.browser.is_waiting() {
                let view = view.clone();
                crate::cef::arm_blank_page_watchdog(
                    cx,
                    move || view.frames().drew_page(),
                    crate::app::windowless_switch_back::web_pages_stayed_blank,
                );
            }
            crate::app::windowless_switch_back::watch_gpu_losses(cx);
        }
        // CDXC:AppModal 2026-09-15 WHY: App-modal windows have their own corners; the work area card's would round Settings a second time.
        // Elsewhere the page takes the work area card's inner corners where it meets them
        // (element/work_area_frame.rs).
        let corners = if self.surface_id == APP_MODAL_HOST_ID {
            Corners::default()
        } else {
            super::work_area_frame::work_area_frame_corner_radii(bounds, window).unwrap_or_default()
        };
        self.frame
            .borrow_mut()
            .set_held(!self.browser.frames_shown());
        /*
        CDXC:Browser 2026-12-09 WHY:
        While an agent resizes a page the user can see (CDXC:Browser 2026-12-09 DECISION in cef/shell/agent_page_size.rs), a windowless page keeps showing its last frame at its own size and tells the relay it is off screen, so the held size change goes to the page. A windowed page is covered by its picture instead (element/cef_surface_picture.rs).
        */
        let shown = self.browser.frames_shown();
        let page_id = self.browser.identifier();
        let frozen = shown && crate::cef::agent_holds_page_size(page_id);
        if self.frame.borrow_mut().set_frozen(frozen) && shown {
            crate::cef::note_page_view_on_screen(page_id, !frozen);
        }
        let browser = Rc::downgrade(&self.browser);
        let parent = self.parent.downgrade();
        let surface_id = self.surface_id.clone();
        let on_press: Rc<dyn Fn(&mut Window, &mut App)> = Rc::new(move |window, cx| {
            /*
            CDXC:FocusRouting 2026-12-09 WHY:
            A press in a windowless page focuses the surface's GPUI handle (a CEF key context) and gives the page Chromium's focus, and counts as a press in a page for the popups drawn in this window (popup_dismissal::PagePointerPress). A windowed page's child view takes the press natively instead (`paint` below).
            */
            let Some(browser) = browser.upgrade() else {
                return;
            };
            support_logs::append(
                support_logs::GpuiSupportLog::TerminalFocus,
                "gpui.cef.gpuiPointerFocusMatch",
                serde_json::json!({
                    "surfaceId": surface_id,
                    "browserId": browser.identifier(),
                    "windowless": true,
                }),
            );
            browser.focus();
            crate::app::window::popup_dismissal::note_page_pointer_press(
                gpui::Window::window_handle(window).window_id(),
                cx,
            );
            if let Some(handler) = parent
                .upgrade()
                .and_then(|parent| parent.read(cx).page_pointer_down.borrow().clone())
            {
                handler();
            }
        });
        paint_page_frame(
            &self.frame,
            hitbox.bounds,
            hitbox,
            corners,
            &self.focus_handle,
            PageFrameHooks {
                on_press: Some(on_press),
            },
            window,
            cx,
        );
    }
}

impl IntoElement for CefElement {
    type Element = CefElement;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for CefElement {
    type RequestLayoutState = ();
    type PrepaintState = Option<Hitbox>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let style = Style {
            size: Size::full(),
            flex_shrink: 1.,
            ..Default::default()
        };
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.parent
            .read(cx)
            .video_bounds
            .set(Some((gpui::Window::window_handle(window), bounds)));
        if self.browser.is_windowless() {
            let parent = self.parent.read(cx);
            if !parent.visible {
                if parent.keep_awake {
                    // Size and keep Chromium awake behind the loading skeleton so initial load
                    // and first workbench paint run un-throttled without exposing hitboxes.
                    self.browser.set_screen_origin(window.bounds().origin);
                    if let Some(display) = super::page_frame::host_display(window, cx) {
                        self.browser.set_host_display(display);
                    }
                    self.browser.set_bounds(bounds, window.scale_factor());
                    self.browser.set_visible_with_keep_awake(false, true);
                    self.browser.idle_probe();
                } else {
                    self.browser.set_visible(false);
                }
                return None;
            }
            // Sized first, so the frame Chromium paints when the page comes back on screen is
            // already the element's size (a frame of another size is not drawn).
            self.browser.set_screen_origin(window.bounds().origin);
            if let Some(display) = super::page_frame::host_display(window, cx) {
                self.browser.set_host_display(display);
            }
            let layout = self.frame.borrow_mut().layout_bounds(bounds);
            self.browser.set_bounds(layout, window.scale_factor());
            self.browser.set_visible(true);
            super::page_tooltip::prepaint_page_tooltip(&self.frame, window, cx);
            return Some(window.insert_hitbox(bounds, gpui::HitboxBehavior::Normal));
        }
        let parent = self.parent.read(cx);
        if !parent.visible {
            if parent.keep_awake {
                // Size the hidden native view to the final pane bounds while VS Code mounts
                // behind the loading skeleton so nothing jumps or reflows when it appears.
                self.browser.set_bounds(bounds, window.scale_factor());
            }
            self.browser
                .set_visible_with_keep_awake(false, parent.keep_awake);
            return None;
        }

        // A held page shows only once a paint has placed it (`CefSurface::show_when_placed`).
        match parent.pending_show.get() {
            None => {
                self.browser.set_visible(true);
                place_browser_view(&self.browser, bounds, window);
            }
            Some(moved_before) => {
                let moves = self.browser.bounds_differ(bounds, window.scale_factor());
                place_browser_view(&self.browser, bounds, window);
                if moves && !moved_before {
                    parent.pending_show.set(Some(true));
                    window.request_animation_frame();
                } else {
                    parent.pending_show.set(None);
                    self.browser.set_visible(true);
                }
            }
        }
        // CDXC:Tooltips 2026-09-24 SEE-ALSO: the tooltip positioners in gpui (`window.rs`) and gpui-component (`tooltip.rs`) lay tooltips out around the regions recorded here, because the page's native view draws over anything GPUI paints inside its frame.
        window.occlude_native_region(bounds);
        #[cfg(target_os = "macos")]
        if self.surface_id != APP_MODAL_HOST_ID
            && let Some(native_view) = self.browser.native_view()
        {
            // CDXC:AppModal 2026-09-15 WHY: App-modal windows have their own AppKit corners. Applying the workspace's 18pt pane mask here rounds Settings a second time and exposes the old backing color at its edges after a live theme change, even with square CSS content.
            // Fullscreen and window-edge changes can change clipping even
            // when the browser's own cached frame is unchanged.
            // The page clips to the work area card's corners (element/work_area_frame.rs), from
            // bounds the card recorded earlier this frame.
            super::work_area_frame::refresh_native_work_area_frame_clip(native_view, window);
        }
        // Windows and Linux: the page's native window takes the work area card's inner corners
        // where it meets them (element/work_area_frame.rs); square everywhere else.
        #[cfg(any(target_os = "windows", target_os = "linux"))]
        if self.surface_id != APP_MODAL_HOST_ID {
            super::work_area_frame::clip_native_view_to_work_area_frame(
                &self.browser,
                bounds,
                window,
            );
        }
        let hitbox = window.insert_hitbox(bounds, gpui::HitboxBehavior::Normal);
        Some(hitbox)
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        hitbox: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if self.browser.is_windowless() {
            if let Some(hitbox) = hitbox.as_ref() {
                self.paint_windowless(bounds, hitbox, window, cx);
            }
            return;
        }
        let Some(hitbox) = hitbox.as_ref() else {
            window.with_content_mask(Some(ContentMask { bounds }), |_window| {});
            return;
        };
        let bounds = hitbox.bounds;
        // A piece over DevTools beside the page takes both off screen: DevTools follows the page.
        let cover_bounds = self
            .browser
            .dev_tools_bounds()
            .map_or(bounds, |dev_tools| bounds.union(&dev_tools));
        picture::paint_page_picture(
            &self.parent,
            &self.browser,
            bounds,
            cover_bounds,
            window,
            cx,
        );
        // Mouse listeners may only be registered while painting (gpui `debug_assert_paint`).
        let browser = self.browser.clone();
        let focus_handle = self.focus_handle.clone();
        let surface_id = self.surface_id.clone();
        window.on_mouse_event(move |event: &gpui::MouseDownEvent, phase, window, cx| {
            /*
            CDXC:FocusRouting 2026-06-14-16:45:
            The CEF child view owns normal web-page input behavior after it is clicked. Focus a GPUI handle with a CEF key context before restoring CEF focus so page text fields receive command-key shortcuts such as Cmd+A instead of leaving the GPUI address bar as the action target.
            */
            if phase.bubble()
                && event.button == MouseButton::Left
                && bounds.contains(&event.position)
            {
                support_logs::append(
                    support_logs::GpuiSupportLog::TerminalFocus,
                    "gpui.cef.gpuiPointerFocusMatch",
                    serde_json::json!({
                        "surfaceId": surface_id,
                        "browserId": browser.identifier(),
                        "eventPosition": [event.position.x.as_f32(), event.position.y.as_f32()],
                        "bounds": [
                            bounds.origin.x.as_f32(),
                            bounds.origin.y.as_f32(),
                            bounds.size.width.as_f32(),
                            bounds.size.height.as_f32(),
                        ],
                    }),
                );
                focus_handle.focus(window, cx);
                browser.focus();
                window.refresh();
            }
        });
        window.with_content_mask(Some(ContentMask { bounds }), |_window| {});
    }
}
