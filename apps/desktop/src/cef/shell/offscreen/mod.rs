//! Windowless (off-screen) browsers: a page Chromium draws into a pixel buffer instead of a native
//! child view, so GPUI can draw it as an ordinary picture inside its own layout. Used for chat
//! extension slots (app/element/offscreen_page.rs draws one, app/native_chat/chat_extension_slots.rs
//! puts them above the chat box).
//!
//! CDXC:Extensions 2026-12-09 DECISION:
//! The user asked for HTML slots above the chat drawn with windowless Chromium (the decision is quoted in packages/gx-protocol/src/chat_extension.rs), so menus and popups draw over them like any other part of the chat. This reverses the 2026-10-11 "no windowless rendering" decision for these slots only: CEF's windowless rendering is switched on for the runtime (lifecycle.rs), every other page stays a windowed child view, and pictures of pages still come from windowed browsers (page_screenshot.rs).
//!
//! CDXC:Extensions 2026-12-09 WHY:
//! CEF calls the render handler on its UI thread, which is the app's main thread on every OS (the external pump on Linux and Windows, CEF's own loop inside the app's run loop on macOS), but possibly inside a gpui update, so the handlers here only copy pixels into the shared frame store and hand an event to the owner's sink; the owner (the element) wakes gpui from a task. Frames are coalesced: one Frame event is outstanding until the owner calls `frame_seen`.
//! SEE-ALSO: cef/offscreen_slot_bridge.rs (the page's host object), app/element/offscreen_page.rs.

mod input;
mod keys;

pub(crate) use input::*;
pub(crate) use keys::*;

use super::*;
use crate::cef::offscreen_slot_bridge::{
    SLOT_PAGE_EXTRA_INFO_KEY, SLOT_PAGE_MESSAGE_MAX_CHARS, SLOT_PAGE_MESSAGE_NAME,
    SLOT_RECEIVE_JS_FUNCTION, SLOT_THEME_EXTRA_INFO_KEY, SLOT_THEME_MESSAGE_NAME,
};
use cef::{
    ImplRenderHandler, PaintElementType, Rect, RenderHandler, ScreenInfo, WrapRenderHandler,
    wrap_render_handler,
};

/// The frame rate Chromium paints a windowless page at; the owner redraws at most once per paint.
const OFFSCREEN_FRAME_RATE: c_int = 60;
/// The profile slot pages use: the app UI's durable global context.
const OFFSCREEN_PROFILE: &str = "session-chat";
const OFFSCREEN_SCRIPT_URL: &str = "ghostex://gpui/offscreen-slot";

/// What a windowless browser tells its owner. Sent from CEF callbacks, so the sink must only queue.
#[derive(Clone, Debug)]
pub enum OffscreenEvent {
    /// A new frame is in the store (`OffscreenBrowser::frame`).
    Frame,
    /// The page sent a message through `ghostexSlotHost.postMessage` (its JSON text).
    Message(String),
    /// The page wants this cursor over it.
    Cursor(gpui::CursorStyle),
    /// The main frame finished loading.
    LoadEnd,
}

pub type OffscreenEventSink = Arc<dyn Fn(OffscreenEvent) + Send + Sync>;

/// The cursor handle `DisplayHandler::on_cursor_change` takes: cef-rs gives macOS a raw byte
/// pointer and the other systems `cef_cursor_handle_t`, and its handler macros reject `#[cfg]` on a
/// parameter, so the handlers name this alias instead.
#[cfg(target_os = "macos")]
pub(crate) type CefCursorHandle = *mut u8;
#[cfg(not(target_os = "macos"))]
pub(crate) type CefCursorHandle = cef::sys::cef_cursor_handle_t;

/// The latest picture of the page: BGRA, top row first, `width * height * 4` bytes.
#[derive(Clone, Default)]
pub struct OffscreenFrame {
    pub generation: u64,
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

#[derive(Default)]
struct OffscreenStore {
    /// The view's size in DIPs and the device scale the page draws at.
    width: i32,
    height: i32,
    scale: f32,
    frame: OffscreenFrame,
    /// Where a `<select>` popup is drawn over the view, in view pixels.
    popup: Option<Rect>,
}

struct OffscreenShared {
    store: Mutex<OffscreenStore>,
    frame_pending: AtomicBool,
    sink: OffscreenEventSink,
    /// The origin the page's messages must come from (the URL it was made or last loaded with).
    origin: Mutex<Option<String>>,
}

impl OffscreenShared {
    fn store(&self) -> std::sync::MutexGuard<'_, OffscreenStore> {
        self.store
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    fn frame_painted(&self) {
        if !self.frame_pending.swap(true, Ordering::AcqRel) {
            (self.sink)(OffscreenEvent::Frame);
        }
    }
}

fn copy_rect(
    target: &mut [u8],
    target_width: usize,
    target_height: usize,
    source: &[u8],
    source_width: usize,
    source_height: usize,
    rect: &Rect,
    offset: (i32, i32),
) {
    let x0 = rect.x.max(0) as usize;
    let y0 = rect.y.max(0) as usize;
    let x1 = ((rect.x + rect.width).max(0) as usize).min(source_width);
    let y1 = ((rect.y + rect.height).max(0) as usize).min(source_height);
    for y in y0..y1 {
        let target_y = y as i32 + offset.1;
        if target_y < 0 || target_y as usize >= target_height {
            continue;
        }
        let target_x0 = x0 as i32 + offset.0;
        let skip = (-target_x0).max(0) as usize;
        let start_x = x0 + skip;
        let target_start = (target_x0.max(0)) as usize;
        if start_x >= x1 || target_start >= target_width {
            continue;
        }
        let count = (x1 - start_x).min(target_width - target_start);
        let source_offset = (y * source_width + start_x) * 4;
        let target_offset = (target_y as usize * target_width + target_start) * 4;
        target[target_offset..target_offset + count * 4]
            .copy_from_slice(&source[source_offset..source_offset + count * 4]);
    }
}

wrap_render_handler! {
    struct GhostexOffscreenRenderHandler {
        shared: Arc<OffscreenShared>,
    }

    impl RenderHandler {
        fn view_rect(&self, _browser: Option<&mut cef::Browser>, rect: Option<&mut Rect>) {
            if let Some(rect) = rect {
                let store = self.shared.store();
                *rect = Rect { x: 0, y: 0, width: store.width.max(1), height: store.height.max(1) };
            }
        }

        fn screen_info(
            &self,
            _browser: Option<&mut cef::Browser>,
            screen_info: Option<&mut ScreenInfo>,
        ) -> c_int {
            let Some(screen_info) = screen_info else {
                return 0;
            };
            let store = self.shared.store();
            let rect = Rect { x: 0, y: 0, width: store.width.max(1), height: store.height.max(1) };
            screen_info.device_scale_factor = if store.scale > 0.0 { store.scale } else { 1.0 };
            screen_info.depth = 24;
            screen_info.depth_per_component = 8;
            screen_info.rect = rect.clone();
            screen_info.available_rect = rect;
            1
        }

        fn on_popup_show(&self, browser: Option<&mut cef::Browser>, show: c_int) {
            if show == 0 {
                self.shared.store().popup = None;
                // Paint the view again where the popup was.
                if let Some(host) = browser.and_then(|browser| browser.host()) {
                    host.invalidate(PaintElementType::VIEW);
                }
            }
        }

        fn on_popup_size(&self, _browser: Option<&mut cef::Browser>, rect: Option<&Rect>) {
            if let Some(rect) = rect {
                let store = &mut *self.shared.store();
                // The popup's rect is in DIPs; the buffer is in device pixels.
                let scale = if store.scale > 0.0 { store.scale } else { 1.0 };
                store.popup = Some(Rect {
                    x: (rect.x as f32 * scale).round() as i32,
                    y: (rect.y as f32 * scale).round() as i32,
                    width: (rect.width as f32 * scale).round() as i32,
                    height: (rect.height as f32 * scale).round() as i32,
                });
            }
        }

        fn on_paint(
            &self,
            _browser: Option<&mut cef::Browser>,
            type_: PaintElementType,
            dirty_rects: Option<&[Rect]>,
            buffer: *const u8,
            width: c_int,
            height: c_int,
        ) {
            if buffer.is_null() || width <= 0 || height <= 0 {
                return;
            }
            let (width, height) = (width as usize, height as usize);
            // SAFETY: CEF hands a `width * height * 4` BGRA buffer that lives for this call.
            let source = unsafe { std::slice::from_raw_parts(buffer, width * height * 4) };
            {
                let store = &mut *self.shared.store();
                if type_ == PaintElementType::VIEW {
                    let frame = &mut store.frame;
                    let same_size = frame.width as usize == width && frame.height as usize == height;
                    match dirty_rects.filter(|_| same_size) {
                        Some(rects) if !rects.is_empty() => {
                            for rect in rects {
                                copy_rect(&mut frame.bgra, width, height, source, width, height, rect, (0, 0));
                            }
                        }
                        _ => {
                            frame.bgra.clear();
                            frame.bgra.extend_from_slice(source);
                            frame.width = width as u32;
                            frame.height = height as u32;
                        }
                    }
                } else {
                    // A `<select>` popup: drawn over the view where `on_popup_size` put it, clipped to
                    // the view (a list longer than the slot is cut off).
                    let Some(popup) = store.popup.clone() else {
                        return;
                    };
                    let frame = &mut store.frame;
                    let (frame_width, frame_height) = (frame.width as usize, frame.height as usize);
                    if frame.bgra.len() != frame_width * frame_height * 4 {
                        return;
                    }
                    let whole = Rect { x: 0, y: 0, width: width as i32, height: height as i32 };
                    copy_rect(
                        &mut frame.bgra,
                        frame_width,
                        frame_height,
                        source,
                        width,
                        height,
                        &whole,
                        (popup.x, popup.y),
                    );
                }
                store.frame.generation += 1;
            }
            self.shared.frame_painted();
        }
    }
}

wrap_display_handler! {
    struct GhostexOffscreenDisplayHandler {
        shared: Arc<OffscreenShared>,
    }

    impl DisplayHandler {
        fn on_cursor_change(
            &self,
            _browser: Option<&mut cef::Browser>,
            _cursor: CefCursorHandle,
            type_: cef::CursorType,
            _custom_cursor_info: Option<&cef::CursorInfo>,
        ) -> c_int {
            (self.shared.sink)(OffscreenEvent::Cursor(cursor_style_for(type_)));
            1
        }
    }
}

wrap_life_span_handler! {
    struct GhostexOffscreenLifeSpanHandler;

    impl LifeSpanHandler {
        // A slot never opens a window of its own.
        fn on_before_popup(
            &self,
            _browser: Option<&mut cef::Browser>,
            _frame: Option<&mut Frame>,
            _popup_id: c_int,
            _target_url: Option<&CefString>,
            _target_frame_name: Option<&CefString>,
            _target_disposition: WindowOpenDisposition,
            _user_gesture: c_int,
            _popup_features: Option<&PopupFeatures>,
            _window_info: Option<&mut WindowInfo>,
            _client: Option<&mut Option<Client>>,
            _settings: Option<&mut BrowserSettings>,
            _extra_info: Option<&mut Option<DictionaryValue>>,
            _no_javascript_access: Option<&mut c_int>,
        ) -> c_int {
            1
        }
    }
}

wrap_context_menu_handler! {
    struct GhostexOffscreenContextMenuHandler;

    impl ContextMenuHandler {
        // No Chromium menu over a slot: it would open as a native window of its own.
        fn on_before_context_menu(
            &self,
            _browser: Option<&mut cef::Browser>,
            _frame: Option<&mut Frame>,
            _params: Option<&mut ContextMenuParams>,
            model: Option<&mut MenuModel>,
        ) {
            if let Some(model) = model {
                model.clear();
            }
        }
    }
}

wrap_jsdialog_handler! {
    struct GhostexOffscreenJsdialogHandler;

    impl JsdialogHandler {
        // `alert`, `confirm` and `prompt` stay silent in a slot (they would open native dialogs).
        fn on_jsdialog(
            &self,
            _browser: Option<&mut cef::Browser>,
            _origin_url: Option<&CefString>,
            _dialog_type: JsdialogType,
            _message_text: Option<&CefString>,
            _default_prompt_text: Option<&CefString>,
            _callback: Option<&mut JsdialogCallback>,
            suppress_message: Option<&mut c_int>,
        ) -> c_int {
            if let Some(suppress_message) = suppress_message {
                *suppress_message = 1;
            }
            0
        }
    }
}

wrap_load_handler! {
    struct GhostexOffscreenLoadHandler {
        shared: Arc<OffscreenShared>,
    }

    impl LoadHandler {
        fn on_load_end(
            &self,
            _browser: Option<&mut cef::Browser>,
            frame: Option<&mut Frame>,
            _http_status_code: c_int,
        ) {
            if frame.is_some_and(|frame| frame.is_main() != 0) {
                (self.shared.sink)(OffscreenEvent::LoadEnd);
            }
        }
    }
}

wrap_client! {
    struct GhostexOffscreenClient {
        shared: Arc<OffscreenShared>,
        render_handler: RenderHandler,
        display_handler: DisplayHandler,
        life_span_handler: LifeSpanHandler,
        context_menu_handler: ContextMenuHandler,
        jsdialog_handler: JsdialogHandler,
        load_handler: LoadHandler,
    }

    impl Client {
        fn render_handler(&self) -> Option<RenderHandler> {
            Some(self.render_handler.clone())
        }

        fn display_handler(&self) -> Option<DisplayHandler> {
            Some(self.display_handler.clone())
        }

        fn life_span_handler(&self) -> Option<LifeSpanHandler> {
            Some(self.life_span_handler.clone())
        }

        fn context_menu_handler(&self) -> Option<ContextMenuHandler> {
            Some(self.context_menu_handler.clone())
        }

        fn jsdialog_handler(&self) -> Option<JsdialogHandler> {
            Some(self.jsdialog_handler.clone())
        }

        fn load_handler(&self) -> Option<LoadHandler> {
            Some(self.load_handler.clone())
        }

        // A hidden page never raises the Open panel (hidden_page_dialogs.rs); a slot has no window.
        fn dialog_handler(&self) -> Option<cef::DialogHandler> {
            Some(GhostexHiddenPageDialogHandler::new())
        }

        fn on_process_message_received(
            &self,
            _browser: Option<&mut cef::Browser>,
            frame: Option<&mut Frame>,
            source_process: ProcessId,
            message: Option<&mut ProcessMessage>,
        ) -> c_int {
            if source_process != ProcessId::RENDERER {
                return 0;
            }
            let Some(message) = message else {
                return 0;
            };
            if CefString::from(&message.name()).to_string() != SLOT_PAGE_MESSAGE_NAME {
                return 0;
            }
            let Some(frame) = frame.filter(|frame| frame.is_main() != 0) else {
                return 1;
            };
            // Only the page the slot was made for: a document that navigated elsewhere is refused.
            let frame_origin = cef_normalized_origin(&CefString::from(&frame.url()).to_string());
            let allowed = self
                .shared
                .origin
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .clone();
            if frame_origin.is_none() || frame_origin != allowed {
                return 1;
            }
            let Some(arguments) = message.argument_list() else {
                return 1;
            };
            if arguments.size() != 1 || arguments.get_type(0) != ValueType::STRING {
                return 1;
            }
            let payload = CefString::from(&arguments.string(0)).to_string();
            if payload.chars().count() <= SLOT_PAGE_MESSAGE_MAX_CHARS {
                (self.shared.sink)(OffscreenEvent::Message(payload));
            }
            1
        }
    }
}

fn cursor_style_for(cursor: cef::CursorType) -> gpui::CursorStyle {
    use cef::CursorType as C;
    use gpui::CursorStyle as S;
    match cursor {
        C::HAND => S::PointingHand,
        C::IBEAM => S::IBeam,
        C::VERTICALTEXT => S::IBeamCursorForVerticalLayout,
        C::CROSS | C::CELL => S::Crosshair,
        C::MOVE | C::MIDDLEPANNING => S::ClosedHand,
        C::EASTRESIZE | C::WESTRESIZE | C::EASTWESTRESIZE | C::COLUMNRESIZE => S::ResizeLeftRight,
        C::NORTHRESIZE | C::SOUTHRESIZE | C::NORTHSOUTHRESIZE | C::ROWRESIZE => S::ResizeUpDown,
        C::NORTHEASTRESIZE | C::SOUTHWESTRESIZE | C::NORTHEASTSOUTHWESTRESIZE => {
            S::ResizeUpRightDownLeft
        }
        C::NORTHWESTRESIZE | C::SOUTHEASTRESIZE | C::NORTHWESTSOUTHEASTRESIZE => {
            S::ResizeUpLeftDownRight
        }
        C::NOTALLOWED | C::NODROP => S::OperationNotAllowed,
        C::COPY => S::DragCopy,
        C::ALIAS => S::DragLink,
        C::CONTEXTMENU => S::ContextualMenu,
        _ => S::Arrow,
    }
}

/// A windowless page. Dropping it closes the browser.
pub struct OffscreenBrowser {
    browser: cef::Browser,
    shared: Arc<OffscreenShared>,
    _client: Client,
}

impl OffscreenBrowser {
    /// Makes a slot page at `url`, `width` x `height` DIPs drawn at `scale`, on `background`
    /// (ARGB; opaque, so the buffer's alpha never matters), starting with `theme_json` as
    /// `ghostexSlotHost.theme`. Needs the runtime up (`context_initialized`).
    pub fn create(
        url: &str,
        width: i32,
        height: i32,
        scale: f32,
        background: u32,
        theme_json: &str,
        sink: OffscreenEventSink,
    ) -> std::result::Result<Self, String> {
        if !context_initialized() {
            return Err("The browser component is not running yet.".to_string());
        }
        let shared = Arc::new(OffscreenShared {
            store: Mutex::new(OffscreenStore {
                width: width.max(1),
                height: height.max(1),
                scale,
                ..Default::default()
            }),
            frame_pending: AtomicBool::new(false),
            sink,
            origin: Mutex::new(cef_normalized_origin(url)),
        });
        let mut client = GhostexOffscreenClient::new(
            shared.clone(),
            GhostexOffscreenRenderHandler::new(shared.clone()),
            GhostexOffscreenDisplayHandler::new(shared.clone()),
            GhostexOffscreenLifeSpanHandler::new(),
            GhostexOffscreenContextMenuHandler::new(),
            GhostexOffscreenJsdialogHandler::new(),
            GhostexOffscreenLoadHandler::new(shared.clone()),
        );
        // SAFETY: a null parent handle (a pointer or a window id, per OS) means "no parent window";
        // CEF then uses the main screen for monitor information.
        let no_parent: cef::sys::cef_window_handle_t = unsafe { std::mem::zeroed() };
        let window_info = WindowInfo::default().set_as_windowless(no_parent);
        let browser_settings = BrowserSettings {
            windowless_frame_rate: OFFSCREEN_FRAME_RATE,
            background_color: background,
            ..Default::default()
        };
        let mut extra_info = cef::dictionary_value_create()
            .ok_or_else(|| "Could not prepare the slot page.".to_string())?;
        extra_info.set_bool(Some(&CefString::from(SLOT_PAGE_EXTRA_INFO_KEY)), 1);
        extra_info.set_string(
            Some(&CefString::from(SLOT_THEME_EXTRA_INFO_KEY)),
            Some(&CefString::from(theme_json)),
        );
        let mut request_context = cef_request_context_for_profile(OFFSCREEN_PROFILE)
            .map_err(|error| error.to_string())?;
        let browser = cef::browser_host_create_browser_sync(
            Some(&window_info),
            Some(&mut client),
            Some(&CefString::from(url)),
            Some(&browser_settings),
            Some(&mut extra_info),
            Some(&mut request_context),
        )
        .ok_or_else(|| "Chromium did not make the slot page.".to_string())?;
        Ok(Self {
            browser,
            shared,
            _client: client,
        })
    }

    fn host(&self) -> Option<cef::BrowserHost> {
        self.browser.host()
    }

    /// The latest frame when it is newer than `seen` (a generation).
    pub fn frame_since(&self, seen: u64) -> Option<OffscreenFrame> {
        let store = self.shared.store();
        (store.frame.generation != seen && !store.frame.bgra.is_empty())
            .then(|| store.frame.clone())
    }

    /// The owner drew (or will draw) the latest frame: the next paint sends a new Frame event.
    pub fn frame_seen(&self) {
        self.shared.frame_pending.store(false, Ordering::Release);
    }

    /// The element's size in DIPs and the window's scale; Chromium paints again at the new size.
    pub fn resize(&self, width: i32, height: i32, scale: f32) {
        let (resized, rescaled) = {
            let store = &mut *self.shared.store();
            let resized = store.width != width.max(1) || store.height != height.max(1);
            let rescaled = (store.scale - scale).abs() > f32::EPSILON;
            store.width = width.max(1);
            store.height = height.max(1);
            store.scale = scale;
            (resized, rescaled)
        };
        let Some(host) = self.host() else {
            return;
        };
        if rescaled {
            host.notify_screen_info_changed();
        }
        if resized || rescaled {
            host.was_resized();
        }
    }

    /// Loads `url` (a new revision of the slot).
    pub fn load(&self, url: &str) {
        *self
            .shared
            .origin
            .lock()
            .unwrap_or_else(|poison| poison.into_inner()) = cef_normalized_origin(url);
        if let Some(frame) = self.browser.main_frame() {
            frame.load_url(Some(&CefString::from(url)));
        }
    }

    /// Calls the page's `__ghostexSlotHostReceive(message)` with `message_json` (a JSON value).
    pub fn post_to_page(&self, message_json: &str) {
        let Some(frame) = self.browser.main_frame() else {
            return;
        };
        let script = format!(
            "(() => {{ const receive = window.{SLOT_RECEIVE_JS_FUNCTION}; if (typeof receive === 'function') receive({message_json}); }})()"
        );
        frame.execute_java_script(
            Some(&CefString::from(script.as_str())),
            Some(&CefString::from(OFFSCREEN_SCRIPT_URL)),
            1,
        );
    }

    /// A new theme: the next document starts with it as `ghostexSlotHost.theme`, and the page that
    /// is open now gets `{"type":"theme","theme":…}`.
    pub fn set_theme(&self, theme_json: &str) {
        let Some(frame) = self.browser.main_frame() else {
            return;
        };
        if let Some(mut message) =
            cef::process_message_create(Some(&CefString::from(SLOT_THEME_MESSAGE_NAME)))
            && let Some(arguments) = message.argument_list()
        {
            arguments.set_size(1);
            arguments.set_string(0, Some(&CefString::from(theme_json)));
            frame.send_process_message(ProcessId::RENDERER, Some(&mut message));
        }
        self.post_to_page(&format!(r#"{{"type":"theme","theme":{theme_json}}}"#));
    }
}

impl Drop for OffscreenBrowser {
    fn drop(&mut self) {
        if let Some(host) = self.host() {
            host.close_browser(1);
        }
        // As CefBrowser's drop does: never pump inline inside a gpui update; ask for a pump soon.
        platform::schedule_message_pump_work(0);
    }
}
