//! The browser build's copy of the desktop's `native_chat/catch_up_page.rs`: the Live page
//! Catch up shows inside its centered card, as a frame the page places over its canvas where the
//! card leaves room for it (www/src/catch-up-page.js), since the canvas cannot hold a page.
//!
//! CDXC:Coordinators 2026-12-08 WHY: like the desktop's browser view, the frame sits above
//! everything the canvas draws, so it lives only while the card shows it and goes when the card
//! moves on, closes, or the chat's pane is hidden.

use futures::StreamExt as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement as _, ParentElement as _,
    Styled as _, Task, div, px, svg,
};
use serde_json::{Value, json};
use wasm_bindgen::JsValue;
use wasm_bindgen::closure::Closure;

use super::appearance::ChatAppearance;
use super::state::NativeChatView;
use crate::app::gx_store::PageAsk;

/// The page Catch up shows now.
#[derive(Default)]
pub(super) struct CatchUpPage {
    url: String,
    _submit_closure: Option<Closure<dyn FnMut(JsValue)>>,
    _submit_task: Option<Task<()>>,
}

impl Drop for CatchUpPage {
    fn drop(&mut self) {
        if let Some(closure) = self._submit_closure.as_ref() {
            clear_submit_handler_if_same(closure);
        }
        if !self.url.is_empty() {
            call_page(JsValue::NULL);
        }
    }
}

fn set_submit_handler(handler: Option<&Closure<dyn FnMut(JsValue)>>) {
    let value = handler
        .map(|closure| closure.as_ref().clone())
        .unwrap_or(JsValue::NULL);
    let _ = js_sys::Reflect::set(
        &js_sys::global(),
        &JsValue::from_str("ghostexCatchUpPageSubmit"),
        &value,
    );
}

fn clear_submit_handler_if_same(handler: &Closure<dyn FnMut(JsValue)>) {
    if let Ok(current) = js_sys::Reflect::get(
        &js_sys::global(),
        &JsValue::from_str("ghostexCatchUpPageSubmit"),
    ) {
        if current == *handler.as_ref() {
            set_submit_handler(None);
        }
    }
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
    let query = if query.split('&').any(|pair| pair.starts_with("gx-surface=")) {
        query
    } else {
        format!("{query}&gx-surface=web_catch_up")
    };
    let query = if query.split('&').any(|pair| pair == "gx-bar=1") {
        query
    } else {
        format!("{query}&gx-bar=1")
    };
    let theme = if light { "light" } else { "dark" };
    format!("{path}?{query}#gx-theme={theme}")
}

impl NativeChatView {
    /// The page at `url` for the card: a slot whose place each paint hands to the frame. Resolves
    /// a remote machine's page through `resolve_remote_visual_page_url` (shared with `openLink`),
    /// never loading another computer's loopback address against this computer's gxserver.
    pub(super) fn catch_up_page_element(
        &mut self,
        url: &str,
        light: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if crate::app::collab_guest::guest().is_some() {
            self.drop_catch_up_page(cx);
            return None;
        }
        let resolved = match crate::app::gx_store::resolve_remote_visual_page_url(
            &self.config.machine_id,
            url,
        ) {
            Ok(resolved) => resolved,
            Err(reason) => {
                self.drop_catch_up_page(cx);
                let p = ChatAppearance::current(&self.snapshot);
                let s = p.scale;
                return Some(
                    div()
                        .id("inbox-catch-up-page-disconnected")
                        .size_full()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap(px(6.0 * s))
                        .px(px(24.0 * s))
                        .child(
                            svg()
                                .path("titlebar/file.svg")
                                .size(px(22.0 * s))
                                .text_color(p.card_muted),
                        )
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.foreground)
                                .child("This page is on another computer"),
                        )
                        .child(div().text_color(p.card_muted).child(reason))
                        .into_any_element(),
                );
            }
        };
        self.board.catch_up_page.url = resolved.clone();
        if self.board.catch_up_page._submit_closure.is_none() {
            let (tx, mut rx) = futures::channel::mpsc::unbounded::<Value>();
            let closure = Closure::wrap(Box::new(move |data: JsValue| {
                let get_str = |key: &str| {
                    js_sys::Reflect::get(&data, &JsValue::from_str(key))
                        .ok()
                        .and_then(|v| v.as_string())
                        .unwrap_or_default()
                };
                let seen_only = js_sys::Reflect::get(&data, &JsValue::from_str("seenOnly"))
                    .ok()
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let phase = get_str("phase");
                let page_id = get_str("pageId");
                let error = get_str("error");
                if page_id.is_empty() {
                    return;
                }
                let change = get_str("type") == "ghostexPageChange";
                let action = match phase.as_str() {
                    "pending" if change => json!({
                        "type": "pageChangePending",
                        "pageId": page_id,
                        "title": get_str("title"),
                        "note": get_str("note"),
                        "atMs": js_sys::Date::now() as i64,
                    }),
                    "settled" if change => json!({
                        "type": "pageChangeSettled",
                        "pageId": page_id,
                    }),
                    "failed" if change => json!({
                        "type": "pageChangeFailed",
                        "pageId": page_id,
                        "error": error,
                    }),
                    "pending" => json!({
                        "type": "pageSubmitPending",
                        "pageId": page_id,
                        "seenOnly": seen_only,
                        "atMs": js_sys::Date::now() as i64,
                    }),
                    "settled" => json!({
                        "type": "pageSubmitSettled",
                        "pageId": page_id,
                        "seenOnly": seen_only,
                    }),
                    "failed" => json!({
                        "type": "pageSubmitFailed",
                        "pageId": page_id,
                        "error": error,
                    }),
                    _ => return,
                };
                let _ = tx.unbounded_send(action);
            }) as Box<dyn FnMut(JsValue)>);
            set_submit_handler(Some(&closure));
            self.board.catch_up_page._submit_closure = Some(closure);
            self.board.catch_up_page._submit_task = Some(cx.spawn(async move |this, cx| {
                while let Some(action) = rx.next().await {
                    let ask = match action["type"].as_str() {
                        Some("pageChangePending") => Some(PageAsk::OnItsWay),
                        Some("pageChangeSettled") => Some(PageAsk::Taken),
                        Some("pageChangeFailed") => Some(PageAsk::NotSent),
                        _ => None,
                    };
                    let page_id = action["pageId"].as_str().unwrap_or_default().to_string();
                    let Ok(app) = this.update(cx, |chat, cx| {
                        chat.invoke(action, cx);
                        chat.config.app.clone()
                    }) else {
                        break;
                    };
                    // The Inbox lists every project's pages, whichever chat this one is in.
                    if let Some((ask, app)) = ask.zip(app) {
                        let _ = app.update(cx, |app, cx| {
                            app.gx_store_inbox_page_asked(&page_id, ask, cx);
                        });
                    }
                }
            }));
        }
        let load = page_url(&resolved, light);
        Some(
            div()
                .id("inbox-catch-up-page")
                .size_full()
                .child(
                    gpui::canvas(
                        |_, _, _| {},
                        move |bounds, _, window, _| {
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
                            call_page(request.into());
                        },
                    )
                    .size_full(),
                )
                .into_any_element(),
        )
    }

    /// Hides the frame while Catch up shows a non-page card.
    pub(super) fn hide_catch_up_page(&mut self, cx: &mut Context<Self>) {
        self.drop_catch_up_page(cx);
    }

    /// Takes the visible frame down (the card moved on, closed, or the pane hid). Keeps the submit
    /// listener alive while this chat view lives so any retired iframe finishing its `/answers`
    /// request still delivers `settled` or `failed` back into `gx-chat-core`.
    pub(super) fn drop_catch_up_page(&mut self, _cx: &mut Context<Self>) {
        if !self.board.catch_up_page.url.is_empty() {
            self.board.catch_up_page.url.clear();
            call_page(JsValue::NULL);
        }
    }

    /// Cmd+F over Catch up's page: the page is a frame the browser itself finds in (its own
    /// Cmd+F while the frame has the keyboard), so the chat's find stays the chat's.
    pub(super) fn open_catch_up_page_find(&mut self, _cx: &mut Context<Self>) -> bool {
        false
    }

    /// The desktop's find bar over the page has no web counterpart (`open_catch_up_page_find`).
    pub(super) fn sync_catch_up_find(
        &mut self,
        _window: &mut gpui::Window,
        _cx: &mut Context<Self>,
    ) {
    }

    /// See `sync_catch_up_find`.
    pub(super) fn catch_up_find_key_down(
        &mut self,
        _event: &gpui::KeyDownEvent,
        _window: &mut gpui::Window,
        _cx: &mut Context<Self>,
    ) -> Option<bool> {
        None
    }
}
