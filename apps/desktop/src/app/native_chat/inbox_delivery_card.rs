//! What a thread sent to the Inbox, in its coordinator's chat: the line "From <thread>" with the
//! time, and under it a row of its icon and title, whose box shows under the pointer. A thread's
//! Live page has the same line over its window card, and takes the row once it is answered
//! (page_card.rs).
//!
//! CDXC:Coordinators 2026-12-30 SEE-ALSO: packages/gx-chat-core/src/transcript/inbox_deliveries.rs
//! (the user's decisions, the words and the icons) and
//! apps/mobile/app/src/chat/native/transcript/InboxDelivery.tsx (the phone's card).

use super::{
    appearance::ChatAppearance, cards::SINGLE_LINE_CARD, cursor::ChatCursor as _,
    state::NativeChatView, transcript::text,
};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px, svg,
};
use serde_json::{Value, json};

const ROW_HEIGHT: f32 = 30.0;
/// The box under the pointer reaches this far past the icon, which stands at the column's edge.
const ROW_PADDING: f32 = 8.0;
const ICON_SIZE: f32 = 16.0;
const CHECK_SIZE: f32 = 17.0;

/// One card.
pub(super) struct Delivery {
    pub key: String,
    pub icon: &'static str,
    /// Which part of the Inbox it went to and what it is, over the icon.
    pub tooltip: String,
    pub title: String,
    /// What the user did with it, over the check mark; empty while it waits and for finished work.
    pub happened: String,
    pub menu: Vec<Value>,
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

/// `row` under the line that names the thread it came from.
pub(super) fn under_sender_line(line: AnyElement, row: AnyElement) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .w_full()
        .min_w_0()
        .child(line)
        .child(row)
        .into_any_element()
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
            menu,
        } = delivery;
        let settled = !happened.is_empty();
        let label = [tooltip.as_str(), title.as_str(), happened.as_str()]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(", ");
        let words = self.find_label(&format!("inbox-delivery:{key}"), title.clone());
        let layout = words.layout().clone();
        let more = self.hover_menu_button(&key, &menu, p, cx);
        let row = div()
            .id(SharedString::from(format!("inbox-delivery:{key}")))
            .role(gpui::Role::Button)
            .aria_label(SharedString::from(label))
            .flex()
            .items_center()
            .max_w_full()
            .min_w_0()
            .h(px(ROW_HEIGHT * s))
            .gap(px(super::cards::TITLE_ROW_GAP * s))
            .px(px(ROW_PADDING * s))
            .rounded(px(SINGLE_LINE_CARD.radius * s))
            .chat_cursor_pointer()
            .hover(|style| style.bg(super::cards::card_hover_fill(p)))
            .on_click(cx.listener(move |this, _, window, cx| open(this, window, cx)))
            .when(!menu.is_empty(), |card| {
                card.on_hover(self.page_card_hover(&key, cx)).on_mouse_down(
                    gpui::MouseButton::Right,
                    cx.listener(move |chat, event: &gpui::MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        chat.show_page_card_menu(menu.clone(), event.position, window, cx);
                    }),
                )
            })
            .child(mark(
                format!("inbox-delivery-kind:{key}"),
                icon,
                ICON_SIZE,
                p.card_muted,
                tooltip,
                s,
            ))
            .child(
                SINGLE_LINE_CARD
                    .title(div().min_w_0().truncate(), p)
                    .id(SharedString::from(format!("inbox-delivery-title:{key}")))
                    .text_color(if settled { p.card_muted } else { p.foreground })
                    .child(words)
                    .tooltip(move |window, cx| {
                        // Only for a title the card cuts short.
                        if layout.text() == title {
                            return cx.new(|_| gpui::EmptyView).into();
                        }
                        crate::app::screenshot_mode::tooltip(title.clone()).build(window, cx)
                    }),
            )
            .when(settled, |card| {
                card.child(mark(
                    format!("inbox-delivery-check:{key}"),
                    "titlebar/circle-check-filled.svg",
                    CHECK_SIZE,
                    super::page_answers::answered_color(p),
                    happened,
                    s,
                ))
            })
            // Last, so nothing before it moves when it comes.
            .children(more);
        div()
            .flex()
            .min_w_0()
            .mx(px(-ROW_PADDING * s))
            .child(row)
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
        let (item, page) = (text(card, "itemId"), card["page"].clone());
        self.inbox_card(
            Delivery {
                key: id.to_string(),
                icon: icon_path(&text(card, "icon")),
                tooltip: text(card, "tooltip"),
                title,
                happened: text(card, "happened"),
                menu,
            },
            move |chat, _, cx| chat.open_delivery(&item, &page, &session, cx),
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

fn open_thread(session: &Value) -> Value {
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
