// C1 wave-2 extraction: the CefSurface entity and CefElement (Element/IntoElement) impls moved verbatim out of main.rs (pure
// move, no logic changes; items made pub(crate) so main.rs and sibling
// modules can still reach them). See docs/2026-08-22/repo-restructure/SPLITS.md C1.

use crate::*;
use gpui::{Corners, CursorStyle, KeyUpEvent, MouseMoveEvent, SharedString};

#[path = "cef_surface_site_prompt.rs"]
mod site_prompt;
pub(crate) use site_prompt::{SitePromptContent, SitePromptIcon, cef_surface_for_browser};

use super::page_frame::{
    PageFrame, PageFrameHooks, PageTarget, SharedPageFrame, page_file_drops, page_key_down,
    page_key_up, page_pinch, paint_page_frame,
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
const PAGE_BRIDGE_RETRY: std::time::Duration = std::time::Duration::from_secs(1);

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

pub(crate) struct CefSurface {
    background: Hsla,
    browser: Rc<CefBrowser>,
    pub(crate) focus_handle: FocusHandle,
    id: String,
    visible: bool,
    /// When the page last went off screen, for the idle sweep (`app/web_page_sleep.rs`).
    hidden_since: Option<std::time::Instant>,
    workarea_theme: Option<(bool, u32, u32, bool)>,
    /// What the page asked of the computer, waiting for an answer (`site_prompt`).
    site_prompts: site_prompt::SitePromptQueue,
    /// The id the DevTools endpoint lists this page under, once asked (`learn_devtools_target_id`).
    devtools_target_id: Option<String>,
    /// The page's picture and pointer (page_frame.rs), and DevTools' beside it.
    frame: SharedPageFrame,
    dev_tools_frame: SharedPageFrame,
    dev_tools_focus: FocusHandle,
    /// Runs on every press in the page (`on_page_pointer_down`).
    page_pointer_down: Option<Rc<dyn Fn()>>,
    /// Redraws the surface when the page has a new frame.
    _frame_wake: gpui::Task<()>,
    /// DevTools beside the page: its share of the pane's width, kept while the app runs.
    dev_tools_fraction: f32,
    /// A divider drag in progress: where it started and the share DevTools had then.
    dev_tools_drag: Option<(f32, f32)>,
    /// The width of the pane's row DevTools shares, from the last paint.
    dev_tools_row_width: Rc<std::cell::Cell<f32>>,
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
        )?);
        Ok(cx.new(|cx| Self::from_browser(id, background, visible, browser, cx)))
    }

    pub(crate) fn from_browser(
        id: String,
        background: Hsla,
        visible: bool,
        browser: Rc<CefBrowser>,
        cx: &mut gpui::Context<Self>,
    ) -> Self {
        browser.set_visible(visible);
        // The page paints on CEF's thread; each new frame (or cursor) redraws this surface.
        let (wake, mut woken) = futures::channel::mpsc::unbounded::<()>();
        browser.set_frame_waker(Arc::new(move || {
            let _ = wake.unbounded_send(());
        }));
        let frame_wake = cx.spawn(async move |surface, cx| {
            use futures::StreamExt as _;
            while woken.next().await.is_some() {
                if !crate::app::element::page_frame::retry_while_app_borrowed(
                    cx.background_executor().clone(),
                    || surface.update(cx, |_, cx| cx.notify()).is_ok(),
                )
                .await
                {
                    break;
                }
            }
        });
        let frame = PageFrame::shared();
        frame.borrow_mut().set_target(Some(PageTarget::new(
            browser.cef_browser(),
            browser.offscreen_view().clone(),
        )));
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
                            if !surface.browser.dev_tools_docked() {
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
        let entity_id = cx.entity_id();
        cx.on_release(move |_, _| {
            site_prompt::unregister_site_prompt_surface(browser_id, entity_id)
        })
        .detach();
        Self {
            background,
            browser,
            focus_handle: cx.focus_handle().tab_stop(false),
            id,
            visible,
            hidden_since: (!visible).then(std::time::Instant::now),
            workarea_theme: None,
            site_prompts: site_prompt::SitePromptQueue::new(cx),
            devtools_target_id: None,
            frame,
            dev_tools_frame: PageFrame::shared(),
            dev_tools_focus: cx.focus_handle().tab_stop(false),
            page_pointer_down: None,
            _frame_wake: frame_wake,
            dev_tools_fraction: crate::cef::DEFAULT_DEVTOOLS_FRACTION,
            dev_tools_drag: None,
            dev_tools_row_width: Rc::new(std::cell::Cell::new(0.0)),
        }
    }

    /// The id the DevTools endpoint lists this page under; `None` until the page has answered.
    pub(crate) fn devtools_target_id(&self) -> Option<&str> {
        self.devtools_target_id.as_deref()
    }

    /// Asks the page for its DevTools target id (`cef/shell/page_target_id.rs`) and keeps the
    /// answer. A page keeps its id for its whole life, so it is asked once.
    pub(crate) fn learn_devtools_target_id(surface: &Entity<Self>, cx: &mut gpui::App) {
        let Some(request) = surface.read(cx).browser.request_devtools_target_id() else {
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
        self.browser.load_url(url);
    }

    pub(crate) fn refresh_workarea_theme(&mut self, light: bool) {
        let chrome = crate::app::consts::GPUI_TITLEBAR_BACKGROUND_RGB
            .load(std::sync::atomic::Ordering::Relaxed) as u32;
        let content = crate::app::helpers::work_area_background_for_variant(
            crate::shared_settings::shared_sidebar_settings_snapshot().object(),
            light,
        );
        let glass = crate::app::helpers::window_glass_active();
        if self.workarea_theme != Some((light, chrome, content, glass))
            && self.execute_app_owned_script(&workarea_theme_script(light, chrome, content, glass))
        {
            self.workarea_theme = Some((light, chrome, content, glass));
            self.background = gpui::rgb(content).into();
        }
    }

    pub(crate) fn set_background(&mut self, background: Hsla, cx: &mut gpui::Context<Self>) {
        if self.background != background {
            self.background = background;
            cx.notify();
        }
    }

    /// Runs `handler` on every press in the page.
    pub(crate) fn on_page_pointer_down(&mut self, handler: Rc<dyn Fn()>) {
        self.page_pointer_down = Some(handler);
    }

    /// The top-left corner of the page in the window, once a paint has placed it.
    pub(crate) fn view_origin(&self) -> Option<Point<Pixels>> {
        self.browser.view_origin()
    }

    pub(crate) fn can_go_back(&self) -> bool {
        self.browser.can_go_back()
    }

    pub(crate) fn go_back(&mut self) {
        self.browser.go_back();
    }

    pub(crate) fn can_go_forward(&self) -> bool {
        self.browser.can_go_forward()
    }

    pub(crate) fn go_forward(&mut self) {
        self.browser.go_forward();
    }

    pub(crate) fn reload(&mut self) {
        self.browser.reload();
    }

    pub(crate) fn stop_load(&mut self) {
        self.browser.stop_load();
    }

    pub(crate) fn find_text(&mut self, search_text: &str, forward: bool, find_next: bool) {
        self.browser.find_text(search_text, forward, find_next);
    }

    pub(crate) fn stop_finding(&mut self, clear_selection: bool) {
        self.browser.stop_finding(clear_selection);
    }

    pub(crate) fn is_zoomed(&self) -> bool {
        self.browser.zoom_level().abs() > BROWSER_ZOOM_EPSILON
    }

    pub(crate) fn zoom_level(&self) -> f64 {
        self.browser.zoom_level()
    }

    pub(crate) fn zoom_in(&mut self) {
        self.browser.zoom_in();
    }

    pub(crate) fn zoom_out(&mut self) {
        self.browser.zoom_out();
    }

    pub(crate) fn reset_zoom(&mut self) {
        self.browser.reset_zoom();
    }

    pub(crate) fn toggle_dev_tools(&mut self) {
        self.browser.toggle_dev_tools();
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

    /// The page with DevTools beside it, a divider between them that drags to resize.
    fn render_docked_dev_tools(
        &self,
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
        let dev_tools = {
            let view = view.clone();
            let browser = self.browser.clone();
            let frame = self.dev_tools_frame.clone();
            frame.borrow_mut().set_target(
                browser
                    .dev_tools_page()
                    .map(|(page, offscreen)| PageTarget::new(page, offscreen)),
            );
            let focus_handle = self.dev_tools_focus.clone();
            let down = frame.clone();
            let up = frame.clone();
            div()
                .id(SharedString::from(format!("{}-devtools", self.id)))
                .key_context(CEF_KEY_CONTEXT)
                .track_focus(&focus_handle)
                .on_key_down(move |event: &KeyDownEvent, _, cx| {
                    if page_key_down(&down, event) {
                        cx.stop_propagation();
                    }
                })
                .on_key_up(move |event: &KeyUpEvent, _, _| page_key_up(&up, event))
                .flex_none()
                .h_full()
                .w(width)
                .bg(self.background)
                .child(
                    canvas(
                        move |bounds, window, cx| {
                            if view.read(cx).visible {
                                browser.place_dev_tools(bounds, window.scale_factor());
                            }
                            window.insert_hitbox(bounds, gpui::HitboxBehavior::Normal)
                        },
                        move |bounds, hitbox, window, cx| {
                            let corners = super::work_area_frame::work_area_frame_corner_radii(
                                bounds, window,
                            )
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
        self.browser.set_mobile_user_agent(agent);
    }

    /// A screenshot of the top of the page (`cef/shell/page_screenshot.rs`).
    pub(crate) fn capture_page_top(
        &self,
        width: f64,
        height: f64,
        scale: f64,
    ) -> Option<cef::PageScreenshot> {
        self.browser.capture_page_top(width, height, scale)
    }

    /// Answers once the page has loaded with its web fonts and pictures, or after `timeout_ms`,
    /// saying whether it is at its top (`cef/shell/page_screenshot.rs`).
    pub(crate) fn wait_for_page_settled(&self, timeout_ms: u64) -> Option<cef::PageSettled> {
        self.browser.wait_for_page_settled(timeout_ms)
    }

    /// Evaluates an async JS expression in the page and returns its string result
    /// (`cef/shell/page_screenshot.rs`).
    pub(crate) fn evaluate_page_script(&self, script: &str) -> Option<cef::PageSettled> {
        self.browser.evaluate_page_script(script)
    }

    /// Overrides the viewport default background to transparent (or clears the override) for
    /// transparent PNG capture (`cef/shell/page_screenshot.rs`).
    pub(crate) fn set_default_background_transparent(
        &self,
        transparent: bool,
    ) -> Option<cef::PageSettled> {
        self.browser.set_default_background_transparent(transparent)
    }

    pub(crate) fn browser_identifier(&self) -> i32 {
        self.browser.identifier()
    }

    pub(crate) fn focus(&mut self) {
        self.browser.focus();
    }

    /// A windowless page is never an AppKit responder: the GPUI window holds the keyboard and
    /// hands keys to the page (app/element/page_frame.rs).
    #[cfg(target_os = "macos")]
    pub(crate) fn native_view_contains_responder(&self, _responder: *mut std::ffi::c_void) -> bool {
        false
    }

    pub(crate) fn inject_feedback_tool_script(&mut self, script: &str) -> bool {
        /*
        CDXC:Browser 2026-06-23-11:04:
        Toolbar feedback injection goes through the tab-owned CEF surface so Browser wake/focus, GitHub disablement, and loaded-surface ownership stay in GPUI's normal Browser path. CEF main-frame execution is fire-and-forget; a false result means only that no main frame was available, not that page-side feedback completed.
        */
        self.browser.execute_java_script_in_main_frame(script)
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
        self.browser.execute_java_script_in_main_frame(script)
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
        if !self.browser.extension_bridge_installed()
            || !self.browser.extension_bridge_main_frame_matches()
        {
            return false;
        }
        let Ok(payload) = serde_json::to_string(message) else {
            return false;
        };
        let Ok(serialized_payload) = serde_json::to_string(&payload) else {
            return false;
        };
        self.browser.execute_java_script_in_main_frame(&format!(
            "window.__ghostexExtensionBridgeReceive?.({serialized_payload});"
        ))
    }

    /// Gives the page a frame before its window first paints; painting places it from then on.
    pub(crate) fn set_initial_bounds(&self, bounds: Bounds<Pixels>, scale_factor: f32) {
        self.browser.set_bounds(bounds, scale_factor);
    }

    /// Gives a page that is made hidden a frame to lay out and render in; nothing once it is on
    /// screen, where painting places it.
    pub(crate) fn set_background_bounds(&self, bounds: Bounds<Pixels>, scale_factor: f32) {
        if !self.visible {
            self.browser.set_bounds(bounds, scale_factor);
        }
    }

    /// Draws none of the page's frames until the page has painted its first one (CDXC:CefRuntime
    /// 2026-12-09 in cef/shell/page_first_paint.rs), so what GPUI paints under the page shows
    /// until then instead of the browser's default background. Give such a surface a transparent
    /// `background`, or that is what shows. Call it right after the surface is made.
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
                        surface.browser.end_first_paint_hold()
                    });
                })
                .detach();
        });
        surface.read(cx).browser.hold_until_first_paint(painted);
    }

    pub(crate) fn set_visible(&mut self, visible: bool) {
        if visible {
            self.hidden_since = None;
        } else if self.visible || self.hidden_since.is_none() {
            self.hidden_since = Some(std::time::Instant::now());
        }
        self.visible = visible;
        self.browser.set_visible(visible);
    }

    /// Whether the page is meant to be on screen (`set_visible`).
    pub(crate) fn is_visible(&self) -> bool {
        self.visible
    }

    /// How long the page has been off screen, `None` while it is shown.
    pub(crate) fn hidden_for(&self) -> Option<std::time::Duration> {
        self.hidden_since.map(|since| since.elapsed())
    }

    pub(crate) fn page_keep_awake(&self) -> crate::cef::PageKeepAwake {
        self.browser.page_keep_awake()
    }

    pub(crate) fn ask_page_keep_awake(&self) {
        self.browser.ask_page_keep_awake();
    }

    /// Puts `script` into every document of this page, the current one included; nothing comes
    /// back from it (cef/shell/page_bridge.rs).
    pub(crate) fn add_page_script(&self, script: &str) -> bool {
        self.browser.add_page_script(script)
    }

    /// Puts `script` into every document of this page and hears what it posts with
    /// `window.__ghostexPageBridge(json)` (cef/shell/page_bridge.rs), for as long as the bridge is
    /// kept and the page lives. `None` when the page has no browser yet.
    pub(crate) fn install_page_bridge(
        surface: &Entity<Self>,
        script: &str,
        cx: &mut gpui::App,
    ) -> Option<PageBridge> {
        let installed = surface.read(cx).browser.install_page_bridge_script(script);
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
            loop {
                let Ok(Some(answer)) =
                    surface.update(cx, |surface, _| surface.browser.wait_for_page_messages())
                else {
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
                        let batch: Vec<String> = serde_json::from_str(&text).unwrap_or_default();
                        for message in batch {
                            if sender.unbounded_send(message).is_err() {
                                return;
                            }
                        }
                    }
                    // The page navigated and its context went with the question; ask its next one.
                    Ok(None) => cx.background_executor().timer(PAGE_BRIDGE_RETRY).await,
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
        self.browser.ask_claude_cloud_page();
    }

    pub(crate) fn take_claude_cloud_page_answer(&self) -> Option<String> {
        self.browser.take_claude_cloud_page_answer()
    }

    /// Kept for the Code window handoff (app/workarea/code_windows.rs): pages are drawn in GPUI's
    /// paint order, so there is no view to raise.
    pub(crate) fn order_front(&mut self) {}

    /// Changes each time the page has a new frame.
    pub(crate) fn content_identity(&self) -> u64 {
        self.browser.offscreen_view().frames().generation()
    }
}

impl Render for CefSurface {
    fn render(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let view = cx.entity().clone();
        let browser = self.browser.clone();
        let focus_handle = self.focus_handle.clone();
        let id = self.id.clone();
        let site_prompt_row = self.render_site_prompt_row(window, cx);
        let dev_tools_docked = self.browser.dev_tools_docked();
        let down = self.frame.clone();
        let up = self.frame.clone();

        let page = div()
            .id(id)
            .key_context(CEF_KEY_CONTEXT)
            .track_focus(&focus_handle)
            .on_key_down(move |event: &KeyDownEvent, _, cx| {
                if page_key_down(&down, event) {
                    cx.stop_propagation();
                }
            })
            .on_key_up(move |event: &KeyUpEvent, _, _| page_key_up(&up, event))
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
            .child(CefElement::new(
                browser,
                view,
                focus_handle,
                self.frame.clone(),
                self.id.clone(),
                window,
                cx,
            ));
        let page = page_file_drops(page, &self.frame);
        let page = if self.browser.pinch_zoom() {
            page_pinch(page, &self.frame)
        } else {
            page
        };
        let page = if dev_tools_docked {
            self.render_docked_dev_tools(page, site_prompt_row.is_some(), cx)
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

/// Draws a page's frames inside the element's bounds and hands it the input GPUI sees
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
        if !self.parent.read(cx).visible {
            self.browser.set_visible(false);
            return None;
        }
        // Sized first, so the frame Chromium paints when the page comes back on screen is
        // already the element's size (a frame of another size is not drawn).
        self.browser.set_screen_origin(window.bounds().origin);
        self.browser.set_bounds(bounds, window.scale_factor());
        self.browser.set_visible(true);
        Some(window.insert_hitbox(bounds, gpui::HitboxBehavior::Normal))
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
        let Some(hitbox) = hitbox.as_ref() else {
            return;
        };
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
        While an agent resizes a page the user can see (CDXC:Browser 2026-12-09 DECISION in cef/shell/agent_page_size.rs), the page keeps showing its last frame at its own size and tells the relay it is off screen, so the held size change goes to the page. Supersedes covering the windowed page with its picture (the deleted element/cef_surface_picture.rs).
        */
        let shown = self.browser.frames_shown();
        let page_id = self.browser.identifier();
        let frozen = shown && crate::cef::agent_holds_page_size(page_id);
        if self.frame.borrow_mut().set_frozen(frozen) && shown {
            crate::cef::note_page_view_on_screen(page_id, !frozen);
        }
        let browser = self.browser.clone();
        let parent = self.parent.downgrade();
        let surface_id = self.surface_id.clone();
        let on_press: Rc<dyn Fn(&mut Window, &mut App)> = Rc::new(move |window, cx| {
            /*
            CDXC:FocusRouting 2026-12-09 WHY:
            A press in the page focuses the surface's GPUI handle (a CEF key context, so Ghostex's own shortcuts still resolve) and gives the page Chromium's focus, and counts as a press in a page for the popups drawn in this window (popup_dismissal::PagePointerPress). Supersedes the windowed child view's native focus handoff.
            */
            support_logs::append(
                support_logs::GpuiSupportLog::TerminalFocus,
                "gpui.cef.gpuiPointerFocusMatch",
                serde_json::json!({
                    "surfaceId": surface_id,
                    "browserId": browser.identifier(),
                }),
            );
            browser.focus();
            crate::app::window::popup_dismissal::note_page_pointer_press(
                gpui::Window::window_handle(window).window_id(),
                cx,
            );
            if let Some(handler) = parent
                .upgrade()
                .and_then(|parent| parent.read(cx).page_pointer_down.clone())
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
