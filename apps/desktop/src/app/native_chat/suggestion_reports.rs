//! The rest of a suggestion's card when more than one agent came across it: "Came up 3 times",
//! which folds open to each one's own words, and under it what belongs with it. Everything is
//! inside the one card (the user's decision is in server/src/session_needs_you/
//! suggestion_cards.rs); "Not the same" and Take out make one a suggestion of its own again, and
//! Undo puts it back. The words are the chat core's (gx-chat-core extras/suggestion_reports.rs);
//! the phone draws the same (apps/mobile/app/src/chat/native/cards/SuggestionReports.tsx).

use super::chat_text_look::{PROSE_LINE_HEIGHT, PROSE_SIZE};
use super::dock_ask_modal::title_markdown;
use super::{appearance::ChatAppearance, state::NativeChatView, transcript::text};
use crate::app::native_chat::cursor::ChatCursor as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px, svg,
};
use serde_json::Value;

const META_SIZE: f32 = 12.0;
const META_LINE: f32 = 17.0;

impl NativeChatView {
    /// What joined the suggestion of row `key`, or `None` for a card with only its own words.
    pub(super) fn suggestion_reports(
        &mut self,
        key: &str,
        reports: &Value,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !reports.is_object() {
            return None;
        }
        let s = p.scale;
        let list = |name: &str| reports[name].as_array().cloned().unwrap_or_default();
        let (same, related, undo) = (list("same"), list("related"), list("undo"));
        let mut parts: Vec<AnyElement> = Vec::new();
        if !same.is_empty() {
            let open = self.board.suggestion_reports_open.as_deref() == Some(key);
            let row = key.to_string();
            let fold = div()
                .id(gpui::SharedString::from(format!("suggestion-times:{key}")))
                .role(gpui::Role::Button)
                .aria_label(text(reports, "label"))
                .aria_expanded(open)
                .flex()
                .items_center()
                .gap(px(4.0 * s))
                .text_color(p.muted)
                .chat_cursor_pointer()
                .hover(|style| style.text_color(p.foreground))
                .child(text(reports, "label"))
                .child(
                    svg()
                        .path(if open {
                            "titlebar/chevron-down.svg"
                        } else {
                            "titlebar/chevron-right.svg"
                        })
                        .size(px(14.0 * s))
                        .text_color(p.muted),
                )
                .on_click(cx.listener(move |this, _: &gpui::ClickEvent, _, cx| {
                    cx.stop_propagation();
                    let open = this.board.suggestion_reports_open.as_deref() == Some(row.as_str());
                    this.board.suggestion_reports_open = (!open).then(|| row.clone());
                    cx.notify();
                }));
            parts.push(div().flex().child(fold).into_any_element());
            if open {
                for (index, report) in same.iter().enumerate() {
                    parts.push(self.suggestion_report(key, &format!("s{index}"), report, p, cx));
                }
            }
        }
        if !related.is_empty() {
            parts.push(
                div()
                    .mt(px(if same.is_empty() { 0.0 } else { 6.0 } * s))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(p.foreground)
                    .child(text(reports, "relatedLabel"))
                    .into_any_element(),
            );
            for (index, report) in related.iter().enumerate() {
                parts.push(self.suggestion_report(key, &format!("b{index}"), report, p, cx));
            }
        }
        for (index, one) in undo.iter().enumerate() {
            let button = self.report_button(&format!("{key}:u{index}"), one, p, cx);
            parts.push(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(10.0 * s))
                    .text_color(p.muted)
                    .child(div().flex_1().min_w_0().child(format!(
                        "{}: {}",
                        text(one, "title"),
                        text(one, "text")
                    )))
                    .child(button)
                    .into_any_element(),
            );
        }
        (!parts.is_empty()).then(|| {
            div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(8.0 * s))
                .children(parts)
                .into_any_element()
        })
    }

    /// One agent's report: when and in which chat, its words, and the way out of the card.
    fn suggestion_report(
        &mut self,
        key: &str,
        id: &str,
        report: &Value,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let word = ghostex_i18n::tr(&text(report, "word")).to_string();
        let related = id.starts_with('b') && !word.is_empty();
        let (title, body) = (text(report, "title"), text(report, "body"));
        let mut words = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(2.0 * s))
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(6.0 * s))
                    .text_size(px(META_SIZE * s))
                    .line_height(px(META_LINE * s))
                    .text_color(p.muted)
                    .when(related, |line| {
                        line.child(
                            svg()
                                .path(super::inbox_statuses::suggestion_icon(&serde_json::json!({
                                    "suggestionType": { "icon": report["icon"] },
                                })))
                                .flex_shrink_0()
                                .size(px(13.0 * s))
                                .text_color(p.muted),
                        )
                        .child(div().flex_shrink_0().child(word))
                    })
                    .child(div().min_w_0().truncate().child(text(report, "from"))),
            );
        if title.is_empty() {
            // The card's own words are above; one from before they were kept has none.
            if !body.is_empty() {
                words = words.child(self.report_words(key, id, report, p, cx));
            }
        } else {
            words = words.child(self.text_view_look(
                format!("suggestion-report:{key}:{id}"),
                title_markdown(&title, &Value::Null),
                &Value::Null,
                p,
                super::rich_markdown::TextLook {
                    color: p.foreground,
                    semibold: false,
                    size: PROSE_SIZE,
                    line_height: PROSE_LINE_HEIGHT,
                    arrow: true,
                    quiet_links: true,
                },
                cx,
            ));
            if !body.is_empty() {
                words = words.child(self.report_words(key, id, report, p, cx));
            }
        }
        let apart = report["apart"]
            .is_object()
            .then(|| self.report_button(&format!("{key}:{id}"), &report["apart"], p, cx));
        div()
            .w_full()
            .min_w_0()
            .flex()
            .items_start()
            .gap(px(10.0 * s))
            .pl(px(10.0 * s))
            .border_l_2()
            .border_color(p.foreground.opacity(0.1))
            .child(words)
            .children(apart)
            .into_any_element()
    }

    fn report_words(
        &mut self,
        key: &str,
        id: &str,
        report: &Value,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.ask_markdown(
            &format!("suggestion-report-body:{key}:{id}"),
            &text(report, "body"),
            report["realBody"].as_str(),
            p.card_muted,
            PROSE_SIZE,
            PROSE_LINE_HEIGHT,
            p,
            cx,
        )
    }

    /// "Not the same", Take out or Undo: plain text, as the foot's Dismiss.
    fn report_button(
        &self,
        id: &str,
        action: &Value,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let command = action["command"].clone();
        div()
            .id(gpui::SharedString::from(format!("suggestion-apart:{id}")))
            .role(gpui::Role::Button)
            .aria_label(text(action, "label"))
            .flex_shrink_0()
            .px(px(4.0 * p.scale))
            .text_color(p.muted)
            .chat_cursor_pointer()
            .hover(|style| style.text_color(p.foreground))
            .child(ghostex_i18n::tr(&text(action, "label")).to_string())
            .on_click(cx.listener(move |this, _: &gpui::ClickEvent, _, cx| {
                cx.stop_propagation();
                this.invoke(command.clone(), cx);
            }))
            .into_any_element()
    }
}
