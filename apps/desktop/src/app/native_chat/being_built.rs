//! The Inbox's Being built group (gx-chat-core `extras::being_built`, the dock's `beingBuilt`):
//! a header with its count beside Snoozed and Recent that folds open in place, its pages under it.
//! A page's "Read message" shows the user's whole message inside the same fold, drawn by the
//! transcript's own prompt and picture code, with a line back to the pages.
//!
//! CDXC:Coordinators 2026-12-07 DECISION:
//! User, of the Being built row: "when i click here please expand this area don't open the pop up for me like this". The row folds open in place like Statuses, Snoozed and Recent (chevron turns, the pages show under it, a click again folds it) instead of opening a list over the chat; the floating list is gone. The fold follows the core's `open`, which the phone reads as its sheet.
//! SEE-ALSO: server/src/coordinators/coming_pages.rs (the pages and the user's first decision), apps/mobile/app/src/chat/native/cards/BeingBuilt.tsx (the phone's sheet).

use super::work_cards::{DOCK_GAP, DOCK_ROW_PAD_X, dock_group_label, dock_group_line};
use super::{appearance::ChatAppearance, state::NativeChatView, transcript::text};
use crate::app::native_chat::cursor::ChatCursor as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px, svg,
};
use serde_json::Value;

/// The fold's motion key (work_cards.rs `dock_fold`).
const BEING_BUILT_MOTION: &str = "work-dock:being-built";
/// A row's icon and the gap after it: where titles start, so a page's lines sit under its title.
const ICON: f32 = 13.0;

fn state_icon(icon: &str) -> &'static str {
    match icon {
        "half" => "titlebar/circle-half.svg",
        "stop" => "titlebar/player-stop.svg",
        _ => "modals/kit/loader-2.svg",
    }
}

impl NativeChatView {
    /// The dock's Being built group: the tool icon, "Being built" and its count, and a chevron
    /// that turns as it folds open; open, its pages follow (or the message one page was asked
    /// in). With rows `above` it, the groups' hairline runs along its top while it is open or
    /// moving, as Snoozed's and Recent's do.
    pub(super) fn work_dock_being_built(
        &mut self,
        value: &Value,
        above: bool,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let s = p.scale;
        let toggle = value["toggle"].clone();
        let open = value["open"] == true;
        let (motion, turn) = self.dock_fold(BEING_BUILT_MOTION, open, cx);
        let line_above = above && (open || motion.is_some());
        let header = div()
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
                    .size(px(ICON * s))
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
                super::disclosure_motion::turned_chevron(turn, false)
                    .flex_shrink_0()
                    .size(px(super::work_cards::DOCK_CHEVRON * s))
                    .text_color(p.card_muted),
            )
            .when(line_above, |header| header.child(dock_group_line(p)))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.invoke(toggle.clone(), cx);
            }));
        let mut out = vec![header.into_any_element()];
        if open || motion.is_some() {
            let panel = &value["panel"];
            let reading = &panel["reading"];
            let body = if reading.is_object() {
                self.being_built_reading(reading, p, cx)
            } else {
                let entries: Vec<Value> = panel["entries"].as_array().cloned().unwrap_or_default();
                let mut body = div().w_full().min_w_0().flex().flex_col();
                for (index, entry) in entries.iter().enumerate() {
                    body = body.child(self.being_built_entry(entry, index, p, cx));
                }
                body.into_any_element()
            };
            out.push(self.disclosure_body_motion(BEING_BUILT_MOTION, motion, 0.0, body));
        }
        out
    }

    /// "Read message" inside the fold: a line with a back arrow and the page's title that returns
    /// to the pages, then the message as the chat draws it.
    fn being_built_reading(
        &mut self,
        reading: &Value,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let back = reading["back"].clone();
        let back_line = div()
            .id("being-built-back")
            .role(gpui::Role::Button)
            .aria_label(text(reading, "backLabel").to_string())
            .w_full()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(DOCK_GAP * s))
            .px(px(DOCK_ROW_PAD_X * s))
            .py(px(6.0 * s))
            .rounded(px(8.0 * s))
            .chat_cursor_pointer()
            .hover(|style| style.bg(p.foreground.opacity(0.04)))
            .child(
                svg()
                    .path("titlebar/chevron-left.svg")
                    .flex_shrink_0()
                    .size(px(ICON * s))
                    .text_color(p.card_muted),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.foreground)
                    .child(text(reading, "title").to_string()),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.invoke(back.clone(), cx);
            }));
        div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .child(back_line)
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .pl(px((DOCK_ROW_PAD_X + ICON + DOCK_GAP) * s))
                    .pr(px(DOCK_ROW_PAD_X * s))
                    .pt(px(2.0 * s))
                    .pb(px(8.0 * s))
                    .child(self.being_built_request(&reading["message"], p, cx)),
            )
            .into_any_element()
    }

    /// One page under the open group: its title, where it stands and its short age, the user's
    /// words, then Read message, and Restart and Drop on a stopped one.
    fn being_built_entry(
        &self,
        entry: &Value,
        index: usize,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let indent = px((ICON + DOCK_GAP) * s);
        let top = div()
            .w_full()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(DOCK_GAP * s))
            .child(
                svg()
                    .path(if text(entry, "kind") == "work" {
                        "titlebar/tool.svg"
                    } else {
                        "titlebar/file.svg"
                    })
                    .flex_shrink_0()
                    .size(px(ICON * s))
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
        // The agent's icon and the short age at the title line's end; the thread's name, the
        // full "asked 33m ago" and why a page stopped are in its tooltip (core `ageTooltip`).
        let agent = text(entry, "agent");
        let age = text(entry, "age");
        let agent_icon = crate::app::helpers::workspace_tab_agent_icon_path(&agent);
        let top = top.when(!age.is_empty() || agent_icon.is_some(), |top| {
            let tooltip = text(entry, "ageTooltip").to_string();
            top.child(
                div()
                    .id(("being-built-age", index))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(5.0 * s))
                    .text_size(px(12.0 * s))
                    .text_color(p.card_muted)
                    .children(agent_icon.map(|asset| {
                        svg()
                            .path(asset)
                            .flex_shrink_0()
                            .size(px(12.0 * s))
                            .text_color(super::new_session_welcome::brand_logo_color(&agent, p))
                    }))
                    .child(age.to_string())
                    .when(!tooltip.is_empty(), |age| {
                        age.tooltip(move |window, cx| {
                            gpui_component::tooltip::Tooltip::new(tooltip.clone()).build(window, cx)
                        })
                    }),
            )
        });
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
            .gap(px(2.0 * s))
            .px(px(DOCK_ROW_PAD_X * s))
            .py(px(6.0 * s))
            .child(top)
            .when(!ask.is_empty(), |column| {
                column.child(div().pl(indent).text_color(p.prose).child(ask.to_string()))
            })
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
