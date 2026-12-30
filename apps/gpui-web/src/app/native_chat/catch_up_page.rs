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
use super::card_deck::CardDeck as _;
use super::state::NativeChatView;
use crate::app::page_change_box::{
    ChangeBoxSlot, ChangeBoxState, ChangePage, PageChangeHost, is_change_box_message,
};
use crate::app::web_page::{self, call_global, page_id, page_url};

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
}

impl PageChangeHost for NativeChatView {
    fn change_box(&mut self) -> &mut ChangeBoxSlot {
        &mut self.board.catch_up_page.change_box
    }

    fn tell_page(&mut self, state: ChangeBoxState, _: &mut Context<Self>) {
        web_page::tell(state);
    }

    /// Nothing to do: the chat was told the page is being changed (`tell_page_change`), and Catch
    /// up goes on to its next card.
    fn close_asked_page(&mut self, _: &mut Context<Self>) {}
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
    call_global("ghostexPageSaidHere", &[said.into()]);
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
            web_page::take_down(web_page::CHAT);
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
                let get_flag = |key: &str| {
                    js_sys::Reflect::get(&data, &JsValue::from_str(key))
                        .ok()
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false)
                };
                let seen_only = get_flag("seenOnly");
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
                        "leftOpen": get_flag("leftOpen"),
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
                    let sent = matches!(
                        action["type"].as_str(),
                        Some("pageSubmitPending" | "pageChangePending")
                    );
                    let told = this.update(cx, |chat, cx| {
                        // As on the desktop (`catch_up_page_answered`): the card goes on, also when
                        // the page in it had moved on to a newer version than the card is for.
                        if sent {
                            chat.invoke(json!({ "type": "inboxCatchUp", "op": "sent" }), cx);
                        }
                        chat.invoke(action, cx)
                    });
                    if told.is_err() {
                        break;
                    }
                }
            }));
        }
        let load = page_url(&resolved, light);
        let card = web_page::InCard::new(web_page::CHAT, &load, light, self.look_mut());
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
                                web_page::place(web_page::CHAT, &load, bounds, &card, window);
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
        if message["type"] == web_page::LOADED {
            self.look_mut().page_is_ready(None);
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
            web_page::take_down(web_page::CHAT);
        }
    }

    /// Whether Catch up offers Find in page: never here, the browser's own finds in it.
    pub(super) fn catch_up_page_on_screen(&self, _: &gpui::App) -> bool {
        false
    }

    /// Cmd+F over Catch up's page: the page is a frame the browser itself finds in (its own
    /// Cmd+F while the frame has the keyboard), so the chat's find stays the chat's.
    pub(super) fn open_catch_up_page_find(&mut self, _cx: &mut Context<Self>) -> bool {
        false
    }

    /// Taking the keyboard back looks for the page's frame itself (focus.rs).
    pub(super) fn close_catch_up_past_preview(&mut self, cx: &mut Context<Self>) {
        let close = self.inbox_catch_up()["close"].clone();
        self.invoke(close, cx);
    }

    pub(super) fn catch_up_page_has_keyboard(&self, _: &gpui::App) -> bool {
        false
    }

    /// Whether the "Ask for changes" box over the page is being typed in.
    pub(super) fn catch_up_page_writes(&self, window: &gpui::Window, cx: &gpui::App) -> bool {
        self.board.catch_up_page.change_box.has_keyboard(window, cx)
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
