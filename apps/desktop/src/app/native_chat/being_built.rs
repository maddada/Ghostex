//! The Inbox's Being built row and the list it opens (gx-chat-core `extras::being_built`, the
//! dock's `beingBuilt`): the row sits with Snoozed and Recent; a click opens the list over the
//! chat, inside the chat's own window, above the Inbox card. A page's "Read message" shows the
//! user's whole message in the same panel, drawn by the transcript's own prompt and picture code.
//!
//! CDXC:Coordinators 2026-12-06 SEE-ALSO: the user's decision lives in
//! server/src/coordinators/coming_pages.rs; the phone draws the same list as a sheet
//! (apps/mobile/app/src/chat/native/cards/BeingBuilt.tsx). The list floats inside the window over
//! the theme's blurred artwork (`floating_glass_backdrop`), never a window of its own.

use super::chat_text_look::{PROSE_LINE_HEIGHT, PROSE_SIZE};
use super::work_cards::{DOCK_GAP, DOCK_ROW_PAD_X, dock_group_label, dock_group_line};
use super::{appearance::ChatAppearance, state::NativeChatView, transcript::text};
use crate::app::native_chat::cursor::ChatCursor as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px, svg,
};
use serde_json::Value;

/// The list's widest, and the most of the window's height it takes before it scrolls.
const PANEL_MAX_WIDTH: f32 = 600.0;
const PANEL_HEIGHT_SHARE: f32 = 0.6;

fn state_icon(icon: &str) -> &'static str {
    match icon {
        "half" => "titlebar/circle-half.svg",
        "stop" => "titlebar/player-stop.svg",
        _ => "modals/kit/loader-2.svg",
    }
}

impl NativeChatView {
    /// The dock's Being built row: the tool icon, "Being built" and its count, and a chevron
    /// pointing at the list it opens. With rows `above` it, the groups' hairline runs along its top.
    pub(super) fn work_dock_being_built(
        &self,
        value: &Value,
        above: bool,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let toggle = value["toggle"].clone();
        let open = value["open"] == true;
        div()
            .id("work-dock-being-built")
            .role(gpui::Role::Button)
            .aria_label(text(value, "countLabel").to_string())
            .aria_expanded(open)
            .relative()
            .w_full()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(DOCK_GAP * s))
            .px(px(DOCK_ROW_PAD_X * s))
            .py(px(6.0 * s))
            .rounded(px(8.0 * s))
            .text_color(p.muted)
            .when(open, |row| {
                row.bg(p.foreground.opacity(0.04)).text_color(p.foreground)
            })
            .chat_cursor_pointer()
            .hover(|style| {
                style
                    .bg(p.foreground.opacity(0.04))
                    .text_color(p.foreground)
            })
            .child(
                svg()
                    .path("titlebar/tool.svg")
                    .flex_shrink_0()
                    .size(px(13.0 * s))
                    .text_color(p.card_muted),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(6.0 * s))
                    .child(dock_group_label(&text(value, "label"), p))
                    .child(crate::app::element::count_badge(
                        value["count"].as_u64().unwrap_or(0).to_string(),
                        p.foreground,
                        s,
                    )),
            )
            .child(
                svg()
                    .path("titlebar/chevron-right.svg")
                    .flex_shrink_0()
                    .size(px(12.0 * s))
                    .text_color(p.card_muted),
            )
            .when(above, |row| row.child(dock_group_line(p)))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.invoke(toggle.clone(), cx);
            }))
            .into_any_element()
    }

    /// The open list, drawn over the chat above the Inbox card (its parent, which is `relative`):
    /// a header with the count and an X, then each page, or the message one page was asked in. A
    /// click outside it closes it.
    pub(super) fn being_built_panel(
        &mut self,
        value: &Value,
        window_height: f32,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if value["open"] != true {
            return None;
        }
        let s = p.scale;
        let panel = &value["panel"];
        let close = panel["close"].clone();
        let close_out = close.clone();
        let radius = px(12.0 * s);
        let light = crate::app::helpers::chrome_uses_light_appearance();
        let backdrop = crate::app::helpers::floating_glass_backdrop(
            gpui::Corners::all(radius),
            p.composer_background.opacity(1.0),
            light,
        );
        let reading = &panel["reading"];
        let back = reading["back"].clone();
        let back_button = reading.is_object().then(|| {
            div()
                .id("being-built-back")
                .role(gpui::Role::Button)
                .aria_label(text(reading, "backLabel").to_string())
                .flex_shrink_0()
                .size(px(28.0 * s))
                .ml(px(-8.0 * s))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(6.0 * s))
                .chat_cursor_pointer()
                .hover(|style| style.bg(p.foreground.opacity(0.06)))
                .child(
                    svg()
                        .path("titlebar/chevron-left.svg")
                        .size(px(14.0 * s))
                        .text_color(p.card_muted),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.invoke(back.clone(), cx);
                }))
        });
        let (title, subtitle) = if reading.is_object() {
            (text(reading, "title").to_string(), String::new())
        } else {
            (
                text(panel, "title").to_string(),
                text(panel, "subtitle").to_string(),
            )
        };
        let header = div()
            .w_full()
            .h(px(44.0 * s))
            .flex()
            .items_center()
            .gap(px(8.0 * s))
            .pl(px(14.0 * s))
            .pr(px(8.0 * s))
            .border_b_1()
            .border_color(p.composer_border)
            .when_some(back_button, |header, back| header.child(back))
            .when(!reading.is_object(), |header| {
                header.child(
                    svg()
                        .path("titlebar/tool.svg")
                        .flex_shrink_0()
                        .size(px(14.0 * s))
                        .text_color(p.card_muted),
                )
            })
            .child(
                div()
                    .min_w_0()
                    .when(reading.is_object(), |title| title.flex_1())
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.foreground)
                    .child(title),
            )
            .when(!reading.is_object(), |header| {
                header.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_color(p.card_muted)
                        .child(subtitle),
                )
            })
            .child(
                div()
                    .id("being-built-close")
                    .role(gpui::Role::Button)
                    .aria_label("Close")
                    .size(px(28.0 * s))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.0 * s))
                    .chat_cursor_pointer()
                    .hover(|style| style.bg(p.foreground.opacity(0.06)))
                    .child(
                        svg()
                            .path("titlebar/x.svg")
                            .size(px(14.0 * s))
                            .text_color(p.card_muted),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.invoke(close.clone(), cx);
                    })),
            );
        let list = if reading.is_object() {
            div()
                .id("being-built-reading")
                .w_full()
                .max_h(px(window_height * PANEL_HEIGHT_SHARE))
                .overflow_y_scroll()
                .px(px(14.0 * s))
                .py(px(12.0 * s))
                .child(self.being_built_request(&reading["message"], p, cx))
        } else {
            let entries: Vec<Value> = panel["entries"].as_array().cloned().unwrap_or_default();
            let mut list = div()
                .id("being-built-list")
                .w_full()
                .flex()
                .flex_col()
                .max_h(px(window_height * PANEL_HEIGHT_SHARE))
                .overflow_y_scroll();
            for (index, entry) in entries.iter().enumerate() {
                list = list.child(self.being_built_entry(entry, index, p, cx));
            }
            list
        };
        let body = div()
            .id("being-built-panel")
            .relative()
            .w_full()
            .max_w(px(PANEL_MAX_WIDTH * s))
            .rounded(radius)
            .border_1()
            .border_color(p.composer_border)
            .when(backdrop.is_none(), |panel| {
                panel.bg(p.composer_background.opacity(1.0))
            })
            .shadow_lg()
            .text_size(px(PROSE_SIZE * s))
            .line_height(px(PROSE_LINE_HEIGHT * s))
            .occlude()
            .when_some(backdrop, |panel, backdrop| panel.child(backdrop))
            .child(div().relative().child(header).child(list))
            .on_mouse_down_out(cx.listener(move |this, _, _, cx| {
                this.invoke(close_out.clone(), cx);
            }));
        Some(
            gpui::deferred(
                div()
                    .absolute()
                    .bottom_full()
                    .left_0()
                    .right_0()
                    .mb(px(8.0 * s))
                    .flex()
                    .justify_center()
                    .child(body),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }

    /// One page of the list: its title and where it stands, the user's words, who is making it
    /// and when it was asked, then Restart and Drop on a stopped one.
    fn being_built_entry(
        &self,
        entry: &Value,
        index: usize,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let indent = px(24.0 * s);
        let top = div()
            .w_full()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(10.0 * s))
            .child(
                svg()
                    .path("titlebar/file.svg")
                    .flex_shrink_0()
                    .size(px(14.0 * s))
                    .text_color(p.card_muted),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.foreground)
                    .child(text(entry, "title").to_string()),
            )
            // A page that is simply being built says nothing here: the list's header says it.
            .when(entry["stateShown"] != false, |top| {
                top.child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap(px(6.0 * s))
                        .text_size(px(13.0 * s))
                        .text_color(p.card_muted)
                        .child(
                            svg()
                                .path(state_icon(&text(entry, "stateIcon")))
                                .size(px(13.0 * s))
                                .text_color(p.card_muted),
                        )
                        .child(text(entry, "stateLabel").to_string()),
                )
            });
        let mut meta = div()
            .pl(indent)
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.0 * s))
            .text_size(px(12.5 * s))
            .line_height(px(19.0 * s))
            .text_color(p.card_muted);
        let agent = text(entry, "agent");
        if let Some(asset) = crate::app::helpers::workspace_tab_agent_icon_path(&agent) {
            meta = meta.child(
                svg()
                    .path(asset)
                    .flex_shrink_0()
                    .size(px(12.0 * s))
                    .text_color(super::new_session_welcome::brand_logo_color(&agent, p)),
            );
        }
        meta = meta.child(text(entry, "who"));
        for part in [text(entry, "asked"), text(entry, "why")] {
            if !part.is_empty() {
                meta = meta.child("\u{b7}").child(part.to_string());
            }
        }
        let ask = text(entry, "ask");
        // "Read message" first, then Restart and Drop on a stopped page.
        let buttons: Vec<Value> = entry["read"]
            .is_object()
            .then(|| entry["read"].clone())
            .into_iter()
            .chain(entry["buttons"].as_array().cloned().unwrap_or_default())
            .collect();
        let fills = p.neutral_button_fills();
        div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(4.0 * s))
            .px(px(14.0 * s))
            .py(px(12.0 * s))
            .when(index > 0, |entry| {
                entry.border_t_1().border_color(p.composer_border)
            })
            .child(top)
            .when(!ask.is_empty(), |column| {
                column.child(div().pl(indent).text_color(p.prose).child(ask.to_string()))
            })
            .child(meta)
            .when(!buttons.is_empty(), |column| {
                column.child(
                    div()
                        .pl(indent)
                        .pt(px(4.0 * s))
                        .flex()
                        .gap(px(6.0 * s))
                        .children(buttons.into_iter().enumerate().map(|(at, button)| {
                            use super::appearance::ChatFilledButton as _;
                            let command = button["command"].clone();
                            div()
                                .id(("being-built-button", index * 4 + at))
                                .aria_label(text(&button, "label").to_string())
                                .role(gpui::Role::Button)
                                .h(px(24.0 * s))
                                .px(px(9.0 * s))
                                .flex()
                                .items_center()
                                .rounded(px(6.0 * s))
                                .border_1()
                                .text_size(px(12.5 * s))
                                .text_color(p.foreground)
                                .chat_filled(fills, true)
                                .chat_cursor_pointer()
                                .child(text(&button, "label").to_string())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.invoke(command.clone(), cx);
                                }))
                        })),
                )
            })
            .into_any_element()
    }

    /// The user's message a page was asked in, as the transcript draws a sent message: its
    /// pictures above, then the bubble with the whole text (`prompt_body`, which renders the
    /// Markdown and the pictures it names).
    fn being_built_request(
        &mut self,
        message: &Value,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let id = text(message, "id").to_string();
        let body = text(message, "text").to_string();
        let mut bubble_appearance = p.clone();
        bubble_appearance.prose = p.strengthened(p.primary);
        bubble_appearance.code_text = p.primary;
        let thumbnails = self.user_image_thumbnails(message, p, cx);
        let bubble = (!body.trim().is_empty()).then(|| {
            div()
                .max_w(gpui::relative(0.9))
                .min_w_0()
                .rounded(px(16.0 * s))
                .p(px(12.0 * s))
                .bg(p.user_message)
                .child(self.prompt_body(&id, message, body.clone(), &bubble_appearance, p, cx))
        });
        div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(4.0 * s))
            .when(!p.left_aligned(), |column| column.items_end())
            .children(thumbnails)
            .children(bubble)
            .into_any_element()
    }
}
