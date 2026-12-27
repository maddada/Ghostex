//! The card a failed API call becomes: the tone card with the failure's glyph, a plain sentence
//! with the agent's own words behind Details, and the retry gxserver runs for it. Which rows get it, the titles, the status and the
//! buttons come from the chat core (packages/gx-chat-core/src/transcript/api_errors.rs, the
//! 2026-10-15 decision there); this file only lays it out. The phone draws the same card in
//! apps/mobile/app/src/chat/native/transcript/ApiErrorCard.tsx.

use super::tone_card::{ToneButton, ToneCardParts, ToneLook, details_box, tone_look};
use super::{appearance::ChatAppearance, state::NativeChatView, transcript::text};
use crate::app::native_chat::cursor::ChatCursor as _;
use ghostex_i18n::tr_sent;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use serde_json::Value;
use std::time::Duration;

fn now_ms() -> i64 {
    web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as i64)
        .unwrap_or_default()
}

/// "12s", "2m", "1m 30s".
fn countdown(seconds: i64) -> String {
    match (seconds / 60, seconds % 60) {
        (0, seconds) => format!("{seconds}s"),
        (minutes, 0) => format!("{minutes}m"),
        (minutes, seconds) => format!("{minutes}m {seconds}s"),
    }
}

impl NativeChatView {
    /// A failed-call row: the open card when it is the failure the core says nothing has answered
    /// yet, otherwise one quiet line.
    pub(super) fn api_error_row(
        &mut self,
        id: &str,
        message: &Value,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let card = self.snapshot["apiErrorCard"].clone();
        if card["messageId"].as_str() == Some(id) {
            return self.api_error_card(&card, p, cx);
        }
        if message["apiError"]["tries"].is_object() {
            return self.api_error_tries(id, &message["apiError"], p, cx);
        }
        self.api_error_note(&message["apiError"], &message["time"], p)
    }

    /// All tries of one failure as one quiet line that opens onto each one's time and the agent's
    /// own words (gx-chat-core `api_error_tries.rs`, the 2026-12-25 decision there).
    fn api_error_tries(
        &self,
        id: &str,
        error: &Value,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let key = format!("api-tries:{id}");
        let open = self.expanded.contains(&key);
        let motion = self.disclosure_frame(&key, open, cx);
        let label = tr_sent(&text(&error["tries"], "label"));
        let row = self.current_disclosure_row();
        let toggle_key = key.clone();
        let line = div()
            .id(gpui::SharedString::from(format!("{key}:toggle")))
            .role(gpui::Role::Button)
            .tab_index(0)
            .aria_label(label.clone())
            .aria_expanded(open)
            .flex()
            .items_start()
            .self_start()
            .max_w_full()
            .min_w_0()
            .gap(px(6.0 * s))
            .py(px(2.0 * s))
            .text_size(px(12.0 * s))
            .line_height(px(16.0 * s))
            .text_color(p.muted)
            .chat_cursor_pointer()
            .hover(|style| style.text_color(p.foreground))
            .child(
                gpui::svg()
                    .path(format!("titlebar/{}.svg", text(error, "icon")))
                    .size(px(13.0 * s))
                    .mt(px(1.5 * s))
                    .flex_shrink_0()
                    .text_color(p.muted),
            )
            .child(div().min_w_0().child(label))
            .child(
                super::disclosure_motion::turned_chevron(self.fold_turn(&key, open, cx), true)
                    .size(px(12.0 * s))
                    .mt(px(2.0 * s))
                    .flex_shrink_0()
                    .text_color(p.muted),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.toggle_marker_disclosure(toggle_key.clone(), open, row, cx);
            }));
        let mut column = div().flex().flex_col().w_full().min_w_0().child(line);
        if open || motion.is_some() {
            let details: Vec<String> = error["tries"]["details"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|line| line.as_str().map(str::to_owned))
                .collect();
            let body = div()
                .pt(px(6.0 * s))
                .child(details_box(&key, &details, p))
                .into_any_element();
            column = column.child(self.disclosure_body_motion(&key, motion, 0.0, body));
        }
        column.into_any_element()
    }

    fn api_error_note(&self, error: &Value, time: &Value, p: &ChatAppearance) -> AnyElement {
        let s = p.scale;
        div()
            .flex()
            .items_center()
            .gap(px(6.0 * s))
            .min_w_0()
            .py(px(2.0 * s))
            .text_size(px(12.0 * s))
            .line_height(px(16.0 * s))
            .text_color(p.muted)
            .child(
                gpui::svg()
                    .path(format!("titlebar/{}.svg", text(error, "icon")))
                    .size(px(13.0 * s))
                    .flex_shrink_0()
                    .text_color(p.muted),
            )
            .child(div().flex_shrink_0().child(tr_sent(&text(error, "title"))))
            .when(time["label"].is_string(), |row| {
                row.child(div().flex_shrink_0().child("\u{b7}"))
                    .child(div().flex_shrink_0().child(text(time, "label")))
            })
            .into_any_element()
    }

    fn api_error_card(
        &self,
        card: &Value,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let base = tone_look(card["tone"].as_str().unwrap_or("warning"), p);
        let look = ToneLook {
            hue: base.hue,
            icon: format!("titlebar/{}.svg", text(card, "icon")),
            icon_on_title: false,
        };
        let status = &card["status"];
        let mut label = text(status, "label");
        if let Some(to) = status["countdownTo"].as_i64() {
            let remaining = (to - now_ms() + 999) / 1000;
            label = if remaining > 0 {
                format!("{label} {}", countdown(remaining))
            } else {
                "Retrying now\u{2026}".to_string()
            };
            self.book_api_error_tick(cx);
        }
        let note = text(status, "note");
        // The retry line sits in the body so Retry now and Stop retrying get the footer row to themselves (Q1118).
        let status_row = (!label.is_empty()).then(|| {
            div()
                .flex()
                .items_center()
                .gap(px(6.0 * s))
                .min_w_0()
                .text_size(px(12.0 * s))
                .text_color(p.foreground)
                .child(div().truncate().child(label))
                .when(!note.is_empty(), |row| {
                    row.child(
                        div()
                            .flex_shrink_0()
                            .text_color(p.muted)
                            .child(format!("\u{b7} {note}")),
                    )
                })
                .into_any_element()
        });
        let actions = card["actions"].as_array().cloned().unwrap_or_default();
        let buttons = actions
            .iter()
            .enumerate()
            .map(|(index, action)| {
                let command = action["command"].clone();
                let kind = if index == 0 {
                    ToneButton::Primary
                } else {
                    ToneButton::Secondary
                };
                let icon = (action["id"] == "retryNow").then_some("titlebar/refresh.svg");
                self.tone_button(
                    gpui::ElementId::Name(format!("api-error-{}", text(action, "id")).into()),
                    &text(action, "label"),
                    icon,
                    kind,
                    None,
                    false,
                    p,
                )
                .on_click(cx.listener(move |this, _, _, cx| this.invoke(command.clone(), cx)))
                .into_any_element()
            })
            .collect::<Vec<_>>();
        div()
            .id("api-error-card")
            .role(gpui::Role::Alert)
            .aria_label(tr_sent(&text(card, "title")))
            .w_full()
            .child(
                self.tone_card(
                    ToneCardParts {
                        look,
                        title: tr_sent(&text(card, "title")),
                        detail: String::new(),
                        trailing: Vec::new(),
                        body: [div()
                            .text_size(px(12.0 * s))
                            .line_height(px(17.0 * s))
                            .text_color(p.muted)
                            .child(tr_sent(&text(card, "body")))
                            .into_any_element()]
                        .into_iter()
                        .chain(status_row)
                        .chain(self.details_toggle(
                            &format!("api-error:{}", text(card, "messageId")),
                            vec![text(card, "detail")],
                            p,
                            cx,
                        ))
                        .collect(),
                        footer_start: Vec::new(),
                        footer_note: None,
                        footer_end: buttons,
                    },
                    None,
                    None,
                    p,
                ),
            )
            .into_any_element()
    }

    /// One redraw a second while the countdown runs, never more than one booked at a time.
    fn book_api_error_tick(&self, cx: &mut Context<Self>) {
        if self.api_error_tick.replace(true) {
            return;
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            let _ = this.update(cx, |this, cx| {
                this.api_error_tick.set(false);
                cx.notify();
            });
        })
        .detach();
    }
}
