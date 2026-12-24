//! The frame that shows a Live page over the canvas (www/src/catch-up-page.js), for what in the
//! page leaves room for one: a chat's Catch up (native_chat/catch_up_page.rs) and the Inbox's
//! (native_inbox/run/live_page_web.rs). One shows at a time; each takes down only its own.

use futures::channel::mpsc::{UnboundedReceiver, unbounded};
use gpui::{Bounds, Pixels, Window, px};
use serde_json::Value;
use wasm_bindgen::JsValue;
use wasm_bindgen::closure::Closure;

use crate::app::page_change_box::ChangeBoxState;

/// Whose page the frame shows.
pub(crate) const CHAT: &str = "chat";
pub(crate) const INBOX: &str = "inbox";

/// Every page's word on what became of its answers or change request.
pub(crate) const SAID: &str = "ghostexPageSaid";
/// The Inbox's page asks for its "Ask for changes" box.
pub(crate) const INBOX_CHANGE_BOX: &str = "ghostexInboxPageChangeBox";

pub(crate) fn call_global(name: &str, args: &[JsValue]) -> Option<JsValue> {
    let function = js_sys::Reflect::get(&js_sys::global(), &JsValue::from_str(name)).ok()?;
    wasm_bindgen::JsCast::dyn_ref::<js_sys::Function>(&function)?
        .apply(&JsValue::NULL, &args.iter().collect::<js_sys::Array>())
        .ok()
}

/// The page id in a `/visual/<id>` address, as the desktop's `page_id` reads it.
pub(crate) fn page_id(url: &str) -> Option<String> {
    let id: String = url
        .split_once("/visual/")?
        .1
        .chars()
        .take_while(char::is_ascii_hexdigit)
        .collect();
    (!id.is_empty()).then_some(id)
}

/// The address the frame loads: a page read inside Ghostex, in its theme.
pub(crate) fn page_url(url: &str, light: bool) -> String {
    let base = url.split('#').next().unwrap_or(url);
    let (path, query) = base.split_once('?').unwrap_or((base, ""));
    let mut pairs: Vec<&str> = query.split('&').filter(|pair| !pair.is_empty()).collect();
    for wanted in [
        "gx-page-script=1",
        "gx-surface=web_catch_up",
        "gx-bar=1",
        "gx-change-box=1",
    ] {
        // Another surface's name stays.
        let had = match wanted.strip_suffix("web_catch_up") {
            Some(name) => pairs.iter().any(|pair| pair.starts_with(name)),
            None => pairs.contains(&wanted),
        };
        if !had {
            pairs.push(wanted);
        }
    }
    let theme = if light { "light" } else { "dark" };
    format!("{path}?{}#gx-theme={theme}", pairs.join("&"))
}

/// Shows the page at `load` where a paint put it, with room for what the app draws over it.
pub(crate) fn place(owner: &str, load: &str, bounds: Bounds<Pixels>, window: &Window) {
    let request = js_sys::Object::new();
    let set = |key: &str, value: JsValue| {
        let _ = js_sys::Reflect::set(&request, &JsValue::from_str(key), &value);
    };
    set("url", JsValue::from_str(load));
    set("x", JsValue::from_f64(f32::from(bounds.origin.x) as f64));
    set("y", JsValue::from_f64(f32::from(bounds.origin.y) as f64));
    set("w", JsValue::from_f64(f32::from(bounds.size.width) as f64));
    set("h", JsValue::from_f64(f32::from(bounds.size.height) as f64));
    let holes = js_sys::Array::new();
    for cover in window.native_view_covers() {
        let hole = cover.intersect(&bounds);
        if hole.size.width > px(0.5) && hole.size.height > px(0.5) {
            let hole = [
                hole.left() - bounds.left(),
                hole.top() - bounds.top(),
                hole.right() - bounds.left(),
                hole.bottom() - bounds.top(),
            ];
            holes.push(&js_sys::Array::from_iter(
                hole.map(|edge| JsValue::from_f64(f32::from(edge) as f64)),
            ));
        }
    }
    set("holes", holes.into());
    call_global(
        "ghostexCatchUpPage",
        &[request.into(), JsValue::from_str(owner)],
    );
}

pub(crate) fn take_down(owner: &str) {
    call_global(
        "ghostexCatchUpPage",
        &[JsValue::NULL, JsValue::from_str(owner)],
    );
}

/// Tells the page on screen how its "Ask for changes" box stands.
pub(crate) fn tell(state: ChangeBoxState) {
    call_global("ghostexTellCatchUpPage", &[JsValue::from_str(state.name())]);
}

/// The keyboard back from the frame, when it has it.
pub(crate) fn take_keyboard_back() {
    call_global("ghostexTakeKeyboardBack", &[]);
}

/// What the page's JavaScript calls `name` with, until this is dropped.
pub(crate) struct Listener {
    name: &'static str,
    closure: Closure<dyn FnMut(JsValue)>,
}

impl Drop for Listener {
    fn drop(&mut self) {
        let (global, name) = (js_sys::global(), JsValue::from_str(self.name));
        if js_sys::Reflect::get(&global, &name).is_ok_and(|now| now == *self.closure.as_ref()) {
            let _ = js_sys::Reflect::set(&global, &name, &JsValue::NULL);
        }
    }
}

/// Hears `name`, whose calls carry their words as JSON.
pub(crate) fn listen(name: &'static str) -> (Listener, UnboundedReceiver<Value>) {
    let (said, heard) = unbounded();
    let closure = Closure::wrap(Box::new(move |words: JsValue| {
        if let Some(words) = words
            .as_string()
            .and_then(|words| serde_json::from_str::<Value>(&words).ok())
        {
            let _ = said.unbounded_send(words);
        }
    }) as Box<dyn FnMut(JsValue)>);
    let _ = js_sys::Reflect::set(
        &js_sys::global(),
        &JsValue::from_str(name),
        closure.as_ref(),
    );
    (Listener { name, closure }, heard)
}
