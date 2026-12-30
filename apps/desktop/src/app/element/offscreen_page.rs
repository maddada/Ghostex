//! A web page drawn as an ordinary GPUI picture: a windowless browser (`cef::OffscreenBrowser`)
//! paints into a pixel buffer and this element draws its latest frame inside its own bounds, so
//! menus, popovers and the rest of the chat draw over it like over any other element. It forwards mouse, wheel, keys and the input method (while focused) to the
//! page, shows the page's cursor, and hands the page's
//! `ghostexSlotHost.postMessage` messages to its owner (`on_message`), which answers through
//! `OffscreenPageHandle::post`. Used by chat extension slots (native_chat/chat_extension_slots.rs).
//!
//! SEE-ALSO: app/element/page_frame.rs (drawing and input), cef/shell/offscreen/ (the browser), cef/offscreen_slot_bridge.rs (the page's host object).

use crate::app::element::page_frame::{
    PageFrame, PageFrameHooks, PageTarget, SharedPageFrame, page_file_drops, page_key_up,
    paint_page_frame,
};
use crate::cef;
use crate::cef::{OffscreenBrowser, OffscreenEvent};
use futures::StreamExt as _;
use gpui::{
    App, Bounds, Context, ElementId, Entity, FocusHandle, HitboxBehavior, InteractiveElement as _,
    IntoElement, KeyUpEvent, ParentElement as _, Pixels, RenderOnce, SharedString, Styled as _,
    Subscription, Task, WeakEntity, Window, div, px,
};
use serde_json::Value;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

thread_local! {
    static LIVE_OFFSCREEN_PAGES: RefCell<Vec<WeakEntity<OffscreenPageState>>> =
        const { RefCell::new(Vec::new()) };
}

/// Closes every live chat extension slot browser after repeated GPU helper crashes so Chromium
/// stops respawning the crashing helper while keeping the surrounding chat untouched.
pub(crate) fn pause_all_offscreen_pages(cx: &mut App) {
    let pages: Vec<WeakEntity<OffscreenPageState>> = LIVE_OFFSCREEN_PAGES.with(|list| {
        let mut list = list.borrow_mut();
        list.retain(|page| page.upgrade().is_some());
        list.clone()
    });
    for page in pages {
        let _ = page.update(cx, |state, cx| state.pause_windowless(cx));
    }
}

/// What the page sent (its JSON message), with a handle to answer it.
pub(crate) type OffscreenMessageHandler =
    Rc<dyn Fn(Value, OffscreenPageHandle, &mut Window, &mut App)>;

/// A way to talk to a page from outside its element: post a message into it.
#[derive(Clone)]
pub(crate) struct OffscreenPageHandle(WeakEntity<OffscreenPageState>);

impl OffscreenPageHandle {
    /// Calls the page's `__ghostexSlotHostReceive(message)`. Nothing happens once the page is gone.
    pub(crate) fn post(&self, message: &Value, cx: &mut App) {
        if let Some(state) = self.0.upgrade() {
            if let Some(browser) = state.read(cx).browser.as_ref() {
                browser.post_to_page(&message.to_string());
            }
        }
    }
}

/// A windowless page at `url`, `height` tall and as wide as its parent. `id` keeps the page alive
/// across frames: the page is made the first frame the element is drawn and closed the first frame
/// it is not.
pub(crate) fn offscreen_page(
    id: impl Into<ElementId>,
    url: impl Into<String>,
    height: Pixels,
) -> OffscreenPage {
    OffscreenPage {
        id: id.into(),
        url: url.into(),
        height,
        revision: 0,
        theme: Value::Object(Default::default()),
        background: 0xFF00_0000,
        corner_radius: px(0.0),
        on_message: None,
    }
}

#[derive(IntoElement)]
pub(crate) struct OffscreenPage {
    id: ElementId,
    url: String,
    height: Pixels,
    revision: u64,
    theme: Value,
    background: u32,
    corner_radius: Pixels,
    on_message: Option<OffscreenMessageHandler>,
}

impl OffscreenPage {
    /// Rounds the picture's corners (to sit inside a rounded border).
    pub(crate) fn corner_radius(mut self, radius: Pixels) -> Self {
        self.corner_radius = radius;
        self
    }

    /// The page loads again when this moves.
    pub(crate) fn revision(mut self, revision: u64) -> Self {
        self.revision = revision;
        self
    }

    /// The page's `ghostexSlotHost.theme` before it loads, and a `{"type":"theme"}` message when it
    /// changes.
    pub(crate) fn theme(mut self, theme: Value) -> Self {
        self.theme = theme;
        self
    }

    /// What shows where the page paints nothing (opaque, as ARGB); a new colour makes the page
    /// again, since Chromium takes it only when the page is made.
    pub(crate) fn background(mut self, background: gpui::Hsla) -> Self {
        let rgba = gpui::Rgba::from(background.opacity(1.0));
        let channel = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u32;
        self.background =
            0xFF00_0000 | channel(rgba.r) << 16 | channel(rgba.g) << 8 | channel(rgba.b);
        self
    }

    pub(crate) fn on_message(
        mut self,
        handler: impl Fn(Value, OffscreenPageHandle, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_message = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for OffscreenPage {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        if cef::gpu_pages_paused() {
            let button_id = SharedString::from(format!("{:?}-paused-restart", self.id));
            return div()
                .id(self.id)
                .w_full()
                .h(self.height)
                .flex_none()
                .flex()
                .rounded(self.corner_radius)
                .overflow_hidden()
                .child(crate::app::windowless_switch_back::render_paused_web_page(
                    SharedString::from(format!("{button_id}-row")),
                    button_id,
                ))
                .into_any_element();
        }
        let state = window.use_keyed_state(self.id.clone(), cx, OffscreenPageState::new);
        let (focus, frame) = state.update(cx, |state, cx| {
            state.configure(self.url, self.revision, self.theme, self.background, cx);
            state.on_message = self.on_message;
            (state.focus.clone(), state.frame.clone())
        });
        let up = frame.clone();
        // Key downs reach the page first (page_keys.rs); one it leaves alone, Escape included,
        // goes on to the chat's own keys.
        let element = div()
            .id(self.id)
            .w_full()
            .h(self.height)
            .flex_none()
            .track_focus(&focus)
            .on_key_up(move |event: &KeyUpEvent, _, _| page_key_up(&up, event));
        page_file_drops(element, &frame)
            .child(page_canvas(state, frame, focus, self.corner_radius))
            .into_any_element()
    }
}

/// The picture and the mouse: bounds come from layout, so the page's size follows the element.
fn page_canvas(
    state: Entity<OffscreenPageState>,
    frame: SharedPageFrame,
    focus: FocusHandle,
    corner_radius: Pixels,
) -> impl IntoElement {
    let tooltip_frame = frame.clone();
    gpui::canvas(
        move |bounds, window, cx| {
            let scale = window.scale_factor();
            state.update(cx, |state, cx| state.place(bounds, scale, window, cx));
            super::page_tooltip::prepaint_page_tooltip(&tooltip_frame, window, cx);
            window.insert_hitbox(bounds, HitboxBehavior::Normal)
        },
        move |bounds, hitbox, window, cx| {
            paint_page_frame(
                &frame,
                bounds,
                &hitbox,
                gpui::Corners::all(corner_radius),
                &focus,
                PageFrameHooks::default(),
                window,
                cx,
            )
        },
    )
    .size_full()
}

/// One page's browser and what the element keeps between frames.
pub(crate) struct OffscreenPageState {
    browser: Option<OffscreenBrowser>,
    url: String,
    revision: u64,
    background: u32,
    theme_json: String,
    /// The size the browser was given: DIPs and scale.
    size: Option<(i32, i32, f32)>,
    /// The picture and the pointer (page_frame.rs).
    frame: SharedPageFrame,
    focus: FocusHandle,
    on_message: Option<OffscreenMessageHandler>,
    sink: cef::OffscreenEventSink,
    /// Why the page could not be made (it is not tried again until the URL changes).
    failed: Option<String>,
    /// Waiting for the browser runtime to come up.
    waiting: Option<Task<()>>,
    _events: Task<()>,
    _subscriptions: Vec<Subscription>,
}

impl OffscreenPageState {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let entity_id = cx.entity_id();
        let weak = cx.weak_entity();
        LIVE_OFFSCREEN_PAGES.with(|list| {
            let mut list = list.borrow_mut();
            list.retain(|entry| entry.upgrade().is_some());
            list.push(weak);
        });
        cx.on_release(move |_, _| {
            LIVE_OFFSCREEN_PAGES.with(|list| {
                list.borrow_mut()
                    .retain(|entry| entry.entity_id() != entity_id);
            });
        })
        .detach();
        let (sender, mut receiver) = futures::channel::mpsc::unbounded::<OffscreenEvent>();
        let sink: cef::OffscreenEventSink = Arc::new(move |event| {
            let _ = sender.unbounded_send(event);
        });
        let events = cx.spawn_in(window, async move |this, cx| {
            // A slot is driven as the app's pages are (`OffscreenBrowser::create`).
            let external_bf = crate::cef::windowless_pages();
            loop {
                let next_event = if external_bf {
                    let recv = receiver.next();
                    let idle_timer = cx
                        .background_executor()
                        .timer(crate::cef::EXTERNAL_BEGIN_FRAME_IDLE_PROBE);
                    futures::pin_mut!(recv, idle_timer);
                    match futures::future::select(recv, idle_timer).await {
                        futures::future::Either::Left((Some(event), _)) => Some(event),
                        futures::future::Either::Left((None, _)) => break,
                        futures::future::Either::Right(((), _)) => {
                            if this.upgrade().is_none() {
                                break;
                            }
                            let _ = this.read_with(cx, |state, _| {
                                if let Some(browser) = state.browser.as_ref() {
                                    browser.idle_probe();
                                }
                            });
                            None
                        }
                    }
                } else {
                    match receiver.next().await {
                        Some(event) => Some(event),
                        None => break,
                    }
                };
                let Some(event) = next_event else {
                    continue;
                };
                let mut event = Some(event);
                let delivered = crate::app::element::page_frame::retry_while_app_borrowed(
                    cx.background_executor().clone(),
                    || {
                        this.update_in(cx, |state, window, cx| {
                            if let Some(event) = event.take() {
                                state.event(event, window, cx);
                            }
                        })
                        .is_ok()
                    },
                )
                .await;
                if !delivered {
                    break;
                }
            }
        });
        let focus = cx.focus_handle();
        let subscriptions = vec![cx.on_focus_out(&focus, window, |state, _, _, _| {
            state.frame.borrow_mut().sync_focus(false);
        })];
        Self {
            browser: None,
            url: String::new(),
            revision: 0,
            background: 0,
            theme_json: "{}".to_string(),
            size: None,
            frame: PageFrame::shared(),
            focus,
            on_message: None,
            sink,
            failed: None,
            waiting: None,
            _events: events,
            _subscriptions: subscriptions,
        }
    }

    fn configure(
        &mut self,
        url: String,
        revision: u64,
        theme: Value,
        background: u32,
        _cx: &mut Context<Self>,
    ) {
        let theme_json = theme.to_string();
        if background != self.background {
            // Chromium takes the background only when the page is made.
            self.frame.borrow_mut().set_target(None);
            self.browser = None;
            self.size = None;
            self.background = background;
        }
        if url != self.url || revision != self.revision {
            self.url = url;
            self.revision = revision;
            self.failed = None;
            if let Some(browser) = self.browser.as_ref() {
                browser.load(&self.url);
            }
        }
        if theme_json != self.theme_json {
            self.theme_json = theme_json;
            if let Some(browser) = self.browser.as_ref() {
                browser.set_theme(&self.theme_json);
            }
        }
    }

    fn pause_windowless(&mut self, cx: &mut Context<Self>) {
        self.frame.borrow_mut().set_target(None);
        self.browser = None;
        self.size = None;
        self.waiting = None;
        cx.notify();
    }

    /// Layout placed the element: make the page, or give it its new size.
    fn place(
        &mut self,
        bounds: Bounds<Pixels>,
        scale: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if cef::gpu_pages_paused() {
            return;
        }
        let width = bounds.size.width.as_f32().round() as i32;
        let height = bounds.size.height.as_f32().round() as i32;
        if width <= 0 || height <= 0 || self.url.is_empty() {
            return;
        }
        if let Some(browser) = self.browser.as_ref() {
            if self.size != Some((width, height, scale))
                && browser.resize(width, height, scale, (0, 0))
            {
                self.size = Some((width, height, scale));
            }
            return;
        }
        if self.failed.is_some() {
            return;
        }
        if !cef::context_initialized() {
            self.wait_for_runtime(window, cx);
            return;
        }
        match OffscreenBrowser::create(
            &self.url,
            width,
            height,
            scale,
            self.background,
            &self.theme_json,
            self.sink.clone(),
        ) {
            Ok(browser) => {
                self.frame.borrow_mut().set_target(Some(PageTarget::new(
                    browser.cef_browser(),
                    browser.view().clone(),
                )));
                self.browser = Some(browser);
                self.size = Some((width, height, scale));
            }
            Err(error) => self.failed = Some(error),
        }
    }

    /// The browser runtime starts on first use; draw again once it is up.
    fn wait_for_runtime(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.waiting.is_some() {
            return;
        }
        if !crate::app::helpers::web_runtime::web_runtime_available() {
            self.failed = Some(crate::app::helpers::web_runtime::web_runtime_loading_message());
            return;
        }
        cef::request_runtime();
        self.waiting = Some(cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                if cef::context_initialized() {
                    let _ = this.update(cx, |state, cx| {
                        state.waiting = None;
                        cx.notify();
                    });
                    break;
                }
            }
        }));
    }

    fn event(&mut self, event: OffscreenEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            OffscreenEvent::Frame => cx.notify(),
            OffscreenEvent::LoadEnd => {
                // The theme the page started with may be older than the chat's now.
                if let Some(browser) = self.browser.as_ref() {
                    browser.set_theme(&self.theme_json);
                }
            }
            OffscreenEvent::Message(text) => {
                let Ok(message) = serde_json::from_str::<Value>(&text) else {
                    return;
                };
                if let Some(handler) = self.on_message.clone() {
                    let handle = OffscreenPageHandle(cx.weak_entity());
                    // The handler may read this state (`post`), so it runs after this update.
                    window.defer(cx, move |window, cx| handler(message, handle, window, cx));
                }
            }
        }
    }
}
