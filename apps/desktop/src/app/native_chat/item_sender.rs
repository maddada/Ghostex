//! Who sent an Inbox item, as the row, its card and the notice card show it, and the way back from
//! the chat it opened (gx-chat-core extras/inbox_sender.rs has the user's words and the rule).

use gpui::{AnyElement, Context, FontWeight, Window, div, prelude::*, px, svg};
use serde_json::{Value, json};

use super::appearance::ChatAppearance;
use super::cursor::ChatCursor as _;
use super::state::NativeChatView;
use super::transcript::text;
use super::work_cards::dock_text_width;

/// The words of the jump, wherever it is offered.
const OPEN_CHAT: &str = "Open the chat";
/// A longer name is cut on a row, and below the least the logo stands alone.
const NAME_MAX: f32 = 170.0;
const NAME_LEAST: f32 = 80.0;
const ICON: f32 = 13.0;
const GAP: f32 = 5.0;
const PAD: f32 = 7.0;

/// The Inbox item a chat was opened from.
#[derive(Clone, Debug)]
pub(crate) struct WayBack {
    /// The chat that lists the item (its sidebar id).
    pub(crate) chat: String,
    pub(crate) key: String,
    pub(crate) title: String,
}

impl WayBack {
    /// What `message` (`openCoordinatorThread`) says to come back to, in the chat it was pressed in.
    pub(crate) fn of(message: &Value, chat: Option<ghostex_gx_core::SessionKey>) -> Option<Self> {
        let back = &message["back"];
        let key = text(back, "key");
        (!key.is_empty()).then_some(())?;
        Some(Self {
            chat: chat?.to_sidebar_session_id(),
            key,
            title: text(back, "title"),
        })
    }
}

/// Whether another chat sent the row and it can be opened.
pub(super) fn has_sender(row: &Value) -> bool {
    row["openThread"].is_object() && row["sender"]["own"] == false
}

/// How wide the sender's name may be on a row that has `room` for the sender: cut when it needs more,
/// 0 for the logo alone.
pub(super) fn sender_name_width(row: &Value, room: f32, p: &ChatAppearance, cx: &gpui::App) -> f32 {
    let whole = dock_text_width(&text(&row["sender"], "title"), 13.0, p, cx).ceil() + 1.0;
    let left = room - (ICON + 2.0 * PAD + GAP);
    if whole.min(NAME_LEAST) > left {
        0.0
    } else {
        whole.min(NAME_MAX).min(left)
    }
}

/// The room the sender takes among a row's buttons with a name of `name`
/// (`sender_name_width`).
pub(super) fn sender_width(name: f32) -> f32 {
    ICON + 2.0 * PAD + if name > 0.0 { GAP + name } else { 0.0 }
}

impl NativeChatView {
    /// Opens the chat that sent `row`, where it sent it; `beside` in a pane of its own (Option or
    /// Alt). What the row stood on (its card, Catch up, the Work panel) closes first.
    pub(super) fn open_sender_chat(
        &mut self,
        row: &Value,
        beside: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !has_sender(row) {
            return;
        }
        let mut open = row["openThread"].clone();
        if beside {
            open["beside"] = json!(true);
        }
        self.close_board_card_menu(cx);
        self.close_dock_ask_modal(cx);
        let catch_up = self.inbox_catch_up()["close"].clone();
        if catch_up.is_object() {
            self.invoke(catch_up, cx);
        }
        self.open_work_target(open, window, cx);
    }

    /// The sender on a row: the agent's logo and the chat's name; without room for it (`name`, `sender_name_width`) the
    /// logo alone, with the name in its tooltip.
    pub(super) fn row_sender(
        &self,
        id: &str,
        row: &Value,
        name_width: f32,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        if !has_sender(row) {
            return None;
        }
        let s = p.scale;
        let name = crate::app::screenshot_mode::masked_string(text(&row["sender"], "title"));
        let tip = format!("{OPEN_CHAT}: {name}");
        let row = row.clone();
        Some(
            div()
                .id(gpui::SharedString::from(format!("inbox-sender:{id}")))
                .role(gpui::Role::Button)
                .aria_label(tip.clone())
                .flex_shrink_0()
                .h(px(22.0 * s))
                .flex()
                .items_center()
                .gap(px(GAP * s))
                .px(px(PAD * s))
                .rounded(px(6.0 * s))
                .text_size(px(13.0 * s))
                .line_height(px(19.0 * s))
                .text_color(p.card_muted)
                .chat_cursor_pointer()
                .hover(|style| {
                    style
                        .bg(p.foreground.opacity(0.08))
                        .text_color(p.foreground)
                })
                .tooltip(move |window, cx| {
                    crate::app::screenshot_mode::tooltip(tip.clone())
                        .keys(super::composer::hotkey_chord(Some("inboxOpenChat")))
                        .build(window, cx)
                })
                .child(sender_logo(&row["sender"], p))
                .when(name_width > 0.0, |chip| {
                    chip.child(div().max_w(px(name_width * s)).truncate().child(name))
                })
                .on_click(
                    cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                        cx.stop_propagation();
                        this.open_sender_chat(&row, event.modifiers().alt, window, cx);
                    }),
                )
                .into_any_element(),
        )
    }

    /// "From", the sender's logo and name, on a card: a click opens its chat where this was sent.
    /// An item of this chat says so and opens nothing.
    pub(super) fn sender_line(
        &self,
        row: &Value,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let sender = &row["sender"];
        if !sender.is_object() {
            return None;
        }
        let s = p.scale;
        let name = crate::app::screenshot_mode::masked_string(text(sender, "title"));
        let opens = has_sender(row);
        let row = row.clone();
        let tip = OPEN_CHAT.to_string();
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(6.0 * s))
                .min_w_0()
                .text_color(p.muted)
                .child(div().flex_shrink_0().child("From"))
                .when(!text(sender, "agent").is_empty(), |line| {
                    line.child(sender_logo(sender, p))
                })
                .child(
                    div()
                        .id("inbox-card-sender")
                        .min_w_0()
                        .truncate()
                        .text_color(p.card_muted)
                        .child(name.clone())
                        .when(opens, |el| {
                            el.role(gpui::Role::Button)
                                .aria_label(format!("{OPEN_CHAT}: {name}"))
                                .chat_cursor_pointer()
                                .hover(|style| style.text_color(p.foreground).underline())
                                .tooltip(move |window, cx| {
                                    crate::app::screenshot_mode::tooltip(tip.clone())
                                        .keys(super::composer::hotkey_chord(Some("inboxOpenChat")))
                                        .build(window, cx)
                                })
                                .on_click(cx.listener(
                                    move |this, event: &gpui::ClickEvent, window, cx| {
                                        cx.stop_propagation();
                                        this.open_sender_chat(
                                            &row,
                                            event.modifiers().alt,
                                            window,
                                            cx,
                                        );
                                    },
                                ))
                        }),
                )
                .into_any_element(),
        )
    }

    /// The Inbox item this chat was opened from; its pill stands at the chat box until it is used or
    /// closed.
    pub(crate) fn set_way_back(&mut self, back: Option<WayBack>, cx: &mut Context<Self>) {
        self.way_back = back;
        cx.notify();
    }

    /// Back from the chat an item opened: its card opens again, or its row is highlighted when it has
    /// none (a Live page). Nothing when it left the Inbox meanwhile.
    pub(crate) fn return_to_inbox_item(&mut self, key: &str, cx: &mut Context<Self>) {
        let rows = self.inbox_rows_shown().0;
        if let Some(at) = rows.iter().position(|row| row["key"] == key) {
            if rows[at]["open"].is_object() && !rows[at]["notice"].is_object() {
                self.board.inbox_focus = Some(at);
                cx.notify();
                return;
            }
        }
        if self.dock_row_of(key).is_some_and(|row| {
            row["note"] == true || row["readOnly"].is_object() || !row["open"].is_object()
        }) {
            self.open_dock_ask_modal_cx(key, cx);
        }
    }

    /// "Back to" the Inbox item, as the first pill over the chat box.
    pub(super) fn way_back_pill(
        &self,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let back = self.way_back.clone()?;
        let s = p.scale;
        let title = crate::app::screenshot_mode::masked_string(back.title.clone());
        let tip = format!("Back to the Inbox item: {title}");
        Some(
            div()
                .id("chat-way-back")
                .tab_index(0)
                .role(gpui::Role::Button)
                .aria_label(tip.clone())
                .flex()
                .items_center()
                .flex_shrink_0()
                .gap(px(5.0 * s))
                .pl(px(7.0 * s))
                .pr(px(3.0 * s))
                .py(px(2.0 * s))
                .rounded_full()
                .border(px(s))
                .border_color(p.foreground.opacity(0.1))
                .text_size(px(13.0 * s))
                .line_height(px(19.0 * s))
                .text_color(p.foreground)
                .whitespace_nowrap()
                .chat_cursor_pointer()
                .focus_visible(|style| style.border_color(p.ring))
                .hover(|style| style.bg(p.foreground.opacity(0.06)))
                .tooltip(move |window, cx| {
                    crate::app::screenshot_mode::tooltip(tip.clone()).build(window, cx)
                })
                .child(super::chat_pills::pill_glyph(
                    "titlebar/arrow-left.svg",
                    p.card_muted,
                    s,
                ))
                .child(
                    div()
                        .font_weight(FontWeight::NORMAL)
                        .child("Back to Inbox item"),
                )
                .child(
                    div()
                        .id("chat-way-back-close")
                        .role(gpui::Role::Button)
                        .aria_label("Close")
                        .size(px(17.0 * s))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .hover(|style| style.bg(p.foreground.opacity(0.08)))
                        .child(
                            svg()
                                .path("titlebar/x.svg")
                                .size(px(11.0 * s))
                                .text_color(p.muted),
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.set_way_back(None, cx);
                        })),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.set_way_back(None, cx);
                    cx.emit(super::state::NativeChatEvent::Host(json!({
                        "type": "sessionChatHostAction",
                        "action": "backToInboxItem",
                        "chat": back.chat,
                        "key": back.key,
                    })));
                }))
                .into_any_element(),
        )
    }
}

fn sender_logo(sender: &Value, p: &ChatAppearance) -> AnyElement {
    let agent = text(sender, "agent");
    let logo = crate::app::helpers::workspace_tab_agent_icon_path(&agent);
    svg()
        .path(logo.unwrap_or("titlebar/message.svg"))
        .flex_shrink_0()
        .size(px(ICON * p.scale))
        .text_color(match logo {
            Some(_) => gpui::rgb(super::option_pills::agent_accent(&agent, p)).into(),
            None => p.card_muted,
        })
        .into_any_element()
}
