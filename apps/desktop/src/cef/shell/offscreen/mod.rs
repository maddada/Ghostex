//! Windowless (off-screen) browsers: Chromium draws a page into a frame instead of a native child
//! view, and GPUI draws that frame as an ordinary part of its own layout, so menus, popovers and
//! the rest of the app draw over pages like over anything else.
//!
//! `OffscreenView` (render_handler.rs) is what every windowless page shares with the element that
//! draws it: its size, the frames in its `FrameSlot` (frame_slot.rs), its cursor, IME boxes and
//! drags. Input goes in through `OffscreenPageInput` (input.rs, keys.rs). The app's pages are
//! `CefBrowser`s (browser.rs) drawn by app/element/cef_surface.rs; chat extension slots are the
//! `OffscreenBrowser` below, drawn by app/element/offscreen_page.rs. Both paint their frames
//! through app/element/page_frame.rs.
//!
//! CDXC:CefRuntime 2026-12-09 DECISION:
//! With Windowless web views on (cef/windowless_pages.rs, CDXC:CefRuntime 2026-12-10 DECISION there), every CEF page the app shows renders windowless and GPUI draws it in paint order, on every OS: the user asked for "the full thing running on the rune style windowless approach and tested on linux and on macos" after the chat extension slots (quoted in packages/gx-protocol/src/chat_extension.rs) showed menus and popups drawing over windowless pages like over anything else. The Browser view, work area pages, extension pages and modals, sidebar pages, visual pages and docked DevTools are then all windowless (`CefBrowser`, browser.rs), so there are no child views to place, clip, cover with pictures or hide behind menus. Only top-level windows stay windowed: the sign-in popup and the DevTools fallback window. This reverses the 2026-10-11 "no windowless rendering" decision for that setting.
//! With the setting off (the default), only the chat extension slots are windowless (they are new and work only that way, so extensions work either way) and draw CPU frames; every other page stays a windowed child view, as before.
//! SEE-ALSO: cef/offscreen_slot_bridge.rs (a slot page's host object), docs/2026-12-09/chat-extensions/WINDOWLESS.md.

mod frame_rate;
mod frame_slot;
pub(crate) mod gpu_frames;
mod gpu_loss;
mod input;
mod key_routing;
mod keys;
mod page_caret;
mod render_handler;

pub(crate) use frame_rate::*;
pub(crate) use frame_slot::*;
pub(crate) use gpu_loss::{
    gpu_pages_paused, gpu_process_starts, note_child_process_launch, pause_gpu_pages,
    paused_at_gpu_starts, watch_for_repeated_losses,
};
pub(crate) use input::*;
pub(crate) use key_routing::*;
pub(crate) use keys::*;
pub(crate) use page_caret::PageCaret;
pub(crate) use render_handler::*;

use super::*;
use crate::cef::offscreen_slot_bridge::{
    SLOT_PAGE_EXTRA_INFO_KEY, SLOT_PAGE_MESSAGE_MAX_CHARS, SLOT_PAGE_MESSAGE_NAME,
    SLOT_RECEIVE_JS_FUNCTION, SLOT_THEME_EXTRA_INFO_KEY, SLOT_THEME_MESSAGE_NAME,
};
use cef::{PaintElementType, Rect};

/// The profile slot pages use: the app UI's durable global context.
const OFFSCREEN_PROFILE: &str = "session-chat";
const OFFSCREEN_SCRIPT_URL: &str = "ghostex://gpui/offscreen-slot";

/// What a slot page tells its owner. Sent from CEF callbacks, so the sink must only queue.
#[derive(Clone, Debug)]
pub enum OffscreenEvent {
    /// Something the element draws changed: a new frame, the cursor, a drag.
    Frame,
    /// The page sent a message through `ghostexSlotHost.postMessage` (its JSON text).
    Message(String),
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

struct OffscreenShared {
    view: Arc<OffscreenView>,
    sink: OffscreenEventSink,
    /// The origin the page's messages must come from (the URL it was made or last loaded with).
    origin: Mutex<Option<String>>,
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
            self.shared.view.set_cursor(cursor_style_for(type_));
            1
        }

        fn on_tooltip(
            &self,
            _browser: Option<&mut cef::Browser>,
            text: Option<&mut CefString>,
        ) -> c_int {
            self.shared.view.set_tooltip(text.map(|text| text.to_string()));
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

/// Keeps Chromium from opening its right-click menu, a native window, over a windowless page.
pub(crate) fn offscreen_context_menu_handler() -> ContextMenuHandler {
    GhostexOffscreenContextMenuHandler::new()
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
        render_handler: cef::RenderHandler,
        display_handler: DisplayHandler,
        life_span_handler: LifeSpanHandler,
        context_menu_handler: ContextMenuHandler,
        jsdialog_handler: JsdialogHandler,
        load_handler: LoadHandler,
        // Hands back the keys the slot's page did not take (key_routing.rs).
        keyboard_handler: Option<KeyboardHandler>,
    }

    impl Client {
        fn keyboard_handler(&self) -> Option<KeyboardHandler> {
            self.keyboard_handler.clone()
        }

        fn render_handler(&self) -> Option<cef::RenderHandler> {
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
        if gpu_pages_paused() {
            return Err("Web pages are paused until Ghostex restarts.".to_string());
        }
        let view = OffscreenView::new(width, height, scale, crate::cef::windowless_pages());
        let frame_sink = sink.clone();
        view.frames()
            .set_waker(Arc::new(move || frame_sink(OffscreenEvent::Frame)));
        let shared = Arc::new(OffscreenShared {
            view: view.clone(),
            sink,
            origin: Mutex::new(cef_normalized_origin(url)),
        });
        let mut client = GhostexOffscreenClient::new(
            shared.clone(),
            view.render_handler(),
            GhostexOffscreenDisplayHandler::new(shared.clone()),
            GhostexOffscreenLifeSpanHandler::new(),
            GhostexOffscreenContextMenuHandler::new(),
            GhostexOffscreenJsdialogHandler::new(),
            GhostexOffscreenLoadHandler::new(shared.clone()),
            surface_keyboard_handler(false, None, true, None, false),
        );
        // SAFETY: a null parent handle (a pointer or a window id, per OS) means "no parent window";
        // CEF then uses the main screen for monitor information.
        let no_parent: cef::sys::cef_window_handle_t = unsafe { std::mem::zeroed() };
        let window_info = windowless_window_info(no_parent, &view);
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
        view.frame_rate().note_load_activity(&browser);
        Ok(Self {
            browser,
            shared,
            _client: client,
        })
    }

    fn host(&self) -> Option<cef::BrowserHost> {
        self.browser.host()
    }

    /// The page's CEF browser (for the element's `PageTarget`).
    pub fn cef_browser(&self) -> cef::Browser {
        self.browser.clone()
    }

    /// The page's shared state: its frames, cursor and drag.
    pub fn view(&self) -> &Arc<OffscreenView> {
        &self.shared.view
    }

    /// The element's size in DIPs and the window's scale; Chromium paints again at the new size.
    /// False when the page does not take it yet (`OffscreenView::place`).
    pub fn resize(&self, width: i32, height: i32, scale: f32, screen: (i32, i32)) -> bool {
        self.shared.view.place(
            &self.browser,
            PagePlace {
                size: (width, height),
                scale,
                screen,
                display: None,
            },
        )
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
        self.shared
            .view
            .frame_rate()
            .note_load_activity(&self.browser);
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
        self.shared
            .view
            .frame_rate()
            .note_interaction(&self.browser);
    }

    /// Lightweight idle BeginFrame probe (`frame_rate.rs`).
    pub fn idle_probe(&self) {
        self.shared.view.frame_rate().idle_probe(&self.browser);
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

impl OffscreenPageInput for OffscreenBrowser {
    fn page_browser(&self) -> Option<cef::Browser> {
        Some(self.browser.clone())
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
