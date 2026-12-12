//! A GBot's desk above its chat (`gbotDesk`, packages/gx-chat-core/src/extras/gbot_desk.rs): one
//! strip with the bot's face, what it is doing, its next run and its counts, which a click opens
//! into the desk's sections (open work, routines, recent, memory, files). The core words every
//! row; this draws them.
//!
//! CDXC:GBots 2026-12-11 DECISION in server/src/gbots/desk.rs (the Desk view).
//! SEE-ALSO: apps/mobile/app/src/chat/native/cards/GbotDesk.tsx (the phone's same desk).

use super::{appearance::ChatAppearance, state::NativeChatView};
use crate::app::native_chat::cursor::ChatCursor as _;
use crate::app::native_sidebar::gbots_rows::GbotLook;
use ghostex_gx_chat_core::extras::gbot_desk::{DeskRow, DeskSection, GbotDesk};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, div, px, rgb, svg,
};
use serde_json::json;

/// The strip's height, unscaled.
const STRIP_HEIGHT: f32 = 36.0;
/// The open desk's tallest, before it scrolls.
const DESK_MAX: f32 = 340.0;
/// The open desk's widest column.
const DESK_COLUMN: f32 = 760.0;

fn status_color(status: &str, p: &ChatAppearance) -> Hsla {
    match status {
        "working" => rgb(0xc68a06).into(),
        "waiting" => rgb(0xe5a33a).into(),
        "paused" => p.card_muted.opacity(0.6),
        _ => rgb(0x3fb27f).into(),
    }
}

fn tone_color(tone: &str, p: &ChatAppearance) -> Option<Hsla> {
    match tone {
        "good" => Some(rgb(0x3fb27f).into()),
        "bad" => Some(rgb(0xe5534b).into()),
        "muted" => Some(p.card_muted.opacity(0.5)),
        _ => None,
    }
}

impl NativeChatView {
    /// The desk of this chat's GBot, or `None` in any other chat.
    pub(super) fn gbot_desk(&self, p: &ChatAppearance, cx: &Context<Self>) -> Option<AnyElement> {
        let desk_value = self.snapshot.get("gbotDesk").filter(|v| v.is_object())?;
        let desk: GbotDesk = serde_json::from_value(desk_value.clone()).ok()?;
        let s = p.scale;
        let open = desk.open;
        let color = gpui::Rgba::try_from(desk.color_hex.as_str())
            .map(Hsla::from)
            .unwrap_or_else(|_| rgb(0x9fb0ff).into());
        let face = crate::app::native_sidebar::gbots_space::gbot_face(
            &GbotLook {
                bot_id: desk.bot_id.clone(),
                name: desk.name.clone(),
                color,
                paused: desk.status == "paused",
                face: desk.face.clone(),
                ..GbotLook::default()
            },
            20.0 * s,
        );
        let hairline = p.foreground.opacity(0.08);
        let strip = div()
            .id("chat-gbot-desk-strip")
            .role(gpui::Role::Button)
            .aria_label(format!("{}'s desk: {}", desk.name, desk.status_line))
            .aria_expanded(open)
            .flex_shrink_0()
            .h(px(STRIP_HEIGHT * s))
            .flex()
            .items_center()
            .gap(px(8.0 * s))
            .px(px(12.0 * s))
            .text_size(px(13.0 * s))
            .chat_cursor_pointer()
            .hover(|style| style.bg(p.foreground.opacity(0.03)))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.invoke(json!({ "type": "setGbotDeskOpen", "open": !open }), cx)
            }))
            .child(face)
            .child(
                div()
                    .flex_shrink_0()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.foreground)
                    .child(desk.name.clone()),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .size(px(7.0 * s))
                    .rounded_full()
                    .bg(status_color(&desk.status, p)),
            )
            .child(
                div()
                    .flex_shrink(1.0)
                    .min_w_0()
                    .truncate()
                    .text_color(p.foreground.opacity(0.85))
                    .child(desk.status_line.clone()),
            )
            .when(!desk.next_line.is_empty(), |strip| {
                strip.child(
                    div()
                        .flex_shrink(1.0)
                        .min_w_0()
                        .truncate()
                        .text_color(p.card_muted)
                        .child(format!("· {}", desk.next_line)),
                )
            })
            .child(div().flex_1())
            .when(!desk.counts.is_empty(), |strip| {
                strip.child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(13.0 * s))
                        .text_color(p.card_muted)
                        .child(desk.counts.join(" · ")),
                )
            })
            .child(
                svg()
                    .path(if open {
                        "titlebar/chevron-up.svg"
                    } else {
                        "titlebar/chevron-down.svg"
                    })
                    .size(px(13.0 * s))
                    .flex_shrink_0()
                    .text_color(p.card_muted),
            );
        let body = open.then(|| self.gbot_desk_body(&desk, p, cx));
        Some(
            div()
                .id("chat-gbot-desk")
                .role(gpui::Role::Group)
                .aria_label(format!("{}'s desk", desk.name))
                .flex_shrink_0()
                .flex()
                .flex_col()
                .border_b(px(s))
                .border_color(hairline)
                .child(strip)
                .children(body)
                .into_any_element(),
        )
    }

    fn gbot_desk_body(
        &self,
        desk: &GbotDesk,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let folder = desk.folder.clone();
        div()
            .id("chat-gbot-desk-body")
            .max_h(px(DESK_MAX * s))
            .overflow_y_scroll()
            .border_t(px(s))
            .border_color(p.foreground.opacity(0.06))
            .child(
                div()
                    .mx_auto()
                    .w_full()
                    .max_w(px(DESK_COLUMN * s))
                    .px(px(16.0 * s))
                    .py(px(10.0 * s))
                    .flex()
                    .flex_col()
                    .gap(px(12.0 * s))
                    .when(!desk.role.is_empty(), |body| {
                        body.child(
                            div()
                                .text_size(px(13.0 * s))
                                .text_color(p.card_muted)
                                .child(desk.role.clone()),
                        )
                    })
                    .children(
                        desk.sections
                            .iter()
                            .map(|section| self.gbot_desk_section(section, p, cx)),
                    )
                    .when(!folder.is_empty(), |body| {
                        body.child(
                            div().flex().child(
                                div()
                                    .id("chat-gbot-desk-folder")
                                    .role(gpui::Role::Button)
                                    .aria_label("Open its folder")
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0 * s))
                                    .px(px(8.0 * s))
                                    .h(px(24.0 * s))
                                    .rounded(px(6.0 * s))
                                    .border_1()
                                    .border_color(p.foreground.opacity(0.1))
                                    .text_size(px(13.0 * s))
                                    .text_color(p.foreground.opacity(0.85))
                                    .chat_cursor_pointer()
                                    .hover(|style| style.bg(p.foreground.opacity(0.06)))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.invoke(
                                            json!({ "type": "openMarkdownLink", "href": folder }),
                                            cx,
                                        )
                                    }))
                                    .child(
                                        svg()
                                            .path("titlebar/folder.svg")
                                            .size(px(12.0 * s))
                                            .text_color(p.card_muted),
                                    )
                                    .child("Open folder"),
                            ),
                        )
                    }),
            )
            .into_any_element()
    }

    fn gbot_desk_section(
        &self,
        section: &DeskSection,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let heading = div()
            .flex()
            .items_center()
            .gap(px(6.0 * s))
            .text_size(px(13.0 * s))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(p.card_muted)
            .child(section.title.to_uppercase())
            .when(!section.more.is_empty(), |heading| {
                heading.child(
                    div()
                        .font_weight(FontWeight::NORMAL)
                        .text_color(p.card_muted.opacity(0.8))
                        .child(format!("· {}", section.more)),
                )
            });
        let rows: Vec<AnyElement> = if section.rows.is_empty() {
            vec![
                div()
                    .text_size(px(13.0 * s))
                    .text_color(p.card_muted.opacity(0.8))
                    .child(section.empty.clone())
                    .into_any_element(),
            ]
        } else {
            section
                .rows
                .iter()
                .enumerate()
                .map(|(index, row)| self.gbot_desk_row(&section.id, index, row, p, cx))
                .collect()
        };
        div()
            .flex()
            .flex_col()
            .gap(px(4.0 * s))
            .child(heading)
            .children(rows)
            .into_any_element()
    }

    fn gbot_desk_row(
        &self,
        section: &str,
        index: usize,
        row: &DeskRow,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let path = row.path.clone();
        let opens = !path.is_empty();
        div()
            .id(gpui::SharedString::from(format!(
                "chat-gbot-desk-row:{section}:{index}"
            )))
            .flex()
            .items_start()
            .gap(px(8.0 * s))
            .px(px(6.0 * s))
            .py(px(3.0 * s))
            .rounded(px(6.0 * s))
            .text_size(px(13.0 * s))
            .when(opens, |row| {
                row.role(gpui::Role::Button)
                    .chat_cursor_pointer()
                    .hover(|style| style.bg(p.foreground.opacity(0.05)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.invoke(json!({ "type": "openMarkdownLink", "href": path }), cx)
                    }))
            })
            .child(
                div()
                    .mt(px(7.0 * s))
                    .flex_shrink_0()
                    .size(px(6.0 * s))
                    .rounded_full()
                    .bg(tone_color(&row.tone, p).unwrap_or(p.foreground.opacity(0.18))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .text_color(if row.tone == "muted" {
                                p.card_muted
                            } else {
                                p.foreground.opacity(0.92)
                            })
                            .child(row.title.clone()),
                    )
                    .when(!row.detail.is_empty(), |text| {
                        text.child(
                            div()
                                .text_size(px(13.0 * s))
                                .text_color(p.card_muted)
                                .truncate()
                                .child(row.detail.clone()),
                        )
                    }),
            )
            .when(!row.when.is_empty(), |line| {
                line.child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(13.0 * s))
                        .text_color(p.card_muted)
                        .child(row.when.clone()),
                )
            })
            .into_any_element()
    }
}
