//! The browser build's copy of live_page.rs: the page is a frame over the canvas, in the room the
//! item has (apps/gpui-web/www/src/catch-up-page.js, shared with a chat's Catch up; each takes
//! down only its own frame).

use std::cell::Cell;

use futures::StreamExt as _;
use ghostex_gx_core::SessionKey;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, KeyDownEvent,
    ParentElement as _, Styled as _, Task, Window, div,
};
use gpui_component::v_flex;
use serde_json::Value;

use super::page_bar::PageBar;
use crate::GhostexGpuiApp;
use crate::app::gx_store::PageAsk;
use crate::app::native_chat::card_deck::CardDeck as _;
use crate::app::native_inbox::page::InboxPage;
use crate::app::native_inbox::parts::{at, icon_at};
use crate::app::page_change_box::{
    ChangeBoxSlot, ChangeBoxState, ChangePage, PageChangeHost, is_change_box_message,
};
use crate::app::web_page;
use crate::app::window::native_modal_kit::{ModalPalette, hsla};

#[derive(Default)]
pub(in crate::app::native_inbox) struct LivePage {
    url: String,
    /// The computer that serves it; `None` is this one.
    machine: Option<String>,
    change_box: ChangeBoxSlot,
    _said: Option<(web_page::Listener, Task<()>)>,
}

impl Drop for LivePage {
    fn drop(&mut self) {
        if !self.url.is_empty() {
            web_page::take_down(web_page::INBOX);
        }
    }
}

/// The frame gives the keyboard back when the canvas is asked to take it.
pub(super) fn reclaim_keyboard(_: &Window) {
    web_page::take_keyboard_back();
}

impl PageChangeHost for InboxPage {
    fn change_box(&mut self) -> &mut ChangeBoxSlot {
        &mut self.run_view.live.change_box
    }

    fn tell_page(&mut self, state: ChangeBoxState, _: &mut Context<Self>) {
        web_page::tell(state);
    }

    /// The run goes on by itself: it was told the page is being changed.
    fn close_asked_page(&mut self, _: &mut Context<Self>) {}
}

impl GhostexGpuiApp {
    /// Every Live page that is sent or asked to be changed, in the Inbox or in a chat: its rows
    /// leave the Inbox on the press.
    pub(crate) fn listen_to_live_pages(&mut self, cx: &mut Context<Self>) {
        thread_local!(static LISTENS: Cell<bool> = const { Cell::new(false) });
        if LISTENS.replace(true) {
            return;
        }
        let (listener, mut said) = web_page::listen(web_page::SAID);
        cx.spawn(async move |this, cx| {
            let _listener = listener;
            while let Some(said) = said.next().await {
                let ask = match said["phase"].as_str() {
                    Some("pending") => PageAsk::OnItsWay,
                    // Some of its questions still wait for the reader, so it stays with those.
                    Some("settled") if said["leftOpen"] == true => PageAsk::NotSent,
                    Some("settled") => PageAsk::Taken,
                    Some("failed") => PageAsk::NotSent,
                    _ => continue,
                };
                let page = said["pageId"].as_str().unwrap_or_default().to_string();
                if page.is_empty() {
                    continue;
                }
                let told = this.update(cx, |app, cx| {
                    app.gx_store_inbox_page_asked(&page, ask, cx);
                    if ask == PageAsk::Taken && said["unchanged"] == true {
                        app.page_answers_unchanged(&page, "", cx);
                    }
                });
                if told.is_err() {
                    return;
                }
            }
        })
        .detach();
    }
}

impl InboxPage {
    /// The page at `url`: a slot whose place each paint hands to the frame.
    pub(super) fn live_page_element(
        &mut self,
        session: &SessionKey,
        url: &str,
        p: &ModalPalette,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let machine = session.machine.remote_id().map(str::to_string);
        let own = machine.as_deref().unwrap_or_default();
        let resolved = match crate::app::gx_store::resolve_remote_visual_page_url(own, url) {
            Ok(resolved) => resolved,
            Err(reason) => {
                self.hide_live_page(cx);
                return Some(away(reason, p));
            }
        };
        self.listen_for_change_box(cx);
        let live = &mut self.run_view.live;
        live.change_box
            .keep_for(web_page::page_id(&resolved).as_deref());
        live.url = resolved.clone();
        live.machine = machine;
        let load = web_page::page_url(&resolved, p.light);
        let card = web_page::InCard::new(web_page::INBOX, &load, p.light, self.look_mut());
        let live = &self.run_view.live;
        Some(
            v_flex()
                .id("inbox-run-page")
                .size_full()
                .child(
                    div().flex_1().min_h_0().w_full().child(
                        gpui::canvas(
                            |_, _, _| {},
                            move |bounds, _, window, _| {
                                web_page::place(web_page::INBOX, &load, bounds, &card, window)
                            },
                        )
                        .size_full(),
                    ),
                )
                .children(live.change_box.shown())
                .into_any_element(),
        )
    }

    /// Hears the page on screen ask for its "Ask for changes" box.
    fn listen_for_change_box(&mut self, cx: &mut Context<Self>) {
        if self.run_view.live._said.is_some() {
            return;
        }
        let (listener, mut said) = web_page::listen(web_page::INBOX_CHANGE_BOX);
        let task = cx.spawn(async move |this, cx| {
            while let Some(said) = said.next().await {
                if this
                    .update(cx, |this, cx| this.take_change_box_message(&said, cx))
                    .is_err()
                {
                    return;
                }
            }
        });
        self.run_view.live._said = Some((listener, task));
    }

    fn take_change_box_message(&mut self, said: &Value, cx: &mut Context<Self>) {
        // The frame loaded its page, so its card may grow.
        if said["type"] == web_page::LOADED {
            self.look_mut().page_is_ready(None);
            cx.notify();
            return;
        }
        let live = &self.run_view.live;
        let Some(id) = web_page::page_id(&live.url) else {
            return;
        };
        if !is_change_box_message(said)
            || said["path"].as_str().and_then(web_page::page_id).as_ref() != Some(&id)
        {
            return;
        }
        let title = said["title"].as_str().map(str::trim).unwrap_or_default();
        let page = ChangePage {
            id,
            url: live.url.clone(),
            remote: None,
            machine_id: live.machine.clone(),
            title: if title.is_empty() { "Page" } else { title }.to_string(),
        };
        crate::app::page_change_box::take_page_message(self, page, said, cx);
    }

    /// Opens the "Ask for changes" box under the page, before the page itself could ask for it.
    pub(super) fn ask_for_change(&mut self, title: &str, cx: &mut Context<Self>) {
        let live = &self.run_view.live;
        let Some(id) = web_page::page_id(&live.url) else {
            return;
        };
        let page = ChangePage {
            id,
            url: live.url.clone(),
            remote: None,
            machine_id: live.machine.clone(),
            title: title.to_string(),
        };
        let asks = serde_json::json!({ "type": "askChanges" });
        crate::app::page_change_box::take_page_message(self, page, &asks, cx);
    }

    /// The page draws its count and its buttons itself.
    pub(super) fn page_bar(&self) -> Option<PageBar> {
        None
    }

    pub(super) fn press_page(&mut self, _: &'static str, _: &mut Context<Self>) {}

    /// Never: the browser's own finds in it.
    pub(super) fn live_page_finds(&self) -> bool {
        false
    }

    pub(super) fn live_page_failed(&self) -> bool {
        false
    }

    pub(super) fn hide_live_page(&mut self, _: &mut Context<Self>) {
        let live = &mut self.run_view.live;
        if !live.url.is_empty() {
            live.url.clear();
            live.change_box.close();
            web_page::take_down(web_page::INBOX);
        }
    }

    /// The change box's own keys; finding in the page is the browser's.
    pub(super) fn live_page_key(
        &mut self,
        _: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<bool> {
        self.live_page_types(window, cx).then_some(false)
    }

    /// A page in a frame shows nothing large (page_script.js runs only in a page of its own).
    pub(super) fn leave_past_preview(
        &mut self,
        cx: &mut Context<Self>,
        leave: impl FnOnce(&mut Self, &mut Context<Self>) + 'static,
    ) {
        leave(self, cx);
    }

    pub(super) fn live_page_types(&self, window: &Window, cx: &gpui::App) -> bool {
        self.run_view.live.change_box.has_keyboard(window, cx)
    }
}

/// A page of a computer that can't be reached from here.
fn away(words: String, p: &ModalPalette) -> AnyElement {
    v_flex()
        .id("inbox-run-page-away")
        .size_full()
        .items_center()
        .justify_center()
        .gap(at(6.0))
        .px(at(24.0))
        .text_size(at(14.0))
        .text_color(hsla(p.muted))
        .child(icon_at("titlebar/file.svg", 22.0, p.muted))
        .child(
            div()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(hsla(p.foreground))
                .child("This page is on another computer"),
        )
        .child(words)
        .into_any_element()
}
