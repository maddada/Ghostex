//! The browser build's copy of the desktop's `native_chat/catch_up_page.rs`: the Live page
//! Catch up shows inside its centered card, as a frame the page places over its canvas where the
//! card leaves room for it (www/src/catch-up-page.js), since the canvas cannot hold a page.
//!
//! CDXC:Coordinators 2026-12-08 WHY: like the desktop's browser view, the frame sits above
//! everything the canvas draws, so it lives only while the card shows it and goes when the card
//! moves on, closes, or the chat's pane is hidden.

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    Styled as _, div,
};
use wasm_bindgen::JsValue;

use super::state::NativeChatView;

/// The page Catch up shows now.
#[derive(Default)]
pub(super) struct CatchUpPage {
    url: String,
}

fn call_page(request: JsValue) {
    let Ok(place) =
        js_sys::Reflect::get(&js_sys::global(), &JsValue::from_str("ghostexCatchUpPage"))
    else {
        return;
    };
    if let Some(place) = wasm_bindgen::JsCast::dyn_ref::<js_sys::Function>(&place) {
        let _ = place.call1(&JsValue::NULL, &request);
    }
}

fn page_url(url: &str, light: bool) -> String {
    let base = url.split('#').next().unwrap_or(url);
    let (path, query) = base.split_once('?').unwrap_or((base, ""));
    let query = if query.split('&').any(|pair| pair == "gx-page-script=1") {
        query.to_string()
    } else if query.is_empty() {
        "gx-page-script=1".to_string()
    } else {
        format!("{query}&gx-page-script=1")
    };
    let theme = if light { "light" } else { "dark" };
    format!("{path}?{query}#gx-theme={theme}")
}

impl NativeChatView {
    /// The page at `url` for the card: a slot whose place each paint hands to the frame.
    pub(super) fn catch_up_page_element(
        &mut self,
        url: &str,
        light: bool,
        _cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.board.catch_up_page.url = url.to_string();
        let load = page_url(url, light);
        Some(
            div()
                .id("inbox-catch-up-page")
                .size_full()
                .child(
                    gpui::canvas(
                        |_, _, _| {},
                        move |bounds, _, _, _| {
                            let request = js_sys::Object::new();
                            let set = |key: &str, value: JsValue| {
                                let _ =
                                    js_sys::Reflect::set(&request, &JsValue::from_str(key), &value);
                            };
                            set("url", JsValue::from_str(&load));
                            set("x", JsValue::from_f64(f32::from(bounds.origin.x) as f64));
                            set("y", JsValue::from_f64(f32::from(bounds.origin.y) as f64));
                            set("w", JsValue::from_f64(f32::from(bounds.size.width) as f64));
                            set("h", JsValue::from_f64(f32::from(bounds.size.height) as f64));
                            call_page(request.into());
                        },
                    )
                    .size_full(),
                )
                .into_any_element(),
        )
    }

    /// Takes the frame down (the card moved on, closed, or the pane hid).
    pub(super) fn drop_catch_up_page(&mut self, _cx: &mut Context<Self>) {
        if !std::mem::take(&mut self.board.catch_up_page).url.is_empty() {
            call_page(JsValue::NULL);
        }
    }
}
