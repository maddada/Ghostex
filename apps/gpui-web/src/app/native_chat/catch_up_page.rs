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
use super::inbox_catch_up::{page_background, page_wash};
use super::state::NativeChatView;
use crate::app::gx_store::PageAsk;
use crate::app::helpers::PageBackdrop;
use crate::app::page_change_box::{
    ChangeBoxSlot, ChangeBoxState, ChangePage, PageChangeHost, is_change_box_message,
};

const CHANGE_BOX_HANDLER: &str = "ghostexCatchUpPageChangeBox";

/// The page Catch up shows now.
#[derive(Default)]
pub(super) struct CatchUpPage {
    url: String,
    _submit_closure: Option<Closure<dyn FnMut(JsValue)>>,
    _submit_task: Option<Task<()>>,
    _change_box_closure: Option<Closure<dyn FnMut(JsValue)>>,
    _change_box_task: Option<Task<()>>,
    /// The page's "Ask for changes" box, under it (app/page_change_box.rs).
    pub(super) change_box: ChangeBoxSlot,
    /// The picture the frame was last given for its background: `Some(None)` for none.
    given_picture: Option<Option<std::sync::Arc<Vec<u8>>>>,
}

impl PageChangeHost for NativeChatView {
    fn change_box(&mut self) -> &mut ChangeBoxSlot {
        &mut self.board.catch_up_page.change_box
    }

    fn tell_page(&mut self, state: ChangeBoxState, _: &mut Context<Self>) {
        call_global("ghostexTellCatchUpPage", &[JsValue::from_str(state.name())]);
    }

    /// Nothing to do: the chat was told the page is being changed (`tell_page_change`), and Catch
    /// up goes on to its next card.
    fn close_asked_page(&mut self, _: &mut Context<Self>) {}
}

fn call_global(name: &str, args: &[JsValue]) -> Option<JsValue> {
    let global = js_sys::global();
    let function = js_sys::Reflect::get(&global, &JsValue::from_str(name)).ok()?;
    wasm_bindgen::JsCast::dyn_ref::<js_sys::Function>(&function)?
        .apply(&JsValue::NULL, &args.iter().collect::<js_sys::Array>())
        .ok()
}

/// The page id in a `/visual/<id>` address, as the desktop's `page_id` reads it.
fn page_id(url: &str) -> Option<String> {
    let id: String = url
        .split_once("/visual/")?
        .1
        .chars()
        .take_while(char::is_ascii_hexdigit)
        .collect();
    (!id.is_empty()).then_some(id)
}

/// gxserver's word on the page (`readVisualPageSource`), from the computer that serves it.
pub(crate) async fn page_status(page: &ChangePage) -> Option<Value> {
    let endpoint = match page.machine_id.as_deref() {
        Some(machine_id) => crate::app::gx_store::cloud_box_endpoint(machine_id),
        None => crate::app::gx_store::web_transport::current_endpoint(),
    }?;
    crate::app::gx_store::web_transport::rpc_envelope(
        &endpoint,
        "/api/readVisualPageSource",
        json!({ "pageId": page.id }),
    )
    .await
    .ok()
}

/// Posts a change request to the page's own address (catch-up-page.js); why it was not taken when
/// it was not.
pub(crate) async fn send_page_change(page: &ChangePage, body: &Value) -> Result<(), String> {
    let base = page.url.split(['?', '#']).next().unwrap_or_default();
    let address = format!("{base}/request-changes");
    let unsent = || "Could not send your change request.".to_string();
    let promise = call_global(
        "ghostexSendPageChange",
        &[
            JsValue::from_str(&address),
            JsValue::from_str(&body.to_string()),
        ],
    )
    .and_then(|answer| wasm_bindgen::JsCast::dyn_into::<js_sys::Promise>(answer).ok())
    .ok_or_else(unsent)?;
    let answer = wasm_bindgen_futures::JsFuture::from(promise)
        .await
        .map_err(|_| unsent())?;
    match answer.as_string().as_deref() {
        Some("") => Ok(()),
        Some(why) => Err(why.to_string()),
        None => Err(unsent()),
    }
}

thread_local! {
    /// Why the last change request of a page never reached gxserver, which has no word of it then.
    static NOT_SENT: std::cell::RefCell<std::collections::HashMap<String, String>> =
        std::cell::RefCell::default();
}

pub(crate) fn not_sent_reason(page_id: &str) -> Option<String> {
    NOT_SENT.with_borrow(|not_sent| not_sent.get(page_id).cloned())
}

/// Keeps `why` for the page's next box and has the page ask for that box when it is on screen;
/// `None` forgets it.
pub(crate) fn note_not_sent(page_id: &str, why: Option<&str>) {
    NOT_SENT.with_borrow_mut(|not_sent| match why {
        Some(why) => {
            not_sent.insert(page_id.to_string(), why.to_string());
        }
        None => {
            not_sent.remove(page_id);
        }
    });
    if why.is_some() {
        call_global(
            "ghostexTellCatchUpPage",
            &[
                JsValue::from_str(ChangeBoxState::NotSent.name()),
                JsValue::from_str(page_id),
            ],
        );
    }
}

/// Says how a change request is going, the way the page's own frame does (`ghostexPageChange`), so
/// the chat and the Inbox hear of both alike.
pub(crate) fn tell_page_change(phase: &str, page_id: &str, title: &str, note: &str, error: &str) {
    let said = js_sys::Object::new();
    for (key, value) in [
        ("type", "ghostexPageChange"),
        ("phase", phase),
        ("pageId", page_id),
        ("title", title),
        ("note", note),
        ("error", error),
    ] {
        let _ = js_sys::Reflect::set(&said, &JsValue::from_str(key), &JsValue::from_str(value));
    }
    call_global("ghostexCatchUpPageSubmit", &[said.into()]);
}

impl Drop for CatchUpPage {
    fn drop(&mut self) {
        if let Some(closure) = self._submit_closure.as_ref() {
            clear_submit_handler_if_same(closure);
        }
        if let Some(closure) = self._change_box_closure.as_ref() {
            let (global, name) = (js_sys::global(), JsValue::from_str(CHANGE_BOX_HANDLER));
            if js_sys::Reflect::get(&global, &name).is_ok_and(|now| now == *closure.as_ref()) {
                let _ = js_sys::Reflect::set(&global, &name, &JsValue::NULL);
            }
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

/// What the page paints behind itself, for `ghostexHostGlass` (server/src/visual_pages/theme.rs).
fn backdrop_js(backdrop: PageBackdrop, light: bool) -> JsValue {
    let css = |color: gpui::Rgba| {
        let part = |value: f32| (value * 255.0).round();
        JsValue::from_str(&format!(
            "rgba({},{},{},{:.3})",
            part(color.r),
            part(color.g),
            part(color.b),
            color.a
        ))
    };
    let said = js_sys::Object::new();
    let set = |key: &str, value: JsValue| {
        let _ = js_sys::Reflect::set(&said, &JsValue::from_str(key), &value);
    };
    match backdrop {
        PageBackdrop::Picture { size, at, tint } => {
            for (key, value) in [
                ("w", size.width),
                ("h", size.height),
                ("x", at.x),
                ("y", at.y),
            ] {
                set(key, JsValue::from_f64(f32::from(value) as f64));
            }
            set("tint", css(tint));
        }
        PageBackdrop::Flat(color) => set("flat", css(color)),
    }
    set(
        "theme",
        JsValue::from_str(if light { "light" } else { "dark" }),
    );
    said.into()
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
    let query = if query.split('&').any(|pair| pair == "gx-change-box=1") {
        query
    } else {
        format!("{query}&gx-change-box=1")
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
        self.board
            .catch_up_page
            .change_box
            .keep_for(page_id(&resolved).as_deref());
        self.listen_for_change_box(cx);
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
        if self.board.catch_up_look.wants_picture() {
            call_global("ghostexCatchUpPageAsked", &[JsValue::from_str(&load)]);
        }
        let glass = self.board.catch_up_look.glass().cloned();
        let picture = glass.as_ref().map(|glass| glass.jpeg.clone());
        let same_picture = match (&self.board.catch_up_page.given_picture, &picture) {
            (Some(Some(given)), Some(picture)) => std::sync::Arc::ptr_eq(given, picture),
            (Some(None), None) => true,
            _ => false,
        };
        if !same_picture {
            use base64::Engine as _;
            let data = picture.as_ref().map_or(String::new(), |jpeg| {
                format!(
                    "data:image/jpeg;base64,{}",
                    base64::engine::general_purpose::STANDARD.encode(jpeg.as_slice())
                )
            });
            call_global("ghostexCatchUpPicture", &[JsValue::from_str(&data)]);
            self.board.catch_up_page.given_picture = Some(picture);
        }
        let shown = self.board.catch_up_look.page_in;
        let backdrop = move |at| {
            PageBackdrop::new(
                glass.as_ref(),
                page_background(light),
                page_wash(light),
                at,
                1.0,
            )
        };
        Some(
            div()
                .id("inbox-catch-up-page")
                .size_full()
                .flex()
                .flex_col()
                .child(
                    div().flex_1().min_h_0().w_full().child(
                        gpui::canvas(
                            |_, _, _| {},
                            move |bounds, _, window, _| {
                                let request = js_sys::Object::new();
                                let set = |key: &str, value: JsValue| {
                                    let _ = js_sys::Reflect::set(
                                        &request,
                                        &JsValue::from_str(key),
                                        &value,
                                    );
                                };
                                set("url", JsValue::from_str(&load));
                                set("x", JsValue::from_f64(f32::from(bounds.origin.x) as f64));
                                set("y", JsValue::from_f64(f32::from(bounds.origin.y) as f64));
                                set("w", JsValue::from_f64(f32::from(bounds.size.width) as f64));
                                set("h", JsValue::from_f64(f32::from(bounds.size.height) as f64));
                                set("backdrop", backdrop_js(backdrop(bounds.origin), light));
                                set("shown", JsValue::from_f64(shown as f64));
                                // The card's own frame, which the page is cut to while it grows.
                                let card = window.content_mask().bounds.intersect(&bounds);
                                set(
                                    "clip",
                                    js_sys::Array::from_iter(
                                        [
                                            card.top() - bounds.top(),
                                            bounds.right() - card.right(),
                                            bounds.bottom() - card.bottom(),
                                            card.left() - bounds.left(),
                                        ]
                                        .map(|edge| JsValue::from_f64(f32::from(edge) as f64)),
                                    )
                                    .into(),
                                );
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
                                        holes.push(&js_sys::Array::from_iter(hole.map(|edge| {
                                            JsValue::from_f64(f32::from(edge) as f64)
                                        })));
                                    }
                                }
                                set("holes", holes.into());
                                call_page(request.into());
                            },
                        )
                        .size_full(),
                    ),
                )
                .children(self.board.catch_up_page.change_box.shown())
                .into_any_element(),
        )
    }

    /// Hears the page on screen ask for its "Ask for changes" box (catch-up-page.js).
    fn listen_for_change_box(&mut self, cx: &mut Context<Self>) {
        if self.board.catch_up_page._change_box_closure.is_some() {
            return;
        }
        let (tx, mut rx) = futures::channel::mpsc::unbounded::<Value>();
        let closure = Closure::wrap(Box::new(move |said: JsValue| {
            if let Some(message) = said
                .as_string()
                .and_then(|said| serde_json::from_str::<Value>(&said).ok())
            {
                let _ = tx.unbounded_send(message);
            }
        }) as Box<dyn FnMut(JsValue)>);
        let _ = js_sys::Reflect::set(
            &js_sys::global(),
            &JsValue::from_str(CHANGE_BOX_HANDLER),
            closure.as_ref(),
        );
        self.board.catch_up_page._change_box_closure = Some(closure);
        self.board.catch_up_page._change_box_task = Some(cx.spawn(async move |this, cx| {
            while let Some(message) = rx.next().await {
                if this
                    .update(cx, |chat, cx| chat.take_change_box_message(&message, cx))
                    .is_err()
                {
                    break;
                }
            }
        }));
    }

    fn take_change_box_message(&mut self, message: &Value, cx: &mut Context<Self>) {
        // The frame loaded its page, so its card may grow (inbox_catch_up/look.rs).
        if message["type"] == "ghostexCatchUpPageLoaded" {
            self.board.catch_up_look.page_is_ready(None);
            self.notify_composer(cx);
            return;
        }
        let url = self.board.catch_up_page.url.clone();
        let Some(id) = page_id(&url) else {
            return;
        };
        if !is_change_box_message(message)
            || message["path"].as_str().and_then(page_id).as_ref() != Some(&id)
        {
            return;
        }
        let machine_id = self.config.machine_id.clone();
        let title = message["title"].as_str().map(str::trim).unwrap_or_default();
        let page = ChangePage {
            id,
            url,
            remote: self.config.remote.clone(),
            machine_id: (!machine_id.is_empty()
                && machine_id != crate::app::gx_chat::LOCAL_MACHINE_ID)
                .then_some(machine_id),
            title: if title.is_empty() { "Page" } else { title }.to_string(),
        };
        crate::app::page_change_box::take_page_message(self, page, message, cx);
    }

    /// Nothing to keep: every paint tells the frame its place in the picture (`backdrop_js`).
    pub(super) fn place_catch_up_backdrop(
        &mut self,
        _at: gpui::Point<gpui::Pixels>,
        _light: bool,
        _cx: &mut Context<Self>,
    ) {
    }

    /// The frame itself moves with its card, so no picture stands in for it.
    pub(super) fn picture_catch_up_page(
        &mut self,
        _cx: &mut Context<Self>,
    ) -> Option<Task<Option<std::sync::Arc<gpui::RenderImage>>>> {
        None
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
            self.board.catch_up_page.change_box.close();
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
