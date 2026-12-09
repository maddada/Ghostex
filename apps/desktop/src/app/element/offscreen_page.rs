//! A web page drawn as an ordinary GPUI picture: a windowless browser (`cef::OffscreenBrowser`)
//! paints into a pixel buffer and this element draws its latest frame inside its own bounds, so
//! menus, popovers and the rest of the chat draw over it like over any other element (a windowed
//! page is a native child view that always stacks above GPUI; page_cover.rs). It forwards mouse,
//! wheel and keys (while focused) to the page, shows the page's cursor, and hands the page's
//! `ghostexSlotHost.postMessage` messages to its owner (`on_message`), which answers through
//! `OffscreenPageHandle::post`. Used by chat extension slots (native_chat/chat_extension_slots.rs).
//!
//! CDXC:Extensions 2026-12-09 WHY:
//! Frames take the CPU path on every OS: CEF's BGRA buffer becomes a `RenderImage` each time the page paints (latest frame wins; one frame is outstanding until it is drawn, then the browser may send the next), and the previous picture is dropped from the sprite atlas. A slot is at most 320pt high, so this is a few MB per frame at most. Keeping the frames on the GPU (an IOSurface on macOS, a D3D11 shared texture on Windows, a dmabuf imported through gpui_wgpu's `WgpuDynamicTexture` on Linux, as opencode-rune does) is a later optimisation behind the same element: only `OffscreenPageState::upload` changes.
//! SEE-ALSO: cef/shell/offscreen/ (the browser), cef/offscreen_slot_bridge.rs (the page's host object).

use crate::cef;
use crate::cef::{OffscreenBrowser, OffscreenEvent, OffscreenMouseButton, OffscreenPageInput as _};
use futures::StreamExt as _;
use gpui::{
    App, Bounds, Context, CursorStyle, DispatchPhase, ElementId, Entity, FocusHandle, Hitbox,
    HitboxBehavior, InteractiveElement as _, IntoElement, KeyDownEvent, KeyUpEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _, Pixels, RenderImage,
    RenderOnce, ScrollEvent, Styled as _, Subscription, Task, WeakEntity, Window, div, px,
};
use serde_json::Value;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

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
        let state = window.use_keyed_state(self.id.clone(), cx, OffscreenPageState::new);
        let focus = state.update(cx, |state, cx| {
            state.configure(self.url, self.revision, self.theme, self.background, cx);
            state.on_message = self.on_message;
            state.focus.clone()
        });
        let down = state.clone();
        let up = state.clone();
        div()
            .id(self.id)
            .w_full()
            .h(self.height)
            .flex_none()
            .track_focus(&focus)
            .on_key_down(move |event: &KeyDownEvent, _, cx| {
                down.update(cx, |state, _| state.key(&event.keystroke, true));
                // Ghostex's own shortcuts (Cmd on macOS, Super elsewhere) and Escape still reach
                // the app; every other key belongs to the page while it has focus.
                if !event.keystroke.modifiers.platform && event.keystroke.key != "escape" {
                    cx.stop_propagation();
                }
            })
            .on_key_up(move |event: &KeyUpEvent, _, cx| {
                up.update(cx, |state, _| state.key(&event.keystroke, false));
            })
            .child(page_canvas(state, self.corner_radius))
    }
}

/// The picture and the mouse: bounds come from layout, so the page's size follows the element.
fn page_canvas(state: Entity<OffscreenPageState>, corner_radius: Pixels) -> impl IntoElement {
    let prepaint_state = state.clone();
    gpui::canvas(
        move |bounds, window, cx| {
            let scale = window.scale_factor();
            prepaint_state.update(cx, |state, cx| state.place(bounds, scale, window, cx));
            window.insert_hitbox(bounds, HitboxBehavior::Normal)
        },
        move |bounds, hitbox, window, cx| {
            paint_page(&state, bounds, hitbox, corner_radius, window, cx)
        },
    )
    .size_full()
}

fn paint_page(
    state: &Entity<OffscreenPageState>,
    bounds: Bounds<Pixels>,
    hitbox: Hitbox,
    corner_radius: Pixels,
    window: &mut Window,
    cx: &mut App,
) {
    let (image, cursor) = state.update(cx, |state, _| (state.upload(window), state.cursor));
    if let Some(image) = image {
        let _ = window.paint_image(
            bounds,
            bounds,
            gpui::Corners::all(corner_radius),
            image,
            0,
            false,
        );
    }
    window.set_cursor_style(cursor, &hitbox);

    let point = move |position: gpui::Point<Pixels>| {
        (
            (position.x - bounds.origin.x).as_f32().round() as i32,
            (position.y - bounds.origin.y).as_f32().round() as i32,
        )
    };
    let moved = state.clone();
    let moved_hitbox = hitbox.clone();
    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
        if phase != DispatchPhase::Bubble {
            return;
        }
        let hovered = moved_hitbox.is_hovered(window);
        moved.update(cx, |state, _| {
            let (x, y) = point(event.position);
            let Some(browser) = state.browser.as_ref() else {
                return;
            };
            let modifiers = cef::offscreen_modifiers(&event.modifiers, state.pressed);
            if hovered || state.pressed.is_some() {
                browser.mouse_move(x, y, modifiers, false);
            } else if state.hovered {
                browser.mouse_move(x, y, modifiers, true);
            }
            state.hovered = hovered;
        });
    });
    let pressed = state.clone();
    let pressed_hitbox = hitbox.clone();
    window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
        if phase != DispatchPhase::Bubble || !pressed_hitbox.is_hovered(window) {
            return;
        }
        let Some(button) = offscreen_button(event.button) else {
            return;
        };
        let focus = pressed.read(cx).focus.clone();
        window.focus(&focus, cx);
        pressed.update(cx, |state, _| {
            let (x, y) = point(event.position);
            if let Some(browser) = state.browser.as_ref() {
                // A click focuses the page, as opencode-rune's engine does.
                browser.set_focus(true);
                let modifiers = cef::offscreen_modifiers(&event.modifiers, None);
                browser.mouse_click(x, y, button, false, event.click_count as i32, modifiers);
            }
            state.pressed = Some(button);
            state.click_count = event.click_count as i32;
        });
        cx.stop_propagation();
    });
    let released = state.clone();
    window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
        if phase != DispatchPhase::Bubble {
            return;
        }
        let Some(button) = offscreen_button(event.button) else {
            return;
        };
        released.update(cx, |state, _| {
            if state.pressed != Some(button) {
                return;
            }
            state.pressed = None;
            let (x, y) = point(event.position);
            if let Some(browser) = state.browser.as_ref() {
                let modifiers = cef::offscreen_modifiers(&event.modifiers, None);
                browser.mouse_click(x, y, button, true, state.click_count, modifiers);
            }
        });
    });
    let wheel = state.clone();
    window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
        if phase != DispatchPhase::Bubble || !hitbox.should_handle_scroll(window) {
            return;
        }
        let delta = event.delta.pixel_delta(px(40.0));
        wheel.update(cx, |state, _| {
            let (x, y) = point(event.position);
            if let Some(browser) = state.browser.as_ref() {
                let modifiers = cef::offscreen_modifiers(&event.modifiers, None);
                browser.mouse_wheel(
                    x,
                    y,
                    delta.x.as_f32().round() as i32,
                    delta.y.as_f32().round() as i32,
                    modifiers,
                    false,
                );
            }
        });
        cx.stop_propagation();
    });
}

/// Runs `attempt` until it reaches the app, for the task that tells the element about its page.
/// False when it never did (the element or its window is gone).
///
/// CDXC:CefRuntime 2026-12-09 WHY:
/// A foreground task can be polled while an app update is still running (a nested run loop such as a macOS live resize), and then every update from it fails with "RefCell already borrowed". The page's event task used to stop for good on the first failure, so the slot stopped drawing; it tries again a frame later instead.
async fn retry_while_app_borrowed(
    executor: gpui::BackgroundExecutor,
    mut attempt: impl FnMut() -> bool,
) -> bool {
    for _ in 0..60 {
        if attempt() {
            return true;
        }
        executor.timer(Duration::from_millis(16)).await;
    }
    false
}

fn offscreen_button(button: MouseButton) -> Option<OffscreenMouseButton> {
    match button {
        MouseButton::Left => Some(OffscreenMouseButton::Left),
        MouseButton::Middle => Some(OffscreenMouseButton::Middle),
        MouseButton::Right => Some(OffscreenMouseButton::Right),
        MouseButton::Navigate(_) => None,
    }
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
    /// The frame drawn last (its generation) and its picture in the sprite atlas.
    texture: Option<(u64, Arc<RenderImage>)>,
    cursor: CursorStyle,
    hovered: bool,
    pressed: Option<OffscreenMouseButton>,
    click_count: i32,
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
        let (sender, mut receiver) = futures::channel::mpsc::unbounded::<OffscreenEvent>();
        let sink: cef::OffscreenEventSink = Arc::new(move |event| {
            let _ = sender.unbounded_send(event);
        });
        let events = cx.spawn_in(window, async move |this, cx| {
            while let Some(event) = receiver.next().await {
                let mut event = Some(event);
                let delivered = retry_while_app_borrowed(cx.background_executor().clone(), || {
                    this.update_in(cx, |state, window, cx| {
                        if let Some(event) = event.take() {
                            state.event(event, window, cx);
                        }
                    })
                    .is_ok()
                })
                .await;
                if !delivered {
                    break;
                }
            }
        });
        let focus = cx.focus_handle();
        let subscriptions = vec![
            cx.on_focus_out(&focus, window, |state, _, _, _| {
                if let Some(browser) = state.browser.as_ref() {
                    browser.set_focus(false);
                }
            }),
            // The last picture leaves the sprite atlas with the page.
            cx.on_release(|state, cx| {
                if let Some((_, image)) = state.texture.take() {
                    cx.drop_image(image, None);
                }
            }),
        ];
        Self {
            browser: None,
            url: String::new(),
            revision: 0,
            background: 0,
            theme_json: "{}".to_string(),
            size: None,
            texture: None,
            cursor: CursorStyle::Arrow,
            hovered: false,
            pressed: None,
            click_count: 1,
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

    /// Layout placed the element: make the page, or give it its new size.
    fn place(
        &mut self,
        bounds: Bounds<Pixels>,
        scale: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let width = bounds.size.width.as_f32().round() as i32;
        let height = bounds.size.height.as_f32().round() as i32;
        if width <= 0 || height <= 0 || self.url.is_empty() {
            return;
        }
        if let Some(browser) = self.browser.as_ref() {
            if self.size != Some((width, height, scale)) {
                browser.resize(width, height, scale, (0, 0));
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

    fn key(&mut self, keystroke: &gpui::Keystroke, down: bool) {
        if let Some(browser) = self.browser.as_ref() {
            for event in cef::offscreen_key_events(keystroke, down) {
                browser.key(&event);
            }
        }
    }

    /// The picture to draw: a new `RenderImage` when the page painted since the last frame (the
    /// old one leaves the sprite atlas), otherwise the last one.
    fn upload(&mut self, window: &mut Window) -> Option<Arc<RenderImage>> {
        let browser = self.browser.as_ref()?;
        let view = browser.view();
        view.frames().woken_seen();
        self.cursor = view.cursor();
        if let Some(cef::FrameUpdate::Cpu { frame, .. }) =
            view.frames().take(self.texture.is_none())
        {
            let generation = self
                .texture
                .as_ref()
                .map_or(0, |(generation, _)| *generation)
                + 1;
            if let Some(buffer) =
                image::RgbaImage::from_raw(frame.width, frame.height, frame.bgra.to_vec())
            {
                // RenderImage holds BGRA, which is what CEF paints.
                let image = Arc::new(RenderImage::new(vec![image::Frame::new(buffer)]));
                if let Some((_, previous)) = self.texture.replace((generation, image)) {
                    let _ = window.drop_image(previous);
                }
            }
        }
        self.texture.as_ref().map(|(_, image)| image.clone())
    }
}
