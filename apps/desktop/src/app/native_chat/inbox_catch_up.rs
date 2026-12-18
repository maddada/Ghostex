//! Catch up (gx-chat-core `extras::inbox_catch_up`, the dock's `catchUpButton` and `catchUp`): the
//! ▶ button with its count in the Inbox bar, and the run it starts. The run draws as one card of a fixed size centered over the window, inside it, over a
//! dimmed backdrop: the list of everything it goes through on the left (the current one marked,
//! the ones to come each a jump, the ones done ticked), the card on the right, and a bar fixed at
//! the card's bottom with every action (Later, Snooze, Not needed; Read, an ask's answers, Go to
//! the asks, Back to the chat), and the Live page window's controls in the header's right corner
//! (⋯ with Pop out, the Keep open pin, ×). A Live page (a status or a ping that is a page) shows
//! as itself, to read, scroll and answer there (catch_up_page.rs, one copy per host); anything else
//! (a to-do style status, an ask, a to-do, a decision, an approval) shows its floating card's content
//! in the card and that card's buttons in the bar (dock_row_card.rs). ← (Later), → (Read), O (Open link), R (Reply), D (Details) and Z (Undo),
//! each rebindable in Settings > Hotkeys, Enter (Pop out) and Escape (close) work while it shows, and a click on the backdrop closes it unless the pin is
//! on (never the click that brings the window back from another app). Answering any
//! ask moves on by itself. The end card closes itself after `closeAfterMs`. The GPUI web build
//! compiles this file too.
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

/// The card's largest size, the same for every step.
const PAGE_PANEL_MAX_WIDTH: f32 = 1180.0;
const PAGE_PANEL_MAX_HEIGHT: f32 = 1040.0;
/// How far the card stays from the window's edges.
const WINDOW_MARGIN: f32 = 28.0;
/// The list beside the card, and the card's narrowest width that still shows it.
const LIST_WIDTH: f32 = 240.0;
const LIST_SHOWN_FROM: f32 = 760.0;
const ICON: &str = "titlebar/stack.svg";
const PLAY_ICON: &str = "titlebar/player-play.svg";
/// The header's ⋯ button, as the chat's menu toggle knows it (menu_toggle.rs).
const MORE_TRIGGER: &str = "inbox-catch-up-more";
/// The ⋯ menu's Pop out row: the chat view opens the page itself (state.rs `invoke`).
pub(super) const POP_OUT: &str = "inboxCatchUpPopOut";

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

    /// The Inbox bar's Catch up button: ▶ and how many things it goes through ("▶ 4"), a quiet
    /// chip before ⋯, there whether the Inbox is open or folded (Q1146 A in gx-chat-core
    /// `inbox_catch_up`). Its hover line names what it goes through.
    pub(super) fn work_dock_catch_up_button(
        &self,
        value: &Value,
        pad: f32,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let command = value["command"].clone();
        let hint = text(value, "hint");
        let count = value["count"].as_u64().unwrap_or(0);
        let hover_bg = p.foreground.opacity(if p.light { 0.075 } else { 0.105 });
        let active_bg = p.foreground.opacity(if p.light { 0.13 } else { 0.16 });
        div()
            .id("work-dock-catch-up")
            .role(gpui::Role::Button)
            .aria_label(format!("{}: {hint}", text(value, "label")))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(4.0 * s))
            .px(px(pad * s))
            .py(px(2.0 * s))
            .rounded(px(6.0 * s))
            .border_1()
            .border_color(gpui::transparent_black())
            .text_color(p.foreground)
            .chat_cursor_pointer()
            .hover(move |style| style.bg(hover_bg))
            .active(move |style| style.bg(active_bg))
            .child(
                svg()
                    .path(PLAY_ICON)
                    .size(px(12.0 * s))
                    .flex_shrink_0()
                    .text_color(p.card_muted),
            )
            .when(count > 0, |button| {
                button.child(
                    div()
                        .font_features(gpui::FontFeatures(vec![("tnum".into(), 1)].into()))
                        .child(count.to_string()),
                )
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.invoke(command.clone(), cx);
            }))
            .with_tip(&format!("Catch up: {hint}, one at a time"))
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
        if !value.is_object() {
            self.drop_catch_up_page(cx);
        } else if Self::catch_up_page_url(&value).is_empty() {
            self.hide_catch_up_page(cx);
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
                self.board.catch_up_snooze = None;
                // Noted on the next turn of the loop: this runs while a document is taken in. Every
                // ask shows inside the card now (Q1008 B); Pop out opens one in its panel.
                cx.spawn(async move |this, cx| {
                    let _ = this.update(cx, |this, cx| {
                        this.invoke(
                            json!({"type": "inboxCatchUp", "op": "opened", "key": key}),
                            cx,
                        );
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

    /// Catch up's keys while its centered card shows, each as Settings > Hotkeys binds it (Catch
    /// up: Later ←, Read →, Open Link O, Reply R, Details D, Undo Z; an ask's Snooze is the Inbox's
    /// S), then Enter pops the page out and Escape closes. Answers whether it took the key.
    pub(super) fn inbox_catch_up_key_down(
        &mut self,
        event: &gpui::KeyDownEvent,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) -> bool {
        use super::keyboard::matches_configured_inbox_hotkey as bound;
        let value = self.inbox_catch_up().clone();
        let phase = text(&value, "phase");
        if !matches!(phase.as_str(), "status" | "pause" | "end" | "ask") {
            return false;
        }
        let keys = &event.keystroke;
        let card = &value["card"];
        let ask = &value["ask"];
        // The row whose link, Reply and Details the bar shows.
        let row = match phase.as_str() {
            "status" => Some(&card["row"]),
            "ask" => Some(&ask["row"]),
            _ => None,
        };
        let pressed = [
            "catchUpLater",
            "catchUpRead",
            "catchUpOpenLink",
            "catchUpReply",
            "catchUpDetails",
            "catchUpUndo",
            "inboxSnooze",
        ]
        .into_iter()
        .find(|id| bound(id, keys));
        let command = match (phase.as_str(), pressed) {
            ("status", Some("catchUpRead")) => card["read"].clone(),
            ("status", Some("catchUpLater")) => card["later"].clone(),
            ("status", Some("catchUpUndo")) => value["undo"]["command"].clone(),
            ("ask", Some("catchUpLater")) => ask["later"]["command"].clone(),
            ("ask", Some("inboxSnooze")) if ask["snooze"].is_array() && ask["gone"].is_null() => {
                self.board.catch_up_snooze = Some(text(ask, "key"));
                cx.notify();
                return true;
            }
            ("pause", Some("catchUpRead")) => value["pause"]["go"]["command"].clone(),
            ("status" | "ask", Some("catchUpOpenLink")) => {
                match row.and_then(super::dock_ask_modal::row_link_command) {
                    Some(command) => command,
                    // A page status has no row: its link is its page, as Pop out opens it.
                    None if phase == "status" && card["open"].is_object() => {
                        self.catch_up_pop_out(cx);
                        return true;
                    }
                    None => return false,
                }
            }
            ("status" | "ask", Some("catchUpReply")) => {
                let row = row.cloned().unwrap_or_default();
                if !Self::row_reply_key_open(&row) {
                    return false;
                }
                if self.snapshot["inboxReplyInChat"] == true {
                    self.invoke(value["close"].clone(), cx);
                }
                return self.reply_to_row_from_key(&row, window, cx);
            }
            ("status" | "ask", Some("catchUpDetails")) => {
                let row = row.cloned().unwrap_or_default();
                if text(&row, "detailsBody").is_empty() {
                    return false;
                }
                self.toggle_row_card_details(
                    super::dock_row_card::RowCardLook {
                        in_catch_up: true,
                        answers: false,
                        reply: false,
                    },
                    &text(&row, "key"),
                );
                cx.notify();
                return true;
            }
            _ => Value::Null,
        };
        if !command.is_null() {
            self.invoke(command, cx);
            return true;
        }
        if keys.modifiers.platform || keys.modifiers.control || keys.modifiers.alt {
            return false;
        }
        let command = match (phase.as_str(), keys.key.as_str()) {
            (_, "escape") => value["close"].clone(),
            ("status" | "ask", "enter") => {
                self.catch_up_pop_out(cx);
                return true;
            }
            ("pause", "enter") => value["pause"]["go"]["command"].clone(),
            ("end", "enter") => value["end"]["back"]["command"].clone(),
            _ => Value::Null,
        };
        if command.is_null() {
            return false;
        }
        self.invoke(command, cx);
        true
    }

    /// Pop out (Enter, or the ⋯ menu's row): the status's page in its own window, an ask's page
    /// in its own window or any other ask in the Inbox's ask panel.
    pub(super) fn catch_up_pop_out(&mut self, cx: &mut Context<Self>) {
        let value = self.inbox_catch_up().clone();
        match text(&value, "phase").as_str() {
            // A to-do style status pops out as its floating card.
            "status" if value["card"]["note"] == true => {
                self.open_dock_ask_modal_cx(&text(&value["card"]["row"], "key"), cx)
            }
            "status" => self.open_catch_up_page(&value["card"], cx),
            "ask" => self.open_catch_up_ask(&value["ask"], cx),
            _ => {}
        }
    }

    /// CDXC:Coordinators 2026-12-10 DECISION:
    /// User (W281, #1551): "add a pin icon at the top right of Catch up; remove the Pop out button from the bottom; show the Live page window's buttons at the top right of Catch up". The header's right corner wears the Live page window's round controls in its order (⋯, the Keep open pin, ×; window/visual_page_modal.rs `top_band`). Pop out moved from the bar into the ⋯ menu (Enter still pops out). The pin keeps the card open when the dimmed window around it is clicked. The page window's Hide has no place here: closing keeps everything in the Inbox, and ▶ starts again.
    fn catch_up_controls(
        &mut self,
        close: Value,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let fills = p.neutral_button_fills();
        let keep_open = self.board.catch_up_keep_open;
        let more_bounds = self.board.catch_up_more.clone();
        let measured = more_bounds.clone();
        let more = round_control(
            "inbox-catch-up-more",
            "titlebar/dots.svg",
            fills,
            p.card_muted,
            p,
        )
        .aria_label("More")
        .when(self.chat_menu_is_open(MORE_TRIGGER), |button| {
            button.bg(fills.pressed)
        })
        .on_click(cx.listener(move |this, _, window, cx| {
            cx.stop_propagation();
            if this.chat_menu_toggled_shut(MORE_TRIGGER, cx) {
                return;
            }
            let rows = vec![json!({
                "label": "Pop out",
                "icon": "titlebar/external-link.svg",
                "description": "In its own window (\u{21b5})",
                "command": { "type": POP_OUT },
            })];
            this.menu_side = Some(super::option_menu::MenuSide::Right);
            this.show_chat_menu(rows, more_bounds.get(), 240.0, window, cx);
        }))
        .with_tip("More")
        .child(
            gpui::canvas(move |bounds, _, _| measured.set(bounds), |_, _, _, _| {})
                .absolute()
                .inset(px(0.0)),
        );
        let pin = round_control(
            "inbox-catch-up-keep-open",
            if keep_open {
                "titlebar/pin-filled.svg"
            } else {
                "titlebar/pin-outline.svg"
            },
            fills,
            if keep_open {
                p.foreground
            } else {
                p.card_muted
            },
            p,
        )
        .aria_label("Keep open")
        .on_click(cx.listener(|this, _, _, cx| {
            cx.stop_propagation();
            this.board.catch_up_keep_open = !this.board.catch_up_keep_open;
            cx.notify();
        }))
        .with_tip(if keep_open {
            "Kept open: clicks around it don't close it"
        } else {
            "Keep open"
        });
        let close = round_control(
            "inbox-catch-up-close",
            "titlebar/x.svg",
            fills,
            p.card_muted,
            p,
        )
        .aria_label("Close")
        .on_click(cx.listener(move |this, _, _, cx| this.invoke(close.clone(), cx)))
        .with_tip("Close; the rest stays in your Inbox");
        div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(6.0 * s))
            .child(more)
            .child(pin)
            .child(close)
            .into_any_element()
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

    /// The run (Q1008 B): one card of a fixed size centered over the window, the same for every
    /// step. The list of everything it goes through on the left (hidden when the window is
    /// narrow), the card itself on the right with its bar fixed at the bottom.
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
            self.hide_catch_up_page(cx);
        }
        let window = self.drawn_window_size;
        let (window_width, window_height) = if window.width > px(0.0) {
            (f32::from(window.width), f32::from(window.height))
        } else {
            (f32::from(self.bounds.get().size.width), window_height)
        };
        let margin = WINDOW_MARGIN * s;
        let panel_width = (window_width - 2.0 * margin)
            .min(PAGE_PANEL_MAX_WIDTH * s)
            .max(0.0);
        let panel_height = (window_height - 2.0 * margin)
            .min(PAGE_PANEL_MAX_HEIGHT * s)
            .max(0.0);
        let show_list = panel_width >= LIST_SHOWN_FROM * s;
        let radius = px(14.0 * s);
        let close = value["close"].clone();
        let header = div()
            .relative()
            .w_full()
            .h(px(44.0 * s))
            .flex_shrink_0()
            .child(crate::app::element::page_cover())
            .flex()
            .items_center()
            .gap(px(8.0 * s))
            .pl(px(16.0 * s))
            .pr(px(8.0 * s))
            .border_b_1()
            .border_color(p.composer_border)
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
            .child(self.catch_up_controls(close.clone(), p, cx));
        // A card that is not a page (a to-do style status, any ping that is not a page) draws its
        // floating card's parts: the content here, the foot's buttons in the bar.
        let row_card = match phase.as_str() {
            "status" if value["card"]["note"] == true => Some((
                value["card"]["row"].clone(),
                status_meta(&value["card"]),
                false,
            )),
            "ask" if page_url.is_empty() => {
                let row = value["ask"]["row"].clone();
                let meta = [text(&row, "thread"), text(&row, "age")]
                    .into_iter()
                    .filter(|part| !part.is_empty())
                    .collect::<Vec<_>>()
                    .join(" \u{b7} ");
                Some((row, meta, true))
            }
            _ => None,
        };
        let mut foot = None;
        let body = if let Some((row, meta, answers)) = row_card {
            let parts = self.dock_row_card_parts(
                &row,
                super::dock_row_card::RowCardLook {
                    in_catch_up: true,
                    answers,
                    reply: false,
                },
                p,
                cx,
            );
            let card_body = catch_up_row_card(&meta, parts.head, parts.column, parts.has_body, p);
            foot = Some((parts.lead, parts.buttons));
            card_body
        } else {
            match phase.as_str() {
                "status" => self.catch_up_status_card(&value, &page_url, p, cx),
                "ask" => self.catch_up_page_ask(&value, &page_url, p, cx),
                "pause" => self.catch_up_pause(&value["pause"], p),
                _ => self.catch_up_end(&value["end"], p),
            }
        };
        let undo = &value["undo"];
        let bar = self.catch_up_bar(&value, &phase, !page_url.is_empty(), foot, p, cx);
        let card = div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .pt(px(12.0 * s))
                    .child(body),
            )
            .when(undo.is_object(), |column| {
                column.child(undo_bar(undo, p, cx))
            })
            .child(bar);
        let panel = div()
            .id("inbox-catch-up")
            .relative()
            .w(px(panel_width))
            .h(px(panel_height))
            .rounded(radius)
            .border_1()
            .border_color(p.composer_border)
            .bg(page_background(p.light))
            .overflow_hidden()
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
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .flex()
                            .when(show_list, |row| {
                                row.child(self.catch_up_list(&value, p, cx))
                            })
                            .child(card),
                    ),
            );
        // CDXC:Coordinators 2026-12-09 WHY:
        // Issue #1518: a web page beside the chat (the Issues column's Ongoing work list) is a
        // native view stacked above everything GPUI draws, so it hid the right side of the card and
        // its answer buttons. The card marks itself as covering pages (`page_cover`), which hides
        // them behind their picture while it shows. With no page of its own the whole backdrop
        // marks; with one, only the window margins, the header and the bar do, so the card's own
        // page (never overlapping those) is not hidden by its own card.
        let own_page = !page_url.is_empty();
        let margin_cover = |id: &'static str, strip: gpui::Div| {
            strip
                .id(id)
                .absolute()
                .child(crate::app::element::page_cover())
        };
        Some(
            gpui::deferred(
                gpui::anchored()
                    .position_mode(gpui::AnchoredPositionMode::Window)
                    .position(gpui::point(px(0.0), px(0.0)))
                    .child(
                        div()
                            .id("inbox-catch-up-backdrop")
                            .relative()
                            .w(px(window_width))
                            .h(px(window_height))
                            .map(|backdrop| {
                                if own_page {
                                    backdrop.children([
                                        margin_cover(
                                            "inbox-catch-up-cover-top",
                                            div().top_0().left_0().w_full().h(px(margin)),
                                        ),
                                        margin_cover(
                                            "inbox-catch-up-cover-bottom",
                                            div().bottom_0().left_0().w_full().h(px(margin)),
                                        ),
                                        margin_cover(
                                            "inbox-catch-up-cover-left",
                                            div().top_0().left_0().h_full().w(px(margin)),
                                        ),
                                        margin_cover(
                                            "inbox-catch-up-cover-right",
                                            div().top_0().right_0().h_full().w(px(margin)),
                                        ),
                                    ])
                                } else {
                                    backdrop.child(crate::app::element::page_cover())
                                }
                            })
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(gpui::black().opacity(if p.light { 0.22 } else { 0.45 }))
                            .occlude()
                            // CDXC:Coordinators 2026-12-10 WHY:
                            // Issue #1551: Catch up closed when the user came back from another
                            // app. The click that brings the window back (`first_mouse`) landed on
                            // this dimmed backdrop and closed the run. That click only activates
                            // the window now, and with the Keep open pin on no backdrop click
                            // closes it; the ×, Escape and finishing the run still do.
                            .on_mouse_down(
                                gpui::MouseButton::Left,
                                cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                                    if event.first_mouse || this.board.catch_up_keep_open {
                                        return;
                                    }
                                    this.invoke(close.clone(), cx)
                                }),
                            )
                            .child(panel),
                    ),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }

    /// The list beside the card (`listView`, CDXC:Coordinators 2026-12-10 in gx-chat-core): plain
    /// one-line rows of what is left, a thread's rows together with space around them, then the
    /// Done row pinned at the bottom, whose rows show faded once opened.
    fn catch_up_list(
        &self,
        value: &Value,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let view = &value["listView"];
        let groups: Vec<Value> = view["groups"].as_array().cloned().unwrap_or_default();
        let done = view["done"].clone();
        let mut index = 0usize;
        let mut children: Vec<AnyElement> = Vec::new();
        for group in &groups {
            let rows: Vec<AnyElement> = group["items"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|item| {
                    index += 1;
                    self.catch_up_list_card(item, index - 1, p, cx)
                })
                .collect();
            if rows.len() > 1 {
                // A thread with several items left: its rows sit together, with space above and
                // below, so they read as one group without a label.
                children.push(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .flex_col()
                        .gap(px(1.0 * s))
                        .my(px(6.0 * s))
                        .children(rows)
                        .into_any_element(),
                );
            } else {
                children.extend(rows);
            }
        }
        // The Done row stays pinned under the scrolling cards, so it is always in reach; the rows
        // it opens go at the end of the cards above it.
        let footer = done.is_object().then(|| {
            for item in done["items"].as_array().into_iter().flatten() {
                children.push(self.catch_up_list_card(item, index, p, cx));
                index += 1;
            }
            let command = done["command"].clone();
            div()
                .flex_shrink_0()
                .px(px(8.0 * s))
                .py(px(6.0 * s))
                .border_t_1()
                .border_color(p.composer_border)
                .child(
                    div()
                        .id("inbox-catch-up-list-done")
                        .flex()
                        .items_center()
                        .gap(px(6.0 * s))
                        .px(px(8.0 * s))
                        .py(px(6.0 * s))
                        .rounded(px(7.0 * s))
                        .text_size(px(11.0 * s))
                        .line_height(px(15.0 * s))
                        .text_color(p.card_muted)
                        .role(gpui::Role::Button)
                        .chat_cursor_pointer()
                        .hover(|style| style.bg(p.foreground.opacity(0.05)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.invoke(command.clone(), cx);
                        }))
                        .child(div().flex_1().child(format!(
                            "{} \u{b7} {}",
                            text(&done, "label"),
                            done["count"].as_u64().unwrap_or_default()
                        )))
                        .child(
                            div()
                                .flex_shrink_0()
                                .child(text(&done, "toggle").to_string()),
                        ),
                )
        });
        div()
            .w(px(LIST_WIDTH * s))
            .flex_shrink_0()
            .h_full()
            .flex()
            .flex_col()
            .border_r_1()
            .border_color(p.composer_border)
            .child(
                div()
                    .id("inbox-catch-up-list")
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .gap(px(3.0 * s))
                    .p(px(8.0 * s))
                    .overflow_y_scroll()
                    .children(children),
            )
            .children(footer)
            .into_any_element()
    }

    /// One plain row of the list: its kind's icon (a page, a pink question, a ✓ once gone through)
    /// and the title on one line, the thread's name in its tip; the current one has a soft fill,
    /// a gone-through one is faded and says in its tip what happened.
    fn catch_up_list_card(
        &self,
        item: &Value,
        index: usize,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let state = text(item, "state");
        let current = state == "current";
        let gone = !matches!(state.as_str(), "current" | "left");
        let command = item["command"].clone();
        let (icon, icon_color): (&str, gpui::Hsla) = if gone {
            ("titlebar/check.svg", p.card_muted)
        } else if item["kind"] == "status" {
            ("titlebar/file.svg", p.card_muted)
        } else if item["kind"] == "ping" {
            // A ping that asks nothing (a finished line of work, a blocked one).
            ("titlebar/bell.svg", p.card_muted)
        } else {
            (
                "titlebar/help-circle.svg",
                gpui::rgb(crate::app::native_sidebar::status::QUESTION_COLOR).into(),
            )
        };
        let thread = text(item, "thread");
        let tip = match state.as_str() {
            "read" => "Read".to_string(),
            "answered" => "Answered".to_string(),
            "later" => "Kept for later".to_string(),
            "snoozed" => "Snoozed".to_string(),
            "dismissed" => "Not needed".to_string(),
            _ if !thread.is_empty() => thread.to_string(),
            _ => "Jump to this one".to_string(),
        };
        div()
            .id(("inbox-catch-up-list-row", index))
            .w_full()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(8.0 * s))
            .px(px(8.0 * s))
            .rounded(px(7.0 * s))
            .when(current, |row| row.bg(p.foreground.opacity(0.08)))
            .when(gone, |row| row.opacity(0.5))
            .with_tip(&tip)
            .when(command.is_object(), |row| {
                row.role(gpui::Role::Button)
                    .chat_cursor_pointer()
                    .hover(|style| style.bg(p.foreground.opacity(0.05)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.invoke(command.clone(), cx);
                    }))
            })
            .child(
                svg()
                    .path(icon)
                    .size(px(12.0 * s))
                    .flex_shrink_0()
                    .text_color(icon_color),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .py(px(5.0 * s))
                    .text_size(px(12.5 * s))
                    .line_height(px(18.0 * s))
                    .text_color(if gone { p.card_muted } else { p.foreground })
                    .child(text(item, "title").to_string()),
            )
            .into_any_element()
    }

    /// The bar at the card's bottom, in the same place on every card: Later, Snooze and Not
    /// needed (an ask's) on the left; the card's own next step on the right (Read, an
    /// ask's answers, Go to the asks, Back to the chat).
    fn catch_up_bar(
        &mut self,
        value: &Value,
        phase: &str,
        has_page: bool,
        foot: Option<(Vec<AnyElement>, Vec<AnyElement>)>,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let fills = p.neutral_button_fills();
        let mut left: Vec<AnyElement> = Vec::new();
        let mut right: Vec<AnyElement> = Vec::new();
        let (foot_lead, foot_buttons) = foot.unwrap_or_default();
        match phase {
            "status" => {
                let card = value["card"].clone();
                left.push(key_button(
                    "inbox-catch-up-later",
                    &text(&card, "laterLabel"),
                    "Keep it in your Inbox for later",
                    &bound_key("catchUpLater"),
                    true,
                    card["later"].clone(),
                    fills,
                    p,
                    cx,
                ));
                // A to-do style status: its link, Details and Reply, then Read (its Seen).
                right.extend(foot_lead);
                right.extend(foot_buttons);
                if let Some(reply) = self.catch_up_reply_button(&card["row"], fills, p, cx) {
                    right.push(reply);
                }
                right.push(key_button(
                    "inbox-catch-up-read",
                    &text(&card, "readLabel"),
                    "Mark it read and go on",
                    &bound_key("catchUpRead"),
                    false,
                    card["read"].clone(),
                    fills,
                    p,
                    cx,
                ));
            }
            "ask" => {
                let ask = value["ask"].clone();
                let key = text(&ask, "key");
                let snoozing = self.board.catch_up_snooze.as_deref() == Some(key.as_str());
                if snoozing {
                    left.push(quiet_text(&format!("Snooze for"), p));
                    for (index, length) in ask["snooze"]
                        .as_array()
                        .cloned()
                        .unwrap_or_default()
                        .into_iter()
                        .enumerate()
                    {
                        let command = length["command"].clone();
                        left.push(
                            plain_button(
                                ("inbox-catch-up-snooze-length", index),
                                &text(&length, "label"),
                                fills,
                                p,
                            )
                            .with_tip(&format!("Bring it back in {}", text(&length, "label")))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.board.catch_up_snooze = None;
                                this.invoke(command.clone(), cx);
                            }))
                            .into_any_element(),
                        );
                    }
                    left.push(
                        quiet_button("inbox-catch-up-snooze-cancel", "Cancel", p)
                            .with_tip("Don't snooze it")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.board.catch_up_snooze = None;
                                cx.notify();
                            }))
                            .into_any_element(),
                    );
                } else {
                    left.push(key_button(
                        "inbox-catch-up-ask-later",
                        &text(&ask["later"], "label"),
                        if ask["gone"].is_object() {
                            "Go on to the next one"
                        } else {
                            "Skip it; it stays in your Inbox"
                        },
                        &bound_key("catchUpLater"),
                        true,
                        ask["later"]["command"].clone(),
                        fills,
                        p,
                        cx,
                    ));
                    if ask["snooze"].is_array() {
                        let snooze_key = key.clone();
                        left.push(
                            plain_button("inbox-catch-up-snooze", "Snooze", fills, p)
                                .with_tip_key("Hide it, then bring it back later", "inboxSnooze")
                                .child(
                                    svg()
                                        .path("titlebar/chevron-down.svg")
                                        .size(px(12.0 * s))
                                        .text_color(p.card_muted),
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.board.catch_up_snooze = Some(snooze_key.clone());
                                    cx.notify();
                                }))
                                .into_any_element(),
                        );
                    }
                    if ask["dismiss"].is_object() {
                        let command = ask["dismiss"]["command"].clone();
                        let label = text(&ask["dismiss"], "label");
                        left.push(
                            plain_button("inbox-catch-up-dismiss", &label, fills, p)
                                .with_tip(dismiss_tip(&label))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.invoke(command.clone(), cx)
                                }))
                                .into_any_element(),
                        );
                    }
                    if ask["gone"].is_object() {
                        // Its page was taken back: Next (the left key) moves on.
                    } else if has_page {
                        right.push(quiet_text("Answer on the page to move on", p));
                    } else if foot_buttons.is_empty() && ask["row"]["needs"] == true {
                        right.push(quiet_text(
                            "Press \u{21b5} to answer it in its own window",
                            p,
                        ));
                    }
                    // Its floating card's foot: item pills, threads and a link, then its answers
                    // (Seen, Done, Approve, a decision's choices) and Details.
                    right.extend(foot_lead);
                    right.extend(foot_buttons);
                    if let Some(reply) = self.catch_up_reply_button(&ask["row"], fills, p, cx) {
                        right.push(reply);
                    }
                }
            }
            "pause" => {
                let pause = &value["pause"];
                let stop = pause["stop"]["command"].clone();
                left.push(
                    quiet_button("inbox-catch-up-stop", &text(&pause["stop"], "label"), p)
                        .with_tip("Close; the asks stay in your Inbox")
                        .on_click(cx.listener(move |this, _, _, cx| this.invoke(stop.clone(), cx)))
                        .into_any_element(),
                );
                right.push(key_button(
                    "inbox-catch-up-go",
                    &text(&pause["go"], "label"),
                    "Go on to the questions",
                    &bound_key("catchUpRead"),
                    false,
                    pause["go"]["command"].clone(),
                    fills,
                    p,
                    cx,
                ));
            }
            _ => {
                let end = &value["end"];
                right.push(key_button(
                    "inbox-catch-up-back",
                    &text(&end["back"], "label"),
                    "Close Catch up",
                    "\u{21b5}",
                    false,
                    end["back"]["command"].clone(),
                    fills,
                    p,
                    cx,
                ));
            }
        }
        div()
            .id("inbox-catch-up-bar")
            .relative()
            .child(crate::app::element::page_cover())
            .w_full()
            .flex_shrink_0()
            .min_h(px(52.0 * s))
            .flex()
            .items_center()
            .gap(px(8.0 * s))
            .px(px(14.0 * s))
            .py(px(10.0 * s))
            .border_t_1()
            .border_color(p.composer_border)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.0 * s))
                    .children(left),
            )
            .child(div().flex_1())
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_end()
                    .items_center()
                    .gap(px(8.0 * s))
                    .children(right),
            )
            .into_any_element()
    }

    /// CDXC:Coordinators 2026-12-10 DECISION:
    /// User (W281 follow-up, #1553): a Reply button in Catch up next to Done, "behaving like the Inbox reply arrow (including the \"Reply in the chat\" setting from #771)", so replying needs no Pop out first. It is the bar's last button on an ask whose row can be replied to: the reply box at the press, or with Reply in the chat on, the reply goes into the chat box and Catch up closes so the chat box can be typed in (the row's floating panel steps aside the same way). Once replied it shows the words sent and takes no second reply, as the row's arrow does. The phone matches (InboxCatchUp.tsx).
    fn catch_up_reply_button(
        &self,
        row: &Value,
        fills: super::appearance::ChatButtonFills,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let reply = row["reply"].clone();
        if !reply.is_object() {
            return None;
        }
        let s = p.scale;
        let replied = text(row, "replied");
        let answer = Self::reply_answer(&reply, &replied, false);
        let picked = answer["picked"] == true;
        let label = if picked {
            format!("Replied: {}", text(&answer, "label"))
        } else {
            "Reply".to_string()
        };
        let in_chat = self.snapshot["inboxReplyInChat"] == true;
        let close = self.inbox_catch_up()["close"].clone();
        Some(
            plain_button("inbox-catch-up-reply", &label, fills, p)
                .child(
                    svg()
                        .path(if picked {
                            "titlebar/check.svg"
                        } else {
                            "titlebar/arrow-back-up.svg"
                        })
                        .size(px(13.0 * s))
                        .flex_shrink_0()
                        .text_color(p.card_muted),
                )
                .when(picked, |button| button.opacity(0.6))
                .with_tip_key(
                    if picked {
                        "Already replied"
                    } else if in_chat {
                        "Reply in the chat box"
                    } else {
                        "Write a reply and send it"
                    },
                    "catchUpReply",
                )
                .on_click(
                    cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                        cx.stop_propagation();
                        if picked {
                            return;
                        }
                        let at = event.position();
                        let command = json!({
                            "question": reply.clone(),
                            "at": [f32::from(at.x), f32::from(at.y)],
                        });
                        if this.snapshot["inboxReplyInChat"] == true {
                            this.invoke(close.clone(), cx);
                        }
                        this.open_row_reply(&command, window, cx);
                    }),
                )
                .into_any_element(),
        )
    }

    /// Pop out for an ask: a page in its own window, any other ask in the Inbox's ask panel.
    fn open_catch_up_ask(&mut self, ask: &Value, cx: &mut Context<Self>) {
        let panel = text(ask, "panel");
        if panel.is_empty() {
            self.open_catch_up_page(ask, cx);
        } else {
            self.open_dock_ask_modal_cx(&panel, cx);
        }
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

    /// A status: who sent it, where it sits among that thread's and when, and the page itself.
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
        let meta = status_meta(&card);
        let page = self.catch_up_page_area(url, &page_id, &card, p, cx);
        let notice = self.catch_up_gone_notice(&card["gone"], p, cx);
        page_column(&text(&card, "title"), &meta, notice, page, s, p)
    }

    /// The line over a page its agent retired or replaced while the run was on it (gx-chat-core
    /// `inbox_catch_up::gone_notice`): Retired or Replaced, what that means, and Open newest when
    /// the newer copy is known. The page stays until the reader moves on.
    fn catch_up_gone_notice(
        &self,
        gone: &Value,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !gone.is_object() {
            return None;
        }
        let s = p.scale;
        let newest = gone["newest"]["command"].clone();
        Some(
            div()
                .id("inbox-catch-up-gone")
                .w_full()
                .flex()
                .items_center()
                .gap(px(10.0 * s))
                .px(px(10.0 * s))
                .py(px(6.0 * s))
                .rounded(px(8.0 * s))
                .border_1()
                .border_color(p.composer_border)
                .child(
                    div()
                        .flex_shrink_0()
                        .px(px(6.0 * s))
                        .rounded(px(4.0 * s))
                        .border_1()
                        .border_color(p.composer_border)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.foreground)
                        .child(text(gone, "label")),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(p.card_muted)
                        .child(text(gone, "line")),
                )
                .when(newest.is_object(), |row| {
                    row.child(
                        plain_button(
                            "inbox-catch-up-open-newest",
                            &text(&gone["newest"], "label"),
                            p.neutral_button_fills(),
                            p,
                        )
                        .with_tip("Open the newer version")
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.invoke(newest.clone(), cx)),
                        ),
                    )
                })
                .into_any_element(),
        )
    }

    /// An ask that is a page: its title and the page itself. Answering it on the page moves the
    /// run on by itself.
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
        let notice = self.catch_up_gone_notice(&ask["gone"], p, cx);
        page_column(
            &text(&ask, "title"),
            &text(&ask["row"], "thread"),
            notice,
            page,
            s,
            p,
        )
    }

    /// Between the statuses and the asks: what was read and kept and how many asks wait; Go to
    /// the asks and Stop here are in the bar.
    fn catch_up_pause(&self, pause: &Value, p: &ChatAppearance) -> AnyElement {
        centered(
            done_column(&text(pause, "title"), &pause["chips"], p)
                .child(div().text_color(p.prose).child(text(pause, "line"))),
        )
    }

    /// The end: what was read, answered and kept, the kept ones listed; Back to the chat is in
    /// the bar.
    fn catch_up_end(&self, end: &Value, p: &ChatAppearance) -> AnyElement {
        let s = p.scale;
        let kept: Vec<Value> = end["kept"].as_array().cloned().unwrap_or_default();
        let note = text(end, "note");
        centered(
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
                                        gpui::rgb(
                                            crate::app::native_sidebar::status::QUESTION_COLOR,
                                        )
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
                }),
        )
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
                .when_some(
                    Some(bound_key("catchUpUndo")).filter(|key| !key.is_empty()),
                    |undo, key| undo.child(key_cap(&key, p)),
                )
                .on_click(cx.listener(move |this, _, _, cx| this.invoke(command.clone(), cx)))
                .with_tip("Undo the last step"),
        )
        .into_any_element()
}

/// A page card's column: its title and the line under it, and the page.
fn page_column(
    title: &str,
    meta: &str,
    notice: Option<AnyElement>,
    page: AnyElement,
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
        .pb(px(12.0 * s))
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
        .children(notice)
        .child(page)
        .into_any_element()
}

/// A status card's line under its title: the thread, its place among that thread's, when sent.
fn status_meta(card: &Value) -> String {
    [
        text(card, "thread"),
        text(card, "place"),
        text(card, "sent"),
    ]
    .into_iter()
    .filter(|part| !part.is_empty())
    .collect::<Vec<_>>()
    .join(" \u{b7} ")
}

/// A card that is not a page: who sent it and when, then its floating card's title and text
/// (dock_row_card.rs), scrolling when longer than the card.
fn catch_up_row_card(
    meta: &str,
    head: gpui::Div,
    column: gpui::Div,
    has_body: bool,
    p: &ChatAppearance,
) -> AnyElement {
    let s = p.scale;
    let pad = super::dock_ask_modal::PANEL_PAD_X;
    div()
        .id("inbox-catch-up-row")
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_y_scroll()
        .py(px(14.0 * s))
        .text_color(p.primary)
        .flex()
        .flex_col()
        .gap(px(8.0 * s))
        .when(!meta.is_empty(), |card| {
            card.child(
                div()
                    .px(px(pad * s))
                    .text_color(p.card_muted)
                    .child(meta.to_string()),
            )
        })
        .child(head)
        .when(has_body, |card| {
            card.child(
                div()
                    .pl(px((pad + super::dock_ask_modal::TEXT_LEAD) * s))
                    .pr(px(pad * s))
                    .pb(px(16.0 * s))
                    .child(column),
            )
        })
        .into_any_element()
}

/// The pause and the end, in the middle of the card's room.
fn centered(column: gpui::Div) -> AnyElement {
    div()
        .flex_1()
        .min_h_0()
        .w_full()
        .flex()
        .items_center()
        .justify_center()
        .overflow_hidden()
        .child(column)
        .into_any_element()
}

/// A bar button with no key: Snooze, Not needed, an answer, a Snooze length.
fn plain_button(
    id: impl Into<gpui::ElementId>,
    label: &str,
    fills: super::appearance::ChatButtonFills,
    p: &ChatAppearance,
) -> gpui::Stateful<gpui::Div> {
    let s = p.scale;
    div()
        .id(id)
        .role(gpui::Role::Button)
        .h(px(30.0 * s))
        .px(px(10.0 * s))
        .flex()
        .items_center()
        .gap(px(6.0 * s))
        .rounded(px(6.0 * s))
        .border_1()
        .text_color(p.foreground)
        .chat_filled(fills, true)
        .chat_cursor_pointer()
        .child(label.to_string())
}

/// A quiet bar button: Stop here, Cancel.
fn quiet_button(id: &'static str, label: &str, p: &ChatAppearance) -> gpui::Stateful<gpui::Div> {
    let s = p.scale;
    div()
        .id(id)
        .role(gpui::Role::Button)
        .h(px(30.0 * s))
        .px(px(8.0 * s))
        .flex()
        .items_center()
        .rounded(px(6.0 * s))
        .text_color(p.muted)
        .chat_cursor_pointer()
        .hover(|style| style.text_color(p.foreground))
        .child(label.to_string())
}

fn quiet_text(words: &str, p: &ChatAppearance) -> AnyElement {
    div()
        .text_color(p.card_muted)
        .child(words.to_string())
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
    tip: &str,
    key: &str,
    later: bool,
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
        // Later leads with a clock, as Inbox rows mark what waits; its key follows the label.
        .when(later, |button| {
            button.child(
                svg()
                    .path("titlebar/clock.svg")
                    .size(px(13.0 * s))
                    .flex_shrink_0()
                    .text_color(p.card_muted),
            )
        })
        .child(label.to_string())
        .when(!key.is_empty(), |button| button.child(key_cap(key, p)))
        .on_click(cx.listener(move |this, _, _, cx| this.invoke(command.clone(), cx)))
        .with_tip(tip)
        .into_any_element()
}

/// A round header control (⋯, the Keep open pin, ×): the Live page window's look
/// (window/page_controls.rs `control_button`), the neutral filled button's fills and no border.
fn round_control(
    id: &'static str,
    icon: &'static str,
    fills: super::appearance::ChatButtonFills,
    icon_color: gpui::Hsla,
    p: &ChatAppearance,
) -> gpui::Stateful<gpui::Div> {
    let s = p.scale;
    div()
        .id(id)
        .relative()
        .role(gpui::Role::Button)
        .flex_shrink_0()
        .size(px(28.0 * s))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .chat_filled(fills, true)
        .chat_cursor_pointer()
        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(svg().path(icon).size(px(14.0 * s)).text_color(icon_color))
}

/// CDXC:Coordinators 2026-12-09 DECISION: User (W136): "please have tooltips for all the buttons
/// like dismiss, snooze, make them short but clear so ppl know what each does". Every Catch up
/// button says on hover what it does, in one short line; the phone has no hover, so none there.
trait CatchUpTip {
    fn with_tip(self, tip: &str) -> Self;
    /// The line, then the key Settings > Hotkeys gives `hotkey` (CDXC:Hotkeys 2026-12-18 in the
    /// hotkey catalog: the bar shows no new key caps, only the tooltips).
    fn with_tip_key(self, tip: &str, hotkey: &'static str) -> Self;
}

impl CatchUpTip for gpui::Stateful<gpui::Div> {
    fn with_tip(self, tip: &str) -> Self {
        let tip = tip.to_string();
        self.tooltip(move |window, cx| {
            crate::app::screenshot_mode::tooltip(tip.clone()).build(window, cx)
        })
    }

    fn with_tip_key(self, tip: &str, hotkey: &'static str) -> Self {
        let tip = tip.to_string();
        self.tooltip(move |window, cx| {
            crate::app::screenshot_mode::tooltip(tip.clone())
                .keys(super::composer::hotkey_chord(Some(hotkey)))
                .build(window, cx)
        })
    }
}

/// The key cap Later and Read wear: their key as Settings > Hotkeys sets it, none when unassigned.
fn bound_key(hotkey: &str) -> String {
    super::composer::hotkey_chord(Some(hotkey))
}

/// What Not needed, Dismiss or Seen does, by the label the ask's row gives it.
fn dismiss_tip(label: &str) -> &'static str {
    match label {
        "Seen" => "Mark it seen and go on",
        "Not needed" => "No answer needed. Undo from Recent",
        _ => "Drop it unanswered. Undo from Recent",
    }
}
