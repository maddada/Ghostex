//! Catch up (gx-chat-core `extras::inbox_catch_up`, the dock's `catchUpButton` and `catchUp`): the
//! Catch up row at the top of the open Inbox (and in the Inbox header's ⋯ menu), and the run it
//! starts. The run draws as one card centered over the window, inside it, over a dimmed backdrop: a
//! strip of the cards still to come along its top (the current one marked, each a jump), then the
//! card itself. A Live page (every status, and an ask that is a page) shows as itself, large, to
//! read, scroll and answer there (catch_up_page.rs, one copy per host), with Later, Read and Pop
//! out under it; the pause between statuses and asks and the end show their own cards. ← (Later),
//! → (Read), Enter (Pop out), Z (Undo) and Escape (close) work while it shows, and a click on the
//! backdrop closes it. An ask that is not a page opens in its panel as before, with a thin Catch
//! up strip above the Inbox carrying Later and Stop; answering any ask moves on by itself. The end
//! card closes itself after `closeAfterMs`. The GPUI web build compiles this file too.
//!
//! CDXC:Coordinators 2026-12-06 SEE-ALSO: the user's decisions live in
//! packages/gx-chat-core/src/extras/inbox_catch_up.rs (2026-12-08: centered, the page inside, the
//! next cards along the top); the phone draws the same run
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

/// The card's widest without a page (the pause and the end), and with one.
const PANEL_MAX_WIDTH: f32 = 640.0;
const PAGE_PANEL_MAX_WIDTH: f32 = 1180.0;
const PAGE_PANEL_MAX_HEIGHT: f32 = 1040.0;
/// How far the card stays from the window's edges.
const WINDOW_MARGIN: f32 = 28.0;
/// One card in the strip of what comes next.
const QUEUE_CARD_WIDTH: f32 = 188.0;
pub(super) const ICON: &str = "titlebar/stack.svg";

/// The Live page's own background (`--gx-backdrop-top`, window/visual_page_modal/glass.rs), which
/// the whole Catch up card paints.
#[cfg(not(ghostex_web))]
use crate::app::window::visual_page_modal::{PAGE_TOP_DARK, PAGE_TOP_LIGHT};
#[cfg(ghostex_web)]
const PAGE_TOP_DARK: u32 = 0x131313;
#[cfg(ghostex_web)]
const PAGE_TOP_LIGHT: u32 = 0xf0f0f0;

/// CDXC:Coordinators 2026-12-09 DECISION:
/// User: "the bg for it is different from the live page bg which isn't good pls fix that too". The
/// card painted the floating glass (the artwork's blurred copy over the composer colour) while the
/// page inside it paints its own dusk or dawn, so the card read as two surfaces. Every Catch up
/// card (a page, the pause and the end, so the look never jumps between cards) and the page's own
/// place now paint the page's background colour, the way the floating page window's header does
/// with no picture. An exception to the floating-glass rule for this card only.
fn page_background(light: bool) -> gpui::Hsla {
    gpui::rgb(if light { PAGE_TOP_LIGHT } else { PAGE_TOP_DARK }).into()
}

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

    /// The Live page the run shows now: the status's page, or the ask's when the ask is a page;
    /// empty for anything else.
    fn catch_up_page_url(value: &Value) -> String {
        match text(value, "phase").as_str() {
            "status" => text(&value["card"]["open"]["page"], "url"),
            "ask" => text(&value["ask"]["open"]["page"], "url"),
            _ => String::new(),
        }
    }

    /// After each new document: take down a page the run no longer shows, open an ask that is not
    /// a page in its panel once, and close the end card once it has shown for its `closeAfterMs`.
    pub(super) fn sync_inbox_catch_up(&mut self, cx: &mut Context<Self>) {
        let value = self.inbox_catch_up().clone();
        let phase = text(&value, "phase");
        if Self::catch_up_page_url(&value).is_empty() {
            self.drop_catch_up_page(cx);
        }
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
                let panel = text(ask, "panel");
                // Opened on the next turn of the loop: this runs while a document is taken in. A
                // page shows inside the centered card instead.
                cx.spawn(async move |this, cx| {
                    let _ = this.update(cx, |this, cx| {
                        this.invoke(
                            json!({"type": "inboxCatchUp", "op": "opened", "key": key}),
                            cx,
                        );
                        if !panel.is_empty() {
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

    /// Catch up's keys while its centered card shows: → reads, ← keeps for later, Enter pops the
    /// page out, Z undoes, Escape closes. Answers whether it took the key.
    pub(super) fn inbox_catch_up_key_down(
        &mut self,
        event: &gpui::KeyDownEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        let value = self.inbox_catch_up().clone();
        let phase = text(&value, "phase");
        let page_ask = phase == "ask" && !Self::catch_up_page_url(&value).is_empty();
        if !matches!(phase.as_str(), "status" | "pause" | "end") && !page_ask {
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
            ("ask", "left") => value["ask"]["later"]["command"].clone(),
            ("ask", "enter") => {
                self.open_catch_up_page(&value["ask"], cx);
                return true;
            }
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

    /// Pop out: the page in its own window (the desktop's floating page window, a browser tab on
    /// the web), the way a page card opens it. `card` is the status card or the ask.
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

    /// The run: centered over the window for a status, a page ask, the pause and the end; the thin
    /// strip above the Inbox card (its parent, which is `relative`) while an ask that is not a page
    /// has its panel open.
    pub(super) fn inbox_catch_up_overlay(
        &mut self,
        window_height: f32,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let value = self.inbox_catch_up().clone();
        if !value.is_object() {
            self.drop_catch_up_page(cx);
            return None;
        }
        let s = p.scale;
        let phase = text(&value, "phase");
        let page_url = Self::catch_up_page_url(&value);
        if page_url.is_empty() {
            self.drop_catch_up_page(cx);
        }
        if phase == "ask" && page_url.is_empty() {
            return Some(self.catch_up_strip(&value, p, cx));
        }
        let has_page = !page_url.is_empty();
        let window = self.drawn_window_size;
        let (window_width, window_height) = if window.width > px(0.0) {
            (f32::from(window.width), f32::from(window.height))
        } else {
            (f32::from(self.bounds.get().size.width), window_height)
        };
        let margin = WINDOW_MARGIN * s;
        let panel_width = (window_width - 2.0 * margin)
            .min(
                if has_page {
                    PAGE_PANEL_MAX_WIDTH
                } else {
                    PANEL_MAX_WIDTH
                } * s,
            )
            .max(0.0);
        let panel_height = (window_height - 2.0 * margin)
            .min(PAGE_PANEL_MAX_HEIGHT * s)
            .max(0.0);
        let radius = px(14.0 * s);
        let close = value["close"].clone();
        let header = div()
            .w_full()
            .h(px(44.0 * s))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(8.0 * s))
            .pl(px(16.0 * s))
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
                    .flex_shrink_0()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.foreground)
                    .child(text(&value, "title")),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(p.card_muted)
                    .child(text(&value, "counts")),
            )
            .child(close_button("inbox-catch-up-close", close.clone(), p, cx));
        let body = match phase.as_str() {
            "status" => self.catch_up_status_card(&value, &page_url, p, cx),
            "ask" => self.catch_up_page_ask(&value, &page_url, p, cx),
            "pause" => self.catch_up_pause(&value["pause"], p, cx),
            _ => self.catch_up_end(&value["end"], p, cx),
        };
        let undo = &value["undo"];
        let queue = self.catch_up_queue(&value, p, cx);
        let panel = div()
            .id("inbox-catch-up")
            .relative()
            .w(px(panel_width))
            .when(has_page, |panel| panel.h(px(panel_height)))
            .when(!has_page, |panel| panel.max_h(px(panel_height)))
            .rounded(radius)
            .border_1()
            .border_color(p.composer_border)
            .bg(page_background(p.light))
            .shadow_lg()
            .text_size(px(PROSE_SIZE * s))
            .line_height(px(PROSE_LINE_HEIGHT * s))
            .occlude()
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .relative()
                    .size_full()
                    .flex()
                    .flex_col()
                    .child(header)
                    .children(queue)
                    .child(body)
                    .when(undo.is_object(), |column| {
                        column.child(undo_bar(undo, p, cx))
                    }),
            );
        Some(
            gpui::deferred(
                gpui::anchored()
                    .position_mode(gpui::AnchoredPositionMode::Window)
                    .position(gpui::point(px(0.0), px(0.0)))
                    .child(
                        div()
                            .id("inbox-catch-up-backdrop")
                            .w(px(window_width))
                            .h(px(window_height))
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(gpui::black().opacity(if p.light { 0.22 } else { 0.45 }))
                            .occlude()
                            .on_mouse_down(
                                gpui::MouseButton::Left,
                                cx.listener(move |this, _, _, cx| this.invoke(close.clone(), cx)),
                            )
                            .child(panel),
                    ),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }

    /// The strip of cards still to come, along the card's top: the current one marked, each a
    /// jump to it, and how many more past the last one shown.
    fn catch_up_queue(
        &self,
        value: &Value,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let items: Vec<Value> = value["queue"].as_array().cloned().unwrap_or_default();
        if items.is_empty() {
            return None;
        }
        let s = p.scale;
        let more = value["queueMore"].as_u64().unwrap_or(0);
        let fills = p.neutral_button_fills();
        Some(
            div()
                .id("inbox-catch-up-queue")
                .w_full()
                .flex_shrink_0()
                .flex()
                .gap(px(8.0 * s))
                .px(px(16.0 * s))
                .pb(px(10.0 * s))
                .overflow_x_scroll()
                .children(items.into_iter().enumerate().map(|(index, item)| {
                    let current = item["current"] == true;
                    let command = item["command"].clone();
                    let (icon, icon_color) = if item["kind"] == "status" {
                        ("titlebar/file.svg", p.card_muted)
                    } else {
                        (
                            "titlebar/help-circle.svg",
                            gpui::rgb(crate::app::native_sidebar::status::QUESTION_COLOR).into(),
                        )
                    };
                    let thread = text(&item, "thread");
                    let label = if thread.is_empty() {
                        text(&item, "label")
                    } else {
                        format!("{} \u{b7} {thread}", text(&item, "label"))
                    };
                    div()
                        .id(("inbox-catch-up-queue-card", index))
                        .role(gpui::Role::Button)
                        .aria_label(format!("{label}: {}", text(&item, "title")))
                        .flex_shrink_0()
                        .w(px(QUEUE_CARD_WIDTH * s))
                        .px(px(10.0 * s))
                        .py(px(7.0 * s))
                        .flex()
                        .flex_col()
                        .gap(px(2.0 * s))
                        .rounded(px(8.0 * s))
                        .border_1()
                        .when(current, |card| {
                            card.border_color(p.foreground.opacity(0.55))
                                .bg(p.foreground.opacity(0.08))
                        })
                        .when(!current, |card| card.chat_filled(fills, true))
                        .chat_cursor_pointer()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0 * s))
                                .text_size(px(11.5 * s))
                                .text_color(p.card_muted)
                                .child(
                                    svg()
                                        .path(icon)
                                        .flex_shrink_0()
                                        .size(px(11.0 * s))
                                        .text_color(icon_color),
                                )
                                .child(div().min_w_0().truncate().child(label)),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(px(12.5 * s))
                                .when(current, |title| title.font_weight(FontWeight::SEMIBOLD))
                                .text_color(p.foreground)
                                .child(text(&item, "title")),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.invoke(command.clone(), cx);
                        }))
                }))
                .when(more > 0, |strip| {
                    strip.child(
                        div()
                            .flex_shrink_0()
                            .self_center()
                            .px(px(6.0 * s))
                            .text_color(p.card_muted)
                            .child(format!("+{more} more")),
                    )
                })
                .into_any_element(),
        )
    }

    /// The Live page itself, filling the room left in the card, or its picture while the page is
    /// being made.
    fn catch_up_page_area(
        &mut self,
        url: &str,
        page_id: &str,
        open: &Value,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let page = self.catch_up_page_element(url, p.light, cx);
        let picture = page
            .is_none()
            .then(|| {
                (!page_id.is_empty())
                    .then(|| self.page_thumbnail(page_id, url, false, p.light, cx))
                    .flatten()
            })
            .flatten();
        let open = open.clone();
        div()
            .id("inbox-catch-up-page-area")
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .rounded(px(8.0 * s))
            .border_1()
            .border_color(p.composer_border)
            .bg(page_background(p.light))
            .child(match (page, picture) {
                (Some(page), _) => page,
                (None, Some((image, _))) => img(image)
                    .size_full()
                    .object_fit(gpui::ObjectFit::Cover)
                    .into_any_element(),
                (None, None) => div()
                    .id("inbox-catch-up-page-opening")
                    .size_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(8.0 * s))
                    .text_color(p.card_muted)
                    .chat_cursor_pointer()
                    .child(
                        svg()
                            .path("titlebar/file.svg")
                            .size(px(22.0 * s))
                            .text_color(p.card_muted),
                    )
                    .child("Opening the page\u{2026}")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_catch_up_page(&open, cx);
                    }))
                    .into_any_element(),
            })
            .into_any_element()
    }

    /// A status: who sent it, where it sits among that thread's and when, the page itself, then
    /// Later, Read and Pop out.
    fn catch_up_status_card(
        &mut self,
        value: &Value,
        url: &str,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let card = value["card"].clone();
        let page_id = text(&card, "pageId");
        let thread = text(&card, "thread");
        let place = text(&card, "place");
        let meta = [thread, place, text(&card, "sent")]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" \u{b7} ");
        let page = self.catch_up_page_area(url, &page_id, &card, p, cx);
        let fills = p.neutral_button_fills();
        let later = card["later"].clone();
        let read = card["read"].clone();
        let open_card = card.clone();
        page_column(
            &text(&card, "title"),
            &meta,
            page,
            div()
                .child(key_button(
                    "inbox-catch-up-later",
                    &text(&card, "laterLabel"),
                    "\u{2190}",
                    true,
                    later,
                    fills,
                    p,
                    cx,
                ))
                .child(key_button(
                    "inbox-catch-up-read",
                    &text(&card, "readLabel"),
                    "\u{2192}",
                    false,
                    read,
                    fills,
                    p,
                    cx,
                ))
                .child(pop_out_button(
                    &text(&card, "openLabel"),
                    p,
                    cx.listener(move |this, _, _, cx| this.open_catch_up_page(&open_card, cx)),
                )),
            s,
            p,
        )
    }

    /// An ask that is a page: its title, the page itself, then Later, Stop and Pop out. Answering
    /// it on the page moves the run on by itself.
    fn catch_up_page_ask(
        &mut self,
        value: &Value,
        url: &str,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let ask = value["ask"].clone();
        let page_id = text(&ask["open"]["page"], "pageId");
        let page = self.catch_up_page_area(url, &page_id, &ask, p, cx);
        let fills = p.neutral_button_fills();
        let later = ask["later"]["command"].clone();
        let stop = ask["stop"]["command"].clone();
        let open_ask = ask.clone();
        page_column(
            &text(&ask, "title"),
            "Answer it on the page to move on",
            page,
            div()
                .child(key_button(
                    "inbox-catch-up-ask-later",
                    &text(&ask["later"], "label"),
                    "\u{2190}",
                    true,
                    later,
                    fills,
                    p,
                    cx,
                ))
                .child(
                    div()
                        .id("inbox-catch-up-ask-stop")
                        .role(gpui::Role::Button)
                        .h(px(30.0 * s))
                        .px(px(10.0 * s))
                        .flex()
                        .items_center()
                        .rounded(px(6.0 * s))
                        .text_color(p.muted)
                        .chat_cursor_pointer()
                        .hover(|style| style.text_color(p.foreground))
                        .child(text(&ask["stop"], "label"))
                        .on_click(cx.listener(move |this, _, _, cx| this.invoke(stop.clone(), cx))),
                )
                .child(pop_out_button(
                    &text(&ask, "openLabel"),
                    p,
                    cx.listener(move |this, _, _, cx| this.open_catch_up_page(&open_ask, cx)),
                )),
            s,
            p,
        )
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

/// A page card's column: its title and the line under it, the page, and the buttons, centered.
fn page_column(
    title: &str,
    meta: &str,
    page: AnyElement,
    buttons: gpui::Div,
    s: f32,
    p: &ChatAppearance,
) -> AnyElement {
    div()
        .flex_1()
        .min_h_0()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(10.0 * s))
        .px(px(16.0 * s))
        .pb(px(14.0 * s))
        .child(
            div()
                .w_full()
                .flex()
                .items_baseline()
                .gap(px(10.0 * s))
                .child(
                    div()
                        .flex_shrink_0()
                        .max_w(gpui::relative(0.6))
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.foreground)
                        .child(title.to_string()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(p.card_muted)
                        .child(meta.to_string()),
                ),
        )
        .child(page)
        .child(
            buttons
                .w_full()
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .gap(px(8.0 * s)),
        )
        .into_any_element()
}

/// Pop out: the page in its own window, a quiet button with its key.
fn pop_out_button(
    label: &str,
    p: &ChatAppearance,
    on_click: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> AnyElement {
    let s = p.scale;
    div()
        .id("inbox-catch-up-open")
        .role(gpui::Role::Button)
        .aria_label(label.to_string())
        .h(px(30.0 * s))
        .px(px(10.0 * s))
        .flex()
        .items_center()
        .gap(px(8.0 * s))
        .rounded(px(6.0 * s))
        .text_color(p.muted)
        .chat_cursor_pointer()
        .hover(|style| style.text_color(p.foreground))
        .child(
            svg()
                .path("titlebar/external-link.svg")
                .size(px(13.0 * s))
                .text_color(p.muted),
        )
        .child(label.to_string())
        .child(key_cap("\u{21b5}", p))
        .on_click(on_click)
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
