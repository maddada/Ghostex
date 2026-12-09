//! The chat extension slot bridge: how a slot page drawn by a windowless browser
//! (`shell/offscreen/`) talks to the app. This file is the renderer half and the names both halves
//! share; the helper binary (`bin/ghostex_gpui_cef_helper.rs`) includes it with `#[path]`, as it
//! does `sidebar_bridge_manifest.rs`, so the app's own render process handler and the helper's run
//! the same code.
//!
//! The page gets `window.ghostexSlotHost` before any of its scripts run:
//! - `ghostexSlotHost.postMessage(json: string) -> bool`: one message to the app. gxserver's
//!   injected bridge sends `{"type":"send","id":…,"data":…}` for `ghostex.send(data)` (and
//!   `setDraft`) and `{"type":"resize","height":…}` for `ghostex.resize(height)`.
//! - `ghostexSlotHost.theme`: the chat's theme as a JSON string
//!   (`{dark, accent, background, foreground, muted, border, font}`), set before load.
//!
//! The app answers by calling `window.__ghostexSlotHostReceive(message)` in the page with
//! `{"type":"reply","id":…,"response":ChatExtensionResponse}` or `{"type":"theme","theme":{…}}`;
//! gxserver's injected bridge defines that function.
//!
//! CDXC:Extensions 2026-12-09 WHY:
//! A slot is a windowless browser, so the existing extension bridge cannot carry it: that bridge is installed at load end (after the page's own scripts ran) and its shim defines a frozen `window.ghostex` of its own, which would clash with the `window.ghostex` gxserver injects into slot pages. A CEF process message from a host object installed in `OnContextCreated` reaches the app before the page's first script, works the same for windowed and windowless browsers, and needs no network route. The browser is marked as a slot page by the `extra_info` it is created with, so no other page ever gets the host object.
//! SEE-ALSO: shell/offscreen/ (the browser half), app/element/offscreen_page.rs,
//! app/native_chat/chat_extension_slots.rs, docs/2026-12-09/chat-extensions/CONTRACT.md
//! ("The slot page bridge"), server/src/extensions/script/ (the injected bridge).
#![allow(dead_code)]

use cef::rc::Rc as _;
use cef::{
    CefString, DictionaryValue, Frame, ImplBrowser as _, ImplDictionaryValue as _, ImplFrame as _,
    ImplListValue as _, ImplProcessMessage as _, ImplV8Context as _, ImplV8Handler,
    ImplV8Value as _, ProcessId, ProcessMessage, V8Handler, V8Propertyattribute, V8Value,
    ValueType, WrapV8Handler, wrap_v8_handler,
};
use std::cell::RefCell;
use std::collections::HashMap;
use std::os::raw::c_int;

/// `extra_info` key that marks a browser as a slot page (a bool).
pub(crate) const SLOT_PAGE_EXTRA_INFO_KEY: &str = "ghostexSlotPage";
/// `extra_info` key holding the theme JSON the page starts with.
pub(crate) const SLOT_THEME_EXTRA_INFO_KEY: &str = "ghostexSlotTheme";
/// Renderer to browser: one string argument, the page's JSON message.
pub(crate) const SLOT_PAGE_MESSAGE_NAME: &str = "ghostex.gpui.slot.message";
/// Browser to renderer: one string argument, the theme JSON the next document starts with.
pub(crate) const SLOT_THEME_MESSAGE_NAME: &str = "ghostex.gpui.slot.theme";
/// The page's host object.
pub(crate) const SLOT_HOST_JS_OBJECT: &str = "ghostexSlotHost";
pub(crate) const SLOT_HOST_POST_MESSAGE_JS_FUNCTION: &str = "postMessage";
pub(crate) const SLOT_HOST_THEME_JS_FIELD: &str = "theme";
/// What the app calls in the page to answer (defined by gxserver's injected bridge).
pub(crate) const SLOT_RECEIVE_JS_FUNCTION: &str = "__ghostexSlotHostReceive";
/// A slot message is a small JSON value; anything bigger is dropped.
pub(crate) const SLOT_PAGE_MESSAGE_MAX_CHARS: usize = 256 * 1024;

thread_local! {
    /// The slot pages this renderer process shows, by browser id, with the theme JSON their next
    /// document starts with.
    static SLOT_BROWSERS: RefCell<HashMap<c_int, String>> = RefCell::new(HashMap::new());
}

/// `RenderProcessHandler::on_browser_created`.
pub(crate) fn slot_browser_created(
    browser: Option<&mut cef::Browser>,
    extra_info: Option<&mut DictionaryValue>,
) {
    let (Some(browser), Some(extra_info)) = (browser, extra_info) else {
        return;
    };
    let key = CefString::from(SLOT_PAGE_EXTRA_INFO_KEY);
    if extra_info.has_key(Some(&key)) == 0 || extra_info.bool(Some(&key)) == 0 {
        return;
    }
    let theme_key = CefString::from(SLOT_THEME_EXTRA_INFO_KEY);
    let theme = if extra_info.has_key(Some(&theme_key)) != 0 {
        CefString::from(&extra_info.string(Some(&theme_key))).to_string()
    } else {
        "{}".to_string()
    };
    SLOT_BROWSERS.with(|browsers| {
        browsers.borrow_mut().insert(browser.identifier(), theme);
    });
}

/// `RenderProcessHandler::on_browser_destroyed`.
pub(crate) fn slot_browser_destroyed(browser: Option<&mut cef::Browser>) {
    if let Some(browser) = browser {
        SLOT_BROWSERS.with(|browsers| {
            browsers.borrow_mut().remove(&browser.identifier());
        });
    }
}

/// `RenderProcessHandler::on_context_created`: a slot page's main frame gets its host object
/// before its first script runs.
pub(crate) fn slot_context_created(
    browser: Option<&mut cef::Browser>,
    frame: Option<&mut Frame>,
    context: Option<&mut cef::V8Context>,
) {
    let (Some(browser), Some(frame), Some(context)) = (browser, frame, context) else {
        return;
    };
    if frame.is_main() == 0 {
        return;
    }
    let Some(theme) =
        SLOT_BROWSERS.with(|browsers| browsers.borrow().get(&browser.identifier()).cloned())
    else {
        return;
    };
    let Some(global) = context.global() else {
        return;
    };
    let Some(mut host) = cef::v8_value_create_object(None, None) else {
        return;
    };
    let mut handler = GhostexSlotHostV8Handler::new();
    let function_name = CefString::from(SLOT_HOST_POST_MESSAGE_JS_FUNCTION);
    let Some(mut post_message) =
        cef::v8_value_create_function(Some(&function_name), Some(&mut handler))
    else {
        return;
    };
    host.set_value_bykey(
        Some(&function_name),
        Some(&mut post_message),
        V8Propertyattribute::default(),
    );
    if let Some(mut theme) = cef::v8_value_create_string(Some(&CefString::from(theme.as_str()))) {
        host.set_value_bykey(
            Some(&CefString::from(SLOT_HOST_THEME_JS_FIELD)),
            Some(&mut theme),
            V8Propertyattribute::default(),
        );
    }
    global.set_value_bykey(
        Some(&CefString::from(SLOT_HOST_JS_OBJECT)),
        Some(&mut host),
        V8Propertyattribute::default(),
    );
}

/// `RenderProcessHandler::on_process_message_received`: the theme a slot page's next document
/// starts with. Returns true when the message was this bridge's.
pub(crate) fn slot_render_process_message(
    browser: Option<&mut cef::Browser>,
    message: &ProcessMessage,
) -> bool {
    if CefString::from(&message.name()).to_string() != SLOT_THEME_MESSAGE_NAME {
        return false;
    }
    let Some(browser) = browser else {
        return true;
    };
    let theme = message
        .argument_list()
        .filter(|arguments| arguments.size() == 1 && arguments.get_type(0) == ValueType::STRING)
        .map(|arguments| CefString::from(&arguments.string(0)).to_string());
    if let Some(theme) = theme {
        SLOT_BROWSERS.with(|browsers| {
            if let Some(saved) = browsers.borrow_mut().get_mut(&browser.identifier()) {
                *saved = theme;
            }
        });
    }
    true
}

wrap_v8_handler! {
    struct GhostexSlotHostV8Handler;

    impl V8Handler {
        fn execute(
            &self,
            name: Option<&CefString>,
            _object: Option<&mut V8Value>,
            arguments: Option<&[Option<V8Value>]>,
            retval: Option<&mut Option<V8Value>>,
            _exception: Option<&mut CefString>,
        ) -> c_int {
            if name.map(CefString::to_string).as_deref() != Some(SLOT_HOST_POST_MESSAGE_JS_FUNCTION) {
                return 0;
            }
            let payload = arguments
                .and_then(|arguments| arguments.first())
                .and_then(Option::as_ref)
                .filter(|argument| argument.is_string() != 0)
                .map(|argument| CefString::from(&argument.string_value()).to_string());
            let sent = payload.is_some_and(|payload| send_slot_page_message(&payload));
            if let Some(retval) = retval {
                *retval = cef::v8_value_create_bool(c_int::from(sent));
            }
            1
        }
    }
}

fn send_slot_page_message(payload: &str) -> bool {
    if payload.chars().count() > SLOT_PAGE_MESSAGE_MAX_CHARS {
        return false;
    }
    let Some(context) = cef::v8_context_get_current_context() else {
        return false;
    };
    let Some(frame) = context.frame() else {
        return false;
    };
    if frame.is_main() == 0 {
        return false;
    }
    let Some(mut message) =
        cef::process_message_create(Some(&CefString::from(SLOT_PAGE_MESSAGE_NAME)))
    else {
        return false;
    };
    let Some(arguments) = message.argument_list() else {
        return false;
    };
    arguments.set_size(1);
    arguments.set_string(0, Some(&CefString::from(payload)));
    frame.send_process_message(ProcessId::BROWSER, Some(&mut message));
    true
}
