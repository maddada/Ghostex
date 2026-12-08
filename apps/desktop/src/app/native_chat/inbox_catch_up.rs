//! Catch up (gx-chat-core `extras::inbox_catch_up`, the dock's `catchUpButton` and `catchUp`): the
//! Catch up row at the top of the open Inbox (and in the Inbox header's ⋯ menu), and the run it starts. A status, the pause between statuses
//! and asks, and the end draw as one card floating over the chat above the Inbox, inside the
//! chat's own window; ← (Later), → (Read), Enter (Open page), Z (Undo) and Escape (close) work
//! while it shows. An ask opens full size as itself (a page in its window, any other ask in its
//! panel) with a thin Catch up strip above the Inbox carrying Later and Stop; answering it moves on
//! by itself. The end card closes itself after `closeAfterMs`. The GPUI web build compiles this
//! file too.
//!
//! CDXC:Coordinators 2026-12-06 SEE-ALSO: the user's decision lives in
//! packages/gx-chat-core/src/extras/inbox_catch_up.rs; the phone draws the same run
//! (apps/mobile/app/src/chat/native/cards/InboxCatchUp.tsx).

use super::chat_text_look::{PROSE_LINE_HEIGHT, PROSE_SIZE};
use super::{
    appearance::{ChatAppearance, ChatFilledButton as _},
    state::NativeChatView,
    transcript::text,
};
use crate::app::native_chat::cursor::ChatCursor as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, StyledImage as _, div, img, px, svg,
};
use serde_json::{Value, json};

/// The card's widest, and the picture's height inside it.
const PANEL_MAX_WIDTH: f32 = 640.0;
const PICTURE_HEIGHT: f32 = 240.0;
pub(super) const ICON: &str = "titlebar/stack.svg";

impl NativeChatView {
    fn inbox_catch_up(&self) -> &Value {
        &self.snapshot["workDock"]["catchUp"]
    }

    /// The first row of the open Inbox: Catch up and what it goes through ("6 statuses, 5 asks"),
    /// a quiet filled row, never accent coloured. Folded, the header's ⋯ menu carries it
    /// (`work_dock_header_menu`). The Q776 C decision is on `work_dock_header`.
    pub(super) fn work_dock_catch_up_row(
        &self,
        value: &Value,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let command = value["command"].clone();
        let hint = text(value, "hint");
        div()
            .id("work-dock-catch-up")
            .role(gpui::Role::Button)
            .aria_label(format!("{}: {hint}", text(value, "label")))
            .min_w_0()
            .flex_shrink_0()
            .mx(px(2.0 * s))
            .mt(px(2.0 * s))
            .mb(px(4.0 * s))
            .px(px(10.0 * s))
            .py(px(6.0 * s))
            .flex()
            .items_center()
            .gap(px(8.0 * s))
            .rounded(px(8.0 * s))
            .border_1()
            .text_color(p.foreground)
            .chat_filled(p.neutral_button_fills(), true)
            .chat_cursor_pointer()
            .child(
                svg()
                    .path(ICON)
                    .size(px(13.0 * s))
                    .flex_shrink_0()
                    .text_color(p.card_muted),
            )
            .child(div().flex_shrink_0().child(text(value, "label")))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(p.card_muted)
                    .child(format!("· {hint}, one at a time")),
            )
            .child(
                svg()
                    .path("titlebar/arrow-right.svg")
                    .size(px(13.0 * s))
                    .flex_shrink_0()
                    .text_color(p.card_muted),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.invoke(command.clone(), cx);
            }))
            .into_any_element()
    }

    /// After each new document: open an ask the run just reached, once, and close the end card
    /// once it has shown for its `closeAfterMs`.
    pub(super) fn sync_inbox_catch_up(&mut self, cx: &mut Context<Self>) {
        let value = self.inbox_catch_up().clone();
        let phase = text(&value, "phase");
        if phase != "end" {
            self.board.catch_up_closing = false;
        }
        if phase != "ask" {
            if !value.is_object() {
                self.board.catch_up_seq = None;
            }
        } else {
            let ask = &value["ask"];
            let seq = text(ask, "seq");
            if self.board.catch_up_seq.as_deref() != Some(seq.as_str()) {
                self.board.catch_up_seq = Some(seq);
                let key = text(ask, "key");
                let open = ask["open"].clone();
                let panel = text(ask, "panel");
                // Opened on the next turn of the loop: this runs while a document is taken in.
                cx.spawn(async move |this, cx| {
                    let _ = this.update(cx, |this, cx| {
                        this.invoke(
                            json!({"type": "inboxCatchUp", "op": "opened", "key": key}),
                            cx,
                        );
                        let page = &open["page"];
                        if let Some(url) = page["url"].as_str().filter(|url| !url.is_empty()) {
                            this.open_page_card(
                                url.to_string(),
                                text(page, "title"),
                                None,
                                page["pageId"].as_str().map(str::to_string),
                                cx,
                            );
                        } else if !panel.is_empty() {
                            this.open_dock_ask_modal_cx(&panel, cx);
                        }
                    });
                })
                .detach();
            }
        }
        if phase == "end" && !self.board.catch_up_closing {
            self.board.catch_up_closing = true;
            let wait = value["end"]["closeAfterMs"].as_u64().unwrap_or(2_000);
            let timer = cx
                .background_executor()
                .timer(std::time::Duration::from_millis(wait));
            cx.spawn(async move |this, cx| {
                timer.await;
                let _ = this.update(cx, |this, cx| {
                    if this.board.catch_up_closing && text(this.inbox_catch_up(), "phase") == "end"
                    {
                        this.invoke(json!({"type": "inboxCatchUp", "op": "close"}), cx);
                    }
                });
            })
            .detach();
        }
    }

    /// Catch up's keys while its card shows: → reads, ← keeps for later, Enter opens the page, Z
    /// undoes, Escape closes. Answers whether it took the key.
    pub(super) fn inbox_catch_up_key_down(
        &mut self,
        event: &gpui::KeyDownEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        let value = self.inbox_catch_up().clone();
        let phase = text(&value, "phase");
        if !matches!(phase.as_str(), "status" | "pause" | "end") {
            return false;
        }
        let keys = &event.keystroke;
        if keys.modifiers.platform || keys.modifiers.control || keys.modifiers.alt {
            return false;
        }
        let card = &value["card"];
        let command = match (phase.as_str(), keys.key.as_str()) {
            (_, "escape") => value["close"].clone(),
            ("status", "right") => card["read"].clone(),
            ("status", "left") => card["later"].clone(),
            ("status", "enter") => {
                self.open_catch_up_page(card, cx);
                return true;
            }
            ("status", "z") => value["undo"]["command"].clone(),
            ("pause", "enter" | "right") => value["pause"]["go"]["command"].clone(),
            ("end", "enter") => value["end"]["back"]["command"].clone(),
            _ => Value::Null,
        };
        if command.is_null() {
            return false;
        }
        self.invoke(command, cx);
        true
    }

    fn open_catch_up_page(&mut self, card: &Value, cx: &mut Context<Self>) {
        let page = &card["open"]["page"];
        if let Some(url) = page["url"].as_str().filter(|url| !url.is_empty()) {
            self.open_page_card(
                url.to_string(),
                text(page, "title"),
                None,
                page["pageId"].as_str().map(str::to_string),
                cx,
            );
        } else if card["open"].is_object() {
            self.invoke(card["open"].clone(), cx);
        }
    }

    /// The run, drawn over the chat above the Inbox card (its parent, which is `relative`): the
    /// card for a status, the pause or the end, or the thin strip while an ask is open.
    pub(super) fn inbox_catch_up_overlay(
        &self,
        window_height: f32,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let value = self.inbox_catch_up();
        if !value.is_object() {
            return None;
        }
        let s = p.scale;
        let phase = text(value, "phase");
        if phase == "ask" {
            return Some(self.catch_up_strip(value, p, cx));
        }
        let radius = px(12.0 * s);
        let light = crate::app::helpers::chrome_uses_light_appearance();
        let backdrop = crate::app::helpers::floating_glass_backdrop(
            gpui::Corners::all(radius),
            p.composer_background.opacity(1.0),
            light,
        );
        let close = value["close"].clone();
        let header = div()
            .w_full()
            .h(px(44.0 * s))
            .flex()
            .items_center()
            .gap(px(8.0 * s))
            .pl(px(14.0 * s))
            .pr(px(8.0 * s))
            .child(
                svg()
                    .path(ICON)
                    .flex_shrink_0()
                    .size(px(14.0 * s))
                    .text_color(p.card_muted),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.foreground)
                    .child(text(value, "title")),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_color(p.card_muted)
                    .child(text(value, "counts")),
            )
            .child(close_button("inbox-catch-up-close", close.clone(), p, cx));
        let body = match phase.as_str() {
            "status" => self.catch_up_status_card(value, window_height, p, cx),
            "pause" => self.catch_up_pause(&value["pause"], p, cx),
            _ => self.catch_up_end(&value["end"], p, cx),
        };
        let undo = &value["undo"];
        let panel = div()
            .id("inbox-catch-up")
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
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .child(header)
                    .child(progress_bar(value, p))
                    .child(body)
                    .when(undo.is_object(), |column| {
                        column.child(undo_bar(undo, p, cx))
                    }),
            );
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
                    .child(panel),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }

    /// A status: who sent it and where it sits among that thread's, the page's picture (or its
    /// mark until it has one), its title and when it was sent, then Later, Read and Open page.
    fn catch_up_status_card(
        &self,
        value: &Value,
        window_height: f32,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let card = &value["card"];
        let page_id = text(card, "pageId");
        let url = text(&card["open"]["page"], "url");
        let picture = (!page_id.is_empty())
            .then(|| self.page_thumbnail(&page_id, &url, false, p.light, cx))
            .flatten();
        let thread = text(card, "thread");
        let place = text(card, "place");
        let height = PICTURE_HEIGHT.min(window_height * 0.35) * s;
        let open_card = card.clone();
        let picture_box = div()
            .id("inbox-catch-up-picture")
            .w_full()
            .h(px(height))
            .overflow_hidden()
            .rounded(px(8.0 * s))
            .border_1()
            .border_color(p.composer_border)
            .chat_cursor_pointer()
            .child(match picture {
                Some((image, _)) => img(image)
                    .size_full()
                    .object_fit(gpui::ObjectFit::Cover)
                    .into_any_element(),
                None => div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(8.0 * s))
                    .text_color(p.card_muted)
                    .child(
                        svg()
                            .path("titlebar/file.svg")
                            .size(px(22.0 * s))
                            .text_color(p.card_muted),
                    )
                    .child("Open the page to read it")
                    .into_any_element(),
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.open_catch_up_page(&open_card, cx);
            }));
        let fills = p.neutral_button_fills();
        let later = card["later"].clone();
        let read = card["read"].clone();
        let open_card = card.clone();
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(10.0 * s))
            .px(px(14.0 * s))
            .pt(px(10.0 * s))
            .pb(px(14.0 * s))
            .when(!thread.is_empty() || !place.is_empty(), |column| {
                column.child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .gap(px(8.0 * s))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.foreground)
                                .child(thread),
                        )
                        .child(div().flex_shrink_0().text_color(p.card_muted).child(place)),
                )
            })
            .child(picture_box)
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.foreground)
                    .child(text(card, "title")),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0 * s))
                    .text_color(p.card_muted)
                    .child(
                        svg()
                            .path("titlebar/file.svg")
                            .size(px(13.0 * s))
                            .text_color(p.card_muted),
                    )
                    .child(text(card, "sent")),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(8.0 * s))
                    .pt(px(4.0 * s))
                    .child(key_button(
                        "inbox-catch-up-later",
                        &text(card, "laterLabel"),
                        "\u{2190}",
                        true,
                        later,
                        fills,
                        p,
                        cx,
                    ))
                    .child(key_button(
                        "inbox-catch-up-read",
                        &text(card, "readLabel"),
                        "\u{2192}",
                        false,
                        read,
                        fills,
                        p,
                        cx,
                    ))
                    .child(
                        div()
                            .id("inbox-catch-up-open")
                            .role(gpui::Role::Button)
                            .h(px(30.0 * s))
                            .px(px(10.0 * s))
                            .flex()
                            .items_center()
                            .gap(px(8.0 * s))
                            .rounded(px(6.0 * s))
                            .text_color(p.muted)
                            .chat_cursor_pointer()
                            .hover(|style| style.text_color(p.foreground))
                            .child(text(card, "openLabel"))
                            .child(key_cap("\u{21b5}", p))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.open_catch_up_page(&open_card, cx);
                            })),
                    ),
            )
            .into_any_element()
    }

    /// Between the statuses and the asks: what was read and kept, how many asks wait, Go to the
    /// asks and Stop here.
    fn catch_up_pause(
        &self,
        pause: &Value,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let go = pause["go"]["command"].clone();
        let stop = pause["stop"]["command"].clone();
        let fills = p.neutral_button_fills();
        done_column(&text(pause, "title"), &pause["chips"], p)
            .child(div().text_color(p.prose).child(text(pause, "line")))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0 * s))
                    .child(
                        div()
                            .id("inbox-catch-up-go")
                            .role(gpui::Role::Button)
                            .h(px(32.0 * s))
                            .px(px(12.0 * s))
                            .flex()
                            .items_center()
                            .gap(px(8.0 * s))
                            .rounded(px(6.0 * s))
                            .border_1()
                            .text_color(p.foreground)
                            .chat_filled(fills, true)
                            .chat_cursor_pointer()
                            .child(text(&pause["go"], "label"))
                            .child(
                                svg()
                                    .path("titlebar/arrow-right.svg")
                                    .size(px(13.0 * s))
                                    .text_color(p.foreground),
                            )
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.invoke(go.clone(), cx)),
                            ),
                    )
                    .child(
                        div()
                            .id("inbox-catch-up-stop")
                            .role(gpui::Role::Button)
                            .px(px(8.0 * s))
                            .text_color(p.muted)
                            .chat_cursor_pointer()
                            .hover(|style| style.text_color(p.foreground))
                            .child(text(&pause["stop"], "label"))
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.invoke(stop.clone(), cx)),
                            ),
                    ),
            )
            .into_any_element()
    }

    /// The end: what was read, answered and kept, the kept ones listed, Back to the chat.
    fn catch_up_end(&self, end: &Value, p: &ChatAppearance, cx: &mut Context<Self>) -> AnyElement {
        let s = p.scale;
        let back = end["back"]["command"].clone();
        let kept: Vec<Value> = end["kept"].as_array().cloned().unwrap_or_default();
        let note = text(end, "note");
        let fills = p.neutral_button_fills();
        done_column(&text(end, "title"), &end["chips"], p)
            .when(!kept.is_empty(), |column| {
                column.child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .rounded(px(8.0 * s))
                        .border_1()
                        .border_color(p.composer_border)
                        .children(kept.iter().enumerate().map(|(index, row)| {
                            let (icon, color) = if row["kind"] == "status" {
                                ("titlebar/file.svg", p.card_muted)
                            } else {
                                (
                                    "titlebar/help-circle.svg",
                                    gpui::rgb(crate::app::native_sidebar::status::QUESTION_COLOR)
                                        .into(),
                                )
                            };
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .gap(px(10.0 * s))
                                .px(px(12.0 * s))
                                .py(px(8.0 * s))
                                .when(index > 0, |row| {
                                    row.border_t_1().border_color(p.composer_border)
                                })
                                .child(
                                    svg()
                                        .path(icon)
                                        .flex_shrink_0()
                                        .size(px(13.0 * s))
                                        .text_color(color),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_color(p.foreground)
                                        .child(text(row, "title")),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .text_color(p.card_muted)
                                        .child(text(row, "age")),
                                )
                        })),
                )
            })
            .when(!note.is_empty(), |column| {
                column.child(div().text_color(p.prose).child(note))
            })
            .child(
                div()
                    .id("inbox-catch-up-back")
                    .role(gpui::Role::Button)
                    .h(px(32.0 * s))
                    .px(px(12.0 * s))
                    .flex()
                    .items_center()
                    .rounded(px(6.0 * s))
                    .border_1()
                    .text_color(p.foreground)
                    .chat_filled(fills, true)
                    .chat_cursor_pointer()
                    .child(text(&end["back"], "label"))
                    .on_click(cx.listener(move |this, _, _, cx| this.invoke(back.clone(), cx))),
            )
            .into_any_element()
    }

    /// While an ask is open: "Catch up, Ask 1 of 3" with Later and Stop, a thin strip above the
    /// Inbox card.
    fn catch_up_strip(
        &self,
        value: &Value,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let ask = &value["ask"];
        let later = ask["later"]["command"].clone();
        let stop = ask["stop"]["command"].clone();
        let fills = p.neutral_button_fills();
        gpui::deferred(
            div()
                .absolute()
                .bottom_full()
                .left_0()
                .right_0()
                .mb(px(6.0 * s))
                .child(
                    div()
                        .id("inbox-catch-up-strip")
                        .w_full()
                        .h(px(36.0 * s))
                        .flex()
                        .items_center()
                        .gap(px(8.0 * s))
                        .px(px(12.0 * s))
                        .rounded(px(10.0 * s))
                        .border_1()
                        .border_color(p.composer_border)
                        .bg(p.composer_background.opacity(1.0))
                        .text_size(px(PROSE_SIZE * s))
                        .occlude()
                        .child(
                            svg()
                                .path(ICON)
                                .flex_shrink_0()
                                .size(px(13.0 * s))
                                .text_color(p.card_muted),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .flex()
                                .gap(px(6.0 * s))
                                .child(
                                    div()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(p.foreground)
                                        .child(text(value, "title")),
                                )
                                .child(div().text_color(p.card_muted).child(text(value, "counts")))
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_color(p.muted)
                                        .child(text(ask, "title")),
                                ),
                        )
                        .child(
                            div()
                                .id("inbox-catch-up-ask-later")
                                .role(gpui::Role::Button)
                                .h(px(24.0 * s))
                                .px(px(9.0 * s))
                                .flex()
                                .items_center()
                                .rounded(px(6.0 * s))
                                .border_1()
                                .text_color(p.foreground)
                                .chat_filled(fills, true)
                                .chat_cursor_pointer()
                                .child(text(&ask["later"], "label"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.invoke(later.clone(), cx)
                                })),
                        )
                        .child(
                            div()
                                .id("inbox-catch-up-ask-stop")
                                .role(gpui::Role::Button)
                                .px(px(6.0 * s))
                                .text_color(p.muted)
                                .chat_cursor_pointer()
                                .hover(|style| style.text_color(p.foreground))
                                .child(text(&ask["stop"], "label"))
                                .on_click(
                                    cx.listener(move |this, _, _, cx| {
                                        this.invoke(stop.clone(), cx)
                                    }),
                                ),
                        ),
                ),
        )
        .with_priority(2)
        .into_any_element()
    }
}

/// The run's progress: a segment per status, a gap, a segment per ask; done ones lit.
fn progress_bar(value: &Value, p: &ChatAppearance) -> AnyElement {
    let s = p.scale;
    let split = value["statusesSplit"].as_u64().unwrap_or(0) as usize;
    let segments: Vec<Value> = value["progress"].as_array().cloned().unwrap_or_default();
    div()
        .w_full()
        .flex()
        .gap(px(4.0 * s))
        .px(px(14.0 * s))
        .children(segments.iter().enumerate().map(|(index, segment)| {
            div()
                .flex_1()
                .h(px(3.0 * s))
                .rounded(px(2.0 * s))
                .when(index == split && split > 0, |bar| bar.ml(px(8.0 * s)))
                .bg(p
                    .foreground
                    .opacity(if segment["done"] == true { 0.7 } else { 0.12 }))
        }))
        .into_any_element()
}

/// The check mark, the title and the count chips of the pause and the end.
fn done_column(title: &str, chips: &Value, p: &ChatAppearance) -> gpui::Div {
    let s = p.scale;
    div()
        .w_full()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(12.0 * s))
        .px(px(18.0 * s))
        .py(px(22.0 * s))
        .child(
            div()
                .size(px(44.0 * s))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(p.foreground.opacity(0.06))
                .child(
                    svg()
                        .path("titlebar/circle-check.svg")
                        .size(px(20.0 * s))
                        .text_color(p.foreground),
                ),
        )
        .child(
            div()
                .text_size(px(18.0 * s))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.foreground)
                .child(title.to_string()),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .justify_center()
                .gap(px(6.0 * s))
                .children(chips.as_array().into_iter().flatten().map(|chip| {
                    div()
                        .px(px(8.0 * s))
                        .py(px(3.0 * s))
                        .rounded(px(6.0 * s))
                        .bg(p.foreground.opacity(0.06))
                        .flex()
                        .gap(px(4.0 * s))
                        .child(
                            div()
                                .text_color(p.foreground)
                                .child(chip["count"].to_string()),
                        )
                        .child(div().text_color(p.card_muted).child(text(chip, "label")))
                })),
        )
}

/// What the last Read or Later did, with Undo (Z).
fn undo_bar(undo: &Value, p: &ChatAppearance, cx: &mut Context<NativeChatView>) -> AnyElement {
    let s = p.scale;
    let command = undo["command"].clone();
    div()
        .w_full()
        .flex()
        .items_center()
        .gap(px(8.0 * s))
        .px(px(14.0 * s))
        .py(px(8.0 * s))
        .border_t_1()
        .border_color(p.composer_border)
        .child(
            svg()
                .path("titlebar/check.svg")
                .flex_shrink_0()
                .size(px(13.0 * s))
                .text_color(p.card_muted),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(p.muted)
                .child(text(undo, "label")),
        )
        .child(
            div()
                .id("inbox-catch-up-undo")
                .role(gpui::Role::Button)
                .flex()
                .items_center()
                .gap(px(6.0 * s))
                .px(px(6.0 * s))
                .rounded(px(6.0 * s))
                .text_color(p.foreground)
                .chat_cursor_pointer()
                .hover(|style| style.bg(p.foreground.opacity(0.06)))
                .child("Undo")
                .child(key_cap("Z", p))
                .on_click(cx.listener(move |this, _, _, cx| this.invoke(command.clone(), cx))),
        )
        .into_any_element()
}

fn key_cap(key: &str, p: &ChatAppearance) -> AnyElement {
    let s = p.scale;
    div()
        .min_w(px(18.0 * s))
        .h(px(18.0 * s))
        .px(px(4.0 * s))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.0 * s))
        .border_1()
        .border_color(p.foreground.opacity(0.18))
        .text_size(px(11.0 * s))
        .text_color(p.card_muted)
        .child(key.to_string())
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn key_button(
    id: &'static str,
    label: &str,
    key: &str,
    key_first: bool,
    command: Value,
    fills: super::appearance::ChatButtonFills,
    p: &ChatAppearance,
    cx: &mut Context<NativeChatView>,
) -> AnyElement {
    let s = p.scale;
    div()
        .id(id)
        .role(gpui::Role::Button)
        .h(px(30.0 * s))
        .px(px(10.0 * s))
        .flex()
        .items_center()
        .gap(px(8.0 * s))
        .rounded(px(6.0 * s))
        .border_1()
        .text_color(p.foreground)
        .chat_filled(fills, true)
        .chat_cursor_pointer()
        .when(key_first, |button| button.child(key_cap(key, p)))
        .child(label.to_string())
        .when(!key_first, |button| button.child(key_cap(key, p)))
        .on_click(cx.listener(move |this, _, _, cx| this.invoke(command.clone(), cx)))
        .into_any_element()
}

fn close_button(
    id: &'static str,
    command: Value,
    p: &ChatAppearance,
    cx: &mut Context<NativeChatView>,
) -> AnyElement {
    let s = p.scale;
    div()
        .id(id)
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
        .on_click(cx.listener(move |this, _, _, cx| this.invoke(command.clone(), cx)))
        .into_any_element()
}
