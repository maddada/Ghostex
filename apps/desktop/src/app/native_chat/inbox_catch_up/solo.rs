//! A notice opened from its Inbox row: its whole card, floating over the app, as tall as what it
//! says. It has the card, the numbered answers and the bar Catch up has for it, and nothing of a run:
//! no list, no Later, no next card. Escape, the × and a click beside it close it without an answer.
//! SEE-ALSO: gx-chat-core extras/inbox_catch_up/solo.rs, extras/notice_rows.rs (the user's decision).

use super::*;

/// The card's width, as wide as the answers' column.
const NOTICE_WIDTH: f32 = 640.0;
/// What the answers leave of the window for the card's header, its text and its bar.
const NOTICE_AROUND_ANSWERS: f32 = 240.0;

impl NativeChatView {
    pub(super) fn notice_overlay(
        &mut self,
        value: &Value,
        window: gpui::Size<gpui::Pixels>,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let ask = &value["ask"];
        let row = ask["row"].clone();
        let close = value["close"].clone();
        self.note_catch_up_card(format!("ask:{}", text(ask, "key")), false, false, cx);
        let margin = px(WINDOW_MARGIN * s);
        let width = px(NOTICE_WIDTH * s).min(window.width - margin * 2.0);
        let height = (window.height - margin * 2.0).max(px(0.0));

        if row["kind"] == "secret" {
            // The request's own card is the floating card: what it asks, its field and its answers.
            let end = vec![
                div()
                    .flex_shrink_0()
                    .text_size(px(12.0 * s))
                    .text_color(p.muted)
                    .child(text(&row, "age"))
                    .into_any_element(),
                self.notice_close(&close, p, cx),
            ];
            let card = self.secret_request_row(&row, Some(end), p, cx);
            let panel = self
                .catch_up_backed(
                    div().relative().w(width).max_h(height),
                    super::super::tone_card::card_radius() * s,
                    p,
                    1.0,
                )
                .id("inbox-notice")
                .role(gpui::Role::Dialog)
                .aria_label(text(&row["notice"], "title"))
                .shadow_lg()
                .occlude()
                .track_focus(&self.catch_up_focus(cx))
                .on_mouse_down(gpui::MouseButton::Left, cx.listener(Self::catch_up_pressed))
                .overflow_y_scroll()
                .children(card);
            return Self::notice_over_app(panel.into_any_element(), close, window, p, cx);
        }
        let (content, beside) = {
            let parts = self.dock_row_card_parts(
                &row,
                super::super::dock_row_card::RowCardLook {
                    in_catch_up: true,
                    answers: !ask["answers"].is_array(),
                    reply: false,
                },
                p,
                cx,
            );
            let mut beside = parts.lead;
            beside.extend(parts.buttons);
            let content = div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(8.0 * s))
                .child(answers::approval_head(&ask["approval"], p).unwrap_or(parts.head))
                .children(self.sender_line(&row, p, cx))
                .children(parts.has_body.then_some(parts.column))
                .children(self.catch_up_approval(&ask["approval"], p, cx))
                // This chat's own approval: when the agent goes on without it, and Leave it.
                .children(self.autopilot_card_line(
                    &format!("notice:{}", text(&row, "key")),
                    &row["autopilot"],
                    Vec::new(),
                    p,
                    cx,
                ));
            (content, beside)
        };
        let (icon, color) = super::super::work_cards::dock_row_mark(&row, p);
        let header = div()
            .w_full()
            .h(px(HEADER_HEIGHT * s))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(10.0 * s))
            .pl(px(24.0 * s))
            .pr(px(12.0 * s))
            .text_color(p.card_muted)
            .child(
                svg()
                    .path(icon)
                    .flex_shrink_0()
                    .size(px(14.0 * s))
                    .text_color(color),
            )
            .child(div().flex_1().min_w_0().truncate().child(
                crate::app::screenshot_mode::masked_string(text(ask, "from")),
            ))
            .child(div().flex_shrink_0().child(text(&row, "age")))
            .child(self.notice_close(&close, p, cx));
        // The card is as tall as all its answers while the window has the room; in a lower one they
        // leave some for the text over them, and scroll.
        let most = (height - px(NOTICE_AROUND_ANSWERS * s)).max(height * low_room::ANSWERS_SHARE);
        let answers =
            self.catch_up_answers(&ask["answers"], gpui::size(width, height), most, p, cx);
        // The bar only where it has something: a Reply, a Snooze, a link, or answers with no
        // numbers.
        let has_bar = !beside.is_empty()
            || row["reply"].is_object()
            || ask["snooze"].is_array()
            || value["seats"]["fourth"]["command"].is_object();
        let bar = has_bar.then(|| self.catch_up_bar(value, f32::from(width), beside, p, cx));
        let panel = self
            .catch_up_backed(div().relative().w(width).max_h(height), 14.0 * s, p, 1.0)
            .id("inbox-notice")
            .role(gpui::Role::Dialog)
            .aria_label(text(&row["notice"], "title"))
            .flex()
            .flex_col()
            .border_1()
            .border_color(p.composer_border)
            .overflow_hidden()
            .shadow_lg()
            .text_size(px(PROSE_SIZE * s))
            .line_height(px(PROSE_LINE_HEIGHT * s))
            .text_color(p.primary)
            .occlude()
            .track_focus(&self.catch_up_focus(cx))
            .on_mouse_down(gpui::MouseButton::Left, cx.listener(Self::catch_up_pressed))
            .child(header)
            .child(
                div()
                    .id(gpui::SharedString::from(format!(
                        "inbox-notice-text:{}",
                        text(ask, "seq")
                    )))
                    .w_full()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(px(24.0 * s))
                    .pt(px(2.0 * s))
                    .pb(px(12.0 * s))
                    .child(content),
            )
            .children(answers)
            .when(bar.is_none(), |panel| {
                panel.child(div().flex_shrink_0().h(px(14.0 * s)))
            })
            .children(bar);
        Self::notice_over_app(panel.into_any_element(), close, window, p, cx)
    }

    fn notice_close(
        &self,
        close: &Value,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let close = close.clone();
        round_control(
            "inbox-notice-close",
            "titlebar/x.svg",
            p.neutral_button_fills(),
            p.card_muted,
            p,
        )
        .aria_label("Close")
        .on_click(cx.listener(move |this, _, _, cx| this.invoke(close.clone(), cx)))
        .with_tip("Close; it stays in your Inbox")
        .into_any_element()
    }

    /// `panel` in the middle of the window over everything, dimmed; a click beside it closes it.
    fn notice_over_app(
        panel: AnyElement,
        close: Value,
        window: gpui::Size<gpui::Pixels>,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        gpui::deferred(
            gpui::anchored()
                .position_mode(gpui::AnchoredPositionMode::Window)
                .position(gpui::point(px(0.0), px(0.0)))
                .child(
                    div()
                        .id("inbox-notice-backdrop")
                        .relative()
                        .w(window.width)
                        .h(window.height)
                        .child(crate::app::element::page_cover())
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(gpui::black().opacity(if p.light { 0.22 } else { 0.45 }))
                        .occlude()
                        // The click that only brings the window back closes nothing (#1551).
                        .on_mouse_down(
                            gpui::MouseButton::Left,
                            cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                                if !event.first_mouse {
                                    this.invoke(close.clone(), cx)
                                }
                            }),
                        )
                        .child(panel),
                ),
        )
        .with_priority(2)
        .into_any_element()
    }
}
