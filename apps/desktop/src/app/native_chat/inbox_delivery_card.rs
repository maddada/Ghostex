//! What a thread sent to the Inbox, in its coordinator's chat once the user dealt with it: a bubble
//! with its icon and title, and the time and the check mark below it (thread_bubble.rs). A thread's Live page
//! has the same bubble with a picture of the page once it is answered or seen (page_card.rs).
//!
//! CDXC:Coordinators 2026-12-30 SEE-ALSO: packages/gx-chat-core/src/transcript/inbox_deliveries.rs
//! (the user's decisions, the words and the icons) and
//! apps/mobile/app/src/chat/native/transcript/InboxDelivery.tsx (the phone's card).

use super::{
    appearance::ChatAppearance, cursor::ChatCursor as _, state::NativeChatView, thread_bubble,
    transcript::text,
};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, px, svg,
};
use serde_json::{Value, json};

const TITLE_LINE_HEIGHT: f32 = 21.0;
const ICON_SIZE: f32 = 16.0;
const CHECK_SIZE: f32 = 13.0;

/// One card.
pub(super) struct Delivery {
    pub key: String,
    pub icon: &'static str,
    /// Which part of the Inbox it went to and what it is, over the icon.
    pub tooltip: String,
    pub title: String,
    /// What the user did with it, over the check mark; empty while it waits and for finished work.
    pub happened: String,
    /// When it stands in the chat, below it.
    pub time: String,
    /// A page's picture and how wide it is to its height.
    pub picture: Option<(std::sync::Arc<gpui::Image>, f32)>,
    pub menu: Vec<Value>,
    pub opens: thread_bubble::Opens,
}

fn icon_path(name: &str) -> &'static str {
    match name {
        "circle-dot" => "titlebar/circle-dot.svg",
        "checklist" => "titlebar/checklist.svg",
        "shield-alert" => "titlebar/shield-alert.svg",
        "git-pull-request" => "titlebar/git-pull-request.svg",
        "file" => "titlebar/file.svg",
        "bulb" => "titlebar/bulb.svg",
        "eye" => "titlebar/eye.svg",
        "circle-minus-filled" => "titlebar/circle-minus-filled.svg",
        _ => "titlebar/checkbox.svg",
    }
}

impl NativeChatView {
    pub(super) fn inbox_card(
        &self,
        delivery: Delivery,
        open: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let Delivery {
            key,
            icon,
            tooltip,
            title,
            happened,
            time,
            picture,
            menu,
            opens,
        } = delivery;
        self.delivered_timed.set(true);
        let settled = !happened.is_empty();
        let label = [tooltip.as_str(), title.as_str(), happened.as_str()]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(", ");
        let words = self.find_label(&format!("inbox-delivery:{key}"), title);
        let more = self.hover_menu_button(&key, &menu, p, cx);
        let check = settled.then(|| {
            mark(
                format!("inbox-delivery-check:{key}"),
                "titlebar/circle-check-filled.svg",
                CHECK_SIZE,
                super::page_answers::answered_color(p),
                happened,
                s,
            )
        });
        let icon = mark(
            format!("inbox-delivery-kind:{key}"),
            icon,
            ICON_SIZE,
            p.card_muted,
            tooltip,
            s,
        );
        let words = div()
            .text_size(px(super::chat_text_look::PROSE_SIZE * s))
            .line_height(px(TITLE_LINE_HEIGHT * s))
            .text_color(p.foreground)
            .child(words)
            .into_any_element();
        let width = picture.is_some().then(thread_bubble::picture_width);
        let bubble = thread_bubble::frame(width, opens, p)
            .id(SharedString::from(format!("inbox-delivery:{key}")))
            .aria_label(SharedString::from(label))
            .when(opens != thread_bubble::Opens::Nothing, |bubble| {
                thread_bubble::pressable(bubble, p)
                    .on_click(cx.listener(move |this, _, window, cx| open(this, window, cx)))
            })
            .children(picture.map(|(image, aspect)| thread_bubble::picture(image, aspect, p)))
            .child(thread_bubble::words(Some(icon), words, opens, p))
            .into_any_element();
        div()
            .id(SharedString::from(format!("inbox-delivery-row:{key}")))
            .min_w_0()
            .when(!menu.is_empty(), |row| {
                row.on_hover(self.page_card_hover(&key, cx)).on_mouse_down(
                    gpui::MouseButton::Right,
                    cx.listener(move |chat, event: &gpui::MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        chat.show_page_card_menu(menu.clone(), event.position, window, cx);
                    }),
                )
            })
            .child(thread_bubble::with_time(&key, bubble, time, check, more, p))
            .into_any_element()
    }

    /// A delivery's row (`systemCard` `inbox-delivery`).
    pub(super) fn inbox_delivery_card(
        &self,
        id: &str,
        message: &Value,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        let card = &message["systemCard"];
        let session = message["delivered"]["card"]["pill"]["session"].clone();
        let title = text(card, "title");
        let mut menu = Vec::new();
        if session.is_object() {
            menu.push(json!({
                "label": "Open thread",
                "iconPath": "titlebar/message-circle.svg",
                "command": open_thread(&session),
            }));
        }
        menu.push(json!({
            "label": "Copy title",
            "iconPath": "titlebar/copy.svg",
            "command": {"type": "copyText", "text": title},
        }));
        let (item, page, link) = (
            text(card, "itemId"),
            card["page"].clone(),
            text(card, "link"),
        );
        let opens = if !link.is_empty() {
            thread_bubble::Opens::PullRequest
        } else if page["url"].is_string() {
            thread_bubble::Opens::Here(thread_bubble::OPEN_PAGE)
        } else if self.dock_key_of_item(&item).is_some() {
            thread_bubble::Opens::Here("Open it in the Inbox")
        } else if session.is_object() {
            thread_bubble::Opens::Here(thread_bubble::OPEN_CHAT)
        } else {
            thread_bubble::Opens::Nothing
        };
        self.inbox_card(
            Delivery {
                key: id.to_string(),
                icon: icon_path(&text(card, "icon")),
                tooltip: text(card, "tooltip"),
                title,
                happened: text(card, "happened"),
                time: text(&message["delivered"], "time"),
                picture: None,
                menu,
                opens,
            },
            move |chat, _, cx| {
                if link.is_empty() {
                    chat.open_delivery(&item, &page, &session, cx);
                } else {
                    chat.invoke(
                        json!({"type": "openMarkdownLink", "href": link, "external": false}),
                        cx,
                    );
                }
            },
            p,
            cx,
        )
    }

    /// Opens what was delivered: its Live page, its card in the Inbox while the Inbox still has it,
    /// else the thread that sent it.
    fn open_delivery(&mut self, item: &str, page: &Value, session: &Value, cx: &mut Context<Self>) {
        if let Some(url) = page["url"].as_str() {
            let id = page["id"].as_str().map(str::to_string);
            self.open_page_card(url.to_string(), text(page, "title"), None, id, cx);
        } else if let Some(key) = self.dock_key_of_item(item) {
            self.open_dock_ask_modal_cx(&key, cx);
        } else if session.is_object() {
            self.invoke(open_thread(session), cx);
        }
    }
}

pub(super) fn open_thread(session: &Value) -> Value {
    json!({
        "type": "openAgentSession",
        "serverId": session["serverId"],
        "projectId": session["projectId"],
        "sessionId": session["sessionId"],
    })
}

/// A small icon with its own words on hover.
fn mark(
    id: String,
    icon: &'static str,
    size: f32,
    color: gpui::Hsla,
    words: String,
    s: f32,
) -> AnyElement {
    let words = SharedString::from(words);
    div()
        .id(SharedString::from(id))
        .flex_shrink_0()
        .child(svg().path(icon).size(px(size * s)).text_color(color))
        .tooltip(move |window, cx| {
            crate::app::screenshot_mode::tooltip(words.clone()).build(window, cx)
        })
        .into_any_element()
}
